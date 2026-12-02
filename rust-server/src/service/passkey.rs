use std::collections::HashSet;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{Duration, Utc};
use serde::Deserialize;
use serde_json::Value;
use sqlx::PgPool;
use url::Url;
use uuid::Uuid;
use webauthn_rs::prelude::*;

use crate::models::db::auth_challenge::{
    self, AuthChallengeType, NewAuthChallenge, consume_challenge, create_challenge,
};
use crate::models::db::auth_permission::Permission;
use crate::models::db::passkey::{self, NewPasskey, PasskeyRow, PasskeySearch};
use crate::models::db::users::UserDb;
use crate::models::dto::auth::AuthDto;
use crate::models::request::auth::LoginReq;
use crate::models::response::auth::LoginResp;
use crate::models::response::response::ErrorResp;
use crate::service::access::require_passkey_access;
use crate::service::auth::AuthService;
use crate::utils::system_config::{get_merged, json_bool, json_str};

const RP_NAME: &str = "Immich";
const MOBILE_RP_ID: &str = "my.immich.app";
const IOS_ORIGIN: &str = "https://my.immich.app";

const ANDROID_CERTIFICATE_FINGERPRINTS: &[&str] = &[
    "86:C5:C4:55:DF:AF:49:85:92:3A:8F:35:AD:B3:1D:0C:9E:0B:95:7D:7F:94:C2:D2:AF:6A:24:38:AA:96:00:20",
    "5A:22:C1:83:47:54:05:F5:49:C4:EB:9F:B2:6C:2E:93:A3:EF:9C:57:66:15:0A:7A:F3:8C:8D:3F:E5:15:CC:D6",
];

