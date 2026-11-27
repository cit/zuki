//! Loading, merging and resolving Yazi keymaps.

use crate::action::{Action, ActionParseError};
use crate::key::{KeyEvent, KeyParseError, format_chord, parse_key};
use crate::paths::ConfigPaths;
use serde::Deserialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::path::Path;

/// Unmodified default keymap from Yazi v26.9.1 (MIT).
pub const DEFAULT_KEYMAP: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../data/keymap-default.toml"
));

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Context {
    Mgr,
    Tasks,
    Spot,
    Pick,
    Input,
    Confirm,
    Cmp,
    Help,
}

impl Context {
    pub const ALL: [Context; 8] = [
        Context::Mgr,
        Context::Tasks,
        Context::Spot,
        Context::Pick,
        Context::Input,
        Context::Confirm,
        Context::Cmp,
        Context::Help,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Context::Mgr => "mgr",
            Context::Tasks => "tasks",
            Context::Spot => "spot",
            Context::Pick => "pick",
            Context::Input => "input",
            Context::Confirm => "confirm",
            Context::Cmp => "cmp",
            Context::Help => "help",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.to_ascii_lowercase().as_str() {
            "mgr" => Some(Context::Mgr),
            "tasks" => Some(Context::Tasks),
            "spot" => Some(Context::Spot),
            "pick" => Some(Context::Pick),
            "input" => Some(Context::Input),
            "confirm" => Some(Context::Confirm),
            "cmp" => Some(Context::Cmp),
            "help" => Some(Context::Help),
            _ => None,
        }
    }
}

impl fmt::Display for Context {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetOs {
    All,
    Linux,
    Macos,
    Windows,
    Android,
    Unix,
}

impl TargetOs {
    pub fn parse(value: &str) -> Option<Self> {
        match value.to_ascii_lowercase().as_str() {
            "all" => Some(TargetOs::All),
            "linux" => Some(TargetOs::Linux),
            "macos" => Some(TargetOs::Macos),
            "windows" => Some(TargetOs::Windows),
            "android" => Some(TargetOs::Android),
            "unix" => Some(TargetOs::Unix),
            _ => None,
        }
    }

    pub fn current() -> Self {
        if cfg!(target_os = "linux") {
            TargetOs::Linux
        } else if cfg!(target_os = "macos") {
            TargetOs::Macos
        } else if cfg!(target_os = "windows") {
            TargetOs::Windows
        } else if cfg!(target_os = "android") {
            TargetOs::Android
        } else {
            TargetOs::Unix
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            TargetOs::All => "all",
            TargetOs::Linux => "linux",
            TargetOs::Macos => "macos",
            TargetOs::Windows => "windows",
            TargetOs::Android => "android",
            TargetOs::Unix => "unix",
        }
    }
}

impl fmt::Display for TargetOs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

fn target_matches(filter: TargetOs, actual: TargetOs) -> bool {
    match filter {
        TargetOs::All => true,
        TargetOs::Unix => actual != TargetOs::Windows,
        other => other == actual,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BindingSource {
    Preset,
    Prepend,
    Append,
    Replace,
}

impl fmt::Display for BindingSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            BindingSource::Preset => "preset",
            BindingSource::Prepend => "prepend",
            BindingSource::Append => "append",
            BindingSource::Replace => "replace",
        })
    }
}

#[derive(Debug, Clone)]
pub struct Binding {
    pub chord: Vec<KeyEvent>,
    pub actions: Vec<Action>,
    pub desc: Option<String>,
    pub source: BindingSource,
}

impl Binding {
    pub fn chord_string(&self) -> String {
        format_chord(&self.chord)
    }

    pub fn action_string(&self) -> String {
        self.actions
            .iter()
            .map(Action::display)
            .collect::<Vec<_>>()
            .join("; ")
    }

