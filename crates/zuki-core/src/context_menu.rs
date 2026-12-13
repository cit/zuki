//! Right-click context menu (pure part): which commands the menu
//! offers in which situation, and which core [`Action`] a command
//! dispatches. The UI only builds the popover from the sections and
//! routes an activated command back through [`command_action`] (or, for
//! the two prompt commands, opens the prompt itself).
//!
//! Selection semantics follow the GNOME/Nautilus convention: a right
//! click on an entry that is part of the current selection acts on the
//! whole selection; a right click on any other entry drops the
//! selection and acts on that entry alone ([`prepare_item_target`]).

use crate::action::{Action, CopyType, actions_from_binding};
use crate::archive::ArchiveKind;
use crate::state::{AppState, status_selected};

/// Where the menu was opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuTarget {
    /// On an entry (or via the keyboard on the cursor entry).
    Item,
    /// On the empty area of the listing.
    Background,
}

/// One menu command. `id()` is the stable string used as the GAction
/// target and in the smoke report; `label_key()` its i18n key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuCommand {
    Open,
    OpenWith,
    Extract,
    Copy,
    Cut,
    Paste,
    Rename,
    Compress,
    CopyPath,
    FileInfo,
    Trash,
    DeletePermanently,
    Restore,
    NewEntry,
    ToggleHidden,
    EmptyTrash,
}

const ALL: [MenuCommand; 16] = [
    MenuCommand::Open,
    MenuCommand::OpenWith,
    MenuCommand::Extract,
    MenuCommand::Copy,
    MenuCommand::Cut,
    MenuCommand::Paste,
    MenuCommand::Rename,
    MenuCommand::Compress,
    MenuCommand::CopyPath,
    MenuCommand::FileInfo,
    MenuCommand::Trash,
    MenuCommand::DeletePermanently,
    MenuCommand::Restore,
    MenuCommand::NewEntry,
    MenuCommand::ToggleHidden,
    MenuCommand::EmptyTrash,
];

impl MenuCommand {
    pub fn id(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::OpenWith => "open-with",
            Self::Extract => "extract",
            Self::Copy => "copy",
            Self::Cut => "cut",
            Self::Paste => "paste",
            Self::Rename => "rename",
            Self::Compress => "compress",
            Self::CopyPath => "copy-path",
            Self::FileInfo => "info",
            Self::Trash => "trash",
            Self::DeletePermanently => "delete",
            Self::Restore => "restore",
            Self::NewEntry => "new",
            Self::ToggleHidden => "hidden",
            Self::EmptyTrash => "empty-trash",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        ALL.into_iter().find(|command| command.id() == id)
    }

    /// i18n key of the menu label. `ToggleHidden` depends on the
    /// current state ("Show" vs. "Hide hidden files").
    pub fn label_key(self, show_hidden: bool) -> &'static str {
        match self {
            Self::Open => "y-ctx-open",
            Self::OpenWith => "y-ctx-open-with",
            Self::Extract => "y-ctx-extract",
            Self::Copy => "y-ctx-copy",
            Self::Cut => "y-ctx-cut",
            Self::Paste => "y-ctx-paste",
            Self::Rename => "y-ctx-rename",
            Self::Compress => "y-ctx-compress",
            Self::CopyPath => "y-ctx-copy-path",
            Self::FileInfo => "y-ctx-info",
            Self::Trash => "y-ctx-trash",
            Self::DeletePermanently => "y-ctx-delete",
            Self::Restore => "y-ctx-restore",
            Self::NewEntry => "y-ctx-new",
            Self::ToggleHidden if show_hidden => "y-ctx-hide-hidden",
            Self::ToggleHidden => "y-ctx-show-hidden",
            Self::EmptyTrash => "y-ctx-empty-trash",
        }
    }
}

