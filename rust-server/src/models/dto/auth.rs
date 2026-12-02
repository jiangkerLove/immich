use crate::models::db::api_key::AuthApiKey;
use crate::models::db::sessions::AuthSession;
use crate::models::db::shared_links::AuthSharedLinkDb;
use crate::models::db::users::AuthUserDb;
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct AuthDto {
    pub user: AuthUserDb,
    pub api_key: Option<AuthApiKey>,
    pub session: Option<AuthSession>,
    pub shared_link: Option<AuthSharedLinkDb>,
}

impl AuthDto {
    /// Matches TS `@CrossOriginResource`: allow CORP when not cookie-bound.
    pub fn allows_cross_origin_resource(&self) -> bool {
        self.api_key.is_some()
            || self.shared_link.is_some()
            || self
                .session
                .as_ref()
                .is_some_and(|session| session.explicit)
    }
}
