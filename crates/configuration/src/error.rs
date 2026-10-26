//! Typed, sanitized configuration failures.
//!
//! [`ConfigError`] describes a value that violates a documented constraint,
//! [`ValueError`] why one explicitly supplied setting could not be converted,
//! and [`LoadError`] every failure a source can contribute while loading.
//! No variant carries a file path, a supplied value, or a raw I/O message.

use thiserror::Error;

/// Deterministic errors produced while constructing configuration values.
#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum ConfigError {
    /// Database paths must not be empty.
    #[error("database path must not be empty")]
    EmptyDatabasePath,
    /// Database paths must be valid UTF-8 so every source has identical semantics.
    #[error("database path must be valid UTF-8")]
    DatabasePathNotUtf8,
    /// NUL bytes cannot be represented safely by storage APIs.
    #[error("database path must not contain a NUL byte")]
    DatabasePathContainsNul,
    /// Database paths have a fixed input bound.
    #[error("database path exceeds the {max_bytes}-byte limit (received {actual_bytes} bytes)")]
    DatabasePathTooLong {
        /// Configured maximum.
        max_bytes: usize,
        /// Supplied UTF-8 byte count; the path itself is intentionally omitted.
        actual_bytes: usize,
    },
    /// A numeric setting is outside its documented inclusive range.
    #[error("{setting} must be between {min} and {max} inclusive (received {actual})")]
    OutOfRange {
        /// Stable setting name.
        setting: &'static str,
        /// Inclusive minimum.
        min: usize,
        /// Inclusive maximum.
        max: usize,
        /// Supplied value.
        actual: usize,
    },
    /// The graceful-shutdown timeout is zero or exceeds its fixed limit.
    #[error(
        "shutdown_timeout must be between {min_millis}ms and {max_millis}ms inclusive (received {actual_millis}ms)"
    )]
    InvalidShutdownTimeout {
        /// Inclusive minimum in milliseconds.
        min_millis: u128,
        /// Inclusive maximum in milliseconds.
        max_millis: u128,
        /// Supplied duration, truncated to milliseconds for stable diagnostics.
        actual_millis: u128,
    },
    /// Request-body size and concurrency combine to exceed the memory envelope.
    #[error(
        "request_body_limit ({request_body_bytes} bytes) multiplied by max_concurrent_requests ({concurrent_requests}) exceeds the {max_bytes}-byte in-flight request limit"
    )]
    InFlightRequestCapacityTooLarge {
        /// Maximum aggregate in-flight request-body capacity.
        max_bytes: usize,
        /// Configured per-request body limit.
        request_body_bytes: usize,
        /// Configured concurrent request limit.
        concurrent_requests: usize,
    },
}

/// Sanitized failure categories for reading an explicitly supplied file.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FileReadErrorKind {
    /// The file does not exist.
    NotFound,
    /// Access to the file was denied.
    PermissionDenied,
    /// Any other I/O error, deliberately stripped of path details.
    Other,
}

impl From<std::io::ErrorKind> for FileReadErrorKind {
    fn from(value: std::io::ErrorKind) -> Self {
        match value {
            std::io::ErrorKind::NotFound => Self::NotFound,
            std::io::ErrorKind::PermissionDenied => Self::PermissionDenied,
            _ => Self::Other,
        }
    }
}

/// Safe reasons an explicit setting could not be converted.
#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum ValueError {
    /// The value is not an unsigned base-10 integer.
    #[error("expected an unsigned integer")]
    ExpectedUnsignedInteger,
    /// The value is not an IP socket address with a port.
    #[error("expected an IP socket address with a port")]
    InvalidSocketAddress,
    /// The parsed value violates a configured scalar limit.
    #[error(transparent)]
    Constraint(#[from] ConfigError),
}

/// Typed, sanitized errors returned while loading configuration sources.
#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum LoadError {
    /// An explicitly supplied file could not be read.
    #[error("could not read the configuration file ({kind:?})")]
    ConfigFileRead {
        /// Stable I/O failure category; the file path is intentionally omitted.
        kind: FileReadErrorKind,
    },
    /// A file exceeded its fixed input bound.
    #[error(
        "configuration file exceeds the {max_bytes}-byte limit (received {actual_bytes} bytes)"
    )]
    ConfigFileTooLarge {
        /// Maximum accepted bytes.
        max_bytes: usize,
        /// Actual bytes read.
        actual_bytes: usize,
    },
    /// TOML syntax, shape, encoding, or scalar type was invalid.
    #[error("configuration file is invalid")]
    InvalidConfigFile,
    /// Individually valid settings form an invalid cross-field combination.
    #[error("configuration settings are incompatible: {reason}")]
    InvalidCombination {
        /// Typed, value-safe cross-field validation failure.
        reason: ConfigError,
    },
    /// The same known environment key was supplied more than once.
    #[error("environment variable '{name}' was supplied more than once")]
    DuplicateEnvironmentVariable {
        /// Non-sensitive variable name.
        name: String,
    },
    /// A command-line flag is not part of the configuration surface.
    #[error("unknown configuration argument '{argument}'")]
    UnknownArgument {
        /// Flag name only; values are never included.
        argument: String,
    },
    /// Positional arguments are outside the configuration loader's surface.
    #[error("unexpected positional configuration argument")]
    UnexpectedPositionalArgument,
    /// A command-line flag was supplied more than once.
    #[error("configuration argument '{argument}' was supplied more than once")]
    DuplicateArgument {
        /// Flag name only.
        argument: String,
    },
    /// A command-line flag had no following or inline value.
    #[error("configuration argument '{argument}' requires a value")]
    MissingArgumentValue {
        /// Flag name only.
        argument: String,
    },
    /// An explicit value could not be parsed or violated a scalar constraint.
    #[error("invalid value for '{setting}': {reason}")]
    InvalidValue {
        /// Stable dotted setting name.
        setting: &'static str,
        /// Safe failure reason; the supplied value is intentionally omitted.
        reason: ValueError,
    },
}
