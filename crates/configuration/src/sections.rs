//! Configuration sections, their built-in defaults, and cross-field validation.
//!
//! [`Config`] is the lowest-priority source in its own right: `Config::default`
//! is the built-in default layer every other source is merged over. Each
//! section owns one area's settings and holds only already-validated values.

use std::fmt;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::time::Duration;

use crate::error::ConfigError;
use crate::values::{ConcurrencyLimit, DatabasePath, PageSize, RequestBodyLimit, ShutdownTimeout};

/// Largest permitted aggregate request-body capacity across concurrent requests.
pub const MAX_IN_FLIGHT_REQUEST_BYTES: usize = 64 * 1_024 * 1_024;

const DEFAULT_DATABASE_PATH: &str = "ledgerforge.sqlite3";
const DEFAULT_HTTP_PORT: u16 = 8_080;
const DEFAULT_REQUEST_BODY_BYTES: usize = 1_024 * 1_024;
const DEFAULT_CONCURRENT_REQUESTS: usize = 64;
const DEFAULT_PAGE_SIZE: usize = 50;
const DEFAULT_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(30);

/// Complete application configuration before source precedence is applied.
#[derive(Clone, Default, Eq, PartialEq)]
pub struct Config {
    /// SQLite storage settings.
    pub database: DatabaseConfig,
    /// HTTP listener and request-limit settings.
    pub http: HttpConfig,
    /// Runtime concurrency and shutdown settings.
    pub runtime: RuntimeConfig,
    /// Query pagination settings.
    pub pagination: PaginationConfig,
}

impl Config {
    /// Validates invariants involving more than one configuration field.
    ///
    /// The HTTP request-body limit multiplied by runtime concurrency may not
    /// exceed [`MAX_IN_FLIGHT_REQUEST_BYTES`]. This bounds the request memory
    /// the runtime can admit even when both scalar settings are valid.
    pub fn validate(&self) -> Result<(), ConfigError> {
        let request_body_bytes = self.http.request_body_limit.get();
        let concurrent_requests = self.runtime.max_concurrent_requests.get();
        let aggregate_bytes = request_body_bytes.checked_mul(concurrent_requests).ok_or(
            ConfigError::InFlightRequestCapacityTooLarge {
                max_bytes: MAX_IN_FLIGHT_REQUEST_BYTES,
                request_body_bytes,
                concurrent_requests,
            },
        )?;
        if aggregate_bytes > MAX_IN_FLIGHT_REQUEST_BYTES {
            return Err(ConfigError::InFlightRequestCapacityTooLarge {
                max_bytes: MAX_IN_FLIGHT_REQUEST_BYTES,
                request_body_bytes,
                concurrent_requests,
            });
        }
        Ok(())
    }
}

impl fmt::Debug for Config {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Config")
            .field("database", &self.database)
            .field("http", &self.http)
            .field("runtime", &self.runtime)
            .field("pagination", &self.pagination)
            .finish()
    }
}

/// SQLite configuration.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DatabaseConfig {
    /// Location of the SQLite database.
    pub path: DatabasePath,
}

impl Default for DatabaseConfig {
    fn default() -> Self {
        Self {
            path: DatabasePath(PathBuf::from(DEFAULT_DATABASE_PATH)),
        }
    }
}

/// HTTP listener configuration and per-request resource limits.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HttpConfig {
    /// Address on which the HTTP server listens.
    pub listen_addr: SocketAddr,
    /// Maximum accepted request-body size.
    pub request_body_limit: RequestBodyLimit,
}

impl Default for HttpConfig {
    fn default() -> Self {
        Self {
            listen_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), DEFAULT_HTTP_PORT),
            request_body_limit: RequestBodyLimit::built_in(DEFAULT_REQUEST_BODY_BYTES),
        }
    }
}

/// Runtime resource and lifecycle settings.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RuntimeConfig {
    /// Maximum number of requests that may execute concurrently.
    pub max_concurrent_requests: ConcurrencyLimit,
    /// Time allowed for graceful shutdown.
    pub shutdown_timeout: ShutdownTimeout,
}

impl Default for RuntimeConfig {
    fn default() -> Self {
        Self {
            max_concurrent_requests: ConcurrencyLimit::built_in(DEFAULT_CONCURRENT_REQUESTS),
            shutdown_timeout: ShutdownTimeout(DEFAULT_SHUTDOWN_TIMEOUT),
        }
    }
}

/// Pagination defaults applied by query adapters.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PaginationConfig {
    /// Page size used when a caller does not explicitly provide one.
    pub default_page_size: PageSize,
}

impl Default for PaginationConfig {
    fn default() -> Self {
        Self {
            default_page_size: PageSize::built_in(DEFAULT_PAGE_SIZE),
        }
    }
}
