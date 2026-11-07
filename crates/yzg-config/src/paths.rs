//! XDG-Pfade für `yazi-gtk` und den Import aus `yazi`.

use std::env;
use std::path::{Path, PathBuf};

/// Aufgelöste Konfigurationspfade.
///
/// `config_dir` ist `$XDG_CONFIG_HOME/yazi-gtk` (Fallback
/// `~/.config/yazi-gtk`). `yazi_dir` ist der optional importierte
/// Yazi-Konfigurationsordner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigPaths {
    pub config_dir: PathBuf,
    pub yazi_dir: PathBuf,
}

impl ConfigPaths {
    /// Ermittelt die Pfade aus der Umgebung.
    pub fn discover() -> Self {
        Self::from_env(env::var_os("XDG_CONFIG_HOME"), env::var_os("HOME"))
    }

    /// Testbare Variante ohne direkten Umgebungszugriff.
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

    /// Eigene Keymap-Datei (`keymap.toml`).
    pub fn keymap_file(&self) -> PathBuf {
        self.config_dir.join("keymap.toml")
    }

    /// Zu importierende Yazi-Keymap, falls vorhanden.
    pub fn yazi_keymap_file(&self) -> PathBuf {
        self.yazi_dir.join("keymap.toml")
    }

    /// `true`, wenn `path` innerhalb des Konfigurationsordners liegt.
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
