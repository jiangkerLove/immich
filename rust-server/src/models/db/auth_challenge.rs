use chrono::{DateTime, Utc};
use sqlx::{FromRow, Pool, Postgres};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthChallengeType {
    PasskeyRegistration,
    PasskeyAuthentication,
    AppLogin,
}

impl AuthChallengeType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::PasskeyRegistration => "PasskeyRegistration",
            Self::PasskeyAuthentication => "PasskeyAuthentication",
            Self::AppLogin => "AppLogin",
        }
    }
}

pub struct NewAuthChallenge {
    pub challenge_type: AuthChallengeType,
    pub challenge: String,
    pub user_id: Option<Uuid>,
    pub code_challenge: Option<String>,
    pub expires_at: DateTime<Utc>,
}

#[derive(Debug, FromRow)]
pub struct ConsumedAuthChallenge {
    pub id: Uuid,
    pub user_id: Option<Uuid>,
    pub code_challenge: Option<String>,
}

pub async fn create_challenge(
    pool: &Pool<Postgres>,
    dto: &NewAuthChallenge,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        r#"
            INSERT INTO auth_challenge (type, challenge, "userId", "codeChallenge", "expiresAt")
            VALUES ($1, $2, $3, $4, $5)
        "#,
    )
    .bind(dto.challenge_type.as_str())
    .bind(&dto.challenge)
    .bind(dto.user_id)
    .bind(dto.code_challenge.as_deref())
    .bind(dto.expires_at)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn consume_challenge(
    pool: &Pool<Postgres>,
    challenge_type: AuthChallengeType,
    challenge: &str,
    code_challenge: Option<&str>,
) -> Result<Option<ConsumedAuthChallenge>, sqlx::Error> {
    sqlx::query_as::<_, ConsumedAuthChallenge>(
        r#"
            DELETE FROM auth_challenge
            WHERE challenge = $1
              AND type = $2
              AND "codeChallenge" IS NOT DISTINCT FROM $3
              AND "expiresAt" > NOW()
            RETURNING id, "userId" as user_id, "codeChallenge" as code_challenge
        "#,
    )
    .bind(challenge)
    .bind(challenge_type.as_str())
    .bind(code_challenge)
    .fetch_optional(pool)
    .await
}

pub async fn delete_expired(pool: &Pool<Postgres>) -> Result<u64, sqlx::Error> {
    let result = sqlx::query(r#"DELETE FROM auth_challenge WHERE "expiresAt" <= NOW()"#)
        .execute(pool)
        .await?;
    Ok(result.rows_affected())
}