/// Prepares the selection for an item menu opened on visible position
/// `view_pos`: inside the current selection (marks or visual range) the
/// selection is kept; otherwise marks and visual mode are dropped and
/// the cursor moves to the entry. Returns `false` when `view_pos` is not
/// a visible entry (then the caller shows the background menu).
pub fn prepare_item_target(state: &mut AppState, view_pos: usize) -> bool {
    let Some(entries_idx) = state.entry_index(view_pos) else {
        return false;
    };
    if state.selected.contains(&entries_idx) {
        state.cursor = view_pos;
        return true;
    }
    if state.visual_active() && state.selection().contains(&view_pos) {
        return true;
    }
    let had_selection = !state.selected.is_empty() || state.visual_active();
    state.selected.clear();
    state.visual_anchor = None;
    state.cursor = view_pos;
    if had_selection {
        // The status bar must not keep claiming "N selected".
        state.status = status_selected(state);
    }
    true
}

/// The menu sections for `target` (each inner vec is one visual group;
/// empty groups are omitted).
pub fn context_menu(state: &AppState, target: MenuTarget) -> Vec<Vec<MenuCommand>> {
    use MenuCommand::*;
    let can_paste = !state.yank.is_empty();
    let sections: Vec<Vec<MenuCommand>> = match target {
        MenuTarget::Background => {
            if state.trash {
                vec![vec![EmptyTrash], vec![ToggleHidden]]
            } else {
                let mut first = vec![NewEntry];
                if can_paste {
                    first.push(Paste);
                }
                vec![first, vec![ToggleHidden]]
            }
        }
        MenuTarget::Item => {
            let focused = state.focused_paths();
            if focused.is_empty() {
                return context_menu(state, MenuTarget::Background);
            }
            if state.trash {
                vec![
                    vec![Restore],
                    vec![CopyPath, FileInfo],
                    vec![DeletePermanently],
                ]
            } else {
                let single = focused.len() == 1;
                let current = state.current();
                let on_cursor =
                    single && current.is_some_and(|entry| Some(&entry.path) == focused.first());
                let mut open = Vec::new();
                if on_cursor {
                    open.push(Open);
                    let entry = current.expect("on_cursor implies a cursor entry");
                    if !entry.is_dir() {
                        open.push(OpenWith);
                        if ArchiveKind::detect(&entry.name).is_extractable() {
                            open.push(Extract);
                        }
                    }
                }
                let mut clipboard = vec![Copy, Cut];
                if can_paste {
                    clipboard.push(Paste);
                }
                let mut edit = Vec::new();
                if on_cursor {
                    edit.push(Rename);
                }
                edit.push(Compress);
                vec![
                    open,
                    clipboard,
                    edit,
                    vec![CopyPath, FileInfo],
                    vec![Trash, DeletePermanently],
                ]
            }
        }
    };
    sections.into_iter().filter(|s| !s.is_empty()).collect()
}

/// The core action a command dispatches. `None` for the two commands
/// whose prompt dialog lives in the UI (`Rename`, `NewEntry`).
pub fn command_action(state: &AppState, command: MenuCommand) -> Option<Action> {
    Some(match command {
        MenuCommand::Open => Action::Open,
        MenuCommand::OpenWith => Action::OpenInteractive,
        MenuCommand::Extract => Action::Extract,
        MenuCommand::Copy => Action::Yank,
        MenuCommand::Cut => Action::Cut,
        MenuCommand::Paste => Action::Paste { force: false },
        MenuCommand::Compress => Action::CompressPrompt,
        MenuCommand::CopyPath => Action::Copy { ty: CopyType::Path },
        MenuCommand::FileInfo => Action::FileInfo,
        MenuCommand::Trash => Action::RemoveRequest { permanently: false },
        MenuCommand::DeletePermanently => Action::RemoveRequest { permanently: true },
        MenuCommand::Restore => Action::Restore {
            paths: state.focused_paths(),
        },
        MenuCommand::ToggleHidden => Action::ToggleHidden,
        MenuCommand::EmptyTrash => Action::EmptyTrashRequest,
        MenuCommand::Rename | MenuCommand::NewEntry => return None,
    })
}

