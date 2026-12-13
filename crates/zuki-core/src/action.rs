//! User intents and effects produced by the reducer.

use std::path::{Path, PathBuf};

use crate::state::{SortBy, SortOrder};
use zuki_config::Binding;

/// What the `copy` action puts on the clipboard for each focused entry
/// (yazi `copy <type>`). `DirPath`/`DirUrl` are the paths/URLs of the
/// CONTAINING directory (yazi semantics), not the entry itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopyType {
    /// Absolute path of the entry.
    Path,
    /// `file://` URL of the entry.
    Url,
    /// Path of the directory containing the entry.
    DirPath,
    /// `file://` URL of the directory containing the entry.
    DirUrl,
    /// Name of the entry (last path component).
    Filename,
    /// Name of the entry without its extension (`.txt` dotfiles keep
    /// their name — Rust's `file_stem` is `None` there).
    NameWithoutExt,
}

/// A user intent. Produced by the keymap or the UI and translated by the
/// reducer into [`crate::state::AppState`] changes and [`Effect`]s.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    MovePrev,
    MoveNext,
    MoveTop,
    MoveBottom,
    /// Move the cursor to the visible entry with the newest
    /// `modified` time (mtime). Entries without an mtime are
    /// skipped; if no visible entry has one, a status is shown.
    /// Pure cursor move — no I/O, no effect (`g n`).
    JumpNewest,
    PageUp,
    PageDown,
    Enter,
    Leave,
    Back,
    Forward,
    ToggleHidden,
    Reload,
    Jump(PathBuf),
    /// `cd --interactive` (`g <Space>`): focus the location bar (the
    /// editable cwd display in the header) with its content
    /// preselected. Pure UI action — the reducer is a no-op.
    CwdPrompt,
    Open,
    /// "Open with …" menu (`O`/`Shift+Enter` in yazi): the UI asks
    /// registered apps for the MIME type of the cursor entry and
    /// shows a selection. The reducer only sets a status.
    OpenInteractive,
    Yank,
    Cut,
    /// Paste; `force = true` means overwrite (yazi's `P`).
    Paste {
        force: bool,
    },
    Rename(String),
    Create {
        path: PathBuf,
        is_dir: bool,
    },
    /// Request deletion: the UI shows a confirmation dialog and
    /// dispatches `Action::Remove` afterwards.
    RemoveRequest {
        permanently: bool,
    },
    /// Delete (confirmed): `permanently = false` → trash (Trash),
    /// `true` → permanent removal.
    Remove {
        paths: Vec<PathBuf>,
        permanently: bool,
    },
    /// `g t` (yazi `plugin trash`): open the trash bin — its `files`
    /// directory — as the current directory. The path is resolved in
    /// the UI (zuki-core has no zuki-fs dependency).
    TrashBin,
    /// Restore (put back) trashed entries at their original
    /// location. In the trash view, Enter/Open on an entry triggers
    /// this instead of opening/navigating.
    Restore {
        paths: Vec<PathBuf>,
    },
    /// Request to empty the trash: the UI shows a confirmation
    /// dialog and dispatches `Action::EmptyTrash` afterwards.
    EmptyTrashRequest,
    /// Empty the trash (confirmed): all entries are permanently
    /// deleted together with their `.trashinfo` files.
    EmptyTrash,
    SetSort(SortBy, SortOrder),
    VisualToggle,
    ExitVisual,
    /// Space: toggle the cursor entry (persistent). Yazi's
    /// `[ "toggle", "arrow 1" ]` is a two-step chain — the `arrow 1`
    /// binding we map separately; `<Space>` emits ToggleSelection and
    /// MoveNext in this order.
    ToggleSelection,
    /// C-a: select all visible (not all entries!).
    SelectAll,
    /// C-r: invert the selection over the currently visible range.
    InvertSelection,
    /// Triggered by the UI when the visual mode is left:
    /// save the visual range as a persistent selection.
    CommitVisual,
    /// Clear the selection completely (e.g. yazi command or the Esc case).
    ClearSelection,
    /// `z`: open a fzf-like file/folder search in the cwd subtree.
    /// Emulates yazi's `plugin fzf` call; the UI builds the dialog itself.
    JumpQuery,
    /// `Z`: open the zoxide jump prompt (UI case — the reducer only
    /// sets a status; the live query is provided by the UI via subprocess).
    ZoxideQuery,
    /// Jump target chosen: cd to this path.
    ZoxideJump(PathBuf),
    /// fzf dialog: the user chose a hit. For a directory: cd;
    /// for a file: open (default app) and mark the path in the listing.
    JumpTo {
        path: PathBuf,
        is_dir: bool,
    },
    /// Create a new tab (yazi `t t`). cwd comes from the current active tab
    /// (yazi default: "create a new tab in CWD").
    TabNew,
    /// Middle click on a folder: open it in a new tab (appended after
    /// the existing ones) and switch to it — browser/Nautilus habit.
    TabOpen(PathBuf),
    /// Close a tab. If only one tab would remain, that is
    /// "Quit" (yazi parity: close active tab, otherwise nothing).
    TabClose,
    /// Direct switch to index (0-based; yazi `1`..`9`).
    TabSwitch(usize),
    /// Relative wrap-around: `+1` = next, `-1` = prev. Boundaries are not
    /// clamped — we wrap around (yazi `[`/`]`).
    TabSwitchRelative(i32),
    /// Swap tabs (yazi `{`/`}`).
    TabSwap(i32),
    /// Interactive rename: the UI opens a prompt with the current title,
    /// Enter sends `TabRenameCommit`. Corresponds to yazi `tab_rename
    /// --interactive` (`t r`).
    TabRenamePrompt,
    /// Rename committed. Empty string = clear the custom name, back to
    /// the automatic cwd title (yazi behavior on empty input).
    TabRenameCommit(String),
    /// Shell search: the UI opens a modal dialog with live results.
    /// `by_content = false` → fd (file names), `true` → rg (content).
    SearchPrompt {
        by_content: bool,
    },
    /// The user chose a search hit: behavior depends on the type.
    /// - Dir: cd into it.
    /// - File (via fd): parent-cd + select (yazi parity, no auto-open).
    /// - File (via rg): parent-cd + select; the hit line goes via
    ///   status visibly into the core status ("texti.txt:24").
    SearchSelect {
        path: PathBuf,
        is_dir: bool,
    },
    /// Show the task manager (yazi `w` in mgr, `show --tasks`).
    TasksShow,
    /// Cancel the marked task (yazi `x` in the tasks context). The index is
    /// the position in the visible task overlay (0-based).
    TaskCancel(usize),
    /// Live find: jumps to the first entry after the cursor that contains
    /// the query (smart-case). `previous` = reverse search (`?`), otherwise `/`.
    Find {
        query: String,
        previous: bool,
    },
    /// Next/previous hit of the last find query (`n`/`N` in yazi).
    FindArrow {
        previous: bool,
    },
    /// Filter request: the UI opens the inline filter prompt, typing
    /// dispatches `Action::Filter` with the current text.
    FilterRequest,
    /// Live filtering: `Some(query)` filters, `None` or an empty query
    /// shows all entries again.
    Filter {
        query: Option<String>,
    },
    /// Run an external command from the keymap (yazi `spawn`).
    /// `command` is the remaining part of the `run` line (without `spawn`),
    /// e.g. `kitty --start-directory "$PWD"`. The UI runs it via
    /// `sh -c` in the active cwd, with the environment variables
    /// `PWD` (current cwd), `SELECTED` (marked paths,
    /// shell-quoted, empty if none) and `CURRENT` (cursor path,
    /// shell-quoted, empty if no file). Non-blocking: the
    /// child is detached.
    Shell {
        command: String,
    },
    /// Interactive shell prompt (yazi `;`/`shell --interactive`): the
    /// UI opens the inline prompt (`>`), the entered text is
    /// executed on Enter as `Action::Shell` with
    /// `command = entered text`.
    ShellPrompt,
    /// Yazi `seek N` (keymap `J`/`K`): scroll the preview pane by N
    /// lines (N>0 down, N<0 up). The preview widget is UI-owned, so
    /// the core only forwards the amount; the image preview is a
    /// silent no-op (yazi parity).
    Seek {
        amount: i32,
    },
    /// `ca`: open the archive name prompt (prefilled: cursor name without
    /// extension). Enter commits the name as `Action::Compress`.
    /// (Current yazi has no compress binding; `ca` is zuki's
    /// chord in the free `c` family.
    CompressPrompt,
    /// Compress the selection (Marks/Visual/Cursor — `focused_paths`) into ONE
    /// archive in the cwd. `archive` is a name relative to the cwd or
    /// an absolute path; the format comes from the extension
    /// (`.zip`, `.7z`, `.tar.xz`, …), without an extension `.zip`
    /// is appended.
    Compress {
        archive: PathBuf,
    },
    /// `cx` or Enter on an archive (yazi parity: the open table
    /// turns Enter on an archive into an Extract): extract the entry under the
    /// cursor into its parent directory (== cwd).
    Extract,
    /// `i`: open the file info dialog for the entry under the cursor
    /// (mode, owner/group, timestamp, inode, symlink target, …).
    /// The UI collects the facts asynchronously (FileOps lane) and shows them
    /// in a modal dialog.
    FileInfo,
    /// `c …`: copy the focused entries (Marks > Visual > Cursor,
    /// `focused_paths`) to the system clipboard as text — one line
    /// per entry. The text is built in the reducer (pure); the UI
    /// performs the clipboard write.
    Copy {
        ty: CopyType,
    },
    /// `F1` (all keymap contexts) / header menu ("About Zuki"): open
    /// the about dialog (the UI presents a custom `adw::Dialog` with
    /// logo, version and license). Yazi parity note: yazi uses F1 for
    /// its help screen in every context; zuki keeps help on `~` (also
    /// bound in every context) and gives F1 to about.
    About,
    /// `~` (all keymap contexts): open the help screen — a dialog
    /// listing every binding of the LOADED keymap (defaults plus the
    /// user's keymap file and the yazi import), grouped by context.
    /// Pure presentation, no state change.
    Help,
    Quit,
}

