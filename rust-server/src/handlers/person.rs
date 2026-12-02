use axum::Extension;
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use uuid::Uuid;

use crate::app_state::AppState;
use crate::models::dto::auth::AuthDto;
use crate::models::response::response::ErrorResp;
use crate::models::response::search::PersonResponse;
use crate::service::album::BulkIdResponse;
use crate::service::person::{
    AssetFaceUpdateReq, BulkIdsReq, MergePersonReq, PeopleResponse, PeopleUpdateReq,
    PeopleUsersUpsertReq, PersonCreateReq, PersonSearchQuery, PersonStatisticsResponse,
    PersonUpdateReq, PersonUsersDeleteReq, PersonUsersResponse, PersonUsersSearchQuery,
};

pub async fn get_people_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthDto>,
    Query(query): Query<PersonSearchQuery>,
) -> Result<Json<PeopleResponse>, ErrorResp> {
    Ok(Json(state.services.person.get_all(&auth, &query).await?))
}

pub async fn create_person_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthDto>,
    Json(dto): Json<PersonCreateReq>,
) -> Result<(axum::http::StatusCode, Json<PersonResponse>), ErrorResp> {
    Ok((
        axum::http::StatusCode::CREATED,
        Json(state.services.person.create(&auth, &dto).await?),
    ))
}

pub async fn update_people_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthDto>,
    Json(dto): Json<PeopleUpdateReq>,
) -> Result<Json<Vec<BulkIdResponse>>, ErrorResp> {
    Ok(Json(state.services.person.update_all(&auth, &dto).await?))
}

pub async fn delete_people_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthDto>,
    Json(dto): Json<BulkIdsReq>,
) -> Result<StatusCode, ErrorResp> {
    state.services.person.delete_all(&auth, &dto).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn get_person_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthDto>,
    Path(id): Path<Uuid>,
) -> Result<Json<PersonResponse>, ErrorResp> {
    Ok(Json(state.services.person.get(&auth, &id).await?))
}

pub async fn update_person_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthDto>,
    Path(id): Path<Uuid>,
    Json(dto): Json<PersonUpdateReq>,
) -> Result<Json<PersonResponse>, ErrorResp> {
    Ok(Json(state.services.person.update(&auth, &id, &dto).await?))
}

pub async fn delete_person_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthDto>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ErrorResp> {
    state.services.person.delete(&auth, &id).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn get_person_statistics_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthDto>,
    Path(id): Path<Uuid>,
) -> Result<Json<PersonStatisticsResponse>, ErrorResp> {
    Ok(Json(
        state.services.person.get_statistics(&auth, &id).await?,
    ))
}

pub async fn get_person_thumbnail_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthDto>,
    Path(id): Path<Uuid>,
) -> Result<axum::response::Response, ErrorResp> {
    state.services.person.get_thumbnail(&auth, &id).await
}

pub async fn reassign_faces_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthDto>,
    Path(id): Path<Uuid>,
    Json(dto): Json<AssetFaceUpdateReq>,
) -> Result<Json<Vec<PersonResponse>>, ErrorResp> {
    Ok(Json(
        state
            .services
            .person
            .reassign_faces(&auth, &id, &dto)
            .await?,
    ))
}

async fn merge_people_ordered(
    state: &AppState,
    auth: &AuthDto,
    ids: &[Uuid],
) -> Result<Vec<BulkIdResponse>, ErrorResp> {
    if ids.len() < 2 {
        return Err(ErrorResp::BadRequest(
            "At least two people are required for merging".to_string(),
        ));
    }
    let unique: std::collections::HashSet<_> = ids.iter().collect();
    if unique.len() != ids.len() {
        return Err(ErrorResp::BadRequest(
            "Cannot merge a person into themselves".to_string(),
        ));
    }
    let target_id = ids[0];
    let sources = MergePersonReq {
        ids: ids[1..].to_vec(),
    };
    state
        .services
        .person
        .merge(auth, &target_id, &sources)
        .await
}

/// `POST /api/people/merge` — TypeScript `mergePeople`.
pub async fn merge_people_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthDto>,
    Json(dto): Json<MergePersonReq>,
) -> Result<Json<Vec<BulkIdResponse>>, ErrorResp> {
    Ok(Json(merge_people_ordered(&state, &auth, &dto.ids).await?))
}

/// Deprecated: `POST /api/people/:id/merge` — same as merge with path id first in the ordered list.
pub async fn merge_person_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthDto>,
    Path(id): Path<Uuid>,
    Json(dto): Json<MergePersonReq>,
) -> Result<Json<Vec<BulkIdResponse>>, ErrorResp> {
    let mut ids = vec![id];
    ids.extend_from_slice(&dto.ids);
    Ok(Json(merge_people_ordered(&state, &auth, &ids).await?))
}

pub async fn get_people_users_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthDto>,
    Query(query): Query<PersonUsersSearchQuery>,
) -> Result<Json<PersonUsersResponse>, ErrorResp> {
    Ok(Json(
        state
            .services
            .person
            .get_users_for_people(&auth, &query)
            .await?,
    ))
}

pub async fn upsert_people_users_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthDto>,
    Json(dto): Json<PeopleUsersUpsertReq>,
) -> Result<StatusCode, ErrorResp> {
    state
        .services
        .person
        .upsert_people_users(&auth, &dto)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn remove_people_users_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthDto>,
    Json(dto): Json<PersonUsersDeleteReq>,
) -> Result<StatusCode, ErrorResp> {
    state
        .services
        .person
        .remove_users_from_people(&auth, &dto)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
