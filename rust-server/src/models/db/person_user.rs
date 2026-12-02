use chrono::{DateTime, Utc};
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

#[derive(Debug, Clone, FromRow)]
struct UserPrefixRow {
    id: Uuid,
    email: String,
    name: String,
    profile_image_path: String,
    avatar_color: Option<String>,
    profile_changed_at: DateTime<Utc>,
}

fn map_user_prefix(row: UserPrefixRow) -> crate::models::response::user::UserResponse {
    let avatar_color =
        crate::models::db::users::avatar_color_or_default(&row.email, row.avatar_color.as_deref());
    crate::models::response::user::UserResponse {
        id: row.id.to_string(),
        email: row.email,
        name: row.name,
        profile_image_path: row.profile_image_path,
        avatar_color,
        profile_changed_at: row.profile_changed_at,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PersonUserRole {
    Read,
    Write,
    Admin,
}

impl PersonUserRole {
    pub fn as_db(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
            Self::Admin => "admin",
        }
    }

    pub fn write_roles() -> &'static [PersonUserRole] {
        &[Self::Write, Self::Admin]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SharingDirection {
    SharedBy,
    SharedWith,
}

#[derive(Debug)]
pub struct PersonOwnerId {
    pub person_group_id: Uuid,
    pub owner_id: Uuid,
}

#[derive(Debug, FromRow)]
struct PersonUserShareRow {
    person_id: Uuid,
    shared_by_id: Uuid,
    shared_with_id: Uuid,
    role: String,
    shared_by_user_id: Uuid,
    shared_with_user_id: Uuid,
}

pub struct PersonUserShare {
    pub person_id: Uuid,
    pub shared_by_id: Uuid,
    pub shared_with_id: Uuid,
    pub role: PersonUserRole,
    pub shared_by: crate::models::response::user::UserResponse,
    pub shared_with: crate::models::response::user::UserResponse,
}

#[derive(Debug)]
pub struct PersonUsersSearch {
    pub person_id: Option<Uuid>,
    pub direction: Option<SharingDirection>,
    pub shared_by_id: Option<Uuid>,
    pub shared_with_id: Option<Uuid>,
    pub role: Option<PersonUserRole>,
}

#[derive(Debug, Clone)]
pub struct PersonUserInsert {
    pub person_group_id: Uuid,
    pub shared_by_id: Uuid,
    pub shared_with_id: Uuid,
    pub role: PersonUserRole,
}

#[derive(Debug, FromRow)]
pub struct PersonUserKey {
    pub shared_by_id: Uuid,
    pub shared_with_id: Uuid,
}

#[derive(Debug, Clone)]
pub struct PersonUserDeleteItem {
    pub person_id: Uuid,
    pub shared_with_id: Uuid,
}

const USER_PREFIX_COLS: &str = r#"
    id,
    email,
    name,
    "profileImagePath" AS profile_image_path,
    "avatarColor" AS avatar_color,
    "profileChangedAt" AS profile_changed_at
"#;

pub async fn check_person_access(
    pool: &PgPool,
    user_id: &Uuid,
    ids: &[PersonOwnerId],
    roles: &[PersonUserRole],
) -> Result<Vec<PersonOwnerId>, sqlx::Error> {
    if ids.is_empty() {
        return Ok(vec![]);
    }

    let person_group_ids: Vec<Uuid> = ids.iter().map(|i| i.person_group_id).collect();
    let owner_ids: Vec<Uuid> = ids.iter().map(|i| i.owner_id).collect();
    let role_names: Vec<String> = roles.iter().map(|r| r.as_db().to_string()).collect();

    let rows = sqlx::query_as::<_, (Uuid, Uuid)>(
        r#"
        SELECT "personGroupId", "ownerId"
        FROM (
            SELECT
                unnest($1::uuid[]) AS "personGroupId",
                unnest($2::uuid[]) AS "ownerId"
        ) AS people
        WHERE (
            EXISTS (
                SELECT *
                FROM person
                WHERE people."personGroupId" = person."personGroupId"
                  AND people."ownerId" = person."ownerId"
                  AND person."ownerId" = $3
            )
            OR EXISTS (
                SELECT *
                FROM person_user
                WHERE person_user."sharedWithId" = $4
                  AND person_user.role = ANY($5::person_user_role_enum[])
                  AND people."personGroupId" = person_user."personGroupId"
                  AND people."ownerId" = person_user."sharedById"
            )
        )
        "#,
    )
    .bind(&person_group_ids)
    .bind(&owner_ids)
    .bind(user_id)
    .bind(user_id)
    .bind(&role_names)
    .fetch_all(pool)
    .await?;

    Ok(rows
        .into_iter()
        .map(|(person_group_id, owner_id)| PersonOwnerId {
            person_group_id,
            owner_id,
        })
        .collect())
}

pub async fn search_people_users(
    pool: &PgPool,
    owner_id: &Uuid,
    dto: &PersonUsersSearch,
) -> Result<Vec<PersonUserShare>, sqlx::Error> {
    let mut query = String::from(
        r#"
        SELECT
            pu."personGroupId" AS person_id,
            pu."sharedById" AS shared_by_id,
            pu."sharedWithId" AS shared_with_id,
            pu.role::text AS role,
            sb.id AS shared_by_user_id,
            sw.id AS shared_with_user_id
        FROM person_user pu
        INNER JOIN "user" sb ON sb.id = pu."sharedById" AND sb."deletedAt" IS NULL
        INNER JOIN "user" sw ON sw.id = pu."sharedWithId" AND sw."deletedAt" IS NULL
        WHERE 1=1
        "#,
    );

    let mut bind_idx = 1u32;
    let mut binds_person_id: Option<Uuid> = None;
    let mut binds_shared_with: Option<Uuid> = None;
    let mut binds_shared_by: Option<Uuid> = None;
    let mut binds_role: Option<String> = None;
    let mut binds_direction_owner: Option<Uuid> = None;
    let mut binds_direction_col: Option<&'static str> = None;
    let mut binds_owner_filter: Option<Uuid> = None;

    if let Some(person_id) = dto.person_id {
        query.push_str(&format!(r#" AND pu."personGroupId" = ${bind_idx}"#));
        bind_idx += 1;
        binds_person_id = Some(person_id);
    }
    if let Some(shared_with_id) = dto.shared_with_id {
        query.push_str(&format!(r#" AND pu."sharedWithId" = ${bind_idx}"#));
        bind_idx += 1;
        binds_shared_with = Some(shared_with_id);
    }
    if let Some(shared_by_id) = dto.shared_by_id {
        query.push_str(&format!(r#" AND pu."sharedById" = ${bind_idx}"#));
        bind_idx += 1;
        binds_shared_by = Some(shared_by_id);
    }
    if let Some(role) = dto.role {
        query.push_str(&format!(
            r#" AND pu.role = ${bind_idx}::person_user_role_enum"#
        ));
        bind_idx += 1;
        binds_role = Some(role.as_db().to_string());
    }
    if dto.direction.is_none() {
        query.push_str(&format!(
            r#" AND (pu."sharedById" = ${bind_idx} OR pu."sharedWithId" = ${bind_idx})"#
        ));
        bind_idx += 1;
        binds_owner_filter = Some(*owner_id);
    } else {
        let col = match dto.direction {
            Some(SharingDirection::SharedBy) => r#""sharedById""#,
            Some(SharingDirection::SharedWith) => r#""sharedWithId""#,
            None => unreachable!(),
        };
        query.push_str(&format!(r#" AND pu.{col} = ${bind_idx}"#));
        bind_idx += 1;
        binds_direction_owner = Some(*owner_id);
        binds_direction_col = Some(col);
    }

    let _ = binds_direction_col;

    let mut q = sqlx::query_as::<_, PersonUserShareRow>(&query);
    if let Some(v) = binds_person_id {
        q = q.bind(v);
    }
    if let Some(v) = binds_shared_with {
        q = q.bind(v);
    }
    if let Some(v) = binds_shared_by {
        q = q.bind(v);
    }
    if let Some(v) = binds_role {
        q = q.bind(v);
    }
    if let Some(v) = binds_owner_filter {
        q = q.bind(v);
    }
    if let Some(v) = binds_direction_owner {
        q = q.bind(v);
    }

    let rows = q.fetch_all(pool).await?;
    if rows.is_empty() {
        return Ok(vec![]);
    }

    let mut user_ids: Vec<Uuid> = Vec::new();
    for row in &rows {
        user_ids.push(row.shared_by_user_id);
        user_ids.push(row.shared_with_user_id);
    }
    user_ids.sort_unstable();
    user_ids.dedup();

    let users = sqlx::query_as::<_, UserPrefixRow>(&format!(
        r#"SELECT {USER_PREFIX_COLS} FROM "user" WHERE id = ANY($1) AND "deletedAt" IS NULL"#
    ))
    .bind(&user_ids)
    .fetch_all(pool)
    .await?;
    let user_map: std::collections::HashMap<Uuid, UserPrefixRow> =
        users.into_iter().map(|u| (u.id, u)).collect();

    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let shared_by = user_map
            .get(&row.shared_by_user_id)
            .cloned()
            .ok_or(sqlx::Error::RowNotFound)?;
        let shared_with = user_map
            .get(&row.shared_with_user_id)
            .cloned()
            .ok_or(sqlx::Error::RowNotFound)?;
        let role = parse_role(&row.role)?;
        out.push(PersonUserShare {
            person_id: row.person_id,
            shared_by_id: row.shared_by_id,
            shared_with_id: row.shared_with_id,
            role,
            shared_by: map_user_prefix(shared_by),
            shared_with: map_user_prefix(shared_with),
        });
    }
    Ok(out)
}

fn parse_role(raw: &str) -> Result<PersonUserRole, sqlx::Error> {
    match raw {
        "read" => Ok(PersonUserRole::Read),
        "write" => Ok(PersonUserRole::Write),
        "admin" => Ok(PersonUserRole::Admin),
        _ => Err(sqlx::Error::Protocol(format!(
            "unknown person_user role: {raw}"
        ))),
    }
}

pub async fn create_all(
    pool: &PgPool,
    items: &[PersonUserInsert],
) -> Result<Vec<PersonUserKey>, sqlx::Error> {
    if items.is_empty() {
        return Ok(vec![]);
    }

    let person_group_ids: Vec<Uuid> = items.iter().map(|i| i.person_group_id).collect();
    let shared_by_ids: Vec<Uuid> = items.iter().map(|i| i.shared_by_id).collect();
    let shared_with_ids: Vec<Uuid> = items.iter().map(|i| i.shared_with_id).collect();
    let roles: Vec<String> = items.iter().map(|i| i.role.as_db().to_string()).collect();

    sqlx::query_as::<_, PersonUserKey>(
        r#"
        INSERT INTO person_user ("personGroupId", "sharedById", "sharedWithId", role)
        SELECT * FROM UNNEST(
            $1::uuid[],
            $2::uuid[],
            $3::uuid[],
            $4::person_user_role_enum[]
        )
        ON CONFLICT ("personGroupId", "sharedById", "sharedWithId")
        DO UPDATE SET role = EXCLUDED.role
        RETURNING "sharedById" AS shared_by_id, "sharedWithId" AS shared_with_id
        "#,
    )
    .bind(&person_group_ids)
    .bind(&shared_by_ids)
    .bind(&shared_with_ids)
    .bind(&roles)
    .fetch_all(pool)
    .await
}

pub async fn create_all_for_owner(
    pool: &PgPool,
    owner_id: &Uuid,
    shared_with_ids: &[Uuid],
    role: PersonUserRole,
) -> Result<Vec<PersonUserKey>, sqlx::Error> {
    if shared_with_ids.is_empty() {
        return Ok(vec![]);
    }

    sqlx::query_as::<_, PersonUserKey>(
        r#"
        INSERT INTO person_user ("personGroupId", "sharedById", "sharedWithId", role)
        SELECT
            person."personGroupId",
            person."ownerId",
            shared."sharedWithId",
            $3::person_user_role_enum
        FROM person
        CROSS JOIN (
            SELECT unnest($2::uuid[]) AS "sharedWithId"
        ) AS shared
        WHERE person."ownerId" = $1
        ON CONFLICT ("personGroupId", "sharedById", "sharedWithId")
        DO UPDATE SET role = EXCLUDED.role
        RETURNING "sharedById" AS shared_by_id, "sharedWithId" AS shared_with_id
        "#,
    )
    .bind(owner_id)
    .bind(shared_with_ids)
    .bind(role.as_db())
    .fetch_all(pool)
    .await
}

pub async fn delete_all(
    pool: &PgPool,
    shared_by_id: &Uuid,
    items: &[PersonUserDeleteItem],
) -> Result<(), sqlx::Error> {
    if items.is_empty() {
        return Ok(());
    }

    let person_group_ids: Vec<Uuid> = items.iter().map(|i| i.person_id).collect();
    let shared_with_ids: Vec<Uuid> = items.iter().map(|i| i.shared_with_id).collect();

    sqlx::query(
        r#"
        DELETE FROM person_user
        WHERE "sharedById" = $3
          AND EXISTS (
            SELECT *
            FROM (
                SELECT
                    unnest($1::uuid[]) AS "personGroupId",
                    unnest($2::uuid[]) AS "sharedWithId"
            ) AS people
            WHERE people."personGroupId" = person_user."personGroupId"
              AND people."sharedWithId" = person_user."sharedWithId"
          )
        "#,
    )
    .bind(&person_group_ids)
    .bind(&shared_with_ids)
    .bind(shared_by_id)
    .execute(pool)
    .await?;
    Ok(())
}