/// Side effect that the UI must run (worker job, close window).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    LoadDirectory {
        path: PathBuf,
    },
    Open {
        path: PathBuf,
    },
    Yank {
        paths: Vec<PathBuf>,
    },
    /// File operations: sources → destination directory. `cut=true` = move,
    /// `force=true` = overwrite destination on conflict.
    Paste {
        sources: Vec<PathBuf>,
        dst: PathBuf,
        cut: bool,
        force: bool,
    },
    /// `from` is renamed to `to` (target is an absolute path).
    Rename {
        from: PathBuf,
        to: PathBuf,
    },
    /// Create a file or directory (ist_dir decides).
    Create {
        path: PathBuf,
        is_dir: bool,
    },
    /// Delete files/directories (confirmed). `permanently = false`
    /// means trash, `true` permanent removal.
    Remove {
        paths: Vec<PathBuf>,
        permanently: bool,
    },
    /// Open the trash bin: the UI resolves the trash path (env-based)
    /// and loads the `files` directory like any other directory.
    TrashBin,
    /// Restore trashed entries to their original location (fallback:
    /// home directory); the UI moves them and reloads the view.
    Restore {
        paths: Vec<PathBuf>,
    },
    /// Empty the trash (confirmed): the UI permanently deletes all
    /// entries and their `.trashinfo` files, then reloads.
    EmptyTrash,
    /// The visible list has changed (e.g. filter cleared via
    /// Esc in normal mode). The UI should refill the list without
    /// touching anything else.
    RefreshList,
    /// The active tab was (re)activated by a tab switch
    /// (`TabSwitch`/`TabSwitchRelative`/`TabSwap`): the UI must silently
    /// re-read the tab's directory in place. Two things are wrong after a
    /// plain switch: (1) external changes that happened while the tab was
    /// in the background never reach the FS monitor (inotify is not
    /// retroactive), so the cached listing is stale; (2) the monitor
    /// itself still watches the PREVIOUS tab's directory, because it is
    /// only (re)installed by `load_directory`. The in-place reload fixes
    /// both at once.
    RefreshActiveTab,
    /// "Open with …" dialog for this path: the UI lists apps and opens
    /// after selection. (Not from the worker — needs `gio::AppInfo`).
    OpenInteractive {
        path: PathBuf,
    },
    /// `zoxide add <path>`: is queued in a background task after each directory
    /// navigation, so zoxide learns the new CWD.
    ZoxideTrack {
        path: PathBuf,
    },
    /// Request to the UI to present the zoxide prompt with live query.
    /// Comes from `Action::ZoxideQuery`; the actual query runs in the UI,
    /// which makes the zoxide process calls.
    ZoxidePrompt,
    /// Request to the UI to present the fzf-like jump dialog.
    /// The walk runs in the background via `zuki_jump::JumpWalker`; the UI
    /// filters client-side over the buffer collected so far.
    JumpPrompt,
    /// Request to the UI to open the tab rename inline prompt prefilled
    /// with the current title of the active tab. Enter
    /// dispatches `Action::TabRenameCommit`.
    TabRenamePrompt,
    /// Request to the UI to open the task manager overlay
    /// (list of running file ops, j/k + x like yazi `w`).
    TasksOverlay,
    /// Request to the UI to open the shell search dialog
    /// (query entry + live list, via fd or rg).
    SearchOverlay {
        by_content: bool,
    },
    /// Run an external command (yazi `spawn` binding). The UI runs
    /// `sh -c command` detached in `cwd` and sets the
    /// environment variables PWD (cwd), SELECTED (marked paths,
    /// shell-quoted) and CURRENT (cursor path, shell-quoted; empty if
    /// no file). Errors (sh not reachable, command not
    /// found) land in a toast.
    Shell {
        command: String,
        cwd: PathBuf,
        selected: Vec<PathBuf>,
        current: Option<PathBuf>,
    },
    /// Request to the UI to open the interactive shell prompt (`>` inline
    /// prompt). Enter takes the entered text as
    /// `Action::Shell` (yazi `;` / `shell --interactive`).
    ShellPrompt,
    /// Yazi `seek N` (keymap `J`/`K`): scroll the preview pane by N
    /// lines (N>0 down, N<0 up). The preview widget is UI-owned, so
    /// the core only forwards the amount; the image preview is a
    /// silent no-op (yazi parity).
    Seek {
        amount: i32,
    },
    /// Request to the UI to open the archive name prompt (`?` inline
    /// prompt respectively compress prefix) prefilled with the cursor name without
    /// extension. Enter dispatches `Action::Compress`.
    CompressPrompt {
        default_name: String,
    },
    /// Request to the UI to present the about dialog
    /// (`adw::AboutWindow` with the zuki logo, version and license).
    About,
    /// Request to the UI to present the help screen: a dialog listing
    /// all bindings of the loaded keymap (defaults + user overrides),
    /// grouped by context. Esc closes (adw::Dialog default).
    Help,
    /// Compress the selection into ONE archive in `dst` (== cwd). `archive`
    /// is the target archive as a `PathBuf` (absolute or relative to `dst`);
    /// the UI derives the format from the extension.
    Compress {
        sources: Vec<PathBuf>,
        dst: PathBuf,
        archive: PathBuf,
    },
    /// Extract `src` (an archive in the cwd) into its parent directory (== cwd).
    /// The UI — like yazi — first creates a temp directory and
    /// "tidies" the result (single entry → rename, multiple →
    /// directory `<trim_ext(name)>/`).
    Extract {
        src: PathBuf,
        dst: PathBuf,
    },
    /// Show file info (`i`). `paths` = `focused_paths`
    /// (Marks > Visual > Cursor), at least one entry. A single path
    /// shows the details (`zuki_fs::fileinfo::query`), multiple show the
    /// combined info (count, kind, total size — yazi parity,
    /// `zuki_fs::fileinfo::common_rows`). The UI collects the facts
    /// asynchronously (FileOps lane) and shows them in a modal
    /// `adw::Dialog`.
    FileInfo {
        paths: Vec<PathBuf>,
    },
    /// `c …`: put `text` on the system clipboard (`gdk::Clipboard`).
    /// The text is already built by the reducer (see
    /// [`crate::clip::clip_text`]).
    CopyText {
        text: String,
    },
    Quit,
}

