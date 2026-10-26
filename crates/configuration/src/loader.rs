//! Deterministic source precedence.

use std::path::Path;

use crate::error::LoadError;
use crate::raw::RawConfig;
use crate::sections::Config;
use crate::sources::read_file;

/// Loads configuration sources in the required low-to-high priority order.
#[derive(Clone, Copy, Debug, Default)]
pub struct ConfigLoader;

impl ConfigLoader {
    /// Loads defaults, an optional TOML file, environment pairs, then CLI arguments.
    ///
    /// Environment keys outside the documented `LEDGERFORGE_*` set are ignored.
    /// CLI arguments are configuration arguments only and reject unknown or duplicate flags.
    pub fn load<I>(
        config_file: Option<&Path>,
        environment: I,
        arguments: &[String],
    ) -> Result<Config, LoadError>
    where
        I: IntoIterator<Item = (String, String)>,
    {
        let mut values = RawConfig::default();
        if let Some(path) = config_file {
            let file = read_file(path)?;
            file.clone().build()?;
            values.apply(file);
        }
        let environment = RawConfig::from_environment(environment)?;
        environment.clone().build()?;
        values.apply(environment);
        let arguments = RawConfig::from_arguments(arguments)?;
        arguments.clone().build()?;
        values.apply(arguments);
        let config = values.build()?;
        config
            .validate()
            .map_err(|reason| LoadError::InvalidCombination { reason })?;
        Ok(config)
    }
}