    /// `noop` is used in Yazi to unbind a key and is not kept.
    pub fn is_noop(&self) -> bool {
        self.actions.len() == 1 && self.actions[0].name == "noop" && self.actions[0].args.is_empty()
    }
}

/// Yazi compares only the first two keys of a sequence when overwriting;
/// from that the dispatch slot is derived.
fn slot(binding: &Binding) -> Vec<KeyEvent> {
    binding.chord.iter().copied().take(2).collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Warning,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub level: Level,
    pub context: Option<Context>,
    pub message: String,
}

impl Diagnostic {
    pub fn warning(context: Option<Context>, message: impl Into<String>) -> Self {
        Self {
            level: Level::Warning,
            context,
            message: message.into(),
        }
    }

    pub fn error(context: Option<Context>, message: impl Into<String>) -> Self {
        Self {
            level: Level::Error,
            context,
            message: message.into(),
        }
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let level = match self.level {
            Level::Warning => "warning",
            Level::Error => "error",
        };
        match self.context {
            Some(context) => write!(f, "{level} [{context}]: {}", self.message),
            None => write!(f, "{level}: {}", self.message),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum KeymapError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("TOML parse error: {0}")]
    Toml(#[from] toml::de::Error),
    #[error("unknown context '{0}'")]
    UnknownContext(String),
    #[error("preset must use 'keymap', not prepend/append, in [{0}]")]
    PresetMerge(String),
    #[error("invalid binding in [{context}]: {message}")]
    InvalidBinding { context: String, message: String },
}

#[derive(Debug, thiserror::Error)]
pub enum BindingError {
    #[error("invalid target OS {0:?}")]
    Target(String),
    #[error("empty key sequence")]
    EmptyChord,
    #[error("empty action list")]
    EmptyActions,
    #[error("invalid key {value:?}: {source}")]
    Key {
        value: String,
        #[source]
        source: KeyParseError,
    },
    #[error("invalid action {value:?}: {source}")]
    Action {
        value: String,
        #[source]
        source: ActionParseError,
    },
}

#[derive(Debug, Deserialize)]
struct RawKeymap {
    #[serde(flatten)]
    contexts: BTreeMap<String, RawContext>,
}

#[derive(Debug, Default, Deserialize)]
struct RawContext {
    keymap: Option<Vec<RawBinding>>,
    prepend_keymap: Option<Vec<RawBinding>>,
    append_keymap: Option<Vec<RawBinding>>,
}

#[derive(Debug, Deserialize)]
struct RawBinding {
    on: OneOrMany,
    run: OneOrMany,
    desc: Option<String>,
    #[serde(rename = "for", default)]
    target: Option<OneOrMany>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum OneOrMany {
    One(String),
    Many(Vec<String>),
}

impl OneOrMany {
    fn into_vec(self) -> Vec<String> {
        match self {
            OneOrMany::One(value) => vec![value],
            OneOrMany::Many(values) => values,
        }
    }
}

fn parse_binding(
    raw: RawBinding,
    source: BindingSource,
    target: TargetOs,
) -> Result<Option<Binding>, BindingError> {
    let RawBinding {
        on,
        run,
        desc,
        target: os_filter,
    } = raw;

    if let Some(filter) = os_filter {
        let mut has_filter = false;
        let mut matches = false;
        for value in filter.into_vec() {
            let os = TargetOs::parse(&value).ok_or_else(|| BindingError::Target(value.clone()))?;
            has_filter = true;
            if target_matches(os, target) {
                matches = true;
            }
        }
        if has_filter && !matches {
            return Ok(None);
        }
    }

    let chord_values = on.into_vec();
    if chord_values.is_empty() {
        return Err(BindingError::EmptyChord);
    }
    let mut chord = Vec::with_capacity(chord_values.len());
    for value in chord_values {
        let key = parse_key(&value).map_err(|source| BindingError::Key {
            value: value.clone(),
            source,
        })?;
        chord.push(key);
    }

    let action_values = run.into_vec();
    if action_values.is_empty() {
        return Err(BindingError::EmptyActions);
    }
    let mut actions = Vec::with_capacity(action_values.len());
    for value in action_values {
        let action = Action::parse(&value).map_err(|source| BindingError::Action {
            value: value.clone(),
            source,
        })?;
        actions.push(action);
    }

    Ok(Some(Binding {
        chord,
        actions,
        desc,
        source,
    }))
}

fn parse_preset_bindings(
    raws: Vec<RawBinding>,
    context: Context,
    target: TargetOs,
) -> Result<Vec<Binding>, KeymapError> {
    let mut bindings = Vec::with_capacity(raws.len());
    for raw in raws {
        if let Some(binding) =
            parse_binding(raw, BindingSource::Preset, target).map_err(|error| {
                KeymapError::InvalidBinding {
                    context: context.as_str().to_string(),
                    message: error.to_string(),
                }
            })?
        {
            bindings.push(binding);
        }
    }
    Ok(bindings)
}

fn parse_user_bindings(
    raws: Vec<RawBinding>,
    source: BindingSource,
    target: TargetOs,
    context: Context,
    diagnostics: &mut Vec<Diagnostic>,
) -> Vec<Binding> {
    let mut bindings = Vec::with_capacity(raws.len());
    for raw in raws {
        match parse_binding(raw, source, target) {
            Ok(Some(binding)) => bindings.push(binding),
            Ok(None) => {}
            Err(error) => diagnostics.push(Diagnostic::warning(
                Some(context),
                format!("skipped binding: {error}"),
            )),
        }
    }
    bindings
}

#[derive(Debug, Clone, Default)]
pub struct Keymap {
    pub bindings: BTreeMap<Context, Vec<Binding>>,
}

impl Keymap {
    /// Loads the embedded Yazi default keymap.
    pub fn load_default(target: TargetOs) -> Result<Self, KeymapError> {
        Self::load_preset_str(DEFAULT_KEYMAP, target)
    }

    pub fn load_preset_str(text: &str, target: TargetOs) -> Result<Self, KeymapError> {
        let raw: RawKeymap = toml::from_str(text)?;
        let mut bindings = BTreeMap::new();

        for (name, raw_context) in raw.contexts {
            let context = Context::parse(&name).ok_or(KeymapError::UnknownContext(name))?;
            if raw_context.prepend_keymap.is_some() || raw_context.append_keymap.is_some() {
                return Err(KeymapError::PresetMerge(context.as_str().to_string()));
            }
            let list = raw_context.keymap.unwrap_or_default();
            let mut parsed = parse_preset_bindings(list, context, target)?;
            parsed.retain(|binding| !binding.is_noop());
            bindings.insert(context, parsed);
        }

        Ok(Self { bindings })
    }

    pub fn load_preset_file(path: impl AsRef<Path>, target: TargetOs) -> Result<Self, KeymapError> {
        let text = std::fs::read_to_string(path)?;
        Self::load_preset_str(&text, target)
    }

    pub fn apply_user_str(
        &mut self,
        text: &str,
        target: TargetOs,
    ) -> Result<Vec<Diagnostic>, KeymapError> {
        let raw: RawKeymap = toml::from_str(text)?;
        let mut diagnostics = Vec::new();

        for (name, raw_context) in raw.contexts {
            let Some(context) = Context::parse(&name) else {
                diagnostics.push(Diagnostic::warning(
                    None,
                    format!("unknown context [{name}] ignored"),
                ));
                continue;
            };

            // Yazi merge: keymap replaces the base, if present. Afterwards
            // prepend/append are laid around the base. A slot is occupied
            // when a binding with the same first two keys exists.
            // noop marks a slot, but is itself not taken over.
            let base = match raw_context.keymap {
                Some(list) => parse_user_bindings(
                    list,
                    BindingSource::Replace,
                    target,
                    context,
                    &mut diagnostics,
                ),
                None => self.bindings.remove(&context).unwrap_or_default(),
            };
            let prepend = parse_user_bindings(
                raw_context.prepend_keymap.unwrap_or_default(),
                BindingSource::Prepend,
                target,
                context,
                &mut diagnostics,
            );
            let append = parse_user_bindings(
                raw_context.append_keymap.unwrap_or_default(),
                BindingSource::Append,
                target,
                context,
                &mut diagnostics,
            );

            let prepend_slots: HashSet<_> = prepend.iter().map(slot).collect();
            let base_slots: HashSet<_> = base.iter().map(slot).collect();

            let mut merged = prepend
                .into_iter()
                .filter(|binding| !binding.is_noop())
                .collect::<Vec<_>>();
            merged.extend(
                base.into_iter().filter(|binding| {
                    !binding.is_noop() && !prepend_slots.contains(&slot(binding))
                }),
            );
            merged.extend(
                append
                    .into_iter()
                    .filter(|binding| !binding.is_noop() && !base_slots.contains(&slot(binding))),
            );

            self.bindings.insert(context, merged);
        }

        diagnostics.extend(self.duplicates());
        Ok(diagnostics)
    }

    pub fn apply_user_file(
        &mut self,
        path: impl AsRef<Path>,
        target: TargetOs,
    ) -> Result<Vec<Diagnostic>, KeymapError> {
        let text = std::fs::read_to_string(path)?;
        self.apply_user_str(&text, target)
    }

    pub fn context_bindings(&self, context: Context) -> &[Binding] {
        self.bindings
            .get(&context)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub fn total_bindings(&self) -> usize {
        self.bindings.values().map(Vec::len).sum()
    }

    pub fn total_sequences(&self) -> usize {
        self.bindings
            .values()
            .flatten()
            .filter(|binding| binding.chord.len() > 1)
            .count()
    }

    pub fn action_counts(&self) -> BTreeMap<String, usize> {
        let mut counts = BTreeMap::new();
        for binding in self.bindings.values().flatten() {
            for action in &binding.actions {
                *counts.entry(action.name.clone()).or_insert(0) += 1;
            }
        }
        counts
    }

    pub fn duplicates(&self) -> Vec<Diagnostic> {
        let mut diagnostics = Vec::new();
        for (context, bindings) in &self.bindings {
            let mut seen: HashMap<String, &Binding> = HashMap::new();
            for binding in bindings {
                let chord = binding.chord_string();
                if let Some(previous) = seen.get(&chord) {
                    diagnostics.push(Diagnostic::warning(
                        Some(*context),
                        format!(
                            "duplicate binding '{chord}': '{}' ({}) shadows '{}' ({})",
                            binding.action_string(),
                            binding.source,
                            previous.action_string(),
                            previous.source
                        ),
                    ));
                } else {
                    seen.insert(chord, binding);
                }
            }
        }
        diagnostics
    }

    /// Resolves a key sequence. For ambiguous prefixes the possible
    /// continuations are returned in binding order.
    pub fn resolve<'a>(&'a self, context: Context, prefix: &[KeyEvent]) -> Resolution<'a> {
        let mut resolution = Resolution::default();
        let mut seen = HashSet::new();

        for binding in self.context_bindings(context) {
            if binding.chord.len() < prefix.len() {
                continue;
            }
            if &binding.chord[..prefix.len()] != prefix {
                continue;
            }

            if binding.chord.len() == prefix.len() {
                if resolution.exact.is_none() {
                    resolution.exact = Some(binding);
                }
            } else {
                let next = binding.chord[prefix.len()];
                if seen.insert(next.to_string()) {
                    resolution.continuations.push(Continuation {
                        next,
                        binding,
                        remaining: binding.chord.len() - prefix.len(),
                    });
                }
            }
        }

        resolution
    }
}

#[derive(Debug)]
pub struct Continuation<'a> {
    pub next: KeyEvent,
    pub binding: &'a Binding,
    pub remaining: usize,
}

#[derive(Debug, Default)]
pub struct Resolution<'a> {
    pub exact: Option<&'a Binding>,
    pub continuations: Vec<Continuation<'a>>,
}

