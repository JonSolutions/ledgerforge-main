//! The individual configuration sources: file, environment, and arguments.
//!
//! Each reader turns one source into the overrides it explicitly supplied and
//! rejects anything ambiguous: an oversized or malformed file, a repeated
//! environment key, and an unknown, repeated, positional, or value-less
//! command-line argument. Unknown environment keys are ignored, since the
//! process environment is shared with everything else on the machine.

use std::fs;
use std::io::Read;
use std::path::Path;

use crate::error::{FileReadErrorKind, LoadError};
use crate::raw::RawConfig;

/// Maximum size read from an explicitly supplied configuration file.
pub const MAX_CONFIG_FILE_BYTES: usize = 64 * 1_024;

pub(crate) fn read_file(path: &Path) -> Result<RawConfig, LoadError> {
    let file = fs::File::open(path).map_err(|error| LoadError::ConfigFileRead {
        kind: FileReadErrorKind::from(error.kind()),
    })?;
    let mut bytes = Vec::with_capacity(MAX_CONFIG_FILE_BYTES.min(8 * 1_024));
    file.take((MAX_CONFIG_FILE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|error| LoadError::ConfigFileRead {
            kind: FileReadErrorKind::from(error.kind()),
        })?;
    if bytes.len() > MAX_CONFIG_FILE_BYTES {
        return Err(LoadError::ConfigFileTooLarge {
            max_bytes: MAX_CONFIG_FILE_BYTES,
            actual_bytes: bytes.len(),
        });
    }
    let text = std::str::from_utf8(&bytes).map_err(|_| LoadError::InvalidConfigFile)?;
    toml::from_str(text).map_err(|_| LoadError::InvalidConfigFile)
}

impl RawConfig {
    pub(crate) fn from_environment<I>(environment: I) -> Result<Self, LoadError>
    where
        I: IntoIterator<Item = (String, String)>,
    {
        let mut raw = Self::default();
        for (key, value) in environment {
            let target = match key.as_str() {
                "LEDGERFORGE_DATABASE_PATH" => &mut raw.database.path,
                "LEDGERFORGE_HTTP_LISTEN_ADDR" => &mut raw.http.listen_addr,
                "LEDGERFORGE_HTTP_REQUEST_BODY_LIMIT" => &mut raw.http.request_body_limit,
                "LEDGERFORGE_MAX_CONCURRENT_REQUESTS" => &mut raw.runtime.max_concurrent_requests,
                "LEDGERFORGE_SHUTDOWN_TIMEOUT_MS" => &mut raw.runtime.shutdown_timeout_ms,
                "LEDGERFORGE_DEFAULT_PAGE_SIZE" => &mut raw.pagination.default_page_size,
                _ => continue,
            };
            if target.is_some() {
                return Err(LoadError::DuplicateEnvironmentVariable { name: key });
            }
            *target = Some(value);
        }
        Ok(raw)
    }

    pub(crate) fn from_arguments(arguments: &[String]) -> Result<Self, LoadError> {
        let mut raw = Self::default();
        let mut index = 0;
        while index < arguments.len() {
            let argument = &arguments[index];
            if !argument.starts_with("--") {
                return Err(LoadError::UnexpectedPositionalArgument);
            }
            let (flag, inline) = argument
                .split_once('=')
                .map_or((argument.as_str(), None), |(flag, value)| {
                    (flag, Some(value))
                });
            let target = match flag {
                "--database-path" => &mut raw.database.path,
                "--http-listen-addr" => &mut raw.http.listen_addr,
                "--http-request-body-limit" => &mut raw.http.request_body_limit,
                "--max-concurrent-requests" => &mut raw.runtime.max_concurrent_requests,
                "--shutdown-timeout-ms" => &mut raw.runtime.shutdown_timeout_ms,
                "--default-page-size" => &mut raw.pagination.default_page_size,
                _ => {
                    return Err(LoadError::UnknownArgument {
                        argument: flag.to_owned(),
                    });
                }
            };
            if target.is_some() {
                return Err(LoadError::DuplicateArgument {
                    argument: flag.to_owned(),
                });
            }
            let value = match inline {
                Some(value) => value,
                None => {
                    index += 1;
                    arguments
                        .get(index)
                        .filter(|value| !value.starts_with("--"))
                        .map(String::as_str)
                        .ok_or_else(|| LoadError::MissingArgumentValue {
                            argument: flag.to_owned(),
                        })?
                }
            };
            *target = Some(value.to_owned());
            index += 1;
        }
        Ok(raw)
    }
}
