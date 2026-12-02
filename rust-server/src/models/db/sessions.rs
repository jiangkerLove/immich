use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{Executor, FromRow, Pool, Postgres};
use uuid::Uuid;

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewSession {
    pub token: Vec<u8>,
    pub device_os: String,
    pub device_type: String,
    pub app_version: Option<String>,
    pub user_id: Uuid,
    pub oauth_sid: Option<String>,
    pub oauth_bearer_token: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthSession {
    pub id: String,
    pub has_elevated_permission: bool,
    /// True when the session came from Bearer / session-key header/query (not cookie).
    #[serde(default)]
    pub explicit: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct SessionPO {
    pub id: Uuid,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub expires_at: Option<DateTime<Utc>>,
    pub user_id: Uuid,
    pub device_os: String,
    pub device_type: String,
    pub app_version: Option<String>,
    pub pin_expires_at: Option<DateTime<Utc>>,
    pub oauth_bearer_token: Option<String>,
}

impl NewSession {
    pub async fn insert(&self, pool: &Pool<Postgres>) -> Result<(), sqlx::Error> {
        sqlx::query(
            r#"INSERT INTO session (token, "deviceOS", "deviceType", "appVersion", "userId", "oauthSid", "oauthBearerToken") VALUES ($1, $2, $3, $4, $5, $6, $7)"#,
        )
        .bind(&self.token)
        .bind(&self.device_os)
        .bind(&self.device_type)
        .bind(&self.app_version)
        .bind(&self.user_id)
        .bind(&self.oauth_sid)
        .bind(&self.oauth_bearer_token)
        .execute(pool)
        .await?;

        Ok(())
    }
}

impl SessionPO {
    pub async fn query_by_token(
        pool: &Pool<Postgres>,
        token: &[u8],
    ) -> Result<Option<SessionPO>, sqlx::Error> {
        let session = sqlx::query_as::<_, Self>(
            r#"
                SELECT
                    id,
                    "createdAt" as "created_at",
                    "updatedAt" as "updated_at",
                    "expiresAt" as "expires_at",
                    "userId" as "user_id",
                    "deviceOS" as "device_os",
                    "deviceType" as "device_type",
                    "appVersion" as "app_version",
                    "pinExpiresAt" as "pin_expires_at",
                    "oauthBearerToken" as "oauth_bearer_token"
                FROM session
                WHERE token = $1
                  AND ("expiresAt" IS NULL OR "expiresAt" > NOW())
            "#,
        )
        .bind(token)
        .fetch_optional(pool)
        .await?;
        Ok(session)
    }

    pub async fn get_by_id(
        pool: &Pool<Postgres>,
        id: &Uuid,
    ) -> Result<Option<SessionPO>, sqlx::Error> {
        let session = sqlx::query_as::<_, Self>(
            r#"
                SELECT
                    id,
                    "createdAt" as "created_at",
                    "updatedAt" as "updated_at",
                    "expiresAt" as "expires_at",
                    "userId" as "user_id",
                    "deviceOS" as "device_os",
                    "deviceType" as "device_type",
                    "appVersion" as "app_version",
                    "pinExpiresAt" as "pin_expires_at",
                    "oauthBearerToken" as "oauth_bearer_token"
                FROM session
                WHERE id = $1
            "#,
        )
        .bind(id)
        .fetch_optional(pool)
        .await?;
        Ok(session)
    }

    pub async fn delete(pool: &Pool<Postgres>, id: &Uuid) -> Result<(), sqlx::Error> {
        sqlx::query(r#"DELETE FROM session WHERE id = $1"#)
            .bind(id)
            .execute(pool)
            .await?;
        Ok(())
    }

    pub async fn update_device(
        pool: &Pool<Postgres>,
        id: &Uuid,
        device_os: &str,
        device_type: &str,
        app_version: Option<&str>,
    ) -> Result<(), sqlx::Error> {
        sqlx::query(
            r#"
                UPDATE session
                SET "updatedAt" = NOW(), "deviceOS" = $2, "deviceType" = $3, "appVersion" = $4
                WHERE id = $1
            "#,
        )
        .bind(id)
        .bind(device_os)
        .bind(device_type)
        .bind(app_version)
        .execute(pool)
        .await?;
        Ok(())
    }

    pub async fn update_pin_expires_at(
        pool: &Pool<Postgres>,
        id: &Uuid,
        pin_expires_at: Option<DateTime<Utc>>,
    ) -> Result<(), sqlx::Error> {
        sqlx::query(r#"UPDATE session SET "pinExpiresAt" = $1 WHERE id = $2"#)
            .bind(pin_expires_at)
            .bind(id)
            .execute(pool)
            .await?;
        Ok(())
    }

    pub async fn lock_all_for_user(
        pool: &Pool<Postgres>,
        user_id: &Uuid,
    ) -> Result<(), sqlx::Error> {
        sqlx::query(r#"UPDATE session SET "pinExpiresAt" = NULL WHERE "userId" = $1"#)
            .bind(user_id)
            .execute(pool)
            .await?;
        Ok(())
    }

    pub async fn invalidate_all_except(
        pool: &Pool<Postgres>,
        user_id: &Uuid,
        exclude_id: Option<&Uuid>,
    ) -> Result<(), sqlx::Error> {
        if let Some(exclude_id) = exclude_id {
            sqlx::query(r#"DELETE FROM session WHERE "userId" = $1 AND id != $2"#)
                .bind(user_id)
                .bind(exclude_id)
                .execute(pool)
                .await?;
        } else {
            sqlx::query(r#"DELETE FROM session WHERE "userId" = $1"#)
                .bind(user_id)
                .execute(pool)
                .await?;
        }
        Ok(())
    }

    pub async fn invalidate_oauth(
        pool: &Pool<Postgres>,
        oauth_sid: Option<&str>,
        oauth_id: Option<&str>,
    ) -> Result<Vec<Uuid>, sqlx::Error> {
        match (oauth_sid, oauth_id) {
            (Some(sid), Some(sub)) => {
                sqlx::query_scalar(
                    r#"
                    DELETE FROM session
                    USING "user"
                    WHERE session."userId" = "user".id
                      AND session."oauthSid" = $1
                      AND "user"."oauthId" = $2
                    RETURNING session.id
                "#,
                )
                .bind(sid)
                .bind(sub)
                .fetch_all(pool)
                .await
            }
            (None, Some(sub)) => {
                sqlx::query_scalar(
                    r#"
                    DELETE FROM session
                    USING "user"
                    WHERE session."userId" = "user".id
                      AND "user"."oauthId" = $1
                    RETURNING session.id
                "#,
                )
                .bind(sub)
                .fetch_all(pool)
                .await
            }
            (Some(sid), None) => {
                sqlx::query_scalar(r#"DELETE FROM session WHERE "oauthSid" = $1 RETURNING id"#)
                    .bind(sid)
                    .fetch_all(pool)
                    .await
            }
            (None, None) => Ok(vec![]),
        }
    }

    pub async fn is_pending_sync_reset<'e, E>(executor: E, id: &Uuid) -> Result<bool, sqlx::Error>
    where
        E: Executor<'e, Database = Postgres>,
    {
        let value: Option<bool> =
            sqlx::query_scalar(r#"SELECT "isPendingSyncReset" FROM session WHERE id = $1"#)
                .bind(id)
                .fetch_optional(executor)
                .await?;
        Ok(value.unwrap_or(false))
    }

    pub async fn reset_sync_progress(
        pool: &Pool<Postgres>,
        session_id: &Uuid,
    ) -> Result<(), sqlx::Error> {
        let mut tx = pool.begin().await?;
        sqlx::query(r#"UPDATE session SET "isPendingSyncReset" = false WHERE id = $1"#)
            .bind(session_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query(r#"DELETE FROM session_sync_checkpoint WHERE "sessionId" = $1"#)
            .bind(session_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn cleanup_expired(pool: &Pool<Postgres>) -> Result<u64, sqlx::Error> {
        let result = sqlx::query(
            r#"
            DELETE FROM session
            WHERE "updatedAt" <= NOW() - INTERVAL '90 days'
               OR ("expiresAt" IS NOT NULL AND "expiresAt" <= NOW())
            "#,
        )
        .execute(pool)
        .await?;
        Ok(result.rows_affected())
    }
}

pub async fn is_pending_sync_reset<'e, E>(executor: E, id: &Uuid) -> Result<bool, sqlx::Error>
where
    E: Executor<'e, Database = Postgres>,
{
    SessionPO::is_pending_sync_reset(executor, id).await
}

pub async fn reset_sync_progress(
    pool: &Pool<Postgres>,
    session_id: &Uuid,
) -> Result<(), sqlx::Error> {
    SessionPO::reset_sync_progress(pool, session_id).await
}
