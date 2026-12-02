use std::sync::{Arc, RwLock};

use redis::RedisError;
use serde::Serialize;
use socketioxide::SocketIo;
use socketioxide::TransportType;
use socketioxide::adapter::Adapter;
use socketioxide::adapter::Emitter;
use socketioxide::extract::{Extension, SocketRef, State};
use socketioxide::handler::ConnectHandler;
use socketioxide::layer::SocketIoLayer;
use socketioxide_redis::{CustomRedisAdapter, RedisAdapterConfig, RedisAdapterCtr};

use crate::service::websocket_redis::{ImmichRedisDriver, connect_driver};
use sqlx::PgPool;
use uuid::Uuid;

use crate::models::dto::auth::AuthDto;
use crate::models::response::asset::AssetResponse;
use crate::models::response::notification::NotificationResponse;
use crate::models::response::sync::{AssetEditReadyV2, AssetUploadReadyV2};
use crate::service::auth::AuthService;
use crate::service::server::ServerService;
use crate::utils::headers::{extract_auth_tokens, get_shared_link_tokens, is_cross_origin_request};

const WS_PATH: &str = "/api/socket.io";

type AppSocketAdapter = CustomRedisAdapter<Emitter, ImmichRedisDriver>;
type AppSocketIo = SocketIo<AppSocketAdapter>;
pub type AppSocketIoLayer = SocketIoLayer<AppSocketAdapter>;

#[derive(Clone)]
pub struct WebsocketAppState {
    pub auth: AuthService,
    pub pool: PgPool,
    pub maintenance:
        Arc<RwLock<Option<Arc<crate::service::maintenance_worker::MaintenanceWorkerRuntime>>>>,
}

#[derive(Clone)]
pub struct WebSocketHub {
    io: AppSocketIo,
    maintenance:
        Arc<RwLock<Option<Arc<crate::service::maintenance_worker::MaintenanceWorkerRuntime>>>>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppRestartEvent {
    pub is_maintenance_mode: bool,
}

impl WebSocketHub {
    pub fn new(
        io: AppSocketIo,
        maintenance: Arc<
            RwLock<Option<Arc<crate::service::maintenance_worker::MaintenanceWorkerRuntime>>>,
        >,
    ) -> Self {
        Self { io, maintenance }
    }

    pub fn attach_maintenance_worker(
        &self,
        worker: crate::service::maintenance_worker::MaintenanceWorkerRuntime,
    ) {
        if let Ok(mut guard) = self.maintenance.write() {
            *guard = Some(Arc::new(worker));
        }
    }

    pub async fn build(
        auth: AuthService,
        pool: PgPool,
        redis_url: &str,
    ) -> Result<(AppSocketIoLayer, Self), RedisError> {
        let driver = connect_driver(redis_url).await?;
        let adapter = RedisAdapterCtr::new_with_driver(driver, RedisAdapterConfig::default());
        let maintenance = Arc::new(RwLock::new(None));
        let app_state = WebsocketAppState {
            auth: auth.clone(),
            pool,
            maintenance: maintenance.clone(),
        };

        let (layer, io) = SocketIo::builder()
            .req_path(WS_PATH)
            .transports([TransportType::Websocket])
            .with_state(app_state)
            .with_adapter::<CustomRedisAdapter<_, _>>(adapter)
            .build_layer();

        let hub = Self::new(io.clone(), maintenance);

        // Redis adapter returns a Future from ns(); dropping it never registers "/".
        // Clients then get connect_error "Invalid namespace" and the UI shows Server Offline.
        io.ns("/", on_connect.with(auth_middleware))
            .await
            .map_err(|err| {
                RedisError::from((
                    redis::ErrorKind::Io,
                    "websocket namespace init failed",
                    err.to_string(),
                ))
            })?;

        Ok((layer, hub))
    }

    pub fn client_send<T: Serialize + Send + Sync + 'static>(
        &self,
        event: &'static str,
        room: impl Into<String>,
        data: T,
    ) {
        let io = self.io.clone();
        let room = room.into();
        tokio::spawn(async move {
            let _ = io.to(room).emit(event, &data).await;
        });
    }

