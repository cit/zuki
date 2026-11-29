use zuki_config::action::Action;
use zuki_config::key::{from_keyval, to_keyval};
use zuki_config::{
    Binding, BindingSource, Context, Keymap, Modifiers, TargetOs, format_chord, parse_key,
};

const PRESET: &str = include_str!("../../../data/keymap-default.toml");

fn preset() -> Keymap {
    Keymap::load_preset_str(PRESET, TargetOs::Linux).expect("preset must load")
}

fn key(value: &str) -> zuki_config::KeyEvent {
    parse_key(value).expect("valid key notation")
}

#[test]
fn notation_basics() {
    assert_eq!(key("g").to_string(), "g");
    assert_eq!(key("<C-a>").to_string(), "<C-a>");
    assert_eq!(key("<C-A>").to_string(), "<C-A>");
    assert_eq!(key("<S-a>").to_string(), "A");
    assert_eq!(key("<S-a>"), key("A"));
    assert_eq!(key("<C-S-a>"), key("<C-A>"));
    assert_eq!(key("<S-Tab>").to_string(), "<S-Tab>");
    assert_eq!(key("<C-[>").to_string(), "<C-[>");
    assert_eq!(key("<C-->").to_string(), "<C-->");
    assert_eq!(key("<Space>").to_string(), "<Space>");
    assert_eq!(key("<F12>").to_string(), "<F12>");
    assert_eq!(key("<D-x>").to_string(), "<D-x>");
    assert_eq!(key("<lt>").to_string(), "<lt>");
    assert_eq!(key("ä").to_string(), "ä");
}

#[test]
fn notation_errors() {
    assert!(parse_key("").is_err());
    assert!(parse_key("ab").is_err());
    assert!(parse_key("<Foo>").is_err());
    assert!(parse_key("<C->").is_err());
    assert!(parse_key("<").is_err());
}

#[test]
fn actions_are_tokenized_with_quotes() {
    let action = Action::parse("search --via=rg --args='--glob=*.rs *.md'").unwrap();
    assert_eq!(action.name, "search");
    assert_eq!(action.args, ["--via=rg", "--args=--glob=*.rs *.md"]);
    assert_eq!(
        action.display(),
        "search --via=rg \"--args=--glob=*.rs *.md\""
    );

    let empty = Action::parse("open \"\"").unwrap();
    assert_eq!(empty.args, [""]);
    assert_eq!(empty.display(), "open \"\"");

    assert!(Action::parse("open 'x").is_err());
    assert!(Action::parse("open \\").is_err());
    assert!(Action::parse("   ").is_err());
}

#[test]
fn preset_contains_all_contexts_and_bindings() {
    let map = preset();
    assert_eq!(map.bindings.len(), 8);
    assert_eq!(map.total_bindings(), 263);
    assert_eq!(map.total_sequences(), 38);
    assert_eq!(map.action_counts().len(), 65);
    assert!(map.duplicates().is_empty(), "{:?}", map.duplicates());

    let expected = [
        (Context::Mgr, 125),
        (Context::Tasks, 12),
        (Context::Spot, 15),
        (Context::Pick, 10),
        (Context::Input, 68),
        (Context::Confirm, 12),
        (Context::Cmp, 11),
        (Context::Help, 10),
    ];
    for (context, count) in expected {
        assert_eq!(
            map.context_bindings(context).len(),
            count,
            "context {context}"
        );
    }
}

#[test]
fn every_preset_key_roundtrips_through_gdk_keyval() {
    let map = preset();
    let mut checked = 0;
    for context in Context::ALL {
        for binding in map.context_bindings(context) {
            for &event in &binding.chord {
                let keyval = to_keyval(event);
                let roundtrip = from_keyval(keyval, event.mods)
                    .unwrap_or_else(|| panic!("keyval {keyval:#x} for {event} is unmapped"));
                assert_eq!(
                    roundtrip, event,
                    "roundtrip failed for {event}: keyval {keyval:#x} -> {roundtrip}"
                );
                checked += 1;
            }
        }
    }
    assert!(checked >= 254, "expected at least 254 keys, got {checked}");
}

