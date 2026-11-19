//! Application settings (`config.toml` in the configuration folder).
//!
//! The file is optional; a missing file yields the defaults. Unknown keys
//! are tolerated so newer configuration files keep working with older
//! binaries.

use std::fs;
use std::io;

use serde::Deserialize;

use crate::paths::ConfigPaths;

/// Settings from `config.toml`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    /// UI language: `"system"` (default, follows the locale environment),
    /// `"en"` or `"de"`. Resolved by `yzg_core::i18n::resolve_locale`.
    pub language: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum AppConfigError {
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
    #[error(transparent)]
    Toml(#[from] toml::de::Error),
}

impl AppConfig {
    /// Loads `config.toml`; a missing file is not an error.
    pub fn load(paths: &ConfigPaths) -> Result<Self, AppConfigError> {
        match fs::read_to_string(paths.config_file()) {
            Ok(text) => Self::parse(&text),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error.into()),
        }
    }

    /// Parses the contents of a `config.toml`.
    pub fn parse(text: &str) -> Result<Self, AppConfigError> {
        Ok(toml::from_str(text)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_file_yields_defaults() {
        assert_eq!(AppConfig::parse("").unwrap(), AppConfig::default());
        assert_eq!(AppConfig::default().language, None);
    }

    #[test]
    fn parses_language() {
        let config = AppConfig::parse("language = \"de\"\n").unwrap();
        assert_eq!(config.language.as_deref(), Some("de"));
    }

    #[test]
    fn tolerates_unknown_keys() {
        let config = AppConfig::parse("language = \"system\"\nfuture = 1\n").unwrap();
        assert_eq!(config.language.as_deref(), Some("system"));
    }

    #[test]
    fn rejects_invalid_toml_and_wrong_types() {
        assert!(matches!(
            AppConfig::parse("language = ").unwrap_err(),
            AppConfigError::Toml(_)
        ));
        assert!(matches!(
            AppConfig::parse("language = 3").unwrap_err(),
            AppConfigError::Toml(_)
        ));
    }

    #[test]
    fn missing_file_is_not_an_error() {
        let paths = ConfigPaths::from_env(Some("/nonexistent/yzg-config-test"), None::<&str>);
        assert_eq!(AppConfig::load(&paths).unwrap(), AppConfig::default());
    }

    #[test]
    fn loads_from_the_config_dir() {
        let base = std::env::temp_dir().join(format!("yzg-config-app-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("yazi-gtk")).unwrap();
        fs::write(base.join("yazi-gtk/config.toml"), "language = \"de\"\n").unwrap();

        let paths = ConfigPaths::from_env(Some(&base), None::<&str>);
        assert_eq!(
            AppConfig::load(&paths).unwrap().language.as_deref(),
            Some("de")
        );
        let _ = fs::remove_dir_all(&base);
    }
}