#[derive(Clone)]
pub struct PasskeyService {
    pool: PgPool,
    auth: AuthService,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PasskeyResponse {
    pub id: Uuid,
    pub name: Option<String>,
    pub created_at: chrono::DateTime<Utc>,
    pub updated_at: chrono::DateTime<Utc>,
    pub used_at: Option<chrono::DateTime<Utc>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PasskeyRegistrationFinishReq {
    pub name: Option<String>,
    pub response: Value,
}

#[derive(Debug, Deserialize)]
pub struct PasskeyAuthenticationFinishReq {
    pub response: Value,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PasskeySearchReq {
    pub id: Option<Uuid>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PasskeyUpdateReq {
    pub name: Option<String>,
}

impl PasskeyService {
    pub fn new(pool: PgPool, auth: AuthService) -> Self {
        Self { pool, auth }
    }

    pub async fn start_registration(
        &self,
        auth: &AuthDto,
        origin: Option<&str>,
    ) -> Result<Value, ErrorResp> {
        self.require_session(auth)?;
        let (rp_id, _) = self.relying_party(origin).await?;

        let passkeys = passkey::PasskeyRow::search(
            &self.pool,
            &PasskeySearch {
                id: None,
                user_id: Some(auth.user.id),
            },
        )
        .await
        .map_err(ErrorResp::from)?;

        let exclude: Option<Vec<CredentialID>> = if passkeys.is_empty() {
            None
        } else {
            Some(
                passkeys
                    .iter()
                    .filter_map(|row| URL_SAFE_NO_PAD.decode(&row.credential_id).ok())
                    .collect(),
            )
        };

        let webauthn = self.build_webauthn(&rp_id, origin)?;
        let (options, reg_state) = webauthn
            .start_passkey_registration(auth.user.id, &auth.user.email, &auth.user.name, exclude)
            .map_err(|_| ErrorResp::BadRequest("Passkey registration failed".to_string()))?;

        let options_value = serde_json::to_value(&options)
            .map_err(|err| ErrorResp::ServerError(err.to_string()))?;
        let challenge = options_value
            .get("challenge")
            .and_then(Value::as_str)
            .ok_or_else(|| ErrorResp::ServerError("Missing WebAuthn challenge".to_string()))?
            .to_string();

        let state_json = serde_json::to_string(&reg_state)
            .map_err(|err| ErrorResp::ServerError(err.to_string()))?;

        create_challenge(
            &self.pool,
            &NewAuthChallenge {
                challenge_type: AuthChallengeType::PasskeyRegistration,
                challenge,
                user_id: Some(auth.user.id),
                code_challenge: Some(state_json),
                expires_at: Utc::now() + Duration::minutes(5),
            },
        )
        .await
        .map_err(ErrorResp::from)?;

        Ok(options_value)
    }

    pub async fn finish_registration(
        &self,
        auth: &AuthDto,
        dto: &PasskeyRegistrationFinishReq,
        origin: Option<&str>,
        login_details: &LoginReq,
    ) -> Result<PasskeyResponse, ErrorResp> {
        self.require_session(auth)?;
        let (rp_id, _) = self.relying_party(origin).await?;

        let challenge = extract_client_challenge(&dto.response)?;
        let record = consume_challenge(
            &self.pool,
            AuthChallengeType::PasskeyRegistration,
            &challenge,
            None,
        )
        .await
        .map_err(ErrorResp::from)?;

        let Some(record) = record else {
            return Err(ErrorResp::BadRequest(
                "Passkey registration failed".to_string(),
            ));
        };
        if record.user_id != Some(auth.user.id) {
            return Err(ErrorResp::BadRequest(
                "Passkey registration failed".to_string(),
            ));
        }

        let state_json = record
            .code_challenge
            .ok_or_else(|| ErrorResp::BadRequest("Passkey registration failed".to_string()))?;
        let reg_state: PasskeyRegistration = serde_json::from_str(&state_json)
            .map_err(|_| ErrorResp::BadRequest("Passkey registration failed".to_string()))?;

        let credential: RegisterPublicKeyCredential = serde_json::from_value(dto.response.clone())
            .map_err(|_| ErrorResp::BadRequest("Passkey registration failed".to_string()))?;

        let webauthn = self.build_webauthn(&rp_id, origin)?;
        let passkey_credential = webauthn
            .finish_passkey_registration(&credential, &reg_state)
            .map_err(|_| ErrorResp::BadRequest("Passkey registration failed".to_string()))?;

        let credential_id = URL_SAFE_NO_PAD.encode(passkey_credential.cred_id());
        if passkey::PasskeyRow::get_by_credential_id(&self.pool, &credential_id)
            .await
            .map_err(ErrorResp::from)?
            .is_some()
        {
            return Err(ErrorResp::BadRequest(
                "Passkey is already registered".to_string(),
            ));
        }

        let name = dto.name.clone().or_else(|| {
            Some(
                [
                    login_details.device_type.as_str(),
                    login_details.device_os.as_str(),
                ]
                .iter()
                .copied()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" on "),
            )
            .filter(|value| !value.is_empty())
        });

        let stored: Credential = passkey_credential.clone().into();
        let public_key = serde_cbor_2::to_vec(&stored.cred)
            .map_err(|err| ErrorResp::ServerError(err.to_string()))?;
        let device_type = if stored.backup_eligible {
            "multiDevice"
        } else {
            "singleDevice"
        };
        let row = passkey::PasskeyRow::create(
            &self.pool,
            &NewPasskey {
                user_id: auth.user.id,
                name: name.or(Some("Passkey".to_string())),
                credential_id,
                public_key,
                counter: 0,
                transports: stored
                    .transports
                    .clone()
                    .unwrap_or_default()
                    .iter()
                    .map(|transport| transport.to_string())
                    .collect(),
                backed_up: stored.backup_state,
                device_type: device_type.to_string(),
            },
        )
        .await
        .map_err(ErrorResp::from)?;

        Ok(map_passkey(row))
    }

    pub async fn start_authentication(&self, origin: Option<&str>) -> Result<Value, ErrorResp> {
        let (rp_id, _) = self.relying_party(origin).await?;
        let webauthn = self.build_webauthn(&rp_id, origin)?;
        let (options, auth_state) = webauthn
            .start_passkey_authentication(&[])
            .map_err(|_| ErrorResp::Unauthorized("Invalid passkey".to_string()))?;

        let options_value = serde_json::to_value(&options)
            .map_err(|err| ErrorResp::ServerError(err.to_string()))?;
        let challenge = options_value
            .get("challenge")
            .and_then(Value::as_str)
            .ok_or_else(|| ErrorResp::ServerError("Missing WebAuthn challenge".to_string()))?
            .to_string();

        let state_json = serde_json::to_string(&auth_state)
            .map_err(|err| ErrorResp::ServerError(err.to_string()))?;

        create_challenge(
            &self.pool,
            &NewAuthChallenge {
                challenge_type: AuthChallengeType::PasskeyAuthentication,
                challenge,
                user_id: None,
                code_challenge: Some(state_json),
                expires_at: Utc::now() + Duration::minutes(5),
            },
        )
        .await
        .map_err(ErrorResp::from)?;

        Ok(options_value)
    }

    pub async fn finish_authentication(
        &self,
        dto: &PasskeyAuthenticationFinishReq,
        origin: Option<&str>,
        login_details: &LoginReq,
    ) -> Result<LoginResp, ErrorResp> {
        let credential_id = dto
            .response
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| ErrorResp::Unauthorized("Invalid passkey".to_string()))?;

        let passkey_row = passkey::PasskeyRow::get_by_credential_id(&self.pool, credential_id)
            .await
            .map_err(ErrorResp::from)?;

        let user_handle = dto
            .response
            .get("response")
            .and_then(|value| value.get("userHandle"))
            .and_then(Value::as_str);
        let user_id_from_handle = user_handle.and_then(|handle| {
            URL_SAFE_NO_PAD
                .decode(handle)
                .ok()
                .and_then(|bytes| String::from_utf8(bytes).ok())
                .and_then(|value| Uuid::parse_str(&value).ok())
        });

        let Some(passkey_row) = passkey_row else {
            tracing::warn!(
                "Failed passkey login attempt from ip address {}",
                login_details.client_ip
            );
            return Err(ErrorResp::Unauthorized("Invalid passkey".to_string()));
        };

        if user_id_from_handle.is_some_and(|user_id| user_id != passkey_row.user_id) {
            tracing::warn!(
                "Failed passkey login attempt from ip address {}",
                login_details.client_ip
            );
            return Err(ErrorResp::Unauthorized("Invalid passkey".to_string()));
        }

        let (rp_id, _) = self.relying_party(origin).await?;
        let credential: PublicKeyCredential = serde_json::from_value(dto.response.clone())
            .map_err(|_| ErrorResp::Unauthorized("Invalid passkey".to_string()))?;

        let challenge = extract_client_challenge(&dto.response)
            .map_err(|_| ErrorResp::Unauthorized("Invalid passkey".to_string()))?;
        let record = consume_challenge(
            &self.pool,
            AuthChallengeType::PasskeyAuthentication,
            &challenge,
            None,
        )
        .await
        .map_err(ErrorResp::from)?;
        let Some(record) = record else {
            return Err(ErrorResp::Unauthorized("Invalid passkey".to_string()));
        };

        let state_json = record
            .code_challenge
            .ok_or_else(|| ErrorResp::Unauthorized("Invalid passkey".to_string()))?;
        let auth_state: PasskeyAuthentication = serde_json::from_str(&state_json)
            .map_err(|_| ErrorResp::Unauthorized("Invalid passkey".to_string()))?;

        let webauthn = self.build_webauthn(&rp_id, origin)?;
        let auth_result = webauthn
            .finish_passkey_authentication(&credential, &auth_state)
            .map_err(|_| ErrorResp::Unauthorized("Invalid passkey".to_string()))?;

        let user = UserDb::select_full_by_id(&self.pool, &passkey_row.user_id)
            .await
            .map_err(ErrorResp::from)?
            .ok_or_else(|| ErrorResp::Unauthorized("Invalid passkey".to_string()))?;

        passkey::PasskeyRow::update(
            &self.pool,
            &passkey_row.id,
            None,
            Some(u32::from(auth_result.counter()) as i64),
            Some(Utc::now()),
        )
        .await
        .map_err(ErrorResp::from)?;

        self.auth.create_login_response(user, login_details).await
    }

    pub async fn search(
        &self,
        auth: &AuthDto,
        dto: &PasskeySearchReq,
    ) -> Result<Vec<PasskeyResponse>, ErrorResp> {
        let rows = passkey::PasskeyRow::search(
            &self.pool,
            &PasskeySearch {
                id: dto.id,
                user_id: Some(auth.user.id),
            },
        )
        .await
        .map_err(ErrorResp::from)?;
        Ok(rows.into_iter().map(map_passkey).collect())
    }

    pub async fn get(&self, auth: &AuthDto, id: &Uuid) -> Result<PasskeyResponse, ErrorResp> {
        require_passkey_access(&self.pool, auth, &[*id], Permission::PasskeyRead).await?;
        let row = passkey::PasskeyRow::get(&self.pool, id)
            .await
            .map_err(ErrorResp::from)?
            .ok_or_else(|| ErrorResp::NotFound("Passkey".to_string()))?;
        if row.user_id != auth.user.id {
            return Err(ErrorResp::NotFound("Passkey".to_string()));
        }
        Ok(map_passkey(row))
    }

    pub async fn update(
        &self,
        auth: &AuthDto,
        id: &Uuid,
        dto: &PasskeyUpdateReq,
    ) -> Result<PasskeyResponse, ErrorResp> {
        require_passkey_access(&self.pool, auth, &[*id], Permission::PasskeyUpdate).await?;
        if dto.name.as_ref().is_some_and(|name| name.is_empty()) {
            return Err(ErrorResp::BadRequest("Invalid passkey name".to_string()));
        }
        let row = passkey::PasskeyRow::update(&self.pool, id, dto.name.as_deref(), None, None)
            .await
            .map_err(ErrorResp::from)?;
        if row.user_id != auth.user.id {
            return Err(ErrorResp::NotFound("Passkey".to_string()));
        }
        Ok(map_passkey(row))
    }

    pub async fn delete(&self, auth: &AuthDto, id: &Uuid) -> Result<(), ErrorResp> {
        require_passkey_access(&self.pool, auth, &[*id], Permission::PasskeyDelete).await?;
        let row = passkey::PasskeyRow::get(&self.pool, id)
            .await
            .map_err(ErrorResp::from)?
            .ok_or_else(|| ErrorResp::NotFound("Passkey".to_string()))?;
        if row.user_id != auth.user.id {
            return Err(ErrorResp::NotFound("Passkey".to_string()));
        }
        passkey::PasskeyRow::delete(&self.pool, id)
            .await
            .map_err(ErrorResp::from)
    }

    pub async fn get_well_known(&self) -> Result<WellKnownPasskeyResp, ErrorResp> {
        let config = get_merged(&self.pool).await.map_err(ErrorResp::from)?;
        let enabled = json_bool(&config, &["passkey", "enabled"], false);
        let domain = json_str(&config, &["passkey", "domain"], "");
        if !enabled || domain.is_empty() {
            return Err(ErrorResp::NotFound("Not found".to_string()));
        }
        let additional = config
            .get("passkey")
            .and_then(|value| value.get("additionalDomains"))
            .and_then(|value| value.as_array())
            .map(|items| {
                items
                    .iter()
                    .filter_map(|value| value.as_str().map(str::to_string))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let mut origins = vec![domain.clone()];
        origins.extend(additional);
        let origins: Result<Vec<_>, _> = origins
            .into_iter()
            .map(|value| Url::parse(&value).map(|url| url.origin().ascii_serialization()))
            .collect();
        Ok(WellKnownPasskeyResp {
            origins: origins.map_err(|_| ErrorResp::NotFound("Not found".to_string()))?,
        })
    }

    pub async fn cleanup_expired_challenges(&self) -> Result<u64, sqlx::Error> {
        auth_challenge::delete_expired(&self.pool).await
    }

    async fn require_enabled(&self) -> Result<(), ErrorResp> {
        let config = get_merged(&self.pool).await.map_err(ErrorResp::from)?;
        if !json_bool(&config, &["passkey", "enabled"], false) {
            return Err(ErrorResp::BadRequest("Passkeys are disabled".to_string()));
        }
        Ok(())
    }

    async fn relying_party(&self, origin: Option<&str>) -> Result<(String, Vec<Url>), ErrorResp> {
        self.require_enabled().await?;
        let config = get_merged(&self.pool).await.map_err(ErrorResp::from)?;
        let domain = json_str(&config, &["passkey", "domain"], "");
        let additional = config
            .get("passkey")
            .and_then(|value| value.get("additionalDomains"))
            .and_then(|value| value.as_array())
            .map(|items| {
                items
                    .iter()
                    .filter_map(|value| value.as_str().map(str::to_string))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();

        if origin.is_none() {
            let mut origins: Vec<Url> = vec![Url::parse(IOS_ORIGIN).unwrap()];
            for fingerprint in ANDROID_CERTIFICATE_FINGERPRINTS {
                let bytes = hex::decode(fingerprint.replace(':', ""))
                    .map_err(|_| ErrorResp::BadRequest("Invalid passkey config".to_string()))?;
                let origin = format!("android:apk-key-hash:{}", URL_SAFE_NO_PAD.encode(bytes));
                origins
                    .push(Url::parse(&origin).map_err(|_| {
                        ErrorResp::BadRequest("Invalid passkey config".to_string())
                    })?);
            }
            return Ok((MOBILE_RP_ID.to_string(), origins));
        }

        let origin = origin.unwrap();
        let origin_url = Url::parse(origin)
            .map_err(|_| ErrorResp::BadRequest("Origin header is invalid".to_string()))?;
        let hostname = origin_url.host_str().unwrap_or_default();

        if domain.is_empty() {
            return Ok((hostname.to_string(), vec![origin_url]));
        }

        let rp_hostname = Url::parse(&domain)
            .map_err(|_| ErrorResp::BadRequest("Invalid passkey config".to_string()))?
            .host_str()
            .unwrap_or_default()
            .to_string();

        let allowed_origins: HashSet<String> = std::iter::once(domain.clone())
            .chain(additional)
            .filter_map(|value| Url::parse(&value).ok())
            .map(|url| url.origin().ascii_serialization())
            .collect();

        if hostname != rp_hostname
            && !allowed_origins.contains(&origin_url.origin().ascii_serialization())
        {
            return Err(ErrorResp::BadRequest("Origin is not trusted".to_string()));
        }

        Ok((rp_hostname, vec![origin_url]))
    }

    fn build_webauthn(&self, rp_id: &str, origin: Option<&str>) -> Result<Webauthn, ErrorResp> {
        let origin_url = if let Some(origin) = origin {
            Url::parse(origin)
                .map_err(|_| ErrorResp::BadRequest("Origin header is invalid".to_string()))?
        } else {
            Url::parse(IOS_ORIGIN).unwrap()
        };

        let builder = WebauthnBuilder::new(rp_id, &origin_url)
            .map_err(|_| ErrorResp::BadRequest("Passkeys are disabled".to_string()))?
            .rp_name(RP_NAME);
        builder
            .build()
            .map_err(|_| ErrorResp::BadRequest("Passkeys are disabled".to_string()))
    }

    fn require_session(&self, auth: &AuthDto) -> Result<(), ErrorResp> {
        if auth.session.is_none() {
            return Err(ErrorResp::BadRequest(
                "This endpoint can only be used with a session token".to_string(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct WellKnownPasskeyResp {
    pub origins: Vec<String>,
}

fn map_passkey(row: PasskeyRow) -> PasskeyResponse {
    PasskeyResponse {
        id: row.id,
        name: row.name,
        created_at: row.created_at,
        updated_at: row.updated_at,
        used_at: row.used_at,
    }
}

fn extract_client_challenge(response: &Value) -> Result<String, ErrorResp> {
    let client_data = response
        .get("response")
        .and_then(|value| value.get("clientDataJSON"))
        .and_then(Value::as_str)
        .ok_or_else(|| ErrorResp::BadRequest("Passkey registration failed".to_string()))?;
    let bytes = URL_SAFE_NO_PAD
        .decode(client_data)
        .or_else(|_| base64::engine::general_purpose::STANDARD.decode(client_data))
        .map_err(|_| ErrorResp::BadRequest("Passkey registration failed".to_string()))?;
    let json: Value = serde_json::from_slice(&bytes)
        .map_err(|_| ErrorResp::BadRequest("Passkey registration failed".to_string()))?;
    json.get("challenge")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| ErrorResp::BadRequest("Passkey registration failed".to_string()))
}