#[test]
fn gdk_keyval_edge_cases() {
    // Shift+Tab arrives on X11/Wayland as ISO_Left_Tab.
    assert_eq!(
        from_keyval(
            zuki_config::key::gdk_keyval::ISO_LEFT_TAB,
            Modifiers::empty()
        ),
        Some(key("<S-Tab>"))
    );
    // Unicode above Latin-1 uses the 0x01000000 prefix.
    assert_eq!(from_keyval(0x0100_20ac, Modifiers::empty()), Some(key("€")));
    assert_eq!(to_keyval(key("€")), 0x0100_20ac);
    // Unknown keyvals are discarded instead of guessing.
    assert_eq!(from_keyval(0x01ff_ffff, Modifiers::empty()), None);
}

#[test]
fn which_key_lists_continuations() {
    let map = preset();

    let resolution = map.resolve(Context::Mgr, &[key("g")]);
    assert!(resolution.exact.is_none());
    let next = resolution
        .continuations
        .iter()
        .map(|continuation| continuation.next.to_string())
        .collect::<Vec<_>>();
    // The order follows the preset file, not the alphabet.
    assert_eq!(next, ["g", "h", "c", "d", "t", "<Space>", "f", "n"]);
    assert_eq!(
        resolution.continuations[0].binding.desc.as_deref(),
        Some("Go to top")
    );

    let resolution = map.resolve(Context::Mgr, &[key("c")]);
    let next = resolution
        .continuations
        .iter()
        .map(|continuation| continuation.next.to_string())
        .collect::<Vec<_>>();
    assert_eq!(next, ["a", "x", "c", "C", "d", "D", "f", "n"]);
}

#[test]
fn resolves_full_sequences_and_multi_actions() {
    let map = preset();

    let resolution = map.resolve(Context::Mgr, &[key("g"), key("g")]);
    let binding = resolution.exact.expect("g g is bound");
    assert_eq!(binding.actions[0].name, "arrow");
    assert_eq!(binding.actions[0].args, ["top"]);

    let resolution = map.resolve(Context::Mgr, &[key("<Space>")]);
    let binding = resolution.exact.expect("<Space> is bound");
    assert_eq!(binding.actions.len(), 2);
    assert_eq!(binding.actions[0].name, "toggle");
    assert_eq!(binding.actions[1].name, "arrow");

    assert_eq!(format_chord(&[key("g"), key("g")]), "g g");
}

#[test]
fn touchpad_swipes_are_history_bindings() {
    // Two-finger swipes arrive as Alt+arrows (the compositor synthesizes
    // the key events); they must walk the directory history.
    let map = preset();

    let resolution = map.resolve(Context::Mgr, &[key("<A-Left>")]);
    let binding = resolution.exact.expect("A-Left is bound");
    assert_eq!(binding.actions[0].name, "back");

    let resolution = map.resolve(Context::Mgr, &[key("<A-Right>")]);
    let binding = resolution.exact.expect("A-Right is bound");
    assert_eq!(binding.actions[0].name, "forward");

    // Plain arrow keys keep their leave/enter meaning.
    let resolution = map.resolve(Context::Mgr, &[key("<Left>")]);
    assert_eq!(
        resolution.exact.expect("Left is bound").actions[0].name,
        "leave"
    );
}

#[test]
fn prepend_and_append_merge_in_order() {
    let user = r#"
[mgr]
prepend_keymap = [
  { on = "b", run = "plugin custom", desc = "Custom B" },
]
append_keymap = [
  { on = "<F5>", run = "refresh", desc = "Refresh", for = "linux" },
]
"#;

    let mut map = preset();
    let diagnostics = map.apply_user_str(user, TargetOs::Linux).unwrap();
    assert!(diagnostics.is_empty(), "{diagnostics:?}");

    let bindings = map.context_bindings(Context::Mgr);
    assert_eq!(bindings.len(), 127); // 125 Default + 2 User
    assert_eq!(bindings[0].source, BindingSource::Prepend);
    assert_eq!(bindings.last().unwrap().source, BindingSource::Append);

    let resolution = map.resolve(Context::Mgr, &[key("b")]);
    assert_eq!(
        resolution.exact.unwrap().actions[0].name,
        "plugin",
        "prepend must win over the preset"
    );

    let mut macos = preset();
    macos.apply_user_str(user, TargetOs::Macos).unwrap();
    assert_eq!(
        macos.context_bindings(Context::Mgr).len(),
        126,
        "for = linux must be skipped on macOS (125 Defaults + 1 macOS-User-Key)"
    );
}

