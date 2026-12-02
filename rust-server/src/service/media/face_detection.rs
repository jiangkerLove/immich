use std::collections::HashSet;
use std::path::Path;

use sqlx::PgPool;
use uuid::Uuid;

use crate::models::db::asset_edit;
use crate::models::db::face::{self, NewMlFace};
use crate::models::db::ml_job::{self, DetectFaceAssetFace};
use crate::models::db::system_metadata::{
    get_machine_learning_config, is_facial_recognition_enabled,
};
use crate::service::job::JobService;
use crate::service::media::edits::output_dimensions;
use crate::service::media::visibility::asset_dimensions_from_exif;
use crate::service::ml;
use crate::utils::transform::{
    FaceBoundingBox, FaceTransformDimensions, ImageDimensions, inverse_transform_face_bounding_box,
};

const JOBS_BATCH_SIZE: usize = 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaceDetectionOutcome {
    Skipped,
    Failed,
    Success,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaceDetectionQueueAllOutcome {
    Skipped,
    Success,
}

#[derive(Clone)]
pub struct FaceDetectionService {
    pool: PgPool,
    jobs: JobService,
}

impl FaceDetectionService {
    pub fn new(pool: PgPool, jobs: JobService) -> Self {
        Self { pool, jobs }
    }

    pub async fn queue_all(
        &self,
        force: Option<bool>,
    ) -> Result<FaceDetectionQueueAllOutcome, String> {
        let config = get_machine_learning_config(&self.pool)
            .await
            .map_err(|err| err.to_string())?;
        if !is_facial_recognition_enabled(&config) {
            return Ok(FaceDetectionQueueAllOutcome::Skipped);
        }

        if force.unwrap_or(false) {
            face::delete_ml_faces(&self.pool)
                .await
                .map_err(|err| err.to_string())?;
            crate::service::person::cleanup_people(&self.pool).await?;
            crate::models::db::person::vacuum_faces(&self.pool, true)
                .await
                .map_err(|err| err.to_string())?;
        }

        let asset_ids = ml_job::stream_for_detect_faces(&self.pool, force)
            .await
            .map_err(|err| err.to_string())?;

        for chunk in asset_ids.chunks(JOBS_BATCH_SIZE) {
            for asset_id in chunk {
                self.jobs
                    .queue_asset_detect_faces(asset_id, None)
                    .await
                    .map_err(|err| err.to_string())?;
            }
        }

        if force.is_none() {
            self.jobs
                .queue_person_cleanup()
                .await
                .map_err(|err| err.to_string())?;
        }

        Ok(FaceDetectionQueueAllOutcome::Success)
    }

    pub async fn detect_asset(&self, asset_id: &Uuid) -> Result<FaceDetectionOutcome, String> {
        let config = get_machine_learning_config(&self.pool)
            .await
            .map_err(|err| err.to_string())?;
        if !is_facial_recognition_enabled(&config) {
            return Ok(FaceDetectionOutcome::Skipped);
        }

        let Some(asset) = ml_job::get_for_detect_faces(&self.pool, asset_id)
            .await
            .map_err(|err| err.to_string())?
        else {
            return Ok(FaceDetectionOutcome::Failed);
        };

        let Some(preview_path) = asset.preview_path else {
            return Ok(FaceDetectionOutcome::Failed);
        };

        if asset.visibility == "hidden" {
            return Ok(FaceDetectionOutcome::Skipped);
        }

        if !Path::new(&preview_path).exists() {
            return Ok(FaceDetectionOutcome::Failed);
        }

        let existing_faces = parse_existing_faces(asset.faces);
        let asset_edits = asset_edit::from_action_parameters_json(asset.edits);
        let edits = if asset.preview_is_edited {
            asset_edits.as_slice()
        } else {
            &[]
        };
        let original = asset_dimensions_from_exif(
            asset.exif_image_width,
            asset.exif_image_height,
            asset.orientation.as_deref(),
        );
        let original_dimensions = ImageDimensions {
            width: original.width as i32,
            height: original.height as i32,
        };
        let (edited_width, edited_height) = output_dimensions(
            edits,
            original_dimensions.width.max(0) as u32,
            original_dimensions.height.max(0) as u32,
        );
        let edited_dimensions = ImageDimensions {
            width: edited_width as i32,
            height: edited_height as i32,
        };

        let detection = ml::detect_faces(
            &config,
            Path::new(&preview_path),
            &config.facial_recognition.model_name,
            config.facial_recognition.min_score,
        )
        .await
        .map_err(|err| err.to_string())?;

        let mut ml_face_ids: HashSet<Uuid> = existing_faces
            .iter()
            .filter(|face| face.source_type == "machine-learning")
            .map(|face| face.id)
            .collect();

        let mut faces_to_add = Vec::new();
        let mut face_ids_to_remove = Vec::new();
        let mut new_face_ids = Vec::new();

        for detected in &detection.faces {
            let box_in_original = inverse_transform_face_bounding_box(
                FaceBoundingBox {
                    bounding_box_x1: detected.x1 as i32,
                    bounding_box_y1: detected.y1 as i32,
                    bounding_box_x2: detected.x2 as i32,
                    bounding_box_y2: detected.y2 as i32,
                    image_width: detection.image_width,
                    image_height: detection.image_height,
                },
                edits,
                FaceTransformDimensions {
                    edited: edited_dimensions,
                    original: original_dimensions,
                },
            );
            let matched = existing_faces
                .iter()
                .find(|face| normalized_iou(face, &box_in_original) > 0.5);

            if let Some(existing) = matched {
                if !ml_face_ids.remove(&existing.id) {
                    face::upsert_face_embedding(&self.pool, &existing.id, &detected.embedding)
                        .await
                        .map_err(|err| err.to_string())?;
                }
            } else {
                let face_id = Uuid::new_v4();
                faces_to_add.push(NewMlFace {
                    id: face_id,
                    asset_id: *asset_id,
                    image_width: box_in_original.image_width,
                    image_height: box_in_original.image_height,
                    bounding_box_x1: box_in_original.bounding_box_x1,
                    bounding_box_y1: box_in_original.bounding_box_y1,
                    bounding_box_x2: box_in_original.bounding_box_x2,
                    bounding_box_y2: box_in_original.bounding_box_y2,
                    embedding: &detected.embedding,
                });
                new_face_ids.push(face_id);
            }
        }

        face_ids_to_remove.extend(ml_face_ids);

        if !faces_to_add.is_empty() || !face_ids_to_remove.is_empty() {
            face::refresh_ml_faces(&self.pool, &faces_to_add, &face_ids_to_remove)
                .await
                .map_err(|err| err.to_string())?;
        }

        if !new_face_ids.is_empty() {
            self.jobs
                .queue_facial_recognition_queue_all(false, None)
                .await
                .map_err(|err| err.to_string())?;
            for face_id in new_face_ids {
                self.jobs
                    .queue_facial_recognition(&face_id, false)
                    .await
                    .map_err(|err| err.to_string())?;
            }
        }

        ml_job::set_faces_recognized_at(&self.pool, asset_id)
            .await
            .map_err(|err| err.to_string())?;

        Ok(FaceDetectionOutcome::Success)
    }
}

#[derive(Debug)]
struct BoundingBox {
    x1: f64,
    y1: f64,
    x2: f64,
    y2: f64,
}

fn parse_existing_faces(value: Option<serde_json::Value>) -> Vec<DetectFaceAssetFace> {
    value
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default()
}

/// Official `imageHeight || 1`: a stored size of 0 is treated as 1.
fn face_match_scale(detected: i32, stored: i32) -> f64 {
    let denom = if stored == 0 { 1 } else { stored };
    detected as f64 / f64::from(denom)
}

fn normalized_iou(face: &DetectFaceAssetFace, new_face: &FaceBoundingBox) -> f64 {
    let face_width = face.image_width.max(1) as f64;
    let face_height = face.image_height.max(1) as f64;
    let new_width = new_face.image_width.max(1) as f64;
    let new_height = new_face.image_height.max(1) as f64;

    let box1 = BoundingBox {
        x1: face.bounding_box_x1 as f64 / face_width,
        y1: face.bounding_box_y1 as f64 / face_height,
        x2: face.bounding_box_x2 as f64 / face_width,
        y2: face.bounding_box_y2 as f64 / face_height,
    };
    let box2 = BoundingBox {
        x1: new_face.bounding_box_x1 as f64 / new_width,
        y1: new_face.bounding_box_y1 as f64 / new_height,
        x2: new_face.bounding_box_x2 as f64 / new_width,
        y2: new_face.bounding_box_y2 as f64 / new_height,
    };

    let x1 = f64::max(box1.x1, box2.x1);
    let y1 = f64::max(box1.y1, box2.y1);
    let x2 = f64::min(box1.x2, box2.x2);
    let y2 = f64::min(box1.y2, box2.y2);

    let intersection = f64::max(0.0, x2 - x1) * f64::max(0.0, y2 - y1);
    let area1 = (box1.x2 - box1.x1) * (box1.y2 - box1.y1);
    let area2 = (box2.x2 - box2.x1) * (box2.y2 - box2.y1);
    let union = area1 + area2 - intersection;

    if union <= 0.0 {
        0.0
    } else {
        intersection / union
    }
}

#[cfg(test)]
mod tests {
    use super::face_match_scale;

    #[test]
    fn zero_stored_face_size_scales_as_one() {
        assert_eq!(face_match_scale(800, 0), 800.0);
        assert_eq!(face_match_scale(400, 200), 2.0);
    }
}
