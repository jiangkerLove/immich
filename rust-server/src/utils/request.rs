pub const REDACTED: &str = "********";

const SENSITIVE_QUERY_PARAMS: &[&str] = &["key", "slug", "apiKey", "sessionKey", "code"];

const SENSITIVE_KEYS: &[&str] = &[
    "password",
    "pincode",
    "secret",
    "token",
    "verifier",
    "licensekey",
    "activationkey",
];

pub fn is_sensitive_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    SENSITIVE_KEYS.iter().any(|item| lower.contains(item))
}

/// Redact sensitive query parameters in URLs (parity with `server/src/utils/request.ts`).
pub fn redact_url(url: &str) -> String {
    let mut out = url.to_string();
    for param in SENSITIVE_QUERY_PARAMS {
        let pattern = format!(r"(?i)([?&]{param}=)[^&#]*");
        if let Ok(re) = regex::Regex::new(&pattern) {
            out = re
                .replace_all(&out, |caps: &regex::Captures| {
                    format!("{}{}", &caps[1], REDACTED)
                })
                .into_owned();
        }
    }
    out
}

pub fn redact_json_value(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(map) => {
            for (key, v) in map.iter_mut() {
                if is_sensitive_key(key) {
                    *v = serde_json::Value::String(REDACTED.to_string());
                } else {
                    redact_json_value(v);
                }
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                redact_json_value(item);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_shared_link_key() {
        assert_eq!(
            redact_url("/api/assets?key=secret123&foo=bar"),
            format!("/api/assets?key={REDACTED}&foo=bar")
        );
    }

    #[test]
    fn redacts_password_field() {
        let mut value = serde_json::json!({"email": "a@b.c", "password": "x"});
        redact_json_value(&mut value);
        assert_eq!(value["password"], REDACTED);
        assert_eq!(value["email"], "a@b.c");
    }
}
