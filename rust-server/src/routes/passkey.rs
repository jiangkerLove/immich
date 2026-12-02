use axum::Router;
use axum::routing::{delete, get, patch, post};

use crate::app_state::AppState;
use crate::handlers::passkey::{
    delete_passkey_handler, finish_authentication_handler, finish_registration_handler,
    get_passkey_handler, search_passkeys_handler, start_authentication_handler,
    start_registration_handler, update_passkey_handler, well_known_webauthn_handler,
};

pub fn public_router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/passkeys/authentication/start",
            post(start_authentication_handler),
        )
        .route(
            "/api/passkeys/authentication/finish",
            post(finish_authentication_handler),
        )
        .route("/.well-known/webauthn", get(well_known_webauthn_handler))
}

pub fn protected_router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/passkeys/registration/start",
            post(start_registration_handler),
        )
        .route(
            "/api/passkeys/registration/finish",
            post(finish_registration_handler),
        )
        .route("/api/passkeys", get(search_passkeys_handler))
        .route("/api/passkeys/{id}", get(get_passkey_handler))
        .route("/api/passkeys/{id}", patch(update_passkey_handler))
        .route("/api/passkeys/{id}", delete(delete_passkey_handler))
}
