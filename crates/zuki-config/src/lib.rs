//! Configuration, keymap notation and merge rules following Yazi.

pub mod action;
pub mod app;
pub mod config;
pub mod key;
pub mod paths;

pub use action::{Action, ActionParseError};
pub use app::{AppConfig, AppConfigError, PreviewConfig};
pub use config::{
    Binding, BindingSource, Context, Continuation, Diagnostic, Keymap, KeymapConfig, KeymapError,
    Level, Resolution, TargetOs,
};
pub use key::{
    Key, KeyEvent, KeyParseError, Modifiers, format_chord, from_keyval, parse_key, to_keyval,
};
pub use paths::ConfigPaths;
