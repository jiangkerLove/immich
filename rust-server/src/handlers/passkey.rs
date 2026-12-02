use axum::Extension;
use axum::Json;
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, Response, StatusCode};
use serde_json::Value;
use uuid::Uuid;

use crate::app_state::AppState;
use crate::models::dto::auth::AuthDto;
use crate::models::request::auth::LoginReq;
use crate::models::response::response::ErrorResp;
use crate::service::passkey::{
    PasskeyAuthenticationFinishReq, PasskeyRegistrationFinishReq, PasskeyResponse,
    PasskeySearchReq, PasskeyUpdateReq,
};
use crate::utils::response::respond_with_auth_cookies;

fn header_origin(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(axum::http::header::ORIGIN)
        .and_then(|value| value.to_str().ok())
}

pub async fn start_registration_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthDto>,
    headers: HeaderMap,
) -> Result<Json<Value>, ErrorResp> {
    Ok(Json(
        state
            .services
            .passkey
            .start_registration(&auth, header_origin(&headers))
            .await?,
    ))
}

pub async fn finish_registration_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthDto>,
    Extension(login_details): Extension<LoginReq>,
    headers: HeaderMap,
    Json(dto): Json<PasskeyRegistrationFinishReq>,
) -> Result<Json<PasskeyResponse>, ErrorResp> {
    Ok(Json(
        state
            .services
            .passkey
            .finish_registration(&auth, &dto, header_origin(&headers), &login_details)
            .await?,
    ))
}

pub async fn start_authentication_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ErrorResp> {
    Ok(Json(
        state
            .services
            .passkey
            .start_authentication(header_origin(&headers))
            .await?,
    ))
}

pub async fn finish_authentication_handler(
    State(state): State<AppState>,
    Extension(login_details): Extension<LoginReq>,
    headers: HeaderMap,
    Json(dto): Json<PasskeyAuthenticationFinishReq>,
) -> Result<Response<Body>, ErrorResp> {
    let body = state
        .services
        .passkey
        .finish_authentication(&dto, header_origin(&headers), &login_details)
        .await?;
    let mut response = crate::utils::response::json_response(&body);
    let headers_mut = response.headers_mut();
    for cookie in respond_with_auth_cookies(
        &body,
        login_details.is_secure,
        &body.access_token,
        "passkey",
    )
    .headers()
    .get_all(axum::http::header::SET_COOKIE)
    {
        headers_mut.append(axum::http::header::SET_COOKIE, cookie.clone());
    }
    Ok(response)
}

pub async fn search_passkeys_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthDto>,
    Query(dto): Query<PasskeySearchReq>,
) -> Result<Json<Vec<PasskeyResponse>>, ErrorResp> {
    Ok(Json(state.services.passkey.search(&auth, &dto).await?))
}

pub async fn get_passkey_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthDto>,
    Path(id): Path<Uuid>,
) -> Result<Json<PasskeyResponse>, ErrorResp> {
    Ok(Json(state.services.passkey.get(&auth, &id).await?))
}

pub async fn update_passkey_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthDto>,
    Path(id): Path<Uuid>,
    Json(dto): Json<PasskeyUpdateReq>,
) -> Result<Json<PasskeyResponse>, ErrorResp> {
    Ok(Json(state.services.passkey.update(&auth, &id, &dto).await?))
}

pub async fn delete_passkey_handler(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthDto>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ErrorResp> {
    state.services.passkey.delete(&auth, &id).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn well_known_webauthn_handler(
    State(state): State<AppState>,
) -> Result<Json<crate::service::passkey::WellKnownPasskeyResp>, ErrorResp> {
    Ok(Json(state.services.passkey.get_well_known().await?))
}
