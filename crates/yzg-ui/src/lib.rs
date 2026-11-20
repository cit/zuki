//! GTK4/libadwaita frontend for Yazi GTK.

pub mod window;

mod bottom_menu;
mod icons;
mod inline_prompt;
mod tasks_overlay;

use std::path::PathBuf;

use libadwaita as adw;
use yzg_config::KeymapConfig;
use yzg_core::AppState;

/// Options for building the main window.
pub struct UiOptions {
    pub state: AppState,
    pub keymap: KeymapConfig,
    pub home: Option<PathBuf>,
    /// Keys that are sent automatically after the initial load.
    pub smoke_keys: Vec<yzg_config::KeyEvent>,
    /// Terminates the application after `n` milliseconds (UI smoke test).
    pub smoke_ms: Option<u64>,
}

/// Builds the main window and starts the initial listing.
pub fn build(app: &adw::Application, options: UiOptions) -> adw::ApplicationWindow {
    window::build(app, options)
}
