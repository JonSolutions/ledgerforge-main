//! Unresolved per-source overrides and the precedence merge applied to them.
//!
//! Every source contributes a [`RawConfig`]: settings it explicitly supplied,
//! still as text, with everything it did not mention left absent. Merging a
//! higher-priority source over a lower one therefore overrides exactly the
//! settings that source named, which is what makes precedence observable.
//!
//! Sources fill a [`RawConfig`] in `crate::sources`; the typed conversion
//! into a [`crate::Config`] lives in `crate::build`.

use serde::{Deserialize, Deserializer};

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct RawConfig {
    pub(crate) database: RawDatabase,
    pub(crate) http: RawHttp,
    pub(crate) runtime: RawRuntime,
    pub(crate) pagination: RawPagination,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct RawDatabase {
    pub(crate) path: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct RawHttp {
    pub(crate) listen_addr: Option<String>,
    #[serde(deserialize_with = "deserialize_scalar")]
    pub(crate) request_body_limit: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct RawRuntime {
    #[serde(deserialize_with = "deserialize_scalar")]
    pub(crate) max_concurrent_requests: Option<String>,
    #[serde(deserialize_with = "deserialize_scalar")]
    pub(crate) shutdown_timeout_ms: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct RawPagination {
    #[serde(deserialize_with = "deserialize_scalar")]
    pub(crate) default_page_size: Option<String>,
}

fn deserialize_scalar<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Option::<toml::Value>::deserialize(deserializer)?;
    value
        .map(|value| match value {
            toml::Value::String(value) => Ok(value),
            toml::Value::Integer(value) if value >= 0 => Ok(value.to_string()),
            _ => Err(serde::de::Error::custom(
                "expected a string or non-negative integer",
            )),
        })
        .transpose()
}

impl RawConfig {
    pub(crate) fn apply(&mut self, higher: Self) {
        replace(&mut self.database.path, higher.database.path);
        replace(&mut self.http.listen_addr, higher.http.listen_addr);
        replace(
            &mut self.http.request_body_limit,
            higher.http.request_body_limit,
        );
        replace(
            &mut self.runtime.max_concurrent_requests,
            higher.runtime.max_concurrent_requests,
        );
        replace(
            &mut self.runtime.shutdown_timeout_ms,
            higher.runtime.shutdown_timeout_ms,
        );
        replace(
            &mut self.pagination.default_page_size,
            higher.pagination.default_page_size,
        );
    }
}

fn replace<T>(current: &mut Option<T>, higher: Option<T>) {
    if higher.is_some() {
        *current = higher;
    }
}
