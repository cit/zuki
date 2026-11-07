//! Keymap-Parser-Spike: Yazi-Notation, Sequenzen, Merge und Which-Key.

pub mod action;
pub mod config;
pub mod key;

pub use action::{Action, ActionParseError};
pub use config::{
    Binding, BindingSource, Context, Continuation, Diagnostic, Keymap, KeymapError, Level,
    Resolution, TargetOs,
};
pub use key::{Key, KeyEvent, KeyParseError, Modifiers, format_chord, parse_key};
