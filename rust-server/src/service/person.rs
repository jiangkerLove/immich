use chrono::{NaiveDate, Utc};
use serde::Serialize;
use sqlx::PgPool;
use uuid::Uuid;

use crate::models::db::asset_edit;
use crate::models::db::auth_permission::Permission;
use crate::models::db::cluster_group;
use crate::models::db::face::{self, CreateAssetFaceData};
use crate::models::db::person::{self, PersonListFilter};
use crate::models::db::person_user::{
    self, PersonOwnerId, PersonUserDeleteItem, PersonUserInsert, PersonUserRole, PersonUserShare,
    PersonUsersSearch, SharingDirection,
};
use crate::models::db::users;
use crate::models::dto::auth::AuthDto;
use crate::models::response::face::{AssetFaceResponse, map_asset_face_with_edits};
use crate::models::response::response::ErrorResp;
use crate::models::response::search::{PersonResponse, map_person};
use crate::models::response::user::UserResponse;
use crate::service::access::require_assets_access;
use crate::service::access::require_person_ids_access;
use crate::service::album::{BulkIdErrorReason, BulkIdResponse};
use crate::service::job::JobService;
use crate::service::media::visibility::asset_dimensions_from_exif;
use crate::service::resource_paths::Resource;
use crate::service::websocket::WebSocketHub;
use crate::utils::file_response::{CacheControl, FileResponse, file_response, guess_mime};
use crate::utils::permission::require_permission;
use crate::utils::query::parse_query_bool;
use crate::utils::transform::{
    FaceBoundingBox, FaceTransformDimensions, ImageDimensions, inverse_transform_face_bounding_box,
};

