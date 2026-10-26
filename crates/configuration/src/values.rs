//! Validated configuration value types and the fixed bounds they enforce.
//!
//! Every scalar setting a source can supply is represented by a type that can
//! only be constructed through a checked constructor, so an out-of-range value
//! is rejected once, at the boundary, rather than at each use site.

use std::fmt;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::error::ConfigError;

/// Maximum UTF-8 byte length accepted for a database path.
pub const MAX_DATABASE_PATH_BYTES: usize = 4_096;
/// Largest accepted HTTP request body, in bytes.
pub const MAX_REQUEST_BODY_BYTES: usize = 16 * 1_024 * 1_024;
/// Largest accepted number of concurrent requests.
pub const MAX_CONCURRENT_REQUESTS: usize = 1_024;
/// Largest accepted pagination page size.
pub const MAX_PAGE_SIZE: usize = 1_000;
/// Largest accepted graceful-shutdown timeout.
pub const MAX_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(300);

/// Validated, non-empty SQLite database path.
#[derive(Clone, Eq, Hash, PartialEq)]
pub struct DatabasePath(pub(crate) PathBuf);

impl DatabasePath {
    /// Creates a database path, rejecting empty, overlong, and NUL-containing values.
    pub fn new(value: impl AsRef<Path>) -> Result<Self, ConfigError> {
        let value = value.as_ref();
        let text = value.to_str().ok_or(ConfigError::DatabasePathNotUtf8)?;
        if text.is_empty() {
            return Err(ConfigError::EmptyDatabasePath);
        }
        if text.as_bytes().contains(&0) {
            return Err(ConfigError::DatabasePathContainsNul);
        }
        if text.len() > MAX_DATABASE_PATH_BYTES {
            return Err(ConfigError::DatabasePathTooLong {
                max_bytes: MAX_DATABASE_PATH_BYTES,
                actual_bytes: text.len(),
            });
        }
        Ok(Self(value.to_path_buf()))
    }

    /// Returns the validated path.
    #[must_use]
    pub fn as_path(&self) -> &Path {
        &self.0
    }
}

impl fmt::Debug for DatabasePath {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("DatabasePath([REDACTED])")
    }
}

macro_rules! bounded_usize {
    ($name:ident, $setting:literal, $max:expr) => {
        #[doc = concat!("Validated ", $setting, ".")]
        #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
        pub struct $name(NonZeroUsize);

        impl $name {
            pub(crate) const fn built_in(value: usize) -> Self {
                match NonZeroUsize::new(value) {
                    Some(value) => Self(value),
                    None => Self(NonZeroUsize::MIN),
                }
            }

            #[doc = concat!("Creates a validated ", $setting, ".")]
            pub fn new(value: usize) -> Result<Self, ConfigError> {
                let value = NonZeroUsize::new(value).ok_or(ConfigError::OutOfRange {
                    setting: $setting,
                    min: 1,
                    max: $max,
                    actual: 0,
                })?;
                if value.get() > $max {
                    return Err(ConfigError::OutOfRange {
                        setting: $setting,
                        min: 1,
                        max: $max,
                        actual: value.get(),
                    });
                }
                Ok(Self(value))
            }

            /// Returns the configured value.
            #[must_use]
            pub const fn get(self) -> usize {
                self.0.get()
            }
        }
    };
}

bounded_usize!(
    RequestBodyLimit,
    "request_body_limit",
    MAX_REQUEST_BODY_BYTES
);
bounded_usize!(
    ConcurrencyLimit,
    "max_concurrent_requests",
    MAX_CONCURRENT_REQUESTS
);
bounded_usize!(PageSize, "default_page_size", MAX_PAGE_SIZE);

/// Validated non-zero graceful-shutdown timeout.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct ShutdownTimeout(pub(crate) Duration);

impl ShutdownTimeout {
    /// Creates a timeout in the inclusive range `1ms..=300s`.
    pub fn new(value: Duration) -> Result<Self, ConfigError> {
        if value < Duration::from_millis(1) || value > MAX_SHUTDOWN_TIMEOUT {
            return Err(ConfigError::InvalidShutdownTimeout {
                min_millis: 1,
                max_millis: MAX_SHUTDOWN_TIMEOUT.as_millis(),
                actual_millis: value.as_millis(),
            });
        }
        Ok(Self(value))
    }

    /// Returns the configured timeout.
    #[must_use]
    pub const fn get(self) -> Duration {
        self.0
    }
}