/// Whether `binding` (from the loaded keymap) runs `command` — used to
/// show the key next to the menu item, so user remaps are reflected.
/// Rename and "new" are UI prompts (no core action): matched by the
/// keymap action name. Every other command matches when the binding
/// maps to exactly the command's action.
pub fn binding_runs(
    state: &AppState,
    command: MenuCommand,
    binding: &zuki_config::Binding,
) -> bool {
    let first = binding.actions.first().map(|action| action.name.as_str());
    match command {
        MenuCommand::Rename => binding.actions.len() == 1 && first == Some("rename"),
        MenuCommand::NewEntry => binding.actions.len() == 1 && first == Some("create"),
        _ => {
            let Some(wanted) = command_action(state, command) else {
                return false;
            };
            actions_from_binding(binding, &state.cwd, None) == [wanted]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entry::{EntryKind, FileEntry};
    use crate::state::{CoreEvent, apply_event};
    use MenuCommand::*;
    use std::path::PathBuf;

    fn state_with(names: &[(&str, bool)]) -> AppState {
        let mut state = AppState::new(PathBuf::from("/work"));
        let entries = names
            .iter()
            .map(|(name, dir)| {
                FileEntry::bare(
                    (*name).into(),
                    PathBuf::from("/work").join(name),
                    if *dir {
                        EntryKind::Directory
                    } else {
                        EntryKind::File
                    },
                    1,
                    None,
                    None,
                )
            })
            .collect();
        apply_event(
            &mut state,
            CoreEvent::DirectoryLoaded {
                path: PathBuf::from("/work"),
                entries,
            },
        );
        state
    }

    fn flat(sections: Vec<Vec<MenuCommand>>) -> Vec<MenuCommand> {
        sections.into_iter().flatten().collect()
    }

    #[test]
    fn ids_round_trip() {
        for command in ALL {
            assert_eq!(MenuCommand::from_id(command.id()), Some(command));
        }
        assert_eq!(MenuCommand::from_id("nope"), None);
    }

    #[test]
    fn file_menu_offers_open_with_and_rename() {
        let state = state_with(&[("a.txt", false), ("b.txt", false)]);
        let menu = context_menu(&state, MenuTarget::Item);
        assert_eq!(
            menu,
            vec![
                vec![Open, OpenWith],
                vec![Copy, Cut],
                vec![Rename, Compress],
                vec![CopyPath, FileInfo],
                vec![Trash, DeletePermanently],
            ]
        );
    }

    #[test]
    fn directory_has_no_open_with_archive_has_extract() {
        let mut state = state_with(&[("dir", true), ("x.zip", false)]);
        let items = flat(context_menu(&state, MenuTarget::Item));
        assert!(items.contains(&Open) && !items.contains(&OpenWith));
        state.cursor = 1;
        let items = flat(context_menu(&state, MenuTarget::Item));
        assert!(items.contains(&Extract) && items.contains(&OpenWith));
    }

    #[test]
    fn multi_selection_drops_single_entry_commands() {
        let mut state = state_with(&[("a", false), ("b", false), ("c", false)]);
        state.selected.extend([0, 2]);
        let items = flat(context_menu(&state, MenuTarget::Item));
        for single in [Open, OpenWith, Rename] {
            assert!(!items.contains(&single), "{single:?}");
        }
        assert!(items.contains(&Copy) && items.contains(&Trash) && items.contains(&Compress));
    }

    #[test]
    fn paste_appears_only_with_a_yank() {
        let mut state = state_with(&[("a", false)]);
        assert!(!flat(context_menu(&state, MenuTarget::Item)).contains(&Paste));
        assert_eq!(
            context_menu(&state, MenuTarget::Background),
            vec![vec![NewEntry], vec![ToggleHidden]]
        );
        state.yank.push(PathBuf::from("/elsewhere/x"));
        assert!(flat(context_menu(&state, MenuTarget::Item)).contains(&Paste));
        assert_eq!(
            context_menu(&state, MenuTarget::Background),
            vec![vec![NewEntry, Paste], vec![ToggleHidden]]
        );
    }

    #[test]
    fn trash_view_menus() {
        let mut state = state_with(&[("old.txt", false)]);
        state.active_mut().trash = true;
        assert_eq!(
            context_menu(&state, MenuTarget::Item),
            vec![
                vec![Restore],
                vec![CopyPath, FileInfo],
                vec![DeletePermanently]
            ]
        );
        assert_eq!(
            context_menu(&state, MenuTarget::Background),
            vec![vec![EmptyTrash], vec![ToggleHidden]]
        );
        assert_eq!(
            command_action(&state, Restore),
            Some(Action::Restore {
                paths: vec![PathBuf::from("/work/old.txt")]
            })
        );
    }

    #[test]
    fn empty_listing_item_menu_falls_back_to_background() {
        let state = state_with(&[]);
        assert_eq!(
            context_menu(&state, MenuTarget::Item),
            context_menu(&state, MenuTarget::Background)
        );
    }

    #[test]
    fn right_click_outside_selection_retargets() {
        let mut state = state_with(&[("a", false), ("b", false), ("c", false)]);
        state.selected.extend([0, 1]);
        // Inside the marks: kept, cursor follows the click.
        assert!(prepare_item_target(&mut state, 1));
        assert_eq!(state.selected.len(), 2);
        assert_eq!(state.cursor, 1);
        // Outside: marks dropped, the clicked entry alone.
        assert!(prepare_item_target(&mut state, 2));
        assert!(state.selected.is_empty());
        assert_eq!(state.cursor, 2);
        assert_eq!(state.status.text(), "Selection cleared");
        assert_eq!(state.focused_paths(), vec![PathBuf::from("/work/c")]);
        // Visual range: kept inside, dropped outside.
        state.cursor = 0;
        state.visual_anchor = Some(0);
        state.cursor = 1;
        assert!(prepare_item_target(&mut state, 0));
        assert!(state.visual_active());
        assert!(prepare_item_target(&mut state, 2));
        assert!(!state.visual_active());
        // Not a visible entry.
        assert!(!prepare_item_target(&mut state, 9));
    }

    fn bound(on: &str, run: &str) -> zuki_config::Binding {
        zuki_config::Binding {
            chord: vec![zuki_config::parse_key(on).unwrap()],
            actions: vec![zuki_config::Action::parse(run).unwrap()],
            desc: None,
            source: zuki_config::BindingSource::Preset,
        }
    }

    #[test]
    fn menu_items_find_their_keymap_binding() {
        let state = state_with(&[("a", false)]);
        assert!(binding_runs(&state, Copy, &bound("y", "yank")));
        assert!(!binding_runs(&state, Copy, &bound("x", "yank --cut")));
        assert!(binding_runs(&state, Cut, &bound("x", "yank --cut")));
        assert!(binding_runs(&state, Paste, &bound("p", "paste")));
        assert!(!binding_runs(&state, Paste, &bound("P", "paste --force")));
        assert!(binding_runs(&state, Trash, &bound("d", "remove")));
        assert!(binding_runs(
            &state,
            DeletePermanently,
            &bound("D", "remove --permanently")
        ));
        assert!(binding_runs(&state, Open, &bound("o", "open")));
        assert!(binding_runs(
            &state,
            OpenWith,
            &bound("O", "open --interactive")
        ));
        assert!(binding_runs(
            &state,
            ToggleHidden,
            &bound(".", "hidden toggle")
        ));
        assert!(binding_runs(
            &state,
            Rename,
            &bound("r", "rename --cursor=before_ext")
        ));
        assert!(binding_runs(&state, NewEntry, &bound("a", "create")));
        assert!(!binding_runs(&state, Open, &bound("l", "enter")));
    }

    #[test]
    fn command_actions() {
        let state = state_with(&[("a", false)]);
        assert_eq!(command_action(&state, Open), Some(Action::Open));
        assert_eq!(command_action(&state, Cut), Some(Action::Cut));
        assert_eq!(
            command_action(&state, Trash),
            Some(Action::RemoveRequest { permanently: false })
        );
        assert_eq!(
            command_action(&state, DeletePermanently),
            Some(Action::RemoveRequest { permanently: true })
        );
        assert_eq!(command_action(&state, Rename), None);
        assert_eq!(command_action(&state, NewEntry), None);
    }
}
