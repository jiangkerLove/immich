use std::fmt;
use std::ops::Deref;

use sqlx::encode::IsNull;
use sqlx::error::BoxDynError;
use sqlx::postgres::{PgArgumentBuffer, PgTypeInfo, PgValueRef};
use sqlx::{Decode, Encode, Postgres, QueryBuilder, Type, TypeInfo};

pub fn parse_query_bool(value: &str) -> Option<bool> {
    match value.to_lowercase().as_str() {
        "true" | "1" => Some(true),
        "false" | "0" => Some(false),
        _ => None,
    }
}

/// Bind a text value compared against `asset_visibility_enum` columns.
pub fn push_visibility_enum_eq(
    query: &mut QueryBuilder<'_, Postgres>,
    column: &str,
    visibility: impl Into<String>,
) {
    query.push(format!(" {column} = "));
    query.push_bind(visibility.into());
    query.push("::asset_visibility_enum");
}

/// Decode Postgres `asset_visibility_enum` (or text) into a Rust `String`.
///
/// Plain `String` only accepts TEXT/VARCHAR; reading the enum OID fails with
/// "mismatched types". Use this on FromRow fields selected from `asset.visibility`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct AssetVisibility(pub String);

impl AssetVisibility {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Deref for AssetVisibility {
    type Target = str;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl AsRef<str> for AssetVisibility {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl From<AssetVisibility> for String {
    fn from(value: AssetVisibility) -> Self {
        value.0
    }
}

impl From<&str> for AssetVisibility {
    fn from(value: &str) -> Self {
        Self(value.to_string())
    }
}

impl From<String> for AssetVisibility {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl fmt::Display for AssetVisibility {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl PartialEq<str> for AssetVisibility {
    fn eq(&self, other: &str) -> bool {
        self.0 == other
    }
}

impl PartialEq<&str> for AssetVisibility {
    fn eq(&self, other: &&str) -> bool {
        self.0 == *other
    }
}

impl Type<Postgres> for AssetVisibility {
    fn type_info() -> PgTypeInfo {
        PgTypeInfo::with_name("asset_visibility_enum")
    }

    fn compatible(ty: &PgTypeInfo) -> bool {
        *ty == Self::type_info()
            || ty.name() == "asset_visibility_enum"
            || <String as Type<Postgres>>::compatible(ty)
    }
}

impl<'r> Decode<'r, Postgres> for AssetVisibility {
    fn decode(value: PgValueRef<'r>) -> Result<Self, BoxDynError> {
        Ok(Self(
            <&str as Decode<'r, Postgres>>::decode(value)?.to_string(),
        ))
    }
}

impl Encode<'_, Postgres> for AssetVisibility {
    fn encode_by_ref(&self, buf: &mut PgArgumentBuffer) -> Result<IsNull, BoxDynError> {
        <&str as Encode<Postgres>>::encode(self.0.as_str(), buf)
    }
}
