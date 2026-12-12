//! Mouse multi-selection (pure part): Ctrl+click toggles the mark of
//! one entry, Shift+click marks the range from the cursor to the
//! clicked entry. Both move the cursor to the clicked entry, like the
//! list does for a plain click.
//!
//! Marks are zuki's persistent selection (`AppState::selected`, the
//! same set `Space`/`v` fill), so mouse and keyboard selections mix
//! freely and every operation (yank, trash, context menu …) acts on
//! them. Deliberate difference to GNOME: a plain click only moves the
//! cursor and keeps the marks, and Shift+click ADDS the range instead
//! of replacing the selection — the keyboard workflow builds marks
//! piece by piece and a stray click must not wipe them (`Esc` clears).

use crate::state::{AppState, status_selected};

/// Which modifier the click carried.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClickSelect {
    /// Ctrl+click: toggle the clicked entry.
    Toggle,
    /// Shift+click: mark cursor..=clicked.
    Range,
}

/// Applies a modified click on visible position `view_pos`. An active
/// visual range is committed into the marks first (it would otherwise
/// be lost when the cursor jumps). Returns the `entries` indices whose
/// mark changed (for a targeted row repaint); `None` when `view_pos` is
/// not a visible entry.
pub fn apply_click(state: &mut AppState, view_pos: usize, mode: ClickSelect) -> Option<Vec<usize>> {
    let clicked = state.entry_index(view_pos)?;
    let mut changed = Vec::new();
    if let Some(anchor) = state.visual_anchor.take() {
        let (lo, hi) = (anchor.min(state.cursor), anchor.max(state.cursor));
        for pos in lo..=hi {
            if let Some(idx) = state.entry_index(pos)
                && state.selected.insert(idx)
            {
                changed.push(idx);
            }
        }
    }
    match mode {
        ClickSelect::Toggle => {
            if !state.selected.remove(&clicked) {
                state.selected.insert(clicked);
            }
            changed.push(clicked);
        }
        ClickSelect::Range => {
            let anchor = state.cursor.min(state.visible_len().saturating_sub(1));
            let (lo, hi) = (anchor.min(view_pos), anchor.max(view_pos));
            for pos in lo..=hi {
                if let Some(idx) = state.entry_index(pos)
                    && state.selected.insert(idx)
                {
                    changed.push(idx);
                }
            }
        }
    }
    state.cursor = view_pos;
    state.status = status_selected(state);
    changed.sort_unstable();
    changed.dedup();
    Some(changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entry::{EntryKind, FileEntry};
    use crate::state::{CoreEvent, apply_event};
    use std::path::PathBuf;

    fn state_with(n: usize) -> AppState {
        let mut state = AppState::new(PathBuf::from("/w"));
        let entries = (0..n)
            .map(|i| {
                let name = format!("f{i}");
                FileEntry::bare(
                    name.clone(),
                    PathBuf::from("/w").join(name),
                    EntryKind::File,
                    1,
                    None,
                    None,
                )
            })
            .collect();
        apply_event(
            &mut state,
            CoreEvent::DirectoryLoaded {
                path: PathBuf::from("/w"),
                entries,
            },
        );
        state
    }

    fn marks(state: &AppState) -> Vec<usize> {
        state.selected.iter().copied().collect()
    }

    #[test]
    fn ctrl_click_toggles_and_moves_the_cursor() {
        let mut state = state_with(5);
        assert_eq!(
            apply_click(&mut state, 2, ClickSelect::Toggle),
            Some(vec![2])
        );
        assert_eq!(marks(&state), [2]);
        assert_eq!(state.cursor, 2);
        apply_click(&mut state, 4, ClickSelect::Toggle);
        assert_eq!(marks(&state), [2, 4]);
        assert_eq!(state.status.text(), "2 selected");
        // Again on 2: unmarked.
        apply_click(&mut state, 2, ClickSelect::Toggle);
        assert_eq!(marks(&state), [4]);
    }

    #[test]
    fn shift_click_marks_the_range_from_the_cursor() {
        let mut state = state_with(6);
        state.cursor = 1;
        assert_eq!(
            apply_click(&mut state, 4, ClickSelect::Range),
            Some(vec![1, 2, 3, 4])
        );
        assert_eq!(marks(&state), [1, 2, 3, 4]);
        assert_eq!(state.cursor, 4);
        // Upwards works too and only reports the new marks.
        let mut state = state_with(6);
        state.selected.insert(2);
        state.cursor = 3;
        assert_eq!(
            apply_click(&mut state, 0, ClickSelect::Range),
            Some(vec![0, 1, 3])
        );
        assert_eq!(marks(&state), [0, 1, 2, 3]);
    }

    #[test]
    fn shift_click_adds_to_existing_marks() {
        let mut state = state_with(8);
        state.selected.insert(7);
        state.cursor = 0;
        apply_click(&mut state, 1, ClickSelect::Range);
        assert_eq!(marks(&state), [0, 1, 7]);
    }

    #[test]
    fn active_visual_range_is_committed_first() {
        let mut state = state_with(6);
        state.visual_anchor = Some(0);
        state.cursor = 1;
        apply_click(&mut state, 4, ClickSelect::Toggle);
        assert!(!state.visual_active());
        assert_eq!(marks(&state), [0, 1, 4]);
    }

    #[test]
    fn respects_the_filter_view() {
        let mut state = AppState::new(PathBuf::from("/w"));
        let entries = ["apple", "berry", "cherry", "avocado"]
            .iter()
            .map(|name| {
                FileEntry::bare(
                    (*name).into(),
                    PathBuf::from("/w").join(name),
                    EntryKind::File,
                    1,
                    None,
                    None,
                )
            })
            .collect();
        apply_event(
            &mut state,
            CoreEvent::DirectoryLoaded {
                path: PathBuf::from("/w"),
                entries,
            },
        );
        // Filter "a": visible = apple, avocado (berry/cherry hidden).
        state.set_filter(Some("a".into()));
        let visible: Vec<_> = (0..state.visible_len())
            .map(|pos| state.visible_entry(pos).unwrap().name.clone())
            .collect();
        assert_eq!(visible, ["apple", "avocado"]);
        state.cursor = 0;
        apply_click(&mut state, 1, ClickSelect::Range);
        // Only the two visible entries are marked, hidden ones are not.
        let names: Vec<_> = state
            .focused_paths()
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["apple", "avocado"]);
    }

    #[test]
    fn click_outside_the_list_is_ignored() {
        let mut state = state_with(2);
        assert_eq!(apply_click(&mut state, 9, ClickSelect::Toggle), None);
        assert!(state.selected.is_empty());
    }
}