#[derive(Clone)]
pub struct PersonService {
    pool: PgPool,
    jobs: JobService,
    websocket: WebSocketHub,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PeopleResponse {
    pub total: i64,
    pub hidden: i64,
    pub people: Vec<PersonResponse>,
    pub has_next_page: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonStatisticsResponse {
    pub assets: i64,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonSearchQuery {
    pub with_hidden: Option<String>,
    pub closest_person_id: Option<Uuid>,
    pub closest_asset_id: Option<Uuid>,
    #[serde(default = "default_page")]
    pub page: i64,
    #[serde(default = "default_size")]
    pub size: i64,
}

#[derive(serde::Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PersonCreateReq {
    pub name: Option<String>,
    pub birth_date: Option<String>,
    pub is_hidden: Option<bool>,
    pub is_favorite: Option<bool>,
    pub color: Option<String>,
}

#[derive(serde::Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PersonUpdateReq {
    pub name: Option<String>,
    pub birth_date: Option<String>,
    pub is_hidden: Option<bool>,
    pub is_favorite: Option<bool>,
    pub color: Option<String>,
    pub feature_face_asset_id: Option<Uuid>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeopleUpdateItemReq {
    pub id: Uuid,
    #[serde(flatten)]
    pub update: PersonUpdateReq,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeopleUpdateReq {
    pub people: Vec<PeopleUpdateItemReq>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BulkIdsReq {
    pub ids: Vec<Uuid>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetFaceUpdateItemReq {
    pub person_id: Uuid,
    pub asset_id: Uuid,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetFaceUpdateReq {
    pub data: Vec<AssetFaceUpdateItemReq>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergePersonReq {
    pub ids: Vec<Uuid>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FaceQuery {
    pub id: Uuid,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FaceReassignReq {
    pub id: Uuid,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetFaceCreateReq {
    pub person_id: Uuid,
    pub asset_id: Uuid,
    pub image_width: i32,
    pub image_height: i32,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetFaceDeleteReq {
    pub force: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonUserShareResponse {
    pub person_id: Uuid,
    pub shared_by_id: Uuid,
    pub shared_with_id: Uuid,
    pub role: PersonUserRole,
    pub shared_by: UserResponse,
    pub shared_with: UserResponse,
}

pub type PersonUsersResponse = Vec<PersonUserShareResponse>;

#[derive(serde::Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PersonUsersSearchQuery {
    pub person_id: Option<Uuid>,
    pub direction: Option<SharingDirection>,
    pub shared_by_id: Option<Uuid>,
    pub shared_with_id: Option<Uuid>,
    pub role: Option<PersonUserRole>,
}

#[derive(Debug, Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PeopleUsersUpsertType {
    Everyone,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeopleUsersUpsertReq {
    pub person_ids: Option<Vec<Uuid>>,
    pub r#type: Option<PeopleUsersUpsertType>,
    pub shared_with_ids: Vec<Uuid>,
    pub role: PersonUserRole,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonUserDeleteItemReq {
    pub person_id: Uuid,
    pub shared_with_id: Uuid,
    pub shared_by_id: Option<Uuid>,
}

pub type PersonUsersDeleteReq = Vec<PersonUserDeleteItemReq>;

fn default_page() -> i64 {
    1
}

fn default_size() -> i64 {
    500
}

impl PersonService {
    pub fn new(pool: PgPool, jobs: JobService, websocket: WebSocketHub) -> Self {
        Self {
            pool,
            jobs,
            websocket,
        }
    }

    pub async fn get_all(
        &self,
        auth: &AuthDto,
        query: &PersonSearchQuery,
    ) -> Result<PeopleResponse, ErrorResp> {
        require_permission(auth, Permission::PersonRead)?;
        let with_hidden = query
            .with_hidden
            .as_deref()
            .and_then(parse_query_bool)
            .unwrap_or(false);
        let page = query.page.max(1);
        let size = query.size.clamp(1, 1000);
        let offset = (page - 1) * size;

        let mut closest_face_id = query.closest_asset_id;
        if let Some(closest_person_id) = query.closest_person_id {
            let person = person::get_by_id_for_owner(&self.pool, &auth.user.id, &closest_person_id)
                .await?
                .ok_or_else(|| ErrorResp::NotFound("Person not found".to_string()))?;
            let face_id = person::get_face_asset_id(&self.pool, &auth.user.id, &person.id)
                .await?
                .ok_or_else(|| ErrorResp::NotFound("Person not found".to_string()))?;
            closest_face_id = Some(face_id);
        }

        let filter = PersonListFilter {
            with_hidden,
            closest_face_id,
            limit: size + 1,
            offset,
        };

        let counts = person::count_for_user(&self.pool, &auth.user.id).await?;
        let mut items = person::list_for_user(&self.pool, &auth.user.id, &filter).await?;

        let has_next_page = items.len() as i64 > size;
        if has_next_page {
            items.pop();
        }

        Ok(PeopleResponse {
            total: counts.total,
            hidden: counts.hidden,
            people: items.iter().map(map_person).collect(),
            has_next_page,
        })
    }

    pub async fn get(&self, auth: &AuthDto, id: &Uuid) -> Result<PersonResponse, ErrorResp> {
        require_permission(auth, Permission::PersonRead)?;
        self.find_or_fail(auth, id).await
    }

    pub async fn get_statistics(
        &self,
        auth: &AuthDto,
        id: &Uuid,
    ) -> Result<PersonStatisticsResponse, ErrorResp> {
        require_permission(auth, Permission::PersonStatistics)?;
        require_permission(auth, Permission::PersonRead)?;
        self.require_person_owner(auth, &[*id]).await?;
        let stats = person::get_statistics(&self.pool, &auth.user.id, id).await?;
        Ok(PersonStatisticsResponse {
            assets: stats.assets,
        })
    }

    pub async fn get_thumbnail(
        &self,
        auth: &AuthDto,
        id: &Uuid,
    ) -> Result<axum::response::Response, ErrorResp> {
        require_permission(auth, Permission::PersonRead)?;
        let row = person::get_by_id_for_owner(&self.pool, &auth.user.id, id)
            .await?
            .ok_or_else(|| ErrorResp::NotFound("Not Found".to_string()))?;

        if row.thumbnail_path.is_empty() {
            return Err(ErrorResp::NotFound("Not Found".to_string()));
        }

        let path = row.thumbnail_path.clone();
        file_response(FileResponse {
            path,
            content_type: guess_mime(&row.thumbnail_path),
            file_name: None,
            cache_control: CacheControl::PrivateWithoutCache,
            range: None,
            allow_cross_origin: auth.allows_cross_origin_resource(),
        })
        .await
    }

    pub async fn create(
        &self,
        auth: &AuthDto,
        dto: &PersonCreateReq,
    ) -> Result<PersonResponse, ErrorResp> {
        require_permission(auth, Permission::PersonCreate)?;
        let birth_date = parse_birth_date(dto.birth_date.as_deref())?;
        let color = parse_color(dto.color.as_deref())?;
        let row = person::create(
            &self.pool,
            &auth.user.id,
            dto.name.as_deref(),
            birth_date,
            dto.is_hidden,
            dto.is_favorite,
            color.as_deref(),
        )
        .await?;
        self.websocket.emit_resource_event(
            [auth.user.id],
            [Resource::people(), Resource::search_person()],
            std::iter::empty::<String>(),
        );
        Ok(map_person(&row))
    }

    pub async fn update(
        &self,
        auth: &AuthDto,
        id: &Uuid,
        dto: &PersonUpdateReq,
    ) -> Result<PersonResponse, ErrorResp> {
        require_permission(auth, Permission::PersonUpdate)?;
        self.require_person_owner(auth, &[*id]).await?;

        let birth_date_update = match dto.birth_date.as_deref() {
            None => None,
            Some(value) => Some(parse_birth_date(Some(value))?),
        };

        let color_update = match dto.color.as_deref() {
            None => None,
            Some(value) => Some(parse_color(Some(value))?),
        };

        let update_face_asset_id = if let Some(asset_id) = dto.feature_face_asset_id {
            require_assets_access(&self.pool, auth, &[asset_id], Permission::AssetRead).await?;
            let face_id = person::get_face_id_for_feature_update(&self.pool, id, &asset_id)
                .await?
                .ok_or_else(|| {
                    ErrorResp::BadRequest(
                        "Invalid assetId for feature face or asset is offline".to_string(),
                    )
                })?;
            Some(Some(face_id))
        } else {
            None
        };

        let row = person::update(
            &self.pool,
            id,
            &auth.user.id,
            dto.name.as_deref(),
            birth_date_update,
            dto.is_hidden,
            dto.is_favorite,
            color_update.as_ref().map(|value| value.as_deref()),
            update_face_asset_id,
        )
        .await?;

        if update_face_asset_id.is_some() {
            self.jobs
                .queue_person_generate_thumbnail(&auth.user.id, id)
                .await?;
        }

        self.websocket.emit_resource_event(
            [auth.user.id],
            [Resource::person(id), Resource::search_person()],
            std::iter::empty::<String>(),
        );

        Ok(map_person(&row))
    }

    pub async fn update_all(
        &self,
        auth: &AuthDto,
        dto: &PeopleUpdateReq,
    ) -> Result<Vec<BulkIdResponse>, ErrorResp> {
        require_permission(auth, Permission::PersonUpdate)?;
        let mut results = Vec::with_capacity(dto.people.len());
        for item in &dto.people {
            match self.update(auth, &item.id, &item.update).await {
                Ok(_) => results.push(BulkIdResponse {
                    id: item.id,
                    success: true,
                    error: None,
                    error_message: None,
                }),
                Err(_) => results.push(BulkIdResponse {
                    id: item.id,
                    success: false,
                    error: Some(BulkIdErrorReason::Unknown),
                    error_message: None,
                }),
            }
        }
        // `update` already emits per person; also refresh the collection once.
        if results.iter().any(|result| result.success) {
            self.websocket.emit_resource_event(
                [auth.user.id],
                [Resource::people(), Resource::search_person()],
                std::iter::empty::<String>(),
            );
        }
        Ok(results)
    }

    pub async fn delete(&self, auth: &AuthDto, id: &Uuid) -> Result<(), ErrorResp> {
        self.delete_all(auth, &BulkIdsReq { ids: vec![*id] }).await
    }

    pub async fn delete_all(&self, auth: &AuthDto, dto: &BulkIdsReq) -> Result<(), ErrorResp> {
        require_permission(auth, Permission::PersonDelete)?;
        self.require_person_owner(auth, &dto.ids).await?;
        let mut user_ids = vec![auth.user.id];
        if let Ok(shares) = person_user::search_people_users(
            &self.pool,
            &auth.user.id,
            &PersonUsersSearch {
                person_id: None,
                direction: None,
                shared_by_id: Some(auth.user.id),
                shared_with_id: None,
                role: None,
            },
        )
        .await
        {
            for share in shares {
                if dto.ids.contains(&share.person_id) {
                    user_ids.push(share.shared_with_id);
                }
            }
        }
        self.unlink_people_thumbnails(&auth.user.id, &dto.ids)
            .await?;
        person::delete_for_owner(&self.pool, &auth.user.id, &dto.ids).await?;
        person::delete_empty_groups(&self.pool).await?;
        self.websocket.emit_resource_event(
            user_ids,
            [Resource::search_person()],
            dto.ids.iter().map(Resource::person),
        );
        Ok(())
    }

    pub async fn reassign_faces(
        &self,
        auth: &AuthDto,
        target_id: &Uuid,
        dto: &AssetFaceUpdateReq,
    ) -> Result<Vec<PersonResponse>, ErrorResp> {
        require_permission(auth, Permission::PersonUpdate)?;
        require_permission(auth, Permission::PersonReassign)?;
        require_permission(auth, Permission::PersonCreate)?;
        self.require_person_owner(auth, &[*target_id]).await?;

        let target_needs_feature = person::get_face_asset_id(&self.pool, &auth.user.id, target_id)
            .await?
            .is_none();
        let mut change_feature_photo = Vec::new();

        for item in &dto.data {
            self.require_person_owner(auth, &[item.person_id]).await?;
            let face_ids =
                person::list_face_ids_for_asset(&self.pool, &item.person_id, &item.asset_id)
                    .await?;
            let source_feature =
                person::get_face_asset_id(&self.pool, &auth.user.id, &item.person_id).await?;
            change_feature_photo.extend(feature_photo_targets(
                target_needs_feature,
                *target_id,
                item.person_id,
                source_feature,
                &face_ids,
            ));
            for face_id in face_ids {
                if !face::owner_owns_face(&self.pool, &auth.user.id, &face_id).await? {
                    return Err(ErrorResp::BadRequest(
                        "Not found or no person.create access".to_string(),
                    ));
                }
                person::reassign_face(&self.pool, &face_id, target_id).await?;
            }
        }

        change_feature_photo.sort_unstable();
        change_feature_photo.dedup();
        if !change_feature_photo.is_empty() {
            self.create_new_feature_photo(&auth.user.id, &change_feature_photo)
                .await?;
        }

        self.websocket.emit_resource_event(
            [auth.user.id],
            [Resource::people()],
            std::iter::empty::<String>(),
        );
        self.websocket.emit_resource_event(
            [auth.user.id],
            [Resource::faces()],
            std::iter::empty::<String>(),
        );

        let person = self.find_or_fail(auth, target_id).await?;
        Ok(vec![person; dto.data.len()])
    }

    pub async fn merge(
        &self,
        auth: &AuthDto,
        target_id: &Uuid,
        dto: &MergePersonReq,
    ) -> Result<Vec<BulkIdResponse>, ErrorResp> {
        require_permission(auth, Permission::PersonUpdate)?;
        require_permission(auth, Permission::PersonMerge)?;
        self.require_person_owner(auth, &[*target_id]).await?;

        if dto.ids.iter().any(|id| id == target_id) {
            return Err(ErrorResp::BadRequest(
                "Cannot merge a person into themselves".to_string(),
            ));
        }

        let mut results = Vec::new();
        let mut allowed = Vec::new();
        for merge_id in &dto.ids {
            if !person::owner_owns_people(&self.pool, &auth.user.id, &[*merge_id]).await? {
                results.push(BulkIdResponse {
                    id: *merge_id,
                    success: false,
                    error: Some(BulkIdErrorReason::NoPermission),
                    error_message: None,
                });
                continue;
            }
            allowed.push(*merge_id);
        }

        let rows = person::list_for_merge(&self.pool, &allowed).await?;
        let mut current_owner: Option<Uuid> = None;
        let mut primary: Option<person::PersonRow> = None;
        for row in rows {
            if current_owner != Some(row.owner_id) {
                primary = person::get_by_id_for_owner(&self.pool, &row.owner_id, target_id).await?;
                current_owner = Some(row.owner_id);
            }
            let Some(primary_person) = primary.as_ref() else {
                continue;
            };

            let decision = merge_decision(
                &primary_person.name,
                primary_person.birth_date,
                &row.name,
                row.birth_date,
            );
            if decision.conflict {
                continue;
            }
            if decision.copy_name.is_some() || decision.copy_birth.is_some() {
                primary = Some(
                    person::update(
                        &self.pool,
                        target_id,
                        &row.owner_id,
                        decision.copy_name.as_deref(),
                        decision.copy_birth.map(Some),
                        None,
                        None,
                        None,
                        None,
                    )
                    .await?,
                );
            }

            person::reassign_faces_by_person(&self.pool, &row.id, target_id, &row.owner_id).await?;
            if !row.thumbnail_path.is_empty() {
                let _ = tokio::fs::remove_file(&row.thumbnail_path).await;
            }
            person::delete_for_owner(&self.pool, &row.owner_id, &[row.id]).await?;
            results.push(BulkIdResponse {
                id: row.id,
                success: true,
                error: None,
                error_message: None,
            });
        }

        if results.iter().any(|result| result.success) {
            let deleted: Vec<String> = results
                .iter()
                .filter(|result| result.success)
                .map(|result| Resource::person(&result.id))
                .collect();
            self.websocket.emit_resource_event(
                [auth.user.id],
                [Resource::people(), Resource::search_person()],
                std::iter::empty::<String>(),
            );
            self.websocket.emit_resource_event(
                [auth.user.id],
                [Resource::faces()],
                std::iter::empty::<String>(),
            );
            self.websocket.emit_resource_event(
                [auth.user.id],
                std::iter::empty::<String>(),
                deleted,
            );
        }

        Ok(results)
    }

    pub async fn create_face(
        &self,
        auth: &AuthDto,
        dto: &AssetFaceCreateReq,
    ) -> Result<(), ErrorResp> {
        require_permission(auth, Permission::FaceCreate)?;
        require_assets_access(&self.pool, auth, &[dto.asset_id], Permission::AssetUpdate).await?;
        self.require_person_owner(auth, &[dto.person_id]).await?;

        let mut image_width = dto.image_width;
        let mut image_height = dto.image_height;
        let mut x1 = dto.x;
        let mut y1 = dto.y;
        let mut x2 = dto.x + dto.width;
        let mut y2 = dto.y + dto.height;

        let edits = asset_edit::list_by_asset(&self.pool, &dto.asset_id).await?;

        if !edits.is_empty() {
            let (asset_width, asset_height, exif_width, exif_height) =
                face::get_asset_scale_for_face(&self.pool, &dto.asset_id)
                    .await?
                    .ok_or_else(|| {
                        ErrorResp::BadRequest("Asset does not have valid dimensions".to_string())
                    })?;

            if asset_width <= 0
                || asset_height <= 0
                || exif_width <= 0
                || exif_height <= 0
                || dto.image_width <= 0
            {
                return Err(ErrorResp::BadRequest(
                    "Asset does not have valid dimensions".to_string(),
                ));
            }

            let box_in_original = inverse_transform_face_bounding_box(
                FaceBoundingBox {
                    bounding_box_x1: dto.x,
                    bounding_box_y1: dto.y,
                    bounding_box_x2: dto.x + dto.width,
                    bounding_box_y2: dto.y + dto.height,
                    image_width: dto.image_width,
                    image_height: dto.image_height,
                },
                &edits,
                FaceTransformDimensions {
                    edited: ImageDimensions {
                        width: asset_width,
                        height: asset_height,
                    },
                    original: ImageDimensions {
                        width: exif_width,
                        height: exif_height,
                    },
                },
            );
            x1 = box_in_original.bounding_box_x1;
            y1 = box_in_original.bounding_box_y1;
            x2 = box_in_original.bounding_box_x2;
            y2 = box_in_original.bounding_box_y2;
            image_width = box_in_original.image_width;
            image_height = box_in_original.image_height;
        }

        face::create_asset_face(
            &self.pool,
            &CreateAssetFaceData {
                person_id: dto.person_id,
                asset_id: dto.asset_id,
                image_width,
                image_height,
                bounding_box_x1: x1.min(x2),
                bounding_box_y1: y1.min(y2),
                bounding_box_x2: x1.max(x2),
                bounding_box_y2: y1.max(y2),
            },
        )
        .await?;

        if face::get_person_face_asset_id(&self.pool, &auth.user.id, &dto.person_id)
            .await?
            .is_none()
        {
            self.create_new_feature_photo(&auth.user.id, &[dto.person_id])
                .await?;
        }

        self.websocket.emit_resource_event(
            [auth.user.id],
            [Resource::person(&dto.person_id)],
            std::iter::empty::<String>(),
        );
        self.websocket.emit_resource_event(
            [auth.user.id],
            [Resource::faces()],
            std::iter::empty::<String>(),
        );

        Ok(())
    }

    pub async fn get_faces_by_asset(
        &self,
        auth: &AuthDto,
        asset_id: &Uuid,
    ) -> Result<Vec<AssetFaceResponse>, ErrorResp> {
        require_permission(auth, Permission::FaceRead)?;
        require_assets_access(&self.pool, auth, &[*asset_id], Permission::AssetRead).await?;

        let rows = face::get_faces_by_asset(&self.pool, asset_id, &auth.user.id).await?;
        let edits = asset_edit::list_by_asset(&self.pool, asset_id).await?;
        let asset = face::get_asset_for_faces(&self.pool, asset_id).await?;
        let exif_dims = asset
            .as_ref()
            .map(|value| {
                asset_dimensions_from_exif(
                    value.exif_image_width,
                    value.exif_image_height,
                    value.orientation.as_deref(),
                )
            })
            .unwrap_or(crate::service::media::visibility::ImageDimensions {
                width: 0.0,
                height: 0.0,
            });
        let image_dimensions = ImageDimensions {
            width: exif_dims.width as i32,
            height: exif_dims.height as i32,
        };

        Ok(rows
            .iter()
            .map(|row| map_asset_face_with_edits(row, &auth.user.id, &edits, image_dimensions))
            .collect())
    }

    pub async fn reassign_face_by_id(
        &self,
        auth: &AuthDto,
        person_id: &Uuid,
        face_id: &Uuid,
    ) -> Result<PersonResponse, ErrorResp> {
        require_permission(auth, Permission::FaceUpdate)?;
        require_permission(auth, Permission::PersonUpdate)?;
        require_permission(auth, Permission::PersonCreate)?;
        self.require_person_owner(auth, &[*person_id]).await?;
        if !face::owner_owns_face(&self.pool, &auth.user.id, face_id).await? {
            return Err(ErrorResp::BadRequest(
                "Not found or no person.create access".to_string(),
            ));
        }

        let face_row = face::get_face_by_id(&self.pool, face_id, &auth.user.id)
            .await?
            .ok_or_else(|| ErrorResp::BadRequest("Face not found".to_string()))?;

        person::reassign_face(&self.pool, face_id, person_id).await?;

        let target_face_asset_id =
            face::get_person_face_asset_id(&self.pool, &auth.user.id, person_id).await?;
        if target_face_asset_id.is_none() {
            self.create_new_feature_photo(&auth.user.id, &[*person_id])
                .await?;
        }

        let mut person_paths = vec![Resource::person(person_id)];
        if let Some(old_person_id) = face_row.person_id {
            if face::get_person_face_asset_id(&self.pool, &auth.user.id, &old_person_id).await?
                == Some(*face_id)
            {
                self.create_new_feature_photo(&auth.user.id, &[old_person_id])
                    .await?;
            }
            if old_person_id != *person_id {
                person_paths.push(Resource::person(&old_person_id));
            }
        }

        self.websocket.emit_resource_event(
            [auth.user.id],
            person_paths,
            std::iter::empty::<String>(),
        );
        self.websocket.emit_resource_event(
            [auth.user.id],
            [Resource::faces()],
            std::iter::empty::<String>(),
        );

        self.find_or_fail(auth, person_id).await
    }

    pub async fn delete_face(
        &self,
        auth: &AuthDto,
        face_id: &Uuid,
        dto: &AssetFaceDeleteReq,
    ) -> Result<(), ErrorResp> {
        require_permission(auth, Permission::FaceDelete)?;
        self.require_face_owner(auth, face_id).await?;

        let face_row = face::get_face_by_id(&self.pool, face_id, &auth.user.id).await?;

        if dto.force {
            face::delete_asset_face(&self.pool, face_id).await?;
        } else {
            face::soft_delete_asset_face(&self.pool, face_id).await?;
        }

        if let Some(person_id) = face_row.and_then(|row| row.person_id) {
            self.websocket.emit_resource_event(
                [auth.user.id],
                [Resource::person(&person_id)],
                std::iter::empty::<String>(),
            );
        }
        self.websocket.emit_resource_event(
            [auth.user.id],
            [Resource::faces()],
            std::iter::empty::<String>(),
        );
        Ok(())
    }

    async fn require_face_owner(&self, auth: &AuthDto, face_id: &Uuid) -> Result<(), ErrorResp> {
        if !face::owner_owns_face(&self.pool, &auth.user.id, face_id).await? {
            return Err(ErrorResp::BadRequest(
                "Not found or no face access".to_string(),
            ));
        }
        Ok(())
    }

    async fn create_new_feature_photo(
        &self,
        owner_id: &Uuid,
        person_ids: &[Uuid],
    ) -> Result<(), ErrorResp> {
        for person_id in person_ids {
            if let Some(face_id) = face::get_random_face_id(&self.pool, person_id).await? {
                face::set_person_face_asset_id(&self.pool, owner_id, person_id, Some(face_id))
                    .await?;
                self.jobs
                    .queue_person_generate_thumbnail(owner_id, person_id)
                    .await?;
            }
        }
        Ok(())
    }

    async fn unlink_people_thumbnails(
        &self,
        owner_id: &Uuid,
        ids: &[Uuid],
    ) -> Result<(), ErrorResp> {
        let paths = person::get_thumbnail_paths_for_owner(&self.pool, owner_id, ids)
            .await
            .map_err(ErrorResp::from)?;
        for path in paths {
            let _ = tokio::fs::remove_file(path).await;
        }
        Ok(())
    }

    async fn find_or_fail(&self, auth: &AuthDto, id: &Uuid) -> Result<PersonResponse, ErrorResp> {
        let row = person::get_by_id_for_owner(&self.pool, &auth.user.id, id)
            .await?
            .ok_or_else(|| ErrorResp::BadRequest("Person not found".to_string()))?;
        Ok(map_person(&row))
    }

    pub async fn get_users_for_people(
        &self,
        auth: &AuthDto,
        query: &PersonUsersSearchQuery,
    ) -> Result<PersonUsersResponse, ErrorResp> {
        require_permission(auth, Permission::PersonRead)?;
        let shares = person_user::search_people_users(
            &self.pool,
            &auth.user.id,
            &PersonUsersSearch {
                person_id: query.person_id,
                direction: query.direction,
                shared_by_id: query.shared_by_id,
                shared_with_id: query.shared_with_id,
                role: query.role,
            },
        )
        .await?;
        Ok(shares.into_iter().map(map_person_user_share).collect())
    }

    pub async fn upsert_people_users(
        &self,
        auth: &AuthDto,
        dto: &PeopleUsersUpsertReq,
    ) -> Result<(), ErrorResp> {
        require_permission(auth, Permission::PersonUpdate)?;

        if dto.shared_with_ids.contains(&auth.user.id) {
            return Err(ErrorResp::BadRequest(
                "Cannot share a person with yourself".to_string(),
            ));
        }

        if dto.person_ids.is_none() && dto.r#type.is_none() {
            return Err(ErrorResp::BadRequest(
                "Either personIds or type must be provided".to_string(),
            ));
        }

        if let Some(person_ids) = &dto.person_ids {
            let access_ids: Vec<PersonOwnerId> = person_ids
                .iter()
                .map(|person_group_id| PersonOwnerId {
                    person_group_id: *person_group_id,
                    owner_id: auth.user.id,
                })
                .collect();
            require_person_ids_access(&self.pool, auth, &access_ids, Permission::PersonUpdate)
                .await?;
        }

        let cluster_group_id = users::cluster_group_ids(&self.pool, &[auth.user.id])
            .await?
            .get(&auth.user.id)
            .copied()
            .ok_or_else(|| ErrorResp::BadRequest("User not found".to_string()))?;

        let cluster_users =
            cluster_group::get_users(&self.pool, &cluster_group_id, &auth.user.id).await?;
        let cluster_user_ids: std::collections::HashSet<Uuid> =
            cluster_users.into_iter().map(|u| u.id).collect();

        for shared_with_id in &dto.shared_with_ids {
            if !cluster_user_ids.contains(shared_with_id) {
                return Err(ErrorResp::BadRequest(
                    "All users must be in the same cluster group".to_string(),
                ));
            }
        }

        let shared_by_id = auth.user.id;

        if let Some(person_ids) = &dto.person_ids {
            let mut items = Vec::with_capacity(person_ids.len() * dto.shared_with_ids.len());
            for shared_with_id in &dto.shared_with_ids {
                for person_group_id in person_ids {
                    items.push(PersonUserInsert {
                        person_group_id: *person_group_id,
                        shared_by_id,
                        shared_with_id: *shared_with_id,
                        role: dto.role,
                    });
                }
            }
            let _ = person_user::create_all(&self.pool, &items).await?;
        } else {
            let _ = person_user::create_all_for_owner(
                &self.pool,
                &shared_by_id,
                &dto.shared_with_ids,
                dto.role,
            )
            .await?;
        }

        let mut user_ids = vec![auth.user.id];
        user_ids.extend(dto.shared_with_ids.iter().copied());
        self.websocket.emit_resource_event(
            user_ids,
            [Resource::people(), Resource::search_person()],
            std::iter::empty::<String>(),
        );

        Ok(())
    }

    pub async fn remove_users_from_people(
        &self,
        auth: &AuthDto,
        dto: &PersonUsersDeleteReq,
    ) -> Result<(), ErrorResp> {
        require_permission(auth, Permission::PersonUpdate)?;

        let access_ids: Vec<PersonOwnerId> = dto
            .iter()
            .map(|item| PersonOwnerId {
                person_group_id: item.person_id,
                owner_id: item.shared_by_id.unwrap_or(auth.user.id),
            })
            .collect();
        require_person_ids_access(&self.pool, auth, &access_ids, Permission::PersonUpdate).await?;

        let mut user_ids = vec![auth.user.id];
        user_ids.extend(dto.iter().map(|item| item.shared_with_id));

        let delete_items: Vec<PersonUserDeleteItem> = dto
            .iter()
            .map(|item| PersonUserDeleteItem {
                person_id: item.person_id,
                shared_with_id: item.shared_with_id,
            })
            .collect();

        person_user::delete_all(&self.pool, &auth.user.id, &delete_items).await?;
        self.websocket.emit_resource_event(
            user_ids,
            [Resource::people(), Resource::search_person()],
            std::iter::empty::<String>(),
        );
        Ok(())
    }

    async fn require_person_owner(&self, auth: &AuthDto, ids: &[Uuid]) -> Result<(), ErrorResp> {
        if !person::owner_owns_people(&self.pool, &auth.user.id, ids).await? {
            return Err(ErrorResp::BadRequest(
                "Not found or no person access".to_string(),
            ));
        }
        Ok(())
    }
}

fn map_person_user_share(share: PersonUserShare) -> PersonUserShareResponse {
    PersonUserShareResponse {
        person_id: share.person_id,
        shared_by_id: share.shared_by_id,
        shared_with_id: share.shared_with_id,
        role: share.role,
        shared_by: share.shared_by,
        shared_with: share.shared_with,
    }
}

/// Official `reassignFaces` only refreshes a feature photo after a face actually moves.
pub(crate) fn feature_photo_targets(
    target_needs_feature: bool,
    target_id: Uuid,
    source_id: Uuid,
    source_feature_face: Option<Uuid>,
    moved_face_ids: &[Uuid],
) -> Vec<Uuid> {
    let mut ids = Vec::new();
    for face_id in moved_face_ids {
        if target_needs_feature {
            ids.push(target_id);
        }
        if source_feature_face == Some(*face_id) {
            ids.push(source_id);
        }
    }
    ids
}

struct MergeDecision {
    conflict: bool,
    copy_name: Option<String>,
    copy_birth: Option<NaiveDate>,
}

/// TypeScript `mergePerson`: skip when the source has a different name or birth date.
/// An empty primary name still conflicts with a named source, so the name is not copied.
fn merge_decision(
    primary_name: &str,
    primary_birth: Option<NaiveDate>,
    merge_name: &str,
    merge_birth: Option<NaiveDate>,
) -> MergeDecision {
    let copy_name =
        (primary_name.is_empty() && !merge_name.is_empty()).then(|| merge_name.to_string());
    let copy_birth = if primary_birth.is_none() {
        merge_birth
    } else {
        None
    };
    let name_conflict = !merge_name.is_empty() && merge_name != primary_name;
    let birth_conflict = merge_birth.is_some() && merge_birth != primary_birth;
    MergeDecision {
        conflict: name_conflict || birth_conflict,
        copy_name,
        copy_birth,
    }
}

fn parse_birth_date(value: Option<&str>) -> Result<Option<NaiveDate>, ErrorResp> {
    match value {
        None => Ok(None),
        Some("") => Ok(None),
        Some(raw) => {
            let date = NaiveDate::parse_from_str(raw, "%Y-%m-%d")
                .map_err(|_| ErrorResp::BadRequest("Invalid birth date".to_string()))?;
            if date > Utc::now().date_naive() {
                return Err(ErrorResp::BadRequest(
                    "Birth date cannot be in the future".to_string(),
                ));
            }
            Ok(Some(date))
        }
    }
}

fn parse_color(value: Option<&str>) -> Result<Option<String>, ErrorResp> {
    match value {
        None => Ok(None),
        Some("") => Ok(None),
        Some(raw) => {
            let hex = raw.trim();
            if !is_valid_hex_color(hex) {
                return Err(ErrorResp::BadRequest("Invalid color".to_string()));
            }
            Ok(Some(if hex.starts_with('#') {
                hex.to_string()
            } else {
                format!("#{hex}")
            }))
        }
    }
}

fn is_valid_hex_color(value: &str) -> bool {
    let digits = value.strip_prefix('#').unwrap_or(value);
    matches!(digits.len(), 3 | 4 | 6 | 8) && digits.chars().all(|ch| ch.is_ascii_hexdigit())
}

/// Official `handlePersonCleanup`: drop people with no faces, then empty groups.
pub(crate) async fn cleanup_people(pool: &PgPool) -> Result<(), String> {
    let people = person::list_without_faces(pool)
        .await
        .map_err(|err| err.to_string())?;

    for (_, thumbnail_path) in &people {
        if !thumbnail_path.is_empty() {
            let _ = tokio::fs::remove_file(thumbnail_path).await;
        }
    }

    if !people.is_empty() {
        let ids: Vec<Uuid> = people.into_iter().map(|(id, _)| id).collect();
        let deleted = ids.len();
        person::delete_by_ids(pool, &ids)
            .await
            .map_err(|err| err.to_string())?;
        tracing::info!("deleted {deleted} people without faces");
    }

    let person_groups = person::delete_empty_groups(pool)
        .await
        .map_err(|err| err.to_string())?;
    let cluster_groups = person::delete_orphaned_cluster_groups(pool)
        .await
        .map_err(|err| err.to_string())?;
    if person_groups > 0 || cluster_groups > 0 {
        tracing::info!(
            "Deleted {person_groups} empty person groups and {cluster_groups} orphaned cluster groups"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;

    use super::{feature_photo_targets, merge_decision};
    use uuid::Uuid;

    fn date(value: &str) -> NaiveDate {
        NaiveDate::parse_from_str(value, "%Y-%m-%d").unwrap()
    }

    #[test]
    fn merge_skips_conflicting_name_or_birth_date() {
        let same = merge_decision(
            "Alice",
            Some(date("1976-06-30")),
            "Alice",
            Some(date("1976-06-30")),
        );
        assert!(!same.conflict);

        let unnamed_into_named = merge_decision("Alice", None, "", None);
        assert!(!unnamed_into_named.conflict);
        assert!(unnamed_into_named.copy_name.is_none());

        let renamed = merge_decision("Alice", None, "Bob", None);
        assert!(renamed.conflict);

        let named_into_empty = merge_decision("", None, "Alice", None);
        assert!(named_into_empty.conflict);

        let birth_mismatch = merge_decision(
            "Alice",
            Some(date("1976-06-30")),
            "Alice",
            Some(date("1980-01-01")),
        );
        assert!(birth_mismatch.conflict);

        let birth_onto_unknown = merge_decision("Alice", None, "Alice", Some(date("1976-06-30")));
        assert!(birth_onto_unknown.conflict);
    }

    #[test]
    fn feature_photo_waits_until_a_face_moves() {
        let target = Uuid::nil();
        let source = Uuid::from_u128(1);
        let face = Uuid::from_u128(2);
        assert!(feature_photo_targets(true, target, source, None, &[]).is_empty());
        assert_eq!(
            feature_photo_targets(true, target, source, Some(face), &[face]),
            vec![target, source]
        );
        assert_eq!(
            feature_photo_targets(false, target, source, None, &[face]),
            Vec::<Uuid>::new()
        );
    }
}
