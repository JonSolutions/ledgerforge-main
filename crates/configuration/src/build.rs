//! Typed conversion from merged text overrides into a validated [`Config`].
//!
//! Each supplied setting is parsed and then handed to its validated value
//! type, so a failure names the stable dotted setting and a safe reason
//! without echoing the value back.

use std::net::SocketAddr;
use std::str::FromStr;
use std::time::Duration;

use crate::error::{ConfigError, LoadError, ValueError};
use crate::raw::RawConfig;
use crate::sections::Config;
use crate::values::{ConcurrencyLimit, DatabasePath, PageSize, RequestBodyLimit, ShutdownTimeout};

impl RawConfig {
    pub(crate) fn build(self) -> Result<Config, LoadError> {
        let mut config = Config::default();
        if let Some(value) = self.database.path {
            config.database.path =
                DatabasePath::new(value).map_err(|error| invalid("database.path", error))?;
        }
        if let Some(value) = self.http.listen_addr {
            config.http.listen_addr =
                SocketAddr::from_str(&value).map_err(|_| LoadError::InvalidValue {
                    setting: "http.listen_addr",
                    reason: ValueError::InvalidSocketAddress,
                })?;
        }
        if let Some(value) = self.http.request_body_limit {
            config.http.request_body_limit =
                RequestBodyLimit::new(parse_usize("http.request_body_limit", &value)?)
                    .map_err(|error| invalid("http.request_body_limit", error))?;
        }
        if let Some(value) = self.runtime.max_concurrent_requests {
            config.runtime.max_concurrent_requests =
                ConcurrencyLimit::new(parse_usize("runtime.max_concurrent_requests", &value)?)
                    .map_err(|error| invalid("runtime.max_concurrent_requests", error))?;
        }
        if let Some(value) = self.runtime.shutdown_timeout_ms {
            let millis = parse_u64("runtime.shutdown_timeout_ms", &value)?;
            config.runtime.shutdown_timeout =
                ShutdownTimeout::new(Duration::from_millis(millis))
                    .map_err(|error| invalid("runtime.shutdown_timeout_ms", error))?;
        }
        if let Some(value) = self.pagination.default_page_size {
            config.pagination.default_page_size =
                PageSize::new(parse_usize("pagination.default_page_size", &value)?)
                    .map_err(|error| invalid("pagination.default_page_size", error))?;
        }
        Ok(config)
    }
}

fn parse_usize(setting: &'static str, value: &str) -> Result<usize, LoadError> {
    value.parse().map_err(|_| LoadError::InvalidValue {
        setting,
        reason: ValueError::ExpectedUnsignedInteger,
    })
}

fn parse_u64(setting: &'static str, value: &str) -> Result<u64, LoadError> {
    value.parse().map_err(|_| LoadError::InvalidValue {
        setting,
        reason: ValueError::ExpectedUnsignedInteger,
    })
}

fn invalid(setting: &'static str, error: ConfigError) -> LoadError {
    LoadError::InvalidValue {
        setting,
        reason: ValueError::Constraint(error),
    }
}
