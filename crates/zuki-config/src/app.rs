//! Application settings (`config.toml` in the configuration folder).
//!
//! The file is optional; a missing file yields the defaults. Unknown keys
//! are tolerated (newer configuration files keep working with older
//! binaries) but reported by [`AppConfig::unknown_keys`], so a typo like
//! `[previw]` does not silently leave a setting at its default.

use std::fs;
use std::io;

use serde::Deserialize;

use crate::paths::ConfigPaths;

/// Settings from `config.toml`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    /// UI language: `"system"` (default, follows the locale environment),
    /// `"en"` or `"de"`. Resolved by `zuki_core::i18n::resolve_locale`.
    pub language: Option<String>,
    /// `[preview]` section.
    pub preview: PreviewConfig,
}

/// `[preview]` in `config.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct PreviewConfig {
    /// Office documents (odt/docx/xlsx/pptx …) are rendered via a
    /// LibreOffice conversion. `false` turns that off: LibreOffice is
    /// never started (they show the generic binary view instead) —
    /// for users who don't want untrusted documents parsed on hover
    /// (see `docs/SECURITY-REVIEW.md`, SR-8). Default `true`.
    pub office: bool,
}

impl Default for PreviewConfig {
    fn default() -> Self {
        Self { office: true }
    }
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

    /// Like [`AppConfig::load`], plus the keys of the file zuki does not
    /// know (see [`AppConfig::unknown_keys`]).
    pub fn load_checked(paths: &ConfigPaths) -> Result<(Self, Vec<String>), AppConfigError> {
        match fs::read_to_string(paths.config_file()) {
            Ok(text) => Ok((Self::parse(&text)?, Self::unknown_keys(&text))),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                Ok((Self::default(), Vec::new()))
            }
            Err(error) => Err(error.into()),
        }
    }

    /// Dotted names of the keys in `text` that zuki does not use
    /// (`previw`, `preview.ofice`). Empty for unparseable text — the
    /// parse error is reported on its own.
    pub fn unknown_keys(text: &str) -> Vec<String> {
        let Ok(table) = toml::from_str::<toml::Table>(text) else {
            return Vec::new();
        };
        let mut unknown = Vec::new();
        for (key, value) in &table {
            match key.as_str() {
                "language" => {}
                "preview" => {
                    if let Some(section) = value.as_table() {
                        for inner in section.keys() {
                            if inner != "office" {
                                unknown.push(format!("preview.{inner}"));
                            }
                        }
                    }
                }
                _ => unknown.push(key.clone()),
            }
        }
        unknown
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
    fn preview_office_switch() {
        // Default: on (also with an empty [preview] section).
        assert!(AppConfig::default().preview.office);
        assert!(AppConfig::parse("[preview]\n").unwrap().preview.office);
        let off = AppConfig::parse("language = \"de\"\n[preview]\noffice = false\n").unwrap();
        assert!(!off.preview.office);
        assert_eq!(off.language.as_deref(), Some("de"));
        assert!(matches!(
            AppConfig::parse("[preview]\noffice = \"no\"\n").unwrap_err(),
            AppConfigError::Toml(_)
        ));
    }

    #[test]
    fn unknown_keys_are_reported() {
        assert!(
            AppConfig::unknown_keys("language = \"de\"\n[preview]\noffice = false\n").is_empty()
        );
        assert_eq!(
            AppConfig::unknown_keys("[previw]\noffice = false\n"),
            ["previw"]
        );
        assert_eq!(
            AppConfig::unknown_keys("languag = \"de\"\n[preview]\nofice = false\n"),
            ["languag", "preview.ofice"]
        );
        // Unparseable text: the parse error is the report.
        assert!(AppConfig::unknown_keys("language = ").is_empty());
    }

    #[test]
    fn missing_file_is_not_an_error() {
        let paths = ConfigPaths::from_env(Some("/nonexistent/zuki-config-test"), None::<&str>);
        assert_eq!(AppConfig::load(&paths).unwrap(), AppConfig::default());
    }

    #[test]
    fn loads_from_the_config_dir() {
        let base = std::env::temp_dir().join(format!("zuki-config-app-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("zuki")).unwrap();
        fs::write(base.join("zuki/config.toml"), "language = \"de\"\n").unwrap();

        let paths = ConfigPaths::from_env(Some(&base), None::<&str>);
        assert_eq!(
            AppConfig::load(&paths).unwrap().language.as_deref(),
            Some("de")
        );
        let _ = fs::remove_dir_all(&base);
    }
}
