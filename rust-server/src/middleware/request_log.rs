use std::time::Instant;

use axum::body::Body;
use axum::extract::Request;
use axum::middleware::Next;
use axum::response::Response;

use crate::utils::request::{REDACTED, redact_json_value, redact_url};

const MAX_BODY_LOG_BYTES: usize = 256 * 1024;

pub async fn log_requests(request: Request, next: Next) -> Response {
    let method = request.method().to_string();
    let uri = request.uri().to_string();
    let redacted_uri = redact_url(&uri);
    let content_type = request
        .headers()
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);

    let (parts, body) = request.into_parts();
    let bytes = match axum::body::to_bytes(body, MAX_BODY_LOG_BYTES).await {
        Ok(bytes) => bytes,
        Err(_) => {
            let req = Request::from_parts(parts, Body::empty());
            return next.run(req).await;
        }
    };

    let req = Request::from_parts(parts, Body::from(bytes.clone()));
    let start = Instant::now();
    let response = next.run(req).await;
    let status = response.status().as_u16();
    let duration_ms = start.elapsed().as_secs_f64() * 1000.0;

    tracing::debug!("{method} {redacted_uri} {status} {duration_ms:.2}ms");

    if should_log_body(&method, content_type.as_deref()) && !bytes.is_empty() {
        if let Ok(mut value) = serde_json::from_slice::<serde_json::Value>(&bytes) {
            redact_json_value(&mut value);
            tracing::trace!("{}", value);
        } else {
            tracing::trace!("{REDACTED}");
        }
    }

    response
}

fn should_log_body(method: &str, content_type: Option<&str>) -> bool {
    matches!(method, "POST" | "PUT" | "PATCH")
        && content_type.is_some_and(|ct| ct.starts_with("application/json") || ct.contains("+json"))
}
