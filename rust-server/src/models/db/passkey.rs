use chrono::{DateTime, Utc};
use sqlx::{FromRow, Pool, Postgres};
use uuid::Uuid;

#[derive(Debug, Clone, FromRow)]
pub struct PasskeyRow {
    pub id: Uuid,
    pub name: Option<String>,
    pub credential_id: String,
    pub public_key: Vec<u8>,
    pub counter: i64,
    pub transports: Vec<String>,
    pub backed_up: bool,
    pub device_type: String,
    pub user_id: Uuid,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub used_at: Option<DateTime<Utc>>,
}

pub struct NewPasskey {
    pub user_id: Uuid,
    pub name: Option<String>,
    pub credential_id: String,
    pub public_key: Vec<u8>,
    pub counter: i64,
    pub transports: Vec<String>,
    pub backed_up: bool,
    pub device_type: String,
}

pub struct PasskeySearch {
    pub id: Option<Uuid>,
    pub user_id: Option<Uuid>,
}

impl PasskeyRow {
    pub async fn create(pool: &Pool<Postgres>, dto: &NewPasskey) -> Result<Self, sqlx::Error> {
        sqlx::query_as::<_, Self>(
            r#"
                INSERT INTO passkey (
                    "userId", name, "credentialId", "publicKey", counter, transports,
                    "backedUp", "deviceType"
                )
                VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
                RETURNING
                    id, name, "credentialId" as credential_id, "publicKey" as public_key,
                    counter, transports, "backedUp" as backed_up, "deviceType" as device_type,
                    "userId" as user_id, "createdAt" as created_at, "updatedAt" as updated_at,
                    "usedAt" as used_at
            "#,
        )
        .bind(dto.user_id)
        .bind(&dto.name)
        .bind(&dto.credential_id)
        .bind(&dto.public_key)
        .bind(dto.counter)
        .bind(&dto.transports)
        .bind(dto.backed_up)
        .bind(&dto.device_type)
        .fetch_one(pool)
        .await
    }

    pub async fn update(
        pool: &Pool<Postgres>,
        id: &Uuid,
        name: Option<&str>,
        counter: Option<i64>,
        used_at: Option<DateTime<Utc>>,
    ) -> Result<Self, sqlx::Error> {
        sqlx::query_as::<_, Self>(
            r#"
                UPDATE passkey
                SET
                    name = COALESCE($2, name),
                    counter = COALESCE($3, counter),
                    "usedAt" = COALESCE($4, "usedAt")
                WHERE id = $1
                RETURNING
                    id, name, "credentialId" as credential_id, "publicKey" as public_key,
                    counter, transports, "backedUp" as backed_up, "deviceType" as device_type,
                    "userId" as user_id, "createdAt" as created_at, "updatedAt" as updated_at,
                    "usedAt" as used_at
            "#,
        )
        .bind(id)
        .bind(name)
        .bind(counter)
        .bind(used_at)
        .fetch_one(pool)
        .await
    }

    pub async fn delete(pool: &Pool<Postgres>, id: &Uuid) -> Result<(), sqlx::Error> {
        sqlx::query(r#"DELETE FROM passkey WHERE id = $1"#)
            .bind(id)
            .execute(pool)
            .await?;
        Ok(())
    }

    pub async fn get(pool: &Pool<Postgres>, id: &Uuid) -> Result<Option<Self>, sqlx::Error> {
        sqlx::query_as::<_, Self>(
            r#"
                SELECT
                    id, name, "credentialId" as credential_id, "publicKey" as public_key,
                    counter, transports, "backedUp" as backed_up, "deviceType" as device_type,
                    "userId" as user_id, "createdAt" as created_at, "updatedAt" as updated_at,
                    "usedAt" as used_at
                FROM passkey
                WHERE id = $1
            "#,
        )
        .bind(id)
        .fetch_optional(pool)
        .await
    }

    pub async fn get_by_credential_id(
        pool: &Pool<Postgres>,
        credential_id: &str,
    ) -> Result<Option<Self>, sqlx::Error> {
        sqlx::query_as::<_, Self>(
            r#"
                SELECT
                    id, name, "credentialId" as credential_id, "publicKey" as public_key,
                    counter, transports, "backedUp" as backed_up, "deviceType" as device_type,
                    "userId" as user_id, "createdAt" as created_at, "updatedAt" as updated_at,
                    "usedAt" as used_at
                FROM passkey
                WHERE "credentialId" = $1
            "#,
        )
        .bind(credential_id)
        .fetch_optional(pool)
        .await
    }

    pub async fn search(
        pool: &Pool<Postgres>,
        options: &PasskeySearch,
    ) -> Result<Vec<Self>, sqlx::Error> {
        sqlx::query_as::<_, Self>(
            r#"
                SELECT
                    id, name, "credentialId" as credential_id, "publicKey" as public_key,
                    counter, transports, "backedUp" as backed_up, "deviceType" as device_type,
                    "userId" as user_id, "createdAt" as created_at, "updatedAt" as updated_at,
                    "usedAt" as used_at
                FROM passkey
                WHERE ($1::uuid IS NULL OR id = $1)
                  AND ($2::uuid IS NULL OR "userId" = $2)
                ORDER BY "createdAt" DESC
            "#,
        )
        .bind(options.id)
        .bind(options.user_id)
        .fetch_all(pool)
        .await
    }

    pub async fn owner_check(
        pool: &Pool<Postgres>,
        user_id: &Uuid,
        passkey_ids: &[Uuid],
    ) -> Result<Vec<Uuid>, sqlx::Error> {
        if passkey_ids.is_empty() {
            return Ok(Vec::new());
        }
        sqlx::query_scalar::<_, Uuid>(
            r#"
                SELECT id FROM passkey
                WHERE id = ANY($1)
                  AND "userId" = $2
            "#,
        )
        .bind(passkey_ids)
        .bind(user_id)
        .fetch_all(pool)
        .await
    }
}
