//! Typed configuration values and deterministic source precedence for LedgerForge.
//!
//! The crate is split by responsibility: `sections` holds the configuration
//! tree and its built-in defaults, `values` the validated scalar types and
//! their fixed bounds, `raw` the unresolved per-source overrides and the
//! precedence merge, `sources` the file, environment, and argument readers,
//! `build` the typed conversion of merged overrides into a [`Config`],
//! `loader` the ordered entry point, and `error` every typed failure.
//!
//! Every public item is re-exported here, so callers depend on this facade
//! rather than on the module each item is defined in.

mod build;
mod error;
mod loader;
mod raw;
mod sections;
mod sources;
mod values;

pub use error::{ConfigError, FileReadErrorKind, LoadError, ValueError};
pub use loader::ConfigLoader;
pub use sections::{
    Config, DatabaseConfig, HttpConfig, MAX_IN_FLIGHT_REQUEST_BYTES, PaginationConfig,
    RuntimeConfig,
};
pub use sources::MAX_CONFIG_FILE_BYTES;
pub use values::{
    ConcurrencyLimit, DatabasePath, MAX_CONCURRENT_REQUESTS, MAX_DATABASE_PATH_BYTES,
    MAX_PAGE_SIZE, MAX_REQUEST_BODY_BYTES, MAX_SHUTDOWN_TIMEOUT, PageSize, RequestBodyLimit,
    ShutdownTimeout,
};
