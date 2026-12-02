//! Web cache resource paths — mirrors `server/src/resource-paths.ts`.
//! Paths have no `/api` prefix; the web invalidates query caches on `ResourceEventV1`.

use uuid::Uuid;

pub struct Resource;

impl Resource {
    pub fn activities() -> String {
        "/activities".into()
    }
    pub fn activity_statistics() -> String {
        "/activities/statistics".into()
    }
    pub fn admin_config() -> String {
        "/admin/config".into()
    }
    pub fn database_backups() -> String {
        "/admin/database-backups".into()
    }
    pub fn integrity_report() -> String {
        "/admin/integrity/report".into()
    }
    pub fn integrity_report_summary() -> String {
        "/admin/integrity/summary".into()
    }
    pub fn admin_users() -> String {
        "/admin/users".into()
    }
    pub fn admin_user(id: &Uuid) -> String {
        format!("/admin/users/{id}")
    }
    pub fn admin_user_preferences(id: &Uuid) -> String {
        format!("/admin/users/{id}/preferences")
    }
    pub fn albums() -> String {
        "/albums".into()
    }
    pub fn album_statistics() -> String {
        "/albums/statistics".into()
    }
    pub fn album(id: &Uuid) -> String {
        format!("/albums/{id}")
    }
    pub fn api_keys() -> String {
        "/api-keys".into()
    }
    pub fn api_key(id: &Uuid) -> String {
        format!("/api-keys/{id}")
    }
    pub fn asset_file(id: &Uuid) -> String {
        format!("/asset-files/{id}")
    }
    pub fn assets() -> String {
        "/assets".into()
    }
    pub fn asset_statistics() -> String {
        "/assets/statistics".into()
    }
    pub fn asset(id: &Uuid) -> String {
        format!("/assets/{id}")
    }
    pub fn auth_status() -> String {
        "/auth/status".into()
    }
    pub fn duplicates() -> String {
        "/duplicates".into()
    }
    pub fn faces() -> String {
        "/faces".into()
    }
    pub fn jobs() -> String {
        "/jobs".into()
    }
    pub fn libraries() -> String {
        "/libraries".into()
    }
    pub fn library(id: &Uuid) -> String {
        format!("/libraries/{id}")
    }
    pub fn map_markers() -> String {
        "/map/markers".into()
    }
    pub fn memories() -> String {
        "/memories".into()
    }
    pub fn memory(id: &Uuid) -> String {
        format!("/memories/{id}")
    }
    pub fn notifications() -> String {
        "/notifications".into()
    }
    pub fn notification(id: &Uuid) -> String {
        format!("/notifications/{id}")
    }
    pub fn partners() -> String {
        "/partners".into()
    }
    pub fn passkeys() -> String {
        "/passkeys".into()
    }
    pub fn passkey(id: &Uuid) -> String {
        format!("/passkeys/{id}")
    }
    pub fn people() -> String {
        "/people".into()
    }
    pub fn person(id: &Uuid) -> String {
        format!("/people/{id}")
    }
    pub fn search() -> String {
        "/search".into()
    }
    pub fn search_person() -> String {
        "/search/person".into()
    }
    pub fn server_about() -> String {
        "/server/about".into()
    }
    pub fn server_license() -> String {
        "/server/license".into()
    }
    pub fn sessions() -> String {
        "/sessions".into()
    }
    pub fn shared_links() -> String {
        "/shared-links".into()
    }
    pub fn shared_link(id: &Uuid) -> String {
        format!("/shared-links/{id}")
    }
    pub fn stacks() -> String {
        "/stacks".into()
    }
    pub fn stack(id: &Uuid) -> String {
        format!("/stacks/{id}")
    }
    pub fn tags() -> String {
        "/tags".into()
    }
    pub fn tag(id: &Uuid) -> String {
        format!("/tags/{id}")
    }
    pub fn my_user() -> String {
        "/users/me".into()
    }
    pub fn my_preferences() -> String {
        "/users/me/preferences".into()
    }
    pub fn my_license() -> String {
        "/users/me/license".into()
    }
    pub fn my_onboarding() -> String {
        "/users/me/onboarding".into()
    }
    pub fn user(id: &Uuid) -> String {
        format!("/users/{id}")
    }
    pub fn view() -> String {
        "/view".into()
    }
    pub fn workflows() -> String {
        "/workflows".into()
    }
    pub fn workflow(id: &Uuid) -> String {
        format!("/workflows/{id}")
    }
}

/// Paths invalidated when asset visibility / trash changes (TS `ASSET_VISIBILITY_DEPENDENT_PATHS`).
pub fn asset_visibility_dependent_paths() -> Vec<String> {
    vec![
        Resource::albums(),
        Resource::duplicates(),
        Resource::map_markers(),
        Resource::memories(),
        Resource::people(),
        Resource::search(),
        Resource::view(),
    ]
}