impl Resolution<'_> {
    pub fn is_empty(&self) -> bool {
        self.exact.is_none() && self.continuations.is_empty()
    }
}

/// Loaded keymap including diagnostics from the optional Yazi import.
#[derive(Debug, Clone)]
pub struct KeymapConfig {
    pub keymap: Keymap,
    pub diagnostics: Vec<Diagnostic>,
    pub imported_from: Option<std::path::PathBuf>,
}

impl KeymapConfig {
    /// Loads the default, optionally the Yazi import and the own keymap.
    ///
    /// Order: `~/.config/yazi-gtk/keymap.toml` wins over the import
    /// from `~/.config/yazi/keymap.toml`, which wins over the default.
    pub fn load(paths: &ConfigPaths, target: TargetOs) -> Result<Self, KeymapError> {
        let mut keymap = Keymap::load_default(target)?;
        let mut diagnostics = Vec::new();

        let import = paths.yazi_keymap_file();
        let imported_from = if import.is_file() {
            match keymap.apply_user_file(&import, target) {
                Ok(import_diags) => {
                    diagnostics.extend(import_diags);
                    Some(import)
                }
                // The import is best-effort: a broken yazi keymap must
                // not discard the user's own keymap and the defaults —
                // skip it and report the problem.
                Err(error) => {
                    diagnostics.push(Diagnostic::error(
                        None,
                        format!("yazi keymap import failed: {error}; import skipped"),
                    ));
                    None
                }
            }
        } else {
            None
        };

        let user = paths.keymap_file();
        if user.is_file() {
            diagnostics.extend(keymap.apply_user_file(&user, target)?);
        }

        Ok(Self {
            keymap,
            diagnostics,
            imported_from,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Isolated config tree under the system temp dir (unique per test
    /// and per process, since tests run in parallel).
    fn test_paths(tag: &str) -> (std::path::PathBuf, ConfigPaths) {
        let base =
            std::env::temp_dir().join(format!("yzg-keymap-test-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("yazi-gtk")).expect("create config dir");
        std::fs::create_dir_all(base.join("yazi")).expect("create yazi dir");
        let paths = ConfigPaths {
            config_dir: base.join("yazi-gtk"),
            yazi_dir: base.join("yazi"),
        };
        (base, paths)
    }

    #[test]
    fn broken_yazi_import_is_skipped_with_error() {
        let (base, paths) = test_paths("import");
        // Broken import: TOML parse error.
        std::fs::write(base.join("yazi/keymap.toml"), "[manager\nkeymap = [\n").unwrap();
        // The own keymap is valid and must survive.
        std::fs::write(
            base.join("yazi-gtk/keymap.toml"),
            "[mgr]\nappend_keymap = [\n    { on = \"<F5>\", run = \"escape\" },\n]\n",
        )
        .unwrap();

        let config = KeymapConfig::load(&paths, TargetOs::Linux)
            .expect("a broken yazi import must not fail the whole load");
        assert!(config.imported_from.is_none());
        assert!(config
            .diagnostics
            .iter()
            .any(|d| d.level == Level::Error && d.message.contains("yazi keymap import failed")));
        // The own binding is present.
        let chord = [crate::parse_key("<F5>").expect("valid key")];
        assert!(
            config
                .keymap
                .context_bindings(Context::Mgr)
                .iter()
                .any(|b| b.chord == chord)
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn broken_own_keymap_still_fails() {
        let (base, paths) = test_paths("own");
        std::fs::write(base.join("yazi-gtk/keymap.toml"), "[manager\nkeymap = [\n").unwrap();
        assert!(KeymapConfig::load(&paths, TargetOs::Linux).is_err());
        let _ = std::fs::remove_dir_all(&base);
    }
}