    pub fn client_send_empty(&self, event: &'static str, room: impl Into<String>) {
        let io = self.io.clone();
        let room = room.into();
        tokio::spawn(async move {
            let _ = io.to(room).emit(event, &()).await;
        });
    }

    pub fn client_broadcast<T: Serialize + Send + Sync + 'static>(
        &self,
        event: &'static str,
        data: T,
    ) {
        let io = self.io.clone();
        tokio::spawn(async move {
            let _ = io.emit(event, &data).await;
        });
    }

    pub fn client_broadcast_empty(&self, event: &'static str) {
        let io = self.io.clone();
        tokio::spawn(async move {
            let _ = io.emit(event, &()).await;
        });
    }

    pub fn emit_app_restart(&self, is_maintenance_mode: bool) {
        self.client_broadcast(
            "AppRestartV1",
            AppRestartEvent {
                is_maintenance_mode,
            },
        );
    }

    pub fn emit_maintenance_status(
        &self,
        status: &crate::models::dto::maintenance::MaintenanceStatusResp,
    ) {
        self.client_send("MaintenanceStatusV1", "private", status.clone());
        let public = crate::service::maintenance::public_maintenance_status(status);
        self.client_send("MaintenanceStatusV1", "public", public);
    }

    pub fn emit_maintenance_end(&self) {
        self.client_broadcast(
            "AppRestartV1",
            AppRestartEvent {
                is_maintenance_mode: false,
            },
        );
    }

    pub fn emit_asset_trash(&self, user_id: Uuid, asset_ids: Vec<String>) {
        self.client_send("on_asset_trash", user_id.to_string(), asset_ids);
    }

    pub fn emit_asset_delete(&self, user_id: Uuid, asset_id: Uuid) {
        self.client_send("on_asset_delete", user_id.to_string(), asset_id.to_string());
    }

    pub fn emit_asset_restore(&self, user_id: Uuid, asset_ids: Vec<String>) {
        self.client_send("on_asset_restore", user_id.to_string(), asset_ids);
    }

    pub fn emit_stack_update(&self, user_id: Uuid) {
        self.client_send_empty("on_asset_stack_update", user_id.to_string());
    }

    pub fn emit_config_update(&self) {
        self.client_broadcast_empty("on_config_update");
    }

    pub fn emit_user_delete(&self, user_id: Uuid) {
        self.client_broadcast("on_user_delete", user_id.to_string());
    }

    pub fn emit_session_delete(&self, session_id: Uuid) {
        let hub = self.clone();
        let session = session_id.to_string();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            hub.client_send("on_session_delete", session.clone(), session);
        });
    }

    pub fn emit_asset_hidden(&self, user_id: Uuid, asset_id: Uuid) {
        self.client_send("on_asset_hidden", user_id.to_string(), asset_id.to_string());
    }

    pub fn emit_asset_update(&self, user_id: Uuid, asset: AssetResponse) {
        self.client_send("on_asset_update", user_id.to_string(), asset);
    }

    pub fn emit_upload_success(&self, user_id: Uuid, asset: AssetResponse) {
        self.client_send("on_upload_success", user_id.to_string(), asset);
    }

    pub fn emit_asset_upload_ready(&self, user_id: Uuid, payload: AssetUploadReadyV2) {
        self.client_send("AssetUploadReadyV2", user_id.to_string(), payload);
    }

    pub fn emit_asset_edit_ready(&self, user_id: Uuid, payload: AssetEditReadyV2) {
        self.client_send("AssetEditReadyV2", user_id.to_string(), payload);
    }

    pub fn emit_person_thumbnail(&self, user_id: Uuid, person_id: Uuid) {
        self.client_send(
            "on_person_thumbnail",
            user_id.to_string(),
            person_id.to_string(),
        );
    }

    pub fn emit_notification(&self, user_id: Uuid, notification: NotificationResponse) {
        self.client_send("on_notification", user_id.to_string(), notification);
    }

    pub fn emit_album_update(&self, user_id: Uuid, album_id: Uuid) {
        self.client_send("on_album_update", user_id.to_string(), album_id.to_string());
    }

    /// Web query-cache invalidation (`ResourceEventV1`), mirrors TS `ResourceRepository.send`.
    pub fn emit_resource_event(
        &self,
        user_ids: impl IntoIterator<Item = Uuid>,
        changed: impl IntoIterator<Item = String>,
        deleted: impl IntoIterator<Item = String>,
    ) {
        let mut seen_users = std::collections::HashSet::new();
        let user_ids: Vec<Uuid> = user_ids
            .into_iter()
            .filter(|id| seen_users.insert(*id))
            .collect();

        let mut seen_changed = std::collections::HashSet::new();
        let changed: Vec<String> = changed
            .into_iter()
            .filter(|p| !p.is_empty() && seen_changed.insert(p.clone()))
            .collect();

        let mut seen_deleted = std::collections::HashSet::new();
        let deleted: Vec<String> = deleted
            .into_iter()
            .filter(|p| !p.is_empty() && seen_deleted.insert(p.clone()))
            .collect();

        if user_ids.is_empty() || (changed.is_empty() && deleted.is_empty()) {
            return;
        }

        let payload = ResourceEventV1 {
            changed,
            deleted,
            correlation_id: Uuid::new_v4().to_string(),
        };
        for user_id in user_ids {
            self.client_send("ResourceEventV1", user_id.to_string(), payload.clone());
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ResourceEventV1 {
    changed: Vec<String>,
    deleted: Vec<String>,
    correlation_id: String,
}

async fn auth_middleware<A: Adapter>(
    socket: SocketRef<A>,
    State(app_state): State<WebsocketAppState>,
) -> Result<(), &'static str> {
    // Headers live on the Engine.IO request parts — not as an HttpExtension.
    // HttpExtension<HeaderMap> looks in request.extensions and is usually empty,
    // so every browser cookie/bearer auth failed and the UI showed "server offline".
    let headers = &socket.req_parts().headers;
    let tokens = extract_auth_tokens(headers, &Default::default());
    let shared_link_tokens = get_shared_link_tokens(headers);

    if tokens.session.is_some()
        && !tokens.session_explicit
        && is_cross_origin_request(headers, "GET")
    {
        // Websocket upgrades are treated as non-safe for cookie sessions.
        return Err("unauthorized");
    }

    let client = crate::middleware::user_agent::login_details_from_headers(headers);
    match app_state
        .auth
        .authenticate(&tokens, WS_PATH, &shared_link_tokens, &client)
        .await
    {
        Ok(auth_dto) => {
            socket.extensions.insert(auth_dto);
            Ok(())
        }
        Err(_) => Err("unauthorized"),
    }
}

async fn on_connect<A: Adapter>(
    socket: SocketRef<A>,
    Extension(auth): Extension<AuthDto>,
    State(app_state): State<WebsocketAppState>,
    io: SocketIo<A>,
) {
    let user_room = auth.user.id.to_string();

    let _ = socket.join(user_room.clone());
    if let Some(session) = &auth.session {
        let _ = socket.join(session.id.clone());
    }

    let version = ServerService::version();
    let _ = io
        .to(user_room.clone())
        .emit("on_server_version", &version)
        .await;

    let pool = app_state.pool.clone();
    let user_id = user_room.clone();
    if let Err(err) =
        crate::service::version_check::on_websocket_connect(&pool, |event, payload| {
            let io = io.clone();
            let user_id = user_id.clone();
            tokio::spawn(async move {
                let _ = io.to(user_id).emit(event, &payload).await;
            });
        })
        .await
    {
        tracing::error!("websocket version check notification failed: {err}");
    }

    if let Ok(guard) = app_state.maintenance.read() {
        if let Some(worker) = guard.as_ref() {
            let is_authenticated = auth.session.is_some();
            let worker = Arc::clone(worker);
            let socket = socket.clone();
            tokio::spawn(async move {
                let status = worker.websocket_connect_status(is_authenticated).await;
                let _ = socket.emit("MaintenanceStatusV1", &status);
            });
        }
    }
}