#[test]
fn target_filters_support_arrays_and_unix() {
    let user = r#"
[mgr]
append_keymap = [
  { on = "<F6>", run = "quit", for = ["macos", "windows"] },
  { on = "<F7>", run = "quit", for = "unix" },
  { on = "<F8>", run = "quit", for = "android" },
  { on = "<F9>", run = "quit", for = "all" },
]
"#;

    let mut linux = preset();
    linux.apply_user_str(user, TargetOs::Linux).unwrap();
    let bindings = linux.context_bindings(Context::Mgr);
    assert_eq!(
        bindings.len(),
        127,
        "F6/F8 are skipped; F7 matches unix and F9 matches all (125 Defaults + 2 User)"
    );
    assert_eq!(bindings.last().unwrap().chord_string(), "<F9>");
}

#[test]
fn replace_context_keeps_other_contexts() {
    let user = r#"
[mgr]
keymap = [{ on = "x", run = "quit" }]
"#;

    let mut map = preset();
    let diagnostics = map.apply_user_str(user, TargetOs::Linux).unwrap();
    assert!(diagnostics.is_empty());
    assert_eq!(map.context_bindings(Context::Mgr).len(), 1);
    assert_eq!(map.total_bindings(), 139);
    assert_eq!(map.context_bindings(Context::Tasks).len(), 12);
}

#[test]
fn replace_context_combines_with_prepend_and_append() {
    let user = r#"
[mgr]
keymap = [{ on = "x", run = "quit" }]
prepend_keymap = [{ on = "y", run = "escape" }]
append_keymap = [
  { on = "z", run = "quit" },
  { on = "x", run = "close" },
]
"#;

    let mut map = preset();
    let diagnostics = map.apply_user_str(user, TargetOs::Linux).unwrap();
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let chords = map
        .context_bindings(Context::Mgr)
        .iter()
        .map(Binding::chord_string)
        .collect::<Vec<_>>();
    // y (prepend) + x (keymap) + z (append); the append-x collides with keymap.
    assert_eq!(chords, ["y", "x", "z"]);
    assert_eq!(map.context_bindings(Context::Mgr).len(), 3);
}

#[test]
fn prepend_overrides_preset_binding() {
    let user = r#"
[mgr]
prepend_keymap = [{ on = "j", run = "plugin custom", desc = "Override" }]
"#;

    let mut map = preset();
    let diagnostics = map.apply_user_str(user, TargetOs::Linux).unwrap();
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    // The preset slot 'j' is replaced, not duplicated.
    assert_eq!(map.context_bindings(Context::Mgr).len(), 125);

    let resolution = map.resolve(Context::Mgr, &[key("j")]);
    assert_eq!(resolution.exact.unwrap().actions[0].name, "plugin");
}

#[test]
fn append_cannot_override_preset_binding() {
    let user = r#"
[mgr]
append_keymap = [{ on = "j", run = "plugin custom" }]
"#;

    let mut map = preset();
    let diagnostics = map.apply_user_str(user, TargetOs::Linux).unwrap();
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    assert_eq!(map.context_bindings(Context::Mgr).len(), 125);

    let resolution = map.resolve(Context::Mgr, &[key("j")]);
    assert_eq!(resolution.exact.unwrap().actions[0].name, "arrow");
}

#[test]
fn noop_unbinds_a_preset_binding() {
    let user = r#"
[mgr]
prepend_keymap = [{ on = "j", run = "noop" }]
"#;

    let mut map = preset();
    let diagnostics = map.apply_user_str(user, TargetOs::Linux).unwrap();
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    assert_eq!(map.context_bindings(Context::Mgr).len(), 124);
    assert!(map.resolve(Context::Mgr, &[key("j")]).is_empty());
    assert!(
        !map.action_counts().contains_key("noop"),
        "noop must not survive as an action"
    );
}

#[test]
fn invalid_user_binding_is_skipped_with_warning() {
    let user = r#"
[mgr]
prepend_keymap = [{ on = "<Foo>", run = "quit" }]
"#;

    let mut map = preset();
    let diagnostics = map.apply_user_str(user, TargetOs::Linux).unwrap();
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.message.contains("skipped binding")),
        "{diagnostics:?}"
    );
    assert_eq!(map.context_bindings(Context::Mgr).len(), 125);
}

#[test]
fn unknown_context_is_ignored_with_warning() {
    let user = r#"
[bogus]
keymap = [{ on = "x", run = "quit" }]
"#;

    let mut map = preset();
    let diagnostics = map.apply_user_str(user, TargetOs::Linux).unwrap();
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.message.contains("unknown context")),
        "{diagnostics:?}"
    );
    assert_eq!(map.total_bindings(), 263);
}
