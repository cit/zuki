//! XDG paths for `yazi-gtk` and the import from `yazi`.

use std::env;
use std::path::{Path, PathBuf};

/// Resolved configuration paths.
///
/// `config_dir` is `$XDG_CONFIG_HOME/yazi-gtk` (fallback
/// `~/.config/yazi-gtk`). `yazi_dir` is the optionally imported
/// Yazi configuration folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigPaths {
    pub config_dir: PathBuf,
    pub yazi_dir: PathBuf,
}

impl ConfigPaths {
    /// Determines the paths from the environment.
    pub fn discover() -> Self {
        Self::from_env(env::var_os("XDG_CONFIG_HOME"), env::var_os("HOME"))
    }

    /// Testable variant without direct environment access.
    pub fn from_env(
        xdg_config_home: Option<impl AsRef<std::ffi::OsStr>>,
        home: Option<impl AsRef<std::ffi::OsStr>>,
    ) -> Self {
        let base = xdg_config_home
            .map(|value| PathBuf::from(value.as_ref()))
            .filter(|path| path.is_absolute())
            .or_else(|| home.map(|home| PathBuf::from(home.as_ref()).join(".config")))
            .unwrap_or_else(|| PathBuf::from(".config"));

        Self {
            config_dir: base.join("yazi-gtk"),
            yazi_dir: base.join("yazi"),
        }
    }

    /// Application settings (`config.toml`).
    pub fn config_file(&self) -> PathBuf {
        self.config_dir.join("config.toml")
    }

    /// Own keymap file (`keymap.toml`).
    pub fn keymap_file(&self) -> PathBuf {
        self.config_dir.join("keymap.toml")
    }

    /// Yazi keymap to import, if present.
    pub fn yazi_keymap_file(&self) -> PathBuf {
        self.yazi_dir.join("keymap.toml")
    }

    /// `true` if `path` is inside the configuration folder.
    pub fn contains(&self, path: &Path) -> bool {
        path.starts_with(&self.config_dir)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uses_xdg_config_home_when_absolute() {
        let paths = ConfigPaths::from_env(Some("/tmp/xdg"), Some("/home/user"));
        assert_eq!(paths.config_dir, PathBuf::from("/tmp/xdg/yazi-gtk"));
        assert_eq!(paths.yazi_dir, PathBuf::from("/tmp/xdg/yazi"));
        assert_eq!(
            paths.keymap_file(),
            PathBuf::from("/tmp/xdg/yazi-gtk/keymap.toml")
        );
        assert_eq!(
            paths.config_file(),
            PathBuf::from("/tmp/xdg/yazi-gtk/config.toml")
        );
    }

    #[test]
    fn falls_back_to_home_config() {
        let paths = ConfigPaths::from_env(None::<&str>, Some("/home/user"));
        assert_eq!(
            paths.config_dir,
            PathBuf::from("/home/user/.config/yazi-gtk")
        );
    }

    #[test]
    fn ignores_relative_xdg_config_home() {
        let paths = ConfigPaths::from_env(Some("relative"), Some("/home/user"));
        assert_eq!(
            paths.config_dir,
            PathBuf::from("/home/user/.config/yazi-gtk")
        );
    }
}
