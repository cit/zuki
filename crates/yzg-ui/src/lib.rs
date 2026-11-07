//! GTK4-/libadwaita-Oberfläche für Yazi GTK.

pub mod window;

mod bottom_menu;
mod inline_prompt;
mod tasks_overlay;

use std::path::PathBuf;

use libadwaita as adw;
use yzg_config::KeymapConfig;
use yzg_core::AppState;

/// Optionen für den Aufbau des Hauptfensters.
pub struct UiOptions {
    pub state: AppState,
    pub keymap: KeymapConfig,
    pub home: Option<PathBuf>,
    /// Tasten, die nach dem initialen Laden automatisch gesendet werden.
    pub smoke_keys: Vec<yzg_config::KeyEvent>,
    /// Beendet die Anwendung nach `n` Millisekunden (UI-Smoke-Test).
    pub smoke_ms: Option<u64>,
}

/// Baut das Hauptfenster und startet das initiale Listing.
pub fn build(app: &adw::Application, options: UiOptions) -> adw::ApplicationWindow {
    window::build(app, options)
}