/// Translates the actions of a yazi binding into core actions.
///
/// Unknown actions (plugins, shell, search) are ignored for the first
/// vertical slice. `cwd` and `home` serve the expansion of
/// relative `cd` arguments and `~`.
pub fn actions_from_binding(binding: &Binding, cwd: &Path, home: Option<&Path>) -> Vec<Action> {
    let mut out = Vec::new();
    for action in &binding.actions {
        if action.name == "noop" {
            continue;
        }
        // `spawn`/`shell` are handled separately: the `sh -c` command is
        // built from the UNQUOTED tokens (see
        // `shell_command_from_args`). `shell` with no command
        // (`shell --interactive`, yazi `;`) opens the inline prompt.
        if action.name == "spawn" || action.name == "shell" {
            let command = shell_command_from_args(&action.args);
            if action.name == "shell" && command.is_empty() {
                out.push(Action::ShellPrompt);
            } else if !command.is_empty() {
                out.push(Action::Shell { command });
            }
            continue;
        }
        if let Some(mapped) = map_action(&action.name, &action.args, cwd, home) {
            out.push(mapped);
        }
    }
    out
}

/// The `sh -c` command of a `spawn`/`shell` binding: the unquoted
/// tokens with the known flags removed, joined by single spaces.
///
/// Like yazi, zuki consumes the run string's quotes at the PARSER
/// layer — they are keymap syntax, not shell syntax. `run = 'shell
/// "nautilus ."'` therefore yields the command `nautilus .`. Feeding
/// the raw string to `sh -c` instead would leak the quotes:
/// `sh -c '"nautilus ."'` looks up a command literally named
/// `nautilus .` and fails with rc 127 — silently (stderr goes to
/// `/dev/null`, the child is never waited for). To pass literal
/// quotes to the inner shell, quote the WHOLE command as one token:
/// `run = 'shell "sh -c \'echo $PWD\'"'`.
///
/// `$VARS` (PWD/SELECTED/CURRENT) survive the tokenizer verbatim;
/// the UI provides them as environment variables of the `sh -c`
/// child, so they expand shell-side (unquoted expansion re-parses
/// the `shell_quote`d `SELECTED`, which is what the env contract
/// expects).
fn shell_command_from_args(args: &[String]) -> String {
    args.iter()
        .filter(|t| {
            !matches!(
                t.as_str(),
                "--orphan" | "--confirm" | "--block" | "--no-args" | "--interactive"
            )
        })
        .cloned()
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn map_action(
    name: &str,
    args: &[String],
    cwd: &Path,
    home: Option<&Path>,
) -> Option<Action> {
    let first = args.first().map(String::as_str);
    match name {
        "arrow" => match first {
            Some("prev") => Some(Action::MovePrev),
            Some("next") => Some(Action::MoveNext),
            // Yazi parity: `arrow N` = N steps (N>0 down, N<0 up).
            // Used in `<Space>` (`["toggle", "arrow 1"]`).
            Some("top") => Some(Action::MoveTop),
            Some("bot") => Some(Action::MoveBottom),
            Some("-50%") | Some("-100%") => Some(Action::PageUp),
            Some("50%") | Some("100%") => Some(Action::PageDown),
            Some(arg) => match arg.parse::<isize>() {
                Ok(n) if n > 0 => Some(Action::MoveNext), // approx
                Ok(n) if n < 0 => Some(Action::MovePrev), // approx
                _ => None,
            },
            None => None,
        },
        // Yazi `seek N` (keymap `J`/`K`): scroll the preview N lines
        // (N>0 down, N<0 up). Missing/invalid number = no action.
        "seek" => first
            .and_then(|a| a.parse::<i32>().ok())
            .map(|amount| Action::Seek { amount }),
        // `g n`: jump the cursor to the visible entry with the
        // newest modification time.
        "jump" if first == Some("newest") => Some(Action::JumpNewest),
        "leave" => Some(Action::Leave),
        "enter" => Some(Action::Enter),
        "open" => {
            if args.iter().any(|a| a == "--interactive") {
                Some(Action::OpenInteractive)
            } else {
                Some(Action::Open)
            }
        }
        "yank" => {
            // `yank --cut` = yazi's x binding.
            if args.iter().any(|a| a == "--cut") {
                Some(Action::Cut)
            } else {
                Some(Action::Yank)
            }
        }
        "paste" => {
            let force = args.iter().any(|a| a == "--force");
            Some(Action::Paste { force })
        }
        "remove" => Some(Action::RemoveRequest {
            permanently: args.iter().any(|a| a == "--permanently"),
        }),
        "back" => Some(Action::Back),
        "forward" => Some(Action::Forward),
        "find_arrow" => Some(Action::FindArrow {
            previous: args.iter().any(|a| a == "--previous"),
        }),
        "quit" => Some(Action::Quit),
        "hidden" if first == Some("toggle") => Some(Action::ToggleHidden),
        "visual_mode" => Some(Action::VisualToggle),
        "escape" => Some(Action::ExitVisual),
        // Selection: `<Space>` toggles, `<C-a>` all, `<C-r>` inverts.
        // `toggle_all --state=on` is handled like `toggle_all` without args
        // (we select over the visible anyway).
        "toggle" => Some(Action::ToggleSelection),
        // Tab management (yazi `t t` / `1..9` / `[`/`]` / `{`/`}` /
        // `<C-c>` in the mgr context).
        "tab_create" => Some(Action::TabNew),
        "tab_switch" => {
            let raw = args.first()?;
            let idx: i32 = raw.parse().ok()?;
            if args.iter().any(|a| a == "--relative") {
                Some(Action::TabSwitchRelative(idx))
            } else {
                Some(Action::TabSwitch(idx.max(0) as usize))
            }
        }
        "tab_swap" => {
            let raw = args.first()?;
            raw.parse().ok().map(Action::TabSwap)
        }
        "tab_rename" => {
            // Yazi: `tab_rename <name>` sets directly, `--interactive`
            // opens the prompt. We support both.
            if args.iter().any(|a| a == "--interactive") {
                Some(Action::TabRenamePrompt)
            } else {
                args.first()
                    .map(|name| Action::TabRenameCommit((*name).to_string()))
            }
        }
        // Yazi `<C-c>` in mgr: "Close the current tab, or quit if it's last".
        // In the tasks context `close` is intercepted by the overlay before an
        // action is created — this arm is the mgr case.
        "close" => Some(Action::TabClose),
        // Task manager display: `w` carries `tasks:show` in yazi
        // (newer syntax), older configs use `show --tasks`.
        // We accept both.
        "show" if args.iter().any(|a| a == "--tasks") => Some(Action::TasksShow),
        "tab_tasks" => Some(Action::TasksShow),
        "tasks:show" => Some(Action::TasksShow),
        "tasks_show" => Some(Action::TasksShow),
        // Yazi s/S: search --via=fd (file name) respectively --via=rg (content).
        "search" => {
            let via = args
                .iter()
                .find_map(|a| a.strip_prefix("--via="))
                .unwrap_or("fd");
            match via {
                "fd" => Some(Action::SearchPrompt { by_content: false }),
                "rg" => Some(Action::SearchPrompt { by_content: true }),
                _ => None,
            }
        }
        // `z` in yazi-default: runs `plugin zoxide`. We have zoxide
        // hard built in — the mapping goes directly to our action.
        "zoxide" => Some(Action::ZoxideQuery),
        "toggle_all" => {
            // Argument forms: `--state=on` = select all; no further
            // argument = invert. Yazi's variant with `--state=off`
            // (deselect all) is an edge case — we map it to
            // ClearSelection.
            match first {
                Some("on") | Some("--state=on") => Some(Action::SelectAll),
                Some("off") | Some("--state=off") => Some(Action::ClearSelection),
                _ => Some(Action::InvertSelection),
            }
        }
        "sort" => map_sort(args),
        "cd" => {
            // `cd --interactive` (`g <Space>`) carries no path — it
            // focuses the location bar instead of navigating.
            if args.iter().any(|a| a == "--interactive") {
                Some(Action::CwdPrompt)
            } else {
                let raw = first?;
                Some(Action::Jump(expand_path(raw, cwd, home)?))
            }
        }
        // `plugin <name>`: we have two plugins hard built in, which are
        // external Lua scripts in yazi.
        "plugin" => match first {
            Some("fzf") => Some(Action::JumpQuery),
            Some("zoxide") => Some(Action::ZoxideQuery),
            Some("trash") => Some(Action::TrashBin),
            _ => None,
        },
        // `empty_trash` (zuki `E`): yazi has no keymap action for
        // emptying the trash (the plugin only shows it).
        "empty_trash" => Some(Action::EmptyTrashRequest),
        // Archive operations: `compress` opens the name prompt,
        // `extract` extracts the cursor entry (yazi `task create
        // --compress` / `--extract`).
        "compress" => Some(Action::CompressPrompt),
        "extract" => Some(Action::Extract),
        // File info: `fileinfo` opens the inspector for the
        // cursor entry (zuki's own, yazi has only mediainfo for media).
        "fileinfo" => Some(Action::FileInfo),
        // About dialog (F1 / header menu).
        "about" => Some(Action::About),
        // Help screen (`~`, all contexts): keybinding overview of the
        // loaded keymap (user bindings included).
        "help" => Some(Action::Help),
        // Clipboard copy (yazi `copy <type>`): the first argument
        // selects what is copied per focused entry. `dirname` is a
        // yazi alias for `dirpath`. Unknown types stay unmapped.
        "copy" => {
            let ty = match first {
                Some("path") => CopyType::Path,
                Some("url") => CopyType::Url,
                Some("dirpath") | Some("dirname") => CopyType::DirPath,
                Some("dirurl") => CopyType::DirUrl,
                Some("filename") => CopyType::Filename,
                Some("name_without_ext") => CopyType::NameWithoutExt,
                _ => return None,
            };
            Some(Action::Copy { ty })
        }
        _ => None,
    }
}

fn map_sort(args: &[String]) -> Option<Action> {
    let mode = args.first()?;
    let by = match mode.as_str() {
        "alphabetical" => SortBy::Alphabetical,
        "extension" => SortBy::Extension,
        "mtime" => SortBy::Modified,
        "size" => SortBy::Size,
        _ => return None,
    };
    // Common change: the sorting toggle in `,sS` yields `--reverse=yes`.
    let reverse = args.iter().any(|arg| arg == "--reverse=yes");
    Some(Action::SetSort(
        by,
        if reverse {
            SortOrder::Descending
        } else {
            SortOrder::Ascending
        },
    ))
}

/// Expands `~`, absolute and relative paths; `None` for an empty argument.
pub fn expand_path(raw: &str, cwd: &Path, home: Option<&Path>) -> Option<PathBuf> {
    if raw.is_empty() {
        return None;
    }
    if raw == "~" {
        return home.map(Path::to_path_buf);
    }
    if let Some(rest) = raw.strip_prefix("~/") {
        return home.map(|home| home.join(rest));
    }
    let path = Path::new(raw);
    if path.is_absolute() {
        Some(path.to_path_buf())
    } else {
        Some(cwd.join(path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zuki_config::{Action as YaziAction, Binding, BindingSource, parse_key};

    fn binding(actions: &[(&str, &[&str])]) -> Binding {
        Binding {
            chord: vec![parse_key("x").unwrap()],
            actions: actions
                .iter()
                .map(|(name, args)| YaziAction {
                    name: (*name).to_string(),
                    args: args.iter().map(|arg| (*arg).to_string()).collect(),
                    raw: if args.is_empty() {
                        (*name).to_string()
                    } else {
                        format!("{name} {}", args.join(" "))
                    },
                })
                .collect(),
            desc: None,
            source: BindingSource::Preset,
        }
    }

    #[test]
    fn maps_spawn_to_shell_command() {
        let cwd = Path::new("/work");
        let home = Path::new("/home/u");
        let spawn = |run: &str| {
            let action = zuki_config::Action::parse(run).unwrap();
            let mut binding = binding(&[("noop", &[])]);
            binding.actions = vec![action];
            actions_from_binding(&binding, cwd, Some(home))
        };
        // Quotes are consumed at the parser layer (yazi parity):
        // `"$PWD"` becomes the unquoted token `$PWD`, which the
        // shell expands against the UI's env contract.
        assert_eq!(
            spawn(r#"spawn kitty --start-directory "$PWD""#),
            [Action::Shell {
                command: "kitty --start-directory $PWD".to_string()
            }]
        );
        // Placeholders for selection: `$SELECTED`/`$CURRENT` stay
        // unchanged in the string (the shell expands them).
        assert_eq!(
            spawn(r#"spawn echo "$SELECTED" "$CURRENT""#),
            [Action::Shell {
                command: "echo $SELECTED $CURRENT".to_string()
            }]
        );
        // A quoted multi-word command is ONE token.
        assert_eq!(
            spawn(r###"spawn "nautilus .""###),
            [Action::Shell {
                command: "nautilus .".to_string()
            }]
        );
        // Empty spawn (name only) → no action.
        assert_eq!(spawn("spawn"), []);
    }

    #[test]
    fn maps_shell_binding_to_shell_or_prompt() {
        let cwd = Path::new("/work");
        let home = Path::new("/home/u");
        let shell = |run: &str| {
            let action = zuki_config::Action::parse(run).unwrap();
            let mut binding = binding(&[("noop", &[])]);
            binding.actions = vec![action];
            actions_from_binding(&binding, cwd, Some(home))
        };
        // yazi `T` binding from the user keymap: flags are filtered,
        // the rest is the command for `sh -c`.
        assert_eq!(
            shell("shell --orphan --confirm kitty"),
            [Action::Shell {
                command: "kitty".to_string()
            }]
        );
        // yazi `N` binding from the user keymap (regression): the
        // quoted multi-word command `"nautilus ."` is ONE token, so
        // the `sh -c` command is `nautilus .` — with the quotes
        // leaked into the raw string, `sh -c '"nautilus ."'` would
        // look up a command literally named `nautilus .` and fail
        // silently with rc 127.
        assert_eq!(
            shell(r##"shell --orphan --confirm "nautilus .""##),
            [Action::Shell {
                command: "nautilus .".to_string()
            }]
        );
        // Bare `shell` (yazi `;` = `shell --interactive`) → prompt.
        assert_eq!(shell("shell"), [Action::ShellPrompt]);
        assert_eq!(shell("shell --interactive"), [Action::ShellPrompt]);
        assert_eq!(shell("shell --block --interactive"), [Action::ShellPrompt]);
        // To pass literal quotes to the inner shell, quote the WHOLE
        // command as one token (yazi semantics).
        assert_eq!(
            shell(r###"shell --orphan "sh -c 'echo $PWD'""###),
            [Action::Shell {
                command: r###"sh -c 'echo $PWD'"###.to_string()
            }]
        );
    }

    #[test]
    fn maps_compress_and_extract_actions() {
        let cwd = Path::new("/work");
        let home = Path::new("/home/u");
        assert_eq!(
            actions_from_binding(&binding(&[("compress", &[])]), cwd, Some(home)),
            [Action::CompressPrompt]
        );
        assert_eq!(
            actions_from_binding(&binding(&[("extract", &[])]), cwd, Some(home)),
            [Action::Extract]
        );
        assert_eq!(
            actions_from_binding(&binding(&[("fileinfo", &[])]), cwd, Some(home)),
            [Action::FileInfo]
        );
        assert_eq!(
            actions_from_binding(&binding(&[("about", &[])]), cwd, Some(home)),
            [Action::About]
        );
        assert_eq!(
            actions_from_binding(&binding(&[("help", &[])]), cwd, Some(home)),
            [Action::Help]
        );
    }

    #[test]
    fn maps_copy_actions() {
        let cwd = Path::new("/work");
        let home = Path::new("/home/u");
        let copy = |arg: &str| actions_from_binding(&binding(&[("copy", &[arg])]), cwd, Some(home));
        assert_eq!(copy("path"), [Action::Copy { ty: CopyType::Path }]);
        assert_eq!(copy("url"), [Action::Copy { ty: CopyType::Url }]);
        assert_eq!(
            copy("dirpath"),
            [Action::Copy {
                ty: CopyType::DirPath
            }]
        );
        // yazi alias.
        assert_eq!(
            copy("dirname"),
            [Action::Copy {
                ty: CopyType::DirPath
            }]
        );
        assert_eq!(
            copy("dirurl"),
            [Action::Copy {
                ty: CopyType::DirUrl
            }]
        );
        assert_eq!(
            copy("filename"),
            [Action::Copy {
                ty: CopyType::Filename
            }]
        );
        assert_eq!(
            copy("name_without_ext"),
            [Action::Copy {
                ty: CopyType::NameWithoutExt
            }]
        );
        // Unknown type (e.g. a future yazi mode) stays unmapped —
        // the UI then reports "not implemented".
        assert_eq!(copy("hardlink"), Vec::<Action>::new());
    }

    #[test]
    fn maps_navigation_actions() {
        let cwd = Path::new("/work");
        let home = Path::new("/home/u");
        let map = |name: &str, arg: &str| {
            actions_from_binding(&binding(&[(name, &[arg])]), cwd, Some(home))
        };
        assert_eq!(map("arrow", "prev"), [Action::MovePrev]);
        assert_eq!(map("arrow", "bot"), [Action::MoveBottom]);
        assert_eq!(map("jump", "newest"), [Action::JumpNewest]);
        assert_eq!(map("arrow", "-100%"), [Action::PageUp]);
        assert_eq!(map("leave", ""), [Action::Leave]);
        assert_eq!(map("hidden", "toggle"), [Action::ToggleHidden]);
        assert_eq!(map("open", ""), [Action::Open]);
        assert_eq!(map("yank", ""), [Action::Yank]);
        assert_eq!(map("quit", ""), [Action::Quit]);
        assert_eq!(
            actions_from_binding(&binding(&[("remove", &[])]), cwd, Some(home)),
            [Action::RemoveRequest { permanently: false }]
        );
        assert_eq!(
            actions_from_binding(&binding(&[("remove", &["--permanently"])]), cwd, Some(home)),
            [Action::RemoveRequest { permanently: true }]
        );
    }

    #[test]
    fn expands_cd_arguments() {
        let cwd = Path::new("/work");
        let home = Path::new("/home/u");
        assert_eq!(
            actions_from_binding(&binding(&[("cd", &["~"])]), cwd, Some(home)),
            [Action::Jump(PathBuf::from("/home/u"))]
        );
        assert_eq!(
            actions_from_binding(&binding(&[("cd", &["~/src"])]), cwd, Some(home)),
            [Action::Jump(PathBuf::from("/home/u/src"))]
        );
        assert_eq!(
            actions_from_binding(&binding(&[("cd", &["sub"])]), cwd, Some(home)),
            [Action::Jump(PathBuf::from("/work/sub"))]
        );
        // `cd --interactive` (`g <Space>`) focuses the location bar.
        assert_eq!(
            actions_from_binding(&binding(&[("cd", &["--interactive"])]), cwd, Some(home)),
            [Action::CwdPrompt]
        );
    }

    #[test]
    fn unknown_actions_are_ignored() {
        let cwd = Path::new("/work");
        let mapped = actions_from_binding(
            &binding(&[("plugin", &["nonexistent"]), ("arrow", &["next"])]),
            cwd,
            None,
        );
        assert_eq!(mapped, [Action::MoveNext]);
    }

    #[test]
    fn plugin_fzf_maps_to_jump_query() {
        // yazi-z default: `plugin fzf` — in zuki we have that hard built in
        // as a native jump dialog.
        let cwd = Path::new("/work");
        let mapped = actions_from_binding(&binding(&[("plugin", &["fzf"])]), cwd, None);
        assert_eq!(mapped, [Action::JumpQuery]);
    }

    #[test]
    fn plugin_trash_maps_to_trash_bin() {
        // yazi-z default: `g t` = `plugin trash` — the trash bin opens
        // the `files` directory (the path is resolved in the UI).
        let cwd = Path::new("/work");
        let mapped = actions_from_binding(&binding(&[("plugin", &["trash"])]), cwd, None);
        assert_eq!(mapped, [Action::TrashBin]);
    }

    #[test]
    fn empty_trash_maps_to_empty_trash_request() {
        // zuki `E`: emptying the trash goes through a confirmation
        // dialog in the UI.
        let cwd = Path::new("/work");
        let mapped = actions_from_binding(&binding(&[("empty_trash", &[])]), cwd, None);
        assert_eq!(mapped, [Action::EmptyTrashRequest]);
    }

    #[test]
    fn seek_maps_to_seek_with_amount() {
        // Yazi `J`/`K`: `seek 5` / `seek -5` scroll the preview.
        let cwd = Path::new("/work");
        let mapped = actions_from_binding(&binding(&[("seek", &["5"])]), cwd, None);
        assert_eq!(mapped, [Action::Seek { amount: 5 }]);
        let mapped = actions_from_binding(&binding(&[("seek", &["-5"])]), cwd, None);
        assert_eq!(mapped, [Action::Seek { amount: -5 }]);
        // No amount / non-numeric = no action.
        let mapped = actions_from_binding(&binding(&[("seek", &[])]), cwd, None);
        assert_eq!(mapped, []);
        let mapped = actions_from_binding(&binding(&[("seek", &["abc"])]), cwd, None);
        assert_eq!(mapped, []);
    }

    #[test]
    fn multi_action_binding_keeps_order() {
        // `<Space>` in yazi: `[ "toggle", "arrow 1" ]` — i.e. first toggle the selection,
        // then the cursor down. Order is essential.
        let cwd = Path::new("/work");
        let mapped =
            actions_from_binding(&binding(&[("toggle", &[]), ("arrow", &["1"])]), cwd, None);
        assert_eq!(
            mapped,
            [Action::ToggleSelection, Action::MoveNext],
            "<Space> chain: toggle then arrow down"
        );
    }
}
