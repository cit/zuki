//! Main window: Miller Columns, Preview, status bar and keymap controller.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::time::{Duration, Instant};

use gdk4 as gdk;
use gio::prelude::ActionMapExt;
use glib::translate::{FromGlib, IntoGlib};
use gtk4 as gtk;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use sourceview5 as sourceview;
use sourceview5::prelude::BufferExt;

use zuki_config::{
    BindingSource, Context, Key, KeyEvent, KeymapConfig, Modifiers, format_chord, from_keyval,
    to_keyval,
};
use zuki_core::context_menu::{
    MenuCommand, MenuTarget, binding_runs, command_action, context_menu, prepare_item_target,
};
use zuki_core::ensure_archive_ext;
use zuki_core::i18n::{Value, t, t0};
use zuki_core::mouse::{ClickSelect, apply_click};
use zuki_core::{
    Action, AppState, CoreEvent, Effect, FileEntry, PreviewRefresh, actions_from_binding,
    apply_event, entries_unchanged, expand_path, paste_focus, preview_refresh, reduce,
};
use zuki_fs::archive::{compress, extract};
use zuki_fs::{
    FsEntry, ListingOptions, copy_tree, create_entry, format_size, move_entry, move_to_trash,
    read_directory_incremental, remove_entry, rename_entry, trash,
};
use zuki_preview::{PdfPage, Preview, PreviewLimits, preview_path_with};
use zuki_scheduler::{JobHandle, Lane, LaneConfig, Priority, Scheduler};

use crate::UiOptions;
use crate::bottom_menu::BottomMenu;
use crate::icons::{icon_for, icon_names};
use crate::inline_prompt::{InlinePrompt, PromptKind};
use crate::tasks_overlay::{TaskRow, TasksOverlay};

const SEQUENCE_TIMEOUT: Duration = Duration::from_millis(3_000);
const MAX_DISPLAY_CHARS: usize = 512 * 1024;
const LIST_PAGE_NAMES: [&str; 2] = ["list-0", "list-1"];
const LIST_TRANSITION: Duration = Duration::from_millis(140);
/// One `<C-n>`/`<C-p>` step in the help dialog (~2 list rows at the
/// default theme row height). Shared by the dialog's key controller
/// (real keys) and the smoke injector (injected keys).
const HELP_SCROLL_STEP: f64 = 52.0;
/// A preview that takes longer than this shows the loading spinner.
/// Fast previews (text, images: a few ms) never flash it.
const PREVIEW_SPINNER_DELAY: Duration = Duration::from_millis(200);

/// One of the two list surfaces for the crossfade on directory change.
/// The open context menu: its popover, where it was opened and the
/// offered commands (grouped in sections as shown).
struct ContextMenuHandle {
    popover: gtk::PopoverMenu,
    target: MenuTarget,
    sections: Vec<Vec<MenuCommand>>,
}

#[derive(Clone)]
struct ListPage {
    store: gio::ListStore,
    selection: gtk::SingleSelection,
    view: gtk::ListView,
    scroll: gtk::ScrolledWindow,
}

enum WorkerMsg {
    DirectoryBatch {
        path: PathBuf,
        entries: Vec<FsEntry>,
        done: bool,
        generation: u64,
    },
    DirectoryFailed {
        path: PathBuf,
        message: String,
        generation: u64,
    },
    ParentDirectory {
        path: PathBuf,
        generation: u64,
        result: Result<Vec<FsEntry>, String>,
    },
    Preview {
        path: PathBuf,
        generation: u64,
        preview: Preview,
    },
    /// Non-intrusive message as a toast: `(text, is_error)`. Errors stay
    /// up longer and are additionally visible in the (red) status line.
    Toast { text: String, error: bool },
    /// After a file op: cwd should be reloaded.
    ReloadDirectory { path: PathBuf },
    /// A paste task finished: the ACTUAL target paths (successful
    /// sources only). Held in `pending_paste_focus` until the reload
    /// batch for that directory arrives; `apply_directory_batch` then
    /// marks the pasted entries (race-guarded on the active cwd).
    PasteFocus {
        path: PathBuf,
        targets: Vec<PathBuf>,
    },
    /// FS watch: file in the watched dir was created/deleted/moved.
    /// Controller debounced + re-loads via `Effect::ReloadCurrentDir`.
    WatchEvent { path: PathBuf },
    /// A file in the watched directory finished being written
    /// (`ChangesDoneHint`). Only acted on when it is the cursor entry:
    /// then the listing reloads in place and the preview follows.
    WatchFileChanged { path: PathBuf, file: PathBuf },
    /// Progress of a file op: `done` units of `total` finished.
    /// Sent per processed item (Copy/Move/Delete are chunked).
    TaskProgress {
        task_id: u64,
        done: usize,
        total: usize,
    },
    /// Task has finished normally (completed or aborted) — the
    /// Task-Manager dialog marks the row as done.
    TaskFinished { task_id: u64 },
    /// File info (from the FileOps lane) is ready. `paths` must match
    /// the open dialog (it may have been closed in the meantime
    /// if the user moved on quickly).
    FileInfo {
        paths: Vec<PathBuf>,
        rows: Result<Vec<(String, String)>, String>,
    },
}

/// A running or recently run file op in the Task-Manager.
struct TaskRecord {
    /// Display text (already markup-escaped), e.g. "Copy 2 items → /tmp".
    label: String,
    handle: JobHandle,
    done: Option<usize>,
    total: Option<usize>,
    running: bool,
    /// Monotonically increasing visibility order (older first).
    seq: u64,
}

/// Renders a `catch_unwind` panic payload as a reportable message
/// (worker threads are wrapped in `catch_unwind` so a panic in a
/// search/zoxide job degrades to an error instead of aborting the app).
fn panic_payload_message(payload: &Box<dyn std::any::Any + Send>) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_string()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "unknown panic payload".to_string()
    }
}

struct Controller {
    window: adw::ApplicationWindow,
    state: AppState,
    keymap: KeymapConfig,
    home: Option<PathBuf>,
    list_stack: gtk::Stack,
    list_pages: [ListPage; 2],
    active_page: usize,
    parent_store: gio::ListStore,
    parent_selection: gtk::SingleSelection,
    parent_view: gtk::ListView,
    which_key: BottomMenu,
    back_button: gtk::Button,
    forward_button: gtk::Button,
    /// Location bar: the current directory as an editable entry
    /// (GNOME/Nautilus convention). Ctrl+L focuses it and preselects
    /// the text; Enter navigates, Esc reverts. While focused, keys are
    /// routed through `handle_key`/`handle_location_key` (which also
    /// makes it smoke-injectable without a real Gdk focus system).
    path_entry: gtk::Entry,
    status_label: gtk::Label,
    /// Right part of the status bar: marked size · free space.
    info_label: gtk::Label,
    /// Free bytes of the file system holding `.0` (queried async on every
    /// directory load; `None` until known or when unsupported).
    free_space: Option<(PathBuf, u64)>,
    preview_title: gtk::Label,
    preview_subtitle: gtk::Label,
    preview_buffer: sourceview::Buffer,
    /// SourceView of the text preview page — the `seek` action
    /// (yazi `J`/`K`) scrolls its vadjustment by N lines.
    preview_view: sourceview::View,
    /// GtkSourceView language id applied to `preview_buffer` ("none"
    /// in the smoke report when there is no highlighting).
    preview_language: Option<String>,
    /// GtkSourceView style scheme id applied to `preview_buffer` —
    /// follows the libadwaita color scheme (see `apply_preview_style`).
    preview_scheme: Option<String>,
    preview_stack: gtk::Stack,
    preview_picture: gtk::Picture,
    /// Page position of the PDF in the preview pane (`None` for every
    /// other preview). Set from the preview result; `seek_preview`
    /// (yazi `J`/`K`) advances it optimistically when it requests
    /// another page, so quick repeated presses keep counting.
    preview_pdf: Option<PdfPage>,
    /// A fresh preview request is still waiting for its result; the
    /// delayed spinner timeout only switches to the loading page while
    /// this is set (and the generation still matches).
    preview_waiting: bool,
    /// Top visible text line to scroll back to after an in-place
    /// preview refresh (the cursor file changed on disk); consumed by
    /// `show_preview`.
    preview_keep_line: Option<i32>,
    /// In-place preview refreshes so far (smoke report
    /// `preview_refreshes=`).
    preview_refreshes: u64,
    /// Number of startup config/keymap problems (smoke `config_problems=`).
    config_problems: usize,
    /// Preview caps and switches (`config.toml` `[preview]`), handed to
    /// every preview job.
    preview_limits: PreviewLimits,
    /// Toast overlay for non-intrusive success/error messages of file ops.
    toast_overlay: adw::ToastOverlay,
    pending_keys: Vec<KeyEvent>,
    pending_at: Option<Instant>,
    preview_generation: u64,
    preview_job: Option<JobHandle>,
    listing_job: Option<JobHandle>,
    parent_job: Option<JobHandle>,
    parent_generation: u64,
    /// Bumped on every new listing run (`load_directory`) and on every
    /// cancel without replacement (`RefreshList`). Late `DirectoryBatch`
    /// / `DirectoryFailed` messages from a superseded or cancelled run
    /// carry the old generation and are dropped — cancellation is
    /// cooperative (the task may already have sent a message), so the
    /// generation is the real staleness guard, like for parent/preview.
    listing_generation: u64,
    scheduler: Scheduler,
    tx: Sender<WorkerMsg>,
    updating: Rc<Cell<bool>>,
    /// Incrementally arriving listing batches that have not yet been
    /// processed by the UI. They are merged in the 8 ms poll into
    /// one UI update, instead of rebuilding the whole store per message.
    pending_batches: Vec<FsEntry>,
    /// `true` if a final batch for the running load already arrived;
    /// prevents a double refresh when merging.
    batch_dirty: bool,
    /// Path of the running incremental load; on completion (`done`)
    /// we finalize state + UI.
    batch_path: Option<PathBuf>,
    /// Weak reference to our own controller so callbacks &
    /// dialogs can dispatch actions without building reference cycles.
    myself: Option<Weak<RefCell<Controller>>>,
    /// Row position of the last left-mouse press on the active
    /// listing page (via the factory_row GestureClick with the
    /// set_data tag from connect_bind). DragSource::prepare prefers
    /// this over state.cursor — Nautilus parity (drag implies
    /// click). None if never clicked or after an inactive page
    /// switch (the value would be unusable then).
    drag_press_pos: Option<usize>,
    /// Counts currently open modal dialogs (prompts/alerts). While
    /// dialogs are open, the global key controller must not process
    /// keys — otherwise Enter etc. would land twice (dialog + listing).
    /// The about window counts here as well.
    open_dialogs: usize,
    /// The open about dialog (`F1` / header menu); `None` while closed.
    /// Tracked so a second trigger cannot open a second dialog and
    /// the open/close is visible in the smoke report.
    about_dialog: Option<adw::Dialog>,
    /// The open help dialog (`~`); `None` while closed. Same tracking
    /// as `about_dialog`; the smoke injector routes Esc to it (the
    /// adw::Dialog's built-in Esc handler never sees injected keys).
    help_dialog: Option<adw::Dialog>,
    /// The open right-click / `Shift+F10` context menu, `None` while
    /// closed. Holds the sections so the smoke report and the smoke
    /// injector (digit = n-th item) can see what is offered.
    context_menu: Option<ContextMenuHandle>,
    /// The help dialog's list vadjustment, for `<C-n>`/`<C-p>`
    /// scrolling (real keys via the dialog's key controller, smoke
    /// keys via the injector) and the smoke report's `help_scroll=`.
    help_scroll_adj: Option<gtk::Adjustment>,
    /// Location bar in editing mode (entered via Ctrl+L or
    /// `Action::CwdPrompt`). Under smoke (Xvfb without a window
    /// manager) GTK never applies real widget focus, so the mode is
    /// tracked explicitly; in a real session the entry's own focus
    /// state counts as well (the two are ORed).
    location_active: bool,
    /// Inline prompt at the bottom (Find `/`/`?` or Filter `f`). When
    /// open, keys are rejected by handle_key — they belong to the entry.
    inline_prompt: InlinePrompt,
    /// What the prompt is doing right now; controls which action goes on typing.
    inline_prompt_kind: PromptKind,
    /// While a remove-confirm dialog is open, we hold the dialog AND
    /// its arguments — smoke tests trigger the default response directly,
    /// without going through the real window system.
    active_remove: Option<ActiveRemove>,
    /// Same for the empty-trash confirmation dialog (`E`).
    active_empty_trash: Option<ActiveEmptyTrash>,
    /// Analog handles for the search dialog (fd/rg): lets smoke
    /// tests close it via Esc injection and (later) type into the
    /// query entry without a real Gdk focus system.
    active_search: Option<SearchDialogHandles>,
    /// File-info dialog (`i`): dialog + grid container (rows are
    /// inserted asynchronously via WorkerMsg::FileInfo) + the associated
    /// path (race guard: late info for a different path is
    /// discarded) + MIME label (delivered via gio in the FileOps lane
    /// afterwards).
    active_fileinfo: Option<FileInfoDialogHandles>,
    /// Zoxide prompt state: counter for the running query (race
    /// protection) and references to the UI elements of the open dialog.
    zoxide_query_id: Rc<Cell<u64>>,
    zoxide_list: Option<gtk::ListBox>,
    zoxide_entry: Option<gtk::Entry>,
    zoxide_dialog: Option<adw::Dialog>,
    zoxide_results: Rc<RefCell<Vec<zuki_zoxide::ZoxideEntry>>>,
    /// Jump prompt (`z`): dialog + entry + list of the open dialog,
    /// so the smoke injector can drive it like the zoxide prompt
    /// (dialog-local otherwise; `None` while closed).
    jump_dialog: Option<adw::Dialog>,
    jump_entry: Option<gtk::Entry>,
    jump_list: Option<gtk::ListBox>,
    /// Path prompt (rename `r` / create): dialog + entry of the open
    /// dialog, so the smoke injector can drive it like the zoxide
    /// prompt (dialog-local otherwise; `None` while closed).
    path_prompt: Option<PathPromptHandles>,
    /// Tab-strip container in the header bar: one pill per tab (title
    /// = cwd basename + index). Rebuilt by `sync_tab_bar` only when the
    /// tab state (count, active tab, titles) changed since the last
    /// render.
    tab_bar: gtk::Box,
    /// Cache of the tab state that produced the current tab strip
    /// (see `sync_tab_bar`); sync_ui runs on every keystroke.
    tab_bar_signature: String,
    /// Task-Manager (yazi `w`): overlay + registry of running/recently
    /// run file ops. The key is a local, monotonically increasing
    /// task ID (not the scheduler job ID), so we keep the holding
    /// structure free of `zuki-scheduler` types.
    tasks_overlay: TasksOverlay,
    tasks: Vec<TaskRecord>,
    next_task_seq: u64,
    /// Filesystem monitor on the active tab's cwd: on Create/Delete/
    /// Move/Change it dispatches a debounced reload.
    /// Replaced on every `load_directory` (nav + reload + tab switch);
    /// dropping the old monitor stops the watching (RAII on the
    /// gio::FileMonitor side).
    watch: Option<gio::FileMonitor>,
    /// Debounce generation: incremented on every watch event; the
    /// poll checks 150 ms later whether the generation has stayed
    /// stable since then — only then is a reload fired (event-storm
    /// guard against countless fsnotify events during .tar extraction etc.).
    watch_generation: u64,
    /// FS-watch reload flag: for in-place reloads (watch events) we
    /// want to avoid the page flip so the ScrolledWindow viewport and
    /// the cursor stay stable. Set on the watch event and consumed in
    /// apply_directory_batch.
    pending_reload_in_place: bool,
    /// Listing generation of the run that was started as an in-place
    /// reload (taken from `pending_reload_in_place` in `load_directory`).
    in_place_generation: Option<u64>,
    /// A finished paste's actual target paths (`PasteFocus`), paired
    /// with the destination directory. Consumed in
    /// `apply_directory_batch` when the reload batch for that
    /// directory lands: the pasted entries become the selection and
    /// the cursor moves to the first one (Nautilus/Explorer semantics).
    pending_paste_focus: Option<(PathBuf, Vec<PathBuf>)>,
    /// Count of watch reloads that were no-ops (entry set unchanged —
    /// e.g. transient files created and deleted within the 150 ms
    /// debounce window) and therefore skipped the store rebuild.
    /// Printed in the smoke report as `noop_reloads=` so file churn
    /// can be smoke tested.
    noop_reloads: u64,
    /// Last text read back from the system clipboard after `c …`.
    /// Clipboard READS are asynchronous (X11 and Wayland alike), so
    /// the value arrives one event later — it exists for the smoke
    /// report only, so the test can assert on the actual clipboard
    /// content.
    clipboard_text: String,
}

/// Bundle for the open remove dialog: reference plus payload, so
/// smoke tests can confirm without GTK input events.
struct ActiveRemove {
    dialog: adw::AlertDialog,
    paths: Vec<PathBuf>,
    permanently: bool,
}

/// Bundle for the open empty-trash dialog: reference, so smoke tests
/// can confirm without GTK input events. The payload (entry names) is
/// re-listed in the worker when the action runs.
struct ActiveEmptyTrash {
    dialog: adw::AlertDialog,
}

/// Handles of the open search dialog (fd/rg). Set by `open_search_prompt`
/// and cleared to None in the `connect_closed` callback. Smoke tests
/// access it through these (Esc closes, Enter selects the current selection).
#[derive(Clone)]
struct SearchDialogHandles {
    dialog: adw::Dialog,
    entry: gtk::Entry,
    list: gtk::ListBox,
    hits: Rc<RefCell<Vec<zuki_search::SearchHit>>>,
}

/// Handles of the open file-info dialog (`i`). `rows_box` is the box
/// into which rows are inserted asynchronously; `paths` serves as a
/// race guard (a moved/closed dialog is skipped).
#[derive(Clone)]
struct FileInfoDialogHandles {
    dialog: adw::Dialog,
    rows_box: gtk::Box,
    paths: Vec<PathBuf>,
}

/// The path prompt's confirm closure — stored in `PathPromptHandles`
/// so the smoke injector can run the prompt's real Enter path (see
/// the Smoke injector layout section in AGENTS.md).
type PathPromptConfirm = std::rc::Rc<dyn Fn(&mut Controller, String) + 'static>;

/// Handles of the open path prompt (rename `r` / create): dialog, entry
/// and the prompt's confirm closure, so the smoke injector can drive it
/// like the zoxide prompt (Esc closes, characters type, Enter = the
/// prompt's real confirm). The injector calls `confirm` directly because
/// `entry.activate()` is unreliable in smoke (focus/context
/// dependency — same workaround as the inline prompt's Enter path).
/// Set by `prompt_for_path`, cleared in the dialog's `connect_closed`.
#[derive(Clone)]
struct PathPromptHandles {
    dialog: adw::Dialog,
    entry: gtk::Entry,
    confirm: PathPromptConfirm,
}

/// Builds the window; the returned reference belongs to the application.
pub fn build(app: &adw::Application, options: UiOptions) -> adw::ApplicationWindow {
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("Zuki")
        .default_width(1180)
        .default_height(760)
        .build();

    let header = adw::HeaderBar::new();
    let back_button = gtk::Button::builder()
        .icon_name("go-previous-symbolic")
        .tooltip_text(t0("y-tooltip-back"))
        .build();
    let forward_button = gtk::Button::builder()
        .icon_name("go-next-symbolic")
        .tooltip_text(t0("y-tooltip-forward"))
        .build();
    let reload_button = gtk::Button::builder()
        .icon_name("view-refresh-symbolic")
        .tooltip_text(t0("y-tooltip-reload"))
        .build();
    let hidden_button = gtk::Button::builder()
        .icon_name("view-reveal-symbolic")
        .tooltip_text(t0("y-tooltip-hidden"))
        .build();
    // Hamburger menu (GNOME convention: rightmost header widget) with
    // the single "About Zuki" item. The item activates the `win.about`
    // window action, which is registered once the controller exists.
    let menu_button = gtk::MenuButton::builder()
        .icon_name("open-menu-symbolic")
        .tooltip_text(t0("y-tooltip-about"))
        .build();
    {
        let menu_model = gio::Menu::new();
        menu_model.append_item(&gio::MenuItem::new(
            Some(&t0("y-about-menu")),
            Some("win.about"),
        ));
        menu_button.set_menu_model(Some(&menu_model));
    }
    // Header bar contents: left Back/Forward, middle tab strip +
    // location bar, right Reload/Hidden. We build the tab strip as a
    // horizontal row of "pills" on the left; the location bar (the
    // current directory as an editable entry) goes below it.
    let path_entry = gtk::Entry::builder()
        .hexpand(true)
        .focusable(true)
        .placeholder_text(t0("y-prompt-location"))
        .tooltip_text(t0("y-tooltip-location"))
        .build();
    path_entry.add_css_class("zuki-location");
    // Select the whole path on focus (Ctrl+L or click), so the first
    // keystroke replaces it instead of inserting in the middle.
    path_entry.connect_notify(Some("is-focus"), move |entry, _| {
        if entry.is_focus() {
            entry.select_region(0, -1);
        }
    });
    let header_center = gtk::Box::new(gtk::Orientation::Vertical, 2);
    let tab_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    tab_row.set_halign(gtk::Align::Center);
    let tab_bar = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    tab_bar.set_halign(gtk::Align::Center);
    // Own styling via CSS; see `install_css` — pill with rounded
    // corners, active tab prominent.
    tab_bar.add_css_class("zuki-tab-bar");
    tab_row.append(&tab_bar);
    header_center.append(&tab_row);
    header_center.append(&path_entry);
    header.set_title_widget(Some(&header_center));
    header.pack_start(&back_button);
    header.pack_start(&forward_button);
    // pack_end stacks from the right edge leftwards, so the menu
    // button (packed first) ends up rightmost.
    header.pack_end(&menu_button);
    header.pack_end(&hidden_button);
    header.pack_end(&reload_button);

    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, object| {
        let Some(item) = object.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        row.set_margin_top(4);
        row.set_margin_bottom(4);
        row.set_margin_start(4);
        row.set_margin_end(10);

        // First slot: marker for persistent selection. A fixed, wide
        // label ("●" or empty) so the text doesn't jump.
        let marker = gtk::Label::new(None);
        marker.set_width_chars(2);
        marker.set_xalign(0.5);
        let icon = gtk::Image::new();
        icon.set_pixel_size(16);
        let name = gtk::Label::builder()
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        let detail = gtk::Label::new(None);
        detail.add_css_class("dim-label");

        row.append(&marker);
        row.append(&icon);
        row.append(&name);
        row.append(&detail);
        item.set_child(Some(&row));

        // Click gesture: remembers the row position on mouse press. This
        // runs BEFORE DragSource::prepare — so prepare can use the
        // mouse row during the drag instead of the keyboard selection.
        // The row position lives in the qdata tag ROW_POS_KEY (set along
        // in connect_bind); no introspection on internal GTK types needed
        // (learned from 18f4f96/0216006: GtkListItemWidget has no
        // 'item' property at all). We do not consume the click — the
        // SelectionModel still receives it.
        //
        // Controller access hangs in a weak at ROW_CLICK_CONTROLLER_KEY —
        // set AFTER controller init via install_row_click_gesture_in_factory.
        let click = gtk::GestureClick::new();
        click.set_button(1); // linke Maustaste
        click.connect_pressed(move |gesture, n_press, _x, _y| {
            let Some(row) = gesture.widget().and_then(|w| w.downcast::<gtk::Box>().ok()) else {
                return;
            };
            // Controller weak from qdata: the Rc object itself is put
            // into qdata (glib can hold a weak). If not set yet →
            // no update.
            let weak = unsafe { row.data::<Weak<RefCell<Controller>>>(ROW_CLICK_CONTROLLER_KEY) }
                .map(|w| unsafe { (*w.as_ref()).clone() });
            let Some(weak) = weak else {
                return;
            };
            // Read qdata from connect_bind. Safety: we set the u32
            // ourselves in connect_bind — type consistent, key unique,
            // no aliasing problems (immutable snapshot).
            let pos =
                unsafe { row.data::<u32>(ROW_POS_KEY) }.map(|p| unsafe { *p.as_ref() } as usize);
            let Some(pos) = pos else {
                return;
            };
            let Some(ctl_lock) = weak.upgrade() else {
                return;
            };
            let Ok(mut ctl) = ctl_lock.try_borrow_mut() else {
                return;
            };
            // IMPORTANT: the position is only usable if the row is on the
            // ACTIVE page. A bind on an inactive (background) page
            // writes the same ROW_POS_KEY tag, but the position
            // semantics differ — active_page must match the row's page
            // to match. We find the row's page via ancestor traversal.
            let mut page_idx = None;
            let mut w = row.parent();
            while let Some(widget) = w {
                w = widget.parent();
                if widget.type_().name() == "GtkListView" {
                    let tag = unsafe { widget.data::<&'static str>(PAGE_TAG_KEY) }
                        .map(|t| unsafe { *t.as_ref() });
                    page_idx = match tag {
                        Some(PAGE_TAG_LEFT) => Some(0),
                        Some(PAGE_TAG_RIGHT) => Some(1),
                        _ => None,
                    };
                    break;
                }
            }
            let Some(page_idx) = page_idx else {
                return;
            };
            if page_idx != ctl.active_page {
                return;
            }
            ctl.drag_press_pos = Some(pos);
            // Mouse multi-selection: Ctrl+click toggles the mark,
            // Shift+click marks cursor..=row. The press is NOT claimed:
            // the list still moves its selection to the row on release
            // (same position we put the cursor on) and a drag can
            // still start from here.
            let modifiers = gesture.current_event_state();
            let mode = if modifiers.contains(gdk::ModifierType::CONTROL_MASK) {
                Some(ClickSelect::Toggle)
            } else if modifiers.contains(gdk::ModifierType::SHIFT_MASK) {
                Some(ClickSelect::Range)
            } else {
                None
            };
            if n_press == 1
                && let Some(mode) = mode
            {
                ctl.mouse_select(pos, mode);
            }
        });
        row.add_controller(click);
    });
    factory.connect_bind(|_, object| {
        let Some(item) = object.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let Some(boxed) = item
            .item()
            .and_then(|object| object.downcast::<glib::BoxedAnyObject>().ok())
        else {
            return;
        };
        let Ok(entry) = boxed.try_borrow::<FileEntry>() else {
            return;
        };
        let Some(row) = item
            .child()
            .and_then(|widget| widget.downcast::<gtk::Box>().ok())
        else {
            return;
        };
        // Store the row position in the qdata tag so the click gesture
        // can find it later without introspection. `set_data` is
        // automatically freed on the row's Gtk destroy (g_object_set_qdata_full
        // with a destroy notify, see glib::object::ObjectExt::set_data).
        unsafe {
            row.set_data(ROW_POS_KEY, item.position());
        }
        // Children in order: marker, icon, name, detail.
        let marker = row
            .first_child()
            .and_then(|widget| widget.downcast::<gtk::Label>().ok());
        let icon = marker
            .as_ref()
            .and_then(|widget| widget.next_sibling())
            .and_then(|widget| widget.downcast::<gtk::Image>().ok());
        let name = icon
            .as_ref()
            .and_then(|widget| widget.next_sibling())
            .and_then(|widget| widget.downcast::<gtk::Label>().ok());
        let detail = name
            .as_ref()
            .and_then(|widget| widget.next_sibling())
            .and_then(|widget| widget.downcast::<gtk::Label>().ok());

        // Marker: bold filled square (like Yazi's "* " for selected).
        // The marker label renders independently of CSS support; Pango
        // styling via markup works without a CssProvider.
        if let Some(marker) = marker {
            if entry.selected {
                // Accent color via the CSS class, otherwise default. The
                // marker is wider than the symbol so subsequent content
                // does not jump.
                marker.set_markup("<span weight='900' size='large'>●</span>");
            } else {
                marker.set_text("");
            }
        }
        // Additionally a CSS class on the whole row box for user theming.
        if entry.selected {
            row.add_css_class("zuki-selected");
        } else {
            row.remove_css_class("zuki-selected");
        }
        if let Some(icon) = icon {
            icon.set_from_gicon(&icon_for(&entry));
        }
        if let Some(name) = name {
            name.set_text(&entry.display_name());
        }
        if let Some(detail) = detail {
            detail.set_text(&if entry.is_dir() {
                t0("y-folder")
            } else {
                format_size(entry.size)
            });
        }
    });

    // Two identical list surfaces; on directory change the
    // inactive surface is refilled and revealed with a crossfade.
    let list_pages = [
        build_list_page(&factory, PAGE_TAG_LEFT),
        build_list_page(&factory, PAGE_TAG_RIGHT),
    ];
    let list_stack = gtk::Stack::builder()
        .transition_type(gtk::StackTransitionType::Crossfade)
        .transition_duration(LIST_TRANSITION.as_millis() as u32)
        .vexpand(true)
        .build();
    list_stack.add_named(&list_pages[0].scroll, Some(LIST_PAGE_NAMES[0]));
    list_stack.add_named(&list_pages[1].scroll, Some(LIST_PAGE_NAMES[1]));
    list_stack.set_visible_child_name(LIST_PAGE_NAMES[0]);

    // Left Miller column: contents of the parent directory. The current
    // folder is marked; a click jumps into the chosen directory.
    let parent_store = gio::ListStore::new::<glib::BoxedAnyObject>();
    let parent_selection = gtk::SingleSelection::new(Some(parent_store.clone()));
    parent_selection.set_autoselect(false);
    parent_selection.set_can_unselect(false);
    parent_selection.set_selected(gtk::INVALID_LIST_POSITION);

    let parent_factory = gtk::SignalListItemFactory::new();
    parent_factory.connect_setup(|_, object| {
        let Some(item) = object.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        row.set_margin_top(4);
        row.set_margin_bottom(4);
        row.set_margin_start(8);
        row.set_margin_end(8);

        let icon = gtk::Image::new();
        icon.set_pixel_size(14);
        let name = gtk::Label::builder()
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();

        row.append(&icon);
        row.append(&name);
        item.set_child(Some(&row));
    });
    parent_factory.connect_bind(|_, object| {
        let Some(item) = object.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let Some(boxed) = item
            .item()
            .and_then(|object| object.downcast::<glib::BoxedAnyObject>().ok())
        else {
            return;
        };
        let Ok(entry) = boxed.try_borrow::<FileEntry>() else {
            return;
        };
        let Some(row) = item
            .child()
            .and_then(|widget| widget.downcast::<gtk::Box>().ok())
        else {
            return;
        };
        let icon = row
            .first_child()
            .and_then(|widget| widget.downcast::<gtk::Image>().ok());
        let name = icon
            .as_ref()
            .and_then(|widget| widget.next_sibling())
            .and_then(|widget| widget.downcast::<gtk::Label>().ok());

        if let Some(icon) = icon {
            icon.set_from_gicon(&icon_for(&entry));
        }
        if let Some(name) = name {
            name.set_text(&entry.name);
        }
    });

    let parent_view = gtk::ListView::new(Some(parent_selection.clone()), Some(parent_factory));
    parent_view.add_css_class("navigation-sidebar");
    parent_view.add_css_class("miller-parent");
    parent_view.set_tooltip_text(Some(&t0("y-tooltip-parent")));
    let parent_scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .width_request(180)
        .child(&parent_view)
        .build();

    let preview_title = gtk::Label::builder()
        .xalign(0.0)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();
    preview_title.add_css_class("title-4");
    let preview_subtitle = gtk::Label::builder()
        .xalign(0.0)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();
    preview_subtitle.add_css_class("dim-label");
    // SourceView buffer/view: identical look and feel (monospace,
    // non-editable) plus syntax highlighting via the buffer's language.
    let preview_buffer = sourceview::Buffer::new(None);
    let preview_view = sourceview::View::new();
    preview_view.set_buffer(Some(&preview_buffer));
    preview_view.set_editable(false);
    preview_view.set_cursor_visible(false);
    preview_view.set_monospace(true);
    preview_view.set_wrap_mode(gtk::WrapMode::None);
    preview_view.set_left_margin(12);
    preview_view.set_right_margin(12);
    let preview_scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Automatic)
        .vexpand(true)
        .child(&preview_view)
        .build();

    let preview_picture = gtk::Picture::new();
    preview_picture.set_content_fit(gtk::ContentFit::Contain);
    preview_picture.set_can_shrink(true);
    preview_picture.set_hexpand(true);
    // Anchor the image to the TOP-LEFT instead of centering it in the
    // (tall) preview pane. The font specimen is a wide, short canvas
    // (1024×600): with vexpand the pane is much taller than the
    // scaled canvas, so `Contain` vertically centered it and the
    // specimen floated in the middle with large empty margins — only
    // a few letters were recognizable. Top-anchoring matches the text
    // preview (which reads top-to-bottom from the top-left).
    preview_picture.set_vexpand(false);
    preview_picture.set_valign(gtk::Align::Start);
    preview_picture.set_margin_top(6);
    preview_picture.set_margin_bottom(12);
    preview_picture.set_margin_start(12);
    preview_picture.set_margin_end(12);

    let preview_stack = gtk::Stack::new();
    preview_stack.set_vexpand(true);
    preview_stack.add_named(&preview_scroll, Some("text"));
    preview_stack.add_named(&preview_picture, Some("image"));
    // Loading page: a minimal centered spinner (libadwaita's, it honors
    // the reduced-motion setting). Only shown after
    // PREVIEW_SPINNER_DELAY, see `request_preview_page`.
    let preview_spinner = adw::Spinner::new();
    preview_spinner.set_size_request(32, 32);
    preview_spinner.set_halign(gtk::Align::Center);
    preview_spinner.set_valign(gtk::Align::Center);
    preview_spinner.add_css_class("dim-label");
    preview_stack.add_named(&preview_spinner, Some("loading"));
    preview_stack.set_visible_child_name("text");

    let preview_header = gtk::Box::new(gtk::Orientation::Vertical, 2);
    preview_header.set_margin_top(10);
    preview_header.set_margin_bottom(6);
    preview_header.set_margin_start(12);
    preview_header.set_margin_end(12);
    preview_header.append(&preview_title);
    preview_header.append(&preview_subtitle);

    let preview_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
    preview_box.set_size_request(360, -1);
    preview_box.append(&preview_header);
    preview_box.append(&preview_stack);

    let inner_paned = gtk::Paned::new(gtk::Orientation::Horizontal);
    inner_paned.set_position(560);
    inner_paned.set_wide_handle(true);
    inner_paned.set_resize_start_child(true);
    inner_paned.set_resize_end_child(true);
    inner_paned.set_shrink_start_child(true);
    inner_paned.set_start_child(Some(&list_stack));
    inner_paned.set_end_child(Some(&preview_box));

    let paned = gtk::Paned::new(gtk::Orientation::Horizontal);
    paned.set_position(220);
    paned.set_wide_handle(true);
    paned.set_resize_start_child(false);
    paned.set_resize_end_child(true);
    paned.set_shrink_start_child(false);
    paned.set_start_child(Some(&parent_scroll));
    paned.set_end_child(Some(&inner_paned));

    // The parent column stays visually restrained so the focus stays on
    // the middle column (as in Yazi).
    let which_key = BottomMenu::new();
    let inline_prompt = InlinePrompt::new();
    // Handle for one-time wiring of the signals in `build()` — `inline_prompt`
    // itself moves into the controller, we need the entry separately.
    let inline_prompt_handle = inline_prompt.clone();
    let css = gtk::CssProvider::new();
    css.load_from_string(
        ".miller-parent { background-color: alpha(@view_bg_color, 0.35); }\n\
         .which-key {\n\
             background-color: @popover_bg_color;\n\
             color: @popover_fg_color;\n\
             border-radius: 12px;\n\
             padding: 10px 12px;\n\
             box-shadow: 0 8px 24px rgba(0, 0, 0, 0.35);\n\
         }\n\
         .keycap {\n\
             background-color: alpha(@accent_bg_color, 0.15);\n\
             border: 1px solid alpha(@borders, 0.8);\n\
             border-radius: 6px;\n\
             padding: 2px 7px;\n\
             font-weight: 700;\n\
         }\n\
         /* Persistent multi-selection (Space/C-a/C-r): clearly offset\n\
            with a strong background + thick accent border. Our row widget\n\
            is a GtkBox (child of the ListItem); the ListItem background\n\
            belongs to GTK. So we explicitly draw the box. */\n\
         box.zuki-selected {\n\
             background-color: alpha(@accent_bg_color, 0.30);\n\
             border-radius: 6px;\n\
             border: 2px solid @accent_bg_color;\n\
         }\n\
         box.zuki-selected label {\n\
             font-weight: 700;\n\
         }\n\
         .zuki-tab-bar button.zuki-tab {\n\
             border-radius: 999px;\n\
             padding: 2px 10px 2px 12px;\n\
             margin: 2px 0;\n\
             background-color: transparent;\n\
             border: 1px solid transparent;\n\
             font-weight: 500;\n\
             min-height: 22px;\n\
         }\n\
         .zuki-tab-bar button.zuki-tab:hover {\n\
             background-color: alpha(currentColor, 0.08);\n\
         }\n\
         .zuki-tab-bar button.zuki-tab.zuki-tab-active {\n\
             background-color: alpha(@accent_bg_color, 0.18);\n\
             color: @accent_bg_color;\n\
             font-weight: 700;\n\
         }\n\
         .zuki-tab-close {\n\
             min-width: 16px;\n\
             min-height: 16px;\n\
             padding: 0;\n\
             margin-left: 4px;\n\
             border-radius: 999px;\n\
             background-color: transparent;\n\
             color: alpha(currentColor, 0.6);\n\
             font-weight: 700;\n\
         }\n\
         .zuki-tab-close:hover {\n\
             background-color: alpha(currentColor, 0.15);\n\
             color: currentColor;\n\
         }\n\
         .zuki-tab-new {\n\
             min-width: 26px;\n\
             min-height: 22px;\n\
             padding: 0 6px;\n\
             border-radius: 999px;\n\
             background-color: transparent;\n\
             border: 1px dashed alpha(currentColor, 0.25);\n\
             color: alpha(currentColor, 0.6);\n\
         }\n\
         .zuki-tab-new:hover {\n\
             background-color: alpha(currentColor, 0.07);\n\
             color: currentColor;\n\
             border-color: alpha(currentColor, 0.5);\n\
         }\n\
                   /* Location bar (current directory, editable): slim so the\n\
             header does not grow tall under the tab strip. */\n\
          entry.zuki-location {\n\
              min-height: 0;\n\
              padding-top: 2px;\n\
              padding-bottom: 2px;\n\
          }\n\
.zuki-tasks-summary {\n\
             color: alpha(currentColor, 0.6);\n\
             font-size: 0.9em;\n\
         }\n\
         row.zuki-tasks-selected {\n\
             background-color: alpha(@accent_bg_color, 0.18);\n\
         }\n\
         .zuki-tasks-list row {\n\
             padding: 4px 6px;\n\
         }",
    );
    if let Some(display) = gdk::Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &css,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }

    let status_label = gtk::Label::builder()
        .xalign(0.0)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        // Expand into the free space so the version label stays right-aligned.
        .hexpand(true)
        .build();
    // Static, dimmed version readout at the right end of the status bar
    // (locale-independent: no i18n key, same rule as the window title).
    let version_label = gtk::Label::builder().xalign(1.0).build();
    version_label.add_css_class("dim-label");
    version_label.set_text(&format!("v{}", env!("CARGO_PKG_VERSION")));
    let status_bar = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    status_bar.set_margin_top(4);
    status_bar.set_margin_bottom(4);
    status_bar.set_margin_start(12);
    status_bar.set_margin_end(12);
    // Dimmed facts next to the version: size of the marked files and
    // the free space of the current file system (see `status_info_text`).
    let info_label = gtk::Label::builder().xalign(1.0).build();
    info_label.add_css_class("dim-label");
    status_bar.append(&status_label);
    status_bar.append(&info_label);
    status_bar.append(&version_label);

    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&paned));
    overlay.add_overlay(which_key.widget());
    overlay.add_overlay(inline_prompt.widget());
    let tasks_overlay = TasksOverlay::new();
    overlay.add_overlay(tasks_overlay.widget());

    // Toasts for file op results: small, at the bottom, gone automatically.
    let toast_overlay = adw::ToastOverlay::new();
    toast_overlay.set_child(Some(&overlay));

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.add_bottom_bar(&status_bar);
    toolbar.set_content(Some(&toast_overlay));
    window.set_content(Some(&toolbar));

    let (scheduler, _events) = Scheduler::new(
        &LaneConfig::for_cores(
            std::thread::available_parallelism()
                .map(|value| value.get())
                .unwrap_or(4),
        ),
        true,
    );
    let (tx, rx) = mpsc::channel();
    let updating = Rc::new(Cell::new(false));

    let controller = Rc::new(RefCell::new(Controller {
        window: window.clone(),
        state: options.state,
        preview_limits: PreviewLimits {
            office: options.office_preview,
            ..PreviewLimits::default()
        },
        keymap: options.keymap,
        home: options.home,
        list_stack,
        list_pages: list_pages.clone(),
        active_page: 0,
        parent_store,
        parent_selection: parent_selection.clone(),
        parent_view: parent_view.clone(),
        which_key,
        back_button: back_button.clone(),
        forward_button: forward_button.clone(),
        path_entry,
        status_label,
        info_label,
        free_space: None,
        preview_title,
        preview_subtitle,
        preview_buffer,
        preview_view,
        preview_language: None,
        preview_scheme: None,
        preview_stack,
        preview_picture,
        preview_pdf: None,
        preview_waiting: false,
        preview_keep_line: None,
        preview_refreshes: 0,
        config_problems: 0,
        toast_overlay,
        pending_keys: Vec::new(),
        pending_at: None,
        preview_generation: 0,
        preview_job: None,
        listing_job: None,
        parent_job: None,
        parent_generation: 0,
        listing_generation: 0,
        scheduler,
        tx,
        updating: updating.clone(),
        pending_batches: Vec::new(),
        batch_dirty: false,
        batch_path: None,
        myself: None,
        drag_press_pos: None,
        open_dialogs: 0,
        about_dialog: None,
        help_dialog: None,
        context_menu: None,
        help_scroll_adj: None,
        location_active: false,
        active_search: None,
        active_fileinfo: None,
        inline_prompt,
        inline_prompt_kind: PromptKind::FindForward,
        active_remove: None,
        active_empty_trash: None,
        zoxide_query_id: Rc::new(Cell::new(0)),
        zoxide_list: None,
        zoxide_entry: None,
        zoxide_dialog: None,
        zoxide_results: Rc::new(RefCell::new(Vec::new())),
        jump_dialog: None,
        jump_entry: None,
        jump_list: None,
        path_prompt: None,
        tab_bar,
        tab_bar_signature: String::new(),
        tasks_overlay,
        tasks: Vec::new(),
        next_task_seq: 1,
        watch: None,
        watch_generation: 0,
        pending_reload_in_place: false,
        in_place_generation: None,
        pending_paste_focus: None,
        noop_reloads: 0,
        clipboard_text: String::new(),
    }));
    controller.borrow_mut().myself = Some(Rc::downgrade(&controller));

    // `win.about` (the header menu's "About Zuki" item): dispatches
    // through the controller like a keypress would.
    {
        let controller_weak = Rc::downgrade(&controller);
        let action = gio::SimpleAction::new("about", None);
        action.connect_activate(move |_action, _param| {
            if let Some(lock) = controller_weak.upgrade()
                && let Ok(mut this) = lock.try_borrow_mut()
            {
                this.dispatch_noteless(Action::About);
            }
        });
        window.add_action(&action);
    }

    // `win.ctx-run(id)`: activated by the context menu items; runs the
    // command through the controller (see `run_context_command`).
    {
        let controller_weak = Rc::downgrade(&controller);
        let action = gio::SimpleAction::new("ctx-run", Some(glib::VariantTy::STRING));
        action.connect_activate(move |_action, param| {
            let Some(id) = param.and_then(|p| p.str().map(str::to_owned)) else {
                return;
            };
            if let Some(lock) = controller_weak.upgrade()
                && let Ok(mut this) = lock.try_borrow_mut()
            {
                this.run_context_command(&id);
            }
        });
        window.add_action(&action);
    }

    // Mouse side buttons (8 = back, 9 = forward): history like `H`/`L`
    // and the touchpad swipes. Capture phase on the window so they work
    // over every pane; any other button is explicitly denied so this
    // gesture never competes with the regular click handling.
    {
        let controller_weak = Rc::downgrade(&controller);
        let nav = gtk::GestureClick::new();
        nav.set_button(0);
        nav.set_propagation_phase(gtk::PropagationPhase::Capture);
        nav.connect_pressed(move |gesture, _n_press, _x, _y| {
            let action = match gesture.current_button() {
                8 => Action::Back,
                9 => Action::Forward,
                _ => {
                    gesture.set_state(gtk::EventSequenceState::Denied);
                    return;
                }
            };
            gesture.set_state(gtk::EventSequenceState::Claimed);
            if let Some(lock) = controller_weak.upgrade()
                && let Ok(mut this) = lock.try_borrow_mut()
                && this.open_dialogs == 0
            {
                this.run_action(action);
            }
        });
        window.add_controller(nav);
    }

    // Location bar focus-out (a click into the list, a tab, the parent
    // column after Ctrl+L): leave location mode. Before, the flag stayed
    // set and every key went to the hidden entry. Revert the text to
    // the cwd. During a commit/Escape the controller is borrowed and
    // the flag is already cleared, so `try_borrow_mut` failing is fine.
    {
        let controller_weak = Rc::downgrade(&controller);
        let entry = controller.borrow().path_entry.clone();
        // A focus controller, not a focus property: the entry's internal
        // GtkText holds the focus, `leave` fires when it leaves the
        // entry's whole subtree.
        let focus = gtk::EventControllerFocus::new();
        focus.connect_leave(move |_| {
            if let Some(lock) = controller_weak.upgrade()
                && let Ok(mut this) = lock.try_borrow_mut()
                && this.location_active
            {
                this.location_active = false;
                this.revert_location();
                this.sync_ui();
            }
        });
        entry.add_controller(focus);
    }

    // The GtkSourceView buffer paints its background and token colors
    // from the style scheme; the default scheme is light, so a dark
    // theme would leave a white box in the preview pane. Follow the
    // effective libadwaita color scheme and re-apply on every switch.
    adw::StyleManager::default().connect_dark_notify({
        let controller_weak = Rc::downgrade(&controller);
        move |_manager| {
            let Some(ctl_lock) = controller_weak.upgrade() else {
                return;
            };
            if let Ok(mut ctl) = ctl_lock.try_borrow_mut() {
                ctl.apply_preview_style();
            }
        }
    });

    // Install the click gesture on the row widget from the shared factory.
    // We build a fresh sub-factory whose setup glues the controller access
    // into a weak — callbacks over weak, so no RefCell cycle.
    // The existing factory is static (connect_setup without controller);
    // we add a connect_setup with a controller-contextualized factory.
    // That is fine afterwards: connect_setup is called again per row widget.
    install_row_click_gesture_in_factory(&factory, Rc::downgrade(&controller));

    // Drag & drop (minimum version):
    //  - DragSource on every ListPage: drag the cursor item as text/uri-list
    //    out (multi-selection deliberately omitted).
    //  - DropTarget on every ListPage: accept text/uri-list, copy files
    //    into cwd (not move — we don't ask first).
    //  Session-AGENTS.md says: weak references, try_borrow_mut.
    for (page_idx, page) in list_pages.iter().enumerate() {
        // ---- DragSource ----
        let drag_source = gtk::DragSource::new();
        drag_source.set_actions(gdk::DragAction::COPY);
        let controller_weak = Rc::downgrade(&controller);
        drag_source.connect_prepare(move |_src, _x, _y| {
            let ctl_lock = controller_weak.upgrade()?;
            let mut ctl = ctl_lock.try_borrow_mut().ok()?;
            // Only on the active page is drag meaningful — on the
            // inactive one there is no visible feedback and the cursor
            // points elsewhere.
            if ctl.active_page != page_idx {
                return None;
            }
            // Hierarchy (Yazi parity: marks ARE the selection):
            //   1) Space/visual marks present → ALWAYS all marks,
            //      no matter which row the drag starts on. A drag
            //      does not implicitly change the existing marks.
            //   2) No marks + mouse press → the row under the mouse
            //   3) No marks + no mouse press → keyboard cursor
            let press_pos = ctl.drag_press_pos.take(); // verbrauchen
            let paths: Vec<std::path::PathBuf> = if !ctl.state.selected.is_empty() {
                ctl.state
                    .selected
                    .iter()
                    .filter_map(|&idx| ctl.state.entries.get(idx))
                    .map(|e| e.path.clone())
                    .collect()
            } else if let Some(press_pos) = press_pos {
                ctl.state
                    .visible_entry(press_pos)
                    .map(|e| vec![e.path.clone()])?
            } else {
                ctl.state.current().map(|e| vec![e.path.clone()])?
            };
            if paths.is_empty() {
                return None;
            }
            drop(ctl);
            // text/uri-list per RFC 2483: one URI per line, CRLF-terminated,
            // comment lines with # possible (none here).
            let mut payload = String::new();
            for path in &paths {
                let uri = glib::filename_to_uri(path, None).ok()?;
                payload.push_str(&uri);
                payload.push_str("\r\n");
            }
            let bytes = glib::Bytes::from(payload.as_bytes());
            Some(gdk::ContentProvider::for_bytes("text/uri-list", &bytes))
        });
        // Custom drag icon deliberately omitted: correct icon setup with
        // WidgetPaintable is error-prone (realize status); the system
        // default icon is fine for the minimum version.
        page.view.add_controller(drag_source);

        // ---- DropTarget ----
        // We accept text/uri-list as gdk::FileList — that is the
        // usual content type when GNOME apps drag files. As soon as
        // something else (plain string URIs) arrives, the value
        // extract fails — we simply let the drop fail then.
        let drop_target = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
        let controller_weak = Rc::downgrade(&controller);
        drop_target.connect_drop(move |_t, value, _x, _y| {
            let Ok(file_list) = value.get::<gdk::FileList>() else {
                return false;
            };
            let Some(ctl_lock) = controller_weak.upgrade() else {
                return false;
            };
            // Only on the active page: the hidden background view of the
            // other tab must not accept drops (a tab switch mid-drag
            // would otherwise copy into that tab's cwd).
            let Ok(mut ctl) = ctl_lock.try_borrow_mut() else {
                return false;
            };
            if ctl.active_page != page_idx {
                return false;
            }
            let mut sources = Vec::new();
            for file in file_list.files() {
                if let Some(src) = file.path() {
                    sources.push(src);
                }
            }
            if sources.is_empty() {
                return false;
            }
            // Drop-in is a copy of the dropped files into the current
            // directory — exactly what yank/paste does, so it runs as
            // the same FileOps task (directory drops work via
            // copy_tree, the main loop never blocks, skips and errors
            // surface as toast + task record instead of silent `fs::copy`
            // failures on the main thread).
            let dst = ctl.state.cwd.clone();
            ctl.run_paste(sources, dst, false, false);
            true
        });
        // Visual feedback: DropTargetHighlighter is the default handler.
        // A CSS indicator style in .zuki-drop-hover would be a nice-to-have;
        // we trust GTK's default highlight.
        page.view.add_controller(drop_target);

        // ---- Context menu (right click) ----
        // On a row: item menu for that entry (or the selection it is
        // part of); on the empty area: background menu. Same
        // active-page guard as the drag controllers.
        let ctx_click = gtk::GestureClick::new();
        ctx_click.set_button(gdk::BUTTON_SECONDARY);
        let controller_weak = Rc::downgrade(&controller);
        ctx_click.connect_pressed(move |gesture, _n_press, x, y| {
            let Some(ctl_lock) = controller_weak.upgrade() else {
                return;
            };
            let Ok(mut ctl) = ctl_lock.try_borrow_mut() else {
                return;
            };
            if ctl.active_page != page_idx {
                return;
            }
            gesture.set_state(gtk::EventSequenceState::Claimed);
            let pos = gesture
                .widget()
                .and_then(|view| row_position_at(&view, x, y));
            ctl.open_context_menu(pos, Some((x, y)));
        });
        page.view.add_controller(ctx_click);

        // ---- Middle click on a folder: open it in a new tab ----
        let mid_click = gtk::GestureClick::new();
        mid_click.set_button(gdk::BUTTON_MIDDLE);
        let controller_weak = Rc::downgrade(&controller);
        mid_click.connect_pressed(move |gesture, _n_press, x, y| {
            let Some(ctl_lock) = controller_weak.upgrade() else {
                return;
            };
            let Ok(mut ctl) = ctl_lock.try_borrow_mut() else {
                return;
            };
            if ctl.active_page != page_idx {
                return;
            }
            let folder = gesture
                .widget()
                .and_then(|view| row_position_at(&view, x, y))
                .and_then(|pos| ctl.state.visible_entry(pos))
                .filter(|entry| entry.is_dir())
                .map(|entry| entry.path.clone());
            if let Some(folder) = folder {
                gesture.set_state(gtk::EventSequenceState::Claimed);
                ctl.run_action(Action::TabOpen(folder));
            }
        });
        page.view.add_controller(mid_click);
    }

    // Wire the find prompt signals once. Background: `open()` resets
    // the entry text, which synchronously fires `changed` — if we installed
    // the handler in `open_find_prompt`, it would still run in the same
    // stack as the triggering `handle_key` and touch an already locked
    // RefCell (panic). Defensive outwards: `try_borrow_mut` everywhere.
    // Wire the inline prompt once. Background: `open()` sets the
    // entry text, which synchronously fires `changed` — if we installed
    // the handler only on open, it would still run in the same stack as
    // the triggering `handle_key` and touch an already locked RefCell
    // (panic). Defensive outwards: `try_borrow_mut` everywhere.
    {
        let entry = inline_prompt_handle.entry().clone();
        let weak = Rc::downgrade(&controller);
        entry.connect_changed(move |entry| {
            let query = entry.text().to_string();
            let Some(lock) = weak.upgrade() else {
                return;
            };
            let Ok(mut this) = lock.try_borrow_mut() else {
                return;
            };
            match this.inline_prompt_kind {
                PromptKind::FindForward => {
                    this.dispatch_noteless(Action::Find {
                        query,
                        previous: false,
                    });
                }
                PromptKind::FindPrevious => {
                    this.dispatch_noteless(Action::Find {
                        query,
                        previous: true,
                    });
                }
                PromptKind::Filter => {
                    let filter_query = if query.is_empty() { None } else { Some(query) };
                    this.dispatch_noteless(Action::Filter {
                        query: filter_query,
                    });
                    // The visible list changed — refresh needed.
                    this.refresh_list();
                    this.request_preview();
                }
                // Rename has no live update — the name only goes into
                // the reducer with Enter (see connect_activate).
                PromptKind::TabRename => {}
                // The shell prompt also has no live update — only
                // Enter executes the typed command.
                PromptKind::Shell => {}
                // Compress prompt: no live update — only Enter
                // commits the name.
                PromptKind::Compress => {}
            }
        });

        let weak = Rc::downgrade(&controller);
        entry.connect_activate(move |entry| {
            let Some(lock) = weak.upgrade() else {
                return;
            };
            let Ok(mut this) = lock.try_borrow_mut() else {
                return;
            };
            // Enter in the rename prompt: commit the text before we close.
            // Empty text triggers a reset to the
            // automatic cwd title in the reducer (Yazi behavior).
            if this.inline_prompt_kind == PromptKind::TabRename {
                let name = entry.text().to_string();
                this.dispatch_noteless(Action::TabRenameCommit(name));
            }
            // Enter in the shell prompt: execute the entered command
            // (empty = just close, execute nothing).
            if this.inline_prompt_kind == PromptKind::Shell {
                let command = entry.text().to_string();
                if !command.trim().is_empty() {
                    this.dispatch_noteless(Action::Shell { command });
                }
            }
            // Enter in the compress prompt: commit the name (empty = cancel).
            if this.inline_prompt_kind == PromptKind::Compress {
                let name = entry.text().to_string();
                if !name.trim().is_empty() {
                    let archive = PathBuf::from(name.trim());
                    this.dispatch_noteless(Action::Compress { archive });
                }
            }
            this.inline_prompt.close();
            this.list_pages[this.active_page].view.grab_focus();
        });

        // Esc inside the entry: close the prompt. For Find, clear the state;
        // for Filter, restore the full list.
        let key_controller = gtk::EventControllerKey::new();
        key_controller.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&controller);
        key_controller.connect_key_pressed(move |_, key, _, _| {
            if key != gdk4::Key::Escape {
                return glib::Propagation::Proceed;
            }
            let Some(lock) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let Ok(mut this) = lock.try_borrow_mut() else {
                return glib::Propagation::Proceed;
            };
            let kind = this.inline_prompt_kind;
            this.inline_prompt.close();
            match kind {
                PromptKind::FindForward | PromptKind::FindPrevious => {
                    this.state.find_last = None;
                    this.set_status(t0("y-find-cancelled"));
                }
                PromptKind::Filter => {
                    // Filter cancel: restore the full list.
                    this.dispatch_noteless(Action::Filter { query: None });
                    this.refresh_list();
                    this.request_preview();
                    this.set_status(t0("y-filter-cleared"));
                }
                // Rename cancel: commit nothing, just close.
                PromptKind::TabRename => {}
                // Shell cancel (Esc): execute nothing, just close.
                PromptKind::Shell => {}
                // Compress cancel (Esc): execute nothing, just close.
                PromptKind::Compress => {}
            }
            this.list_pages[this.active_page].view.grab_focus();
            glib::Propagation::Stop
        });
        entry.add_controller(key_controller);
    }

    // Collect directory results and previews on the main context.
    {
        let controller = Rc::downgrade(&controller);
        glib::timeout_add_local(Duration::from_millis(8), move || {
            let Some(controller) = controller.upgrade() else {
                return glib::ControlFlow::Break;
            };
            // try_borrow_mut (project rule for callbacks): if the
            // controller is busy (a nested main-loop iteration), the
            // messages simply wait for the next tick.
            let Ok(mut controller) = controller.try_borrow_mut() else {
                return glib::ControlFlow::Continue;
            };
            while let Ok(message) = rx.try_recv() {
                controller.on_worker_message(message);
            }
            // Coalescing: if batches are left over, append them once.
            controller.flush_listing_batches();
            controller.check_sequence_timeout();
            glib::ControlFlow::Continue
        });
    }

    for (index, page) in list_pages.iter().enumerate() {
        let selection_controller = controller.clone();
        let updating = updating.clone();
        page.selection.connect_selected_notify(move |selection| {
            if updating.get() {
                return;
            }
            let Ok(mut controller) = selection_controller.try_borrow_mut() else {
                return;
            };
            if controller.active_page != index {
                return;
            }
            controller.on_selection(selection.selected());
        });

        let activate_controller = controller.clone();
        page.view.connect_activate(move |_, position| {
            let Ok(mut controller) = activate_controller.try_borrow_mut() else {
                return;
            };
            if controller.active_page != index {
                return;
            }
            controller.activate(position);
        });
    }

    {
        let controller = controller.clone();
        let updating = updating.clone();
        parent_selection.connect_selected_notify(move |selection| {
            if updating.get() {
                return;
            }
            let Ok(mut controller) = controller.try_borrow_mut() else {
                return;
            };
            controller.on_parent_selection(selection.selected());
        });
    }

    for (button, action) in [
        (&back_button, Action::Back),
        (&forward_button, Action::Forward),
        (&reload_button, Action::Reload),
        (&hidden_button, Action::ToggleHidden),
    ] {
        let controller = controller.clone();
        button.connect_clicked(move |_| {
            let Ok(mut controller) = controller.try_borrow_mut() else {
                return;
            };
            controller.run_action(action.clone());
        });
    }

    let key_controller = gtk::EventControllerKey::new();
    key_controller.set_propagation_phase(gtk::PropagationPhase::Capture);
    {
        let controller = controller.clone();
        key_controller.connect_key_pressed(move |_, keyval, _, modifiers| {
            let handled = controller
                .try_borrow_mut()
                .map(|mut controller| controller.handle_key(keyval, modifiers))
                .unwrap_or(false);
            if handled {
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
    }
    window.add_controller(key_controller);

    {
        let controller = Rc::downgrade(&controller);
        window.connect_close_request(move |_| {
            // `close_request` can be triggered synchronously when we
            // ourselves call `window.close()` from an action handler —
            // the controller is then already borrowed (RefCell borrow).
            // We clean up jobs here only if we get the borrow; otherwise
            // that happens on controller drop anyway. `try_borrow`
            // prevents the RefCell crash.
            if let Some(ctrl) = controller.upgrade()
                && let Ok(mut controller) = ctrl.try_borrow_mut()
            {
                if let Some(job) = controller.preview_job.take() {
                    job.cancel();
                }
                if let Some(job) = controller.listing_job.take() {
                    job.cancel();
                }
                if let Some(job) = controller.parent_job.take() {
                    job.cancel();
                }
            }
            glib::Propagation::Proceed
        });
    }

    {
        let mut controller = controller.borrow_mut();
        controller.refresh_list();
        controller.sync_ui();
        controller.start_initial_load();
        // Config/keymap problems: a desktop launch never shows stderr,
        // so a typo would silently leave a setting at its default.
        controller.config_problems = options.startup_problems.len();
        if let Some(first) = options.startup_problems.first() {
            let text = t(
                "y-config-problems",
                &[
                    ("n", Value::num(options.startup_problems.len() as i64)),
                    ("first", Value::str(first.clone())),
                ],
            );
            controller.show_toast(&text, true);
        }
    }

    if let Some(millis) = options.smoke_ms {
        let app = app.clone();
        let controller = Rc::downgrade(&controller);
        glib::timeout_add_local_once(Duration::from_millis(millis), move || {
            if let Some(controller) = controller.upgrade() {
                controller.borrow().smoke_report();
            }
            app.quit();
        });
    }

    for (index, event) in options.smoke_keys.into_iter().enumerate() {
        let controller = Rc::downgrade(&controller);
        // Shift+character (e.g. `<S-7>` on a DE layout for '/'): GDK would in
        // reality deliver the shifted keyval '/' plus SHIFT. We simulate:
        // if the character can be "reached" via Shift, send the shifted
        // character plus the SHIFT modifier directly — as a real
        // keyboard would do it.
        let (keyval_raw, modifiers) = match event {
            KeyEvent {
                key: Key::Char(c),
                mods,
            } if mods.contains(Modifiers::SHIFT) && c.is_ascii_digit() => {
                // Layout-independent digit→shifted-character table (common in DE/US).
                let shifted = match c {
                    '1' => '!',
                    '2' => '"',
                    '3' => '$',
                    '4' => '$',
                    '5' => '%',
                    '6' => '&',
                    '7' => '/',
                    '8' => '(',
                    '9' => ')',
                    '0' => '=',
                    _ => c,
                };
                (shifted as u32, mods_to_gdk(mods))
            }
            _ => (to_keyval(event), mods_to_gdk(event.mods)),
        };
        // SAFETY: `to_keyval` returns a valid `GDK_KEY_*` keyval;
        // `Key` is only a newtype around exactly this value.
        let keyval = unsafe { gdk::Key::from_glib(keyval_raw) };
        // Larger interval so reloads between sequential
        // bindings (e.g. y → l → p) can kick in.
        let delay = Duration::from_millis(350 + index as u64 * 450);
        glib::timeout_add_local_once(delay, move || {
            let Some(controller_lock) = controller.upgrade() else {
                return;
            };
            // Catch the search-dialog-specific case BEFORE the general
            // "dialog_open + Enter → AlertDialog default" rule kicks in —
            // otherwise a search Enter would never get its hit.
            let search_active = controller_lock
                .try_borrow()
                .map(|c| c.active_search.is_some())
                .unwrap_or(false);
            // Zoxide prompt open? Its keys are injected the same way
            // (the prompt's own EventControllerKey never sees them).
            let zoxide_active = controller_lock
                .try_borrow()
                .map(|c| c.zoxide_dialog.is_some())
                .unwrap_or(false);
            // Jump prompt open? Same injection treatment (the prompt's
            // own EventControllerKey never sees the smoke keys either).
            let jump_active = controller_lock
                .try_borrow()
                .map(|c| c.jump_dialog.is_some())
                .unwrap_or(false);
            // Path prompt open (rename `r` / create)? Same injection
            // treatment: characters type the new name, Enter runs the
            // prompt's confirm closure, Esc closes.
            let path_active = controller_lock
                .try_borrow()
                .map(|c| c.path_prompt.is_some())
                .unwrap_or(false);
            // File-info dialog (`i`) open? Then Esc/Enter/w close
            // the dialog. Catch before the general "dialog_open + Enter" rule,
            // otherwise `confirm_active_take_and_choose_default`
            // would eat the Enter (the remove-confirm handles are None then,
            // nothing visible would happen — the dialog would stay open).
            let fileinfo_active = controller_lock
                .try_borrow()
                .map(|c| c.active_fileinfo.is_some())
                .unwrap_or(false);
            // Context menu open? The popover's own keyboard navigation
            // never sees injected keys: Esc closes it, a digit 1–9
            // activates the n-th offered item through the real
            // `win.ctx-run` action (smoke-only shortcut).
            let context = controller_lock.try_borrow().ok().and_then(|c| {
                c.context_menu.as_ref().map(|h| {
                    (
                        h.popover.clone(),
                        h.sections
                            .iter()
                            .flatten()
                            .map(|cmd| cmd.id())
                            .collect::<Vec<_>>(),
                        c.window.clone(),
                    )
                })
            });
            if let Some((popover, ids, window)) = context {
                let digit = keyval
                    .to_unicode()
                    .and_then(|ch| ch.to_digit(10))
                    .filter(|d| (1..=9).contains(d));
                if keyval == gdk::Key::Escape {
                    glib::idle_add_local_once(move || popover.popdown());
                } else if let Some(id) = digit.and_then(|d| ids.get(d as usize - 1)).copied() {
                    glib::idle_add_local_once(move || {
                        popover.popdown();
                        let _ = gtk::prelude::WidgetExt::activate_action(
                            &window,
                            "win.ctx-run",
                            Some(&id.to_variant()),
                        );
                    });
                }
                return;
            }
            // Help screen (`~`) open? Then Esc closes the dialog and
            // <C-n>/<C-p> scroll it (Emacs convention). The dialog's
            // own handlers never see the injected keys, so route both
            // explicitly (via idle, so the `connect_closed` cleanup
            // can `try_borrow_mut`).
            let help_active = controller_lock
                .try_borrow()
                .map(|c| c.help_dialog.is_some())
                .unwrap_or(false);
            if help_active && keyval == gdk::Key::Escape {
                let dialog = controller_lock
                    .try_borrow()
                    .ok()
                    .and_then(|c| c.help_dialog.clone());
                if let Some(dialog) = dialog {
                    glib::idle_add_local_once(move || {
                        dialog.close();
                    });
                }
                return;
            }
            // <C-n>/<C-p> (Emacs) and j/k + J/K (Vi/shifted) scroll the list.
            let help_scroll_key = {
                let ctrl = modifiers.contains(gdk::ModifierType::CONTROL_MASK);
                (matches!(keyval, gdk::Key::n | gdk::Key::p) && ctrl)
                    || (matches!(
                        keyval,
                        gdk::Key::j | gdk::Key::k | gdk::Key::J | gdk::Key::K
                    ) && !ctrl)
            };
            if help_active && help_scroll_key {
                let adj = controller_lock
                    .try_borrow()
                    .ok()
                    .and_then(|c| c.help_scroll_adj.clone());
                let delta = if matches!(keyval, gdk::Key::n | gdk::Key::j | gdk::Key::J) {
                    HELP_SCROLL_STEP
                } else {
                    -HELP_SCROLL_STEP
                };
                if let Some(adj) = adj {
                    glib::idle_add_local_once(move || {
                        let max = (adj.upper() - adj.page_size()).max(0.0);
                        adj.set_value((adj.value() + delta).clamp(0.0, max));
                    });
                }
                return;
            }
            if fileinfo_active
                && (keyval == gdk::Key::Escape
                    || keyval == gdk::Key::Return
                    || keyval == gdk::Key::KP_Enter
                    || keyval == gdk::Key::ISO_Enter
                    || keyval == gdk::Key::w)
            {
                // Don't hold a borrow_mut: close fires `closed` synchronously,
                // whose cleanup needs try_borrow_mut on the same RefCell.
                let handles = controller_lock
                    .try_borrow()
                    .ok()
                    .and_then(|c| c.active_fileinfo.clone());
                if let Some(handles) = handles {
                    let dialog = handles.dialog.clone();
                    glib::idle_add_local_once(move || {
                        dialog.close();
                    });
                }
                return;
            }
            // Modal dialog (remove/confirm/etc.) open + Enter? Then the
            // default response is meant — smoke does not inject into the
            // real input system, so we route Enter directly to the dialog.
            let dialog_open = controller_lock
                .try_borrow()
                .map(|c| {
                    c.open_dialogs > 0
                        && c.active_search.is_none()
                        && c.active_fileinfo.is_none()
                        && c.zoxide_dialog.is_none()
                        && c.jump_dialog.is_none()
                        && c.path_prompt.is_none()
                })
                .unwrap_or(false);
            if dialog_open
                && (keyval == gdk::Key::Return
                    || keyval == gdk::Key::KP_Enter
                    || keyval == gdk::Key::ISO_Enter)
            {
                // Find the topmost visible modal alert dialog and
                // activate its default response ("remove" for the remove
                // confirm, otherwise the default in general). List toplevels
                // from the front and filter: adw::AlertDialog is no gtk::Window, but
                // ChoiceDialog/AlertDialog sit as adw::Dialog/WL
                // ahead — we deliberately hand the alert dialog of the
                // remove confirm its own object in the controller that
                // is easier to grab.
                let mut ctl = controller_lock.borrow_mut();
                ctl.confirm_active_take_and_choose_default();
                return;
            }
            // Inline prompt open? Then smoke keys go to the entry (simulates
            // real typing); only when it is closed does handle_key apply again.
            let prompt_open = controller_lock
                .try_borrow()
                .map(|c| c.inline_prompt.is_open())
                .unwrap_or(false);
            // Search dialog open? (set above). Then smoke keys go to its
            // handles (Esc → close; characters → into the query entry; Enter →
            // row activation via Action::SearchSelect). The EventControllerKey
            // in the dialog never sees the smoke keys because we
            // inject directly.
            if search_active {
                // No borrow_mut on the controller here! Otherwise
                // try_borrow_mut() in the connect_closed callback would fail (the
                // same RefCell, synchronous signal) and the dialog would remain
                // counted in state. We clone the handles and dispatch
                // the actual action via idle_add after the borrow
                // release.
                let handles = controller_lock
                    .try_borrow()
                    .ok()
                    .and_then(|c| c.active_search.clone());
                let Some(handles) = handles else {
                    return;
                };
                match keyval {
                    gdk::Key::Escape => {
                        let dialog = handles.dialog.clone();
                        glib::idle_add_local_once(move || {
                            dialog.close();
                        });
                        return;
                    }
                    gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::ISO_Enter => {
                        let row = handles
                            .list
                            .selected_row()
                            .or_else(|| handles.list.row_at_index(0));
                        let mut sel: Option<(std::path::PathBuf, bool)> = None;
                        if let Some(row) = row {
                            let hits_g = handles.hits.borrow();
                            if let Some(hit) = hits_g.get(row.index() as usize) {
                                sel = Some((hit.path.clone(), hit.path.is_dir()));
                            }
                        }
                        let dialog = handles.dialog.clone();
                        if let Some((path, is_dir)) = sel {
                            glib::idle_add_local_once(move || {
                                dialog.close();
                                // Dispatch AFTER close — the closed callback must
                                // release the controller first.
                                if let Some(lock) = controller.upgrade()
                                    && let Ok(mut c) = lock.try_borrow_mut()
                                {
                                    c.dispatch_noteless(Action::SearchSelect { path, is_dir });
                                }
                            });
                        } else {
                            glib::idle_add_local_once(move || {
                                dialog.close();
                            });
                        }
                        return;
                    }
                    gdk::Key::BackSpace => {
                        let entry = handles.entry.clone();
                        if entry.selection_bounds().is_some() {
                            entry.delete_selection();
                        } else {
                            let pos = entry.position();
                            if pos > 0 {
                                entry.delete_text(pos - 1, pos);
                                entry.set_position(pos - 1);
                            }
                        }
                        return;
                    }
                    _ => {
                        if let Some(c) = keyval.to_unicode()
                            && !c.is_control()
                        {
                            let entry = handles.entry.clone();
                            if entry.selection_bounds().is_some() {
                                entry.delete_selection();
                            }
                            // Keep the cursor right after the inserted character (like
                            // real typing); jumping to the end appended later keys after
                            // a preselected extension (`r` + `new` gave `n.txtew`).
                            let mut pos = entry.position();
                            entry.insert_text(&c.to_string(), &mut pos);
                            entry.set_position(pos);
                        }
                        return;
                    }
                }
            }
            // Zoxide prompt open? Then smoke keys go to its entry like
            // a real session: Esc closes, Enter jumps to the selected
            // hit (or the first row), characters type the query.
            if zoxide_active {
                let (zdialog, zentry, zlist, zresults) = controller_lock
                    .try_borrow()
                    .ok()
                    .map(|c| {
                        (
                            c.zoxide_dialog.clone(),
                            c.zoxide_entry.clone(),
                            c.zoxide_list.clone(),
                            c.zoxide_results.clone(),
                        )
                    })
                    .unwrap_or((None, None, None, Rc::new(RefCell::new(Vec::new()))));
                let Some(zdialog) = zdialog else {
                    return;
                };
                match keyval {
                    gdk::Key::Escape => {
                        glib::idle_add_local_once(move || {
                            zdialog.close();
                        });
                        return;
                    }
                    gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::ISO_Enter => {
                        // Mirror the prompt's own Enter handler: the
                        // selected row, or the first row when nothing
                        // is selected.
                        let path = zlist
                            .as_ref()
                            .and_then(|l| l.selected_row().or_else(|| l.row_at_index(0)))
                            .and_then(|row| {
                                zresults
                                    .borrow()
                                    .get(row.index() as usize)
                                    .map(|e| PathBuf::from(e.path.clone()))
                            });
                        glib::idle_add_local_once(move || {
                            zdialog.close();
                            // Dispatch AFTER close — the closed callback's
                            // cleanup must release the controller first.
                            if let Some(lock) = controller.upgrade()
                                && let Ok(mut this) = lock.try_borrow_mut()
                                && let Some(path) = path
                            {
                                this.dispatch_noteless(Action::ZoxideJump(path));
                            }
                        });
                        return;
                    }
                    gdk::Key::BackSpace => {
                        let Some(entry) = zentry else {
                            return;
                        };
                        if entry.selection_bounds().is_some() {
                            entry.delete_selection();
                        } else {
                            let pos = entry.position();
                            if pos > 0 {
                                entry.delete_text(pos - 1, pos);
                                entry.set_position(pos - 1);
                            }
                        }
                        return;
                    }
                    _ => {
                        if let Some(entry) = zentry
                            && let Some(c) = keyval.to_unicode()
                            && !c.is_control()
                        {
                            if entry.selection_bounds().is_some() {
                                entry.delete_selection();
                            }
                            // Keep the cursor right after the inserted character (like
                            // real typing); jumping to the end appended later keys after
                            // a preselected extension (`r` + `new` gave `n.txtew`).
                            let mut pos = entry.position();
                            entry.insert_text(&c.to_string(), &mut pos);
                            entry.set_position(pos);
                        }
                        return;
                    }
                }
            }
            // Jump prompt open? Inject like the zoxide prompt: Esc
            // closes, Enter activates the selected (or first) row,
            // characters type the filter query.
            if jump_active {
                let (jdialog, jentry, jlist) = controller_lock
                    .try_borrow()
                    .ok()
                    .map(|c| {
                        (
                            c.jump_dialog.clone(),
                            c.jump_entry.clone(),
                            c.jump_list.clone(),
                        )
                    })
                    .unwrap_or((None, None, None));
                let Some(jdialog) = jdialog else {
                    return;
                };
                match keyval {
                    gdk::Key::Escape => {
                        glib::idle_add_local_once(move || {
                            jdialog.close();
                        });
                        return;
                    }
                    gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::ISO_Enter => {
                        // The row-activated handler resolves the path
                        // and dispatches Action::JumpTo — the prompt's
                        // real Enter path (row.activate() emits the
                        // list's row-activated signal without needing
                        // real focus).
                        let row = jlist
                            .as_ref()
                            .and_then(|l| l.selected_row().or_else(|| l.row_at_index(0)));
                        if let Some(row) = row {
                            row.activate();
                        }
                        return;
                    }
                    gdk::Key::BackSpace => {
                        let Some(entry) = jentry else {
                            return;
                        };
                        if entry.selection_bounds().is_some() {
                            entry.delete_selection();
                        } else {
                            let pos = entry.position();
                            if pos > 0 {
                                entry.delete_text(pos - 1, pos);
                                entry.set_position(pos - 1);
                            }
                        }
                        return;
                    }
                    _ => {
                        if let Some(entry) = jentry
                            && let Some(c) = keyval.to_unicode()
                            && !c.is_control()
                        {
                            if entry.selection_bounds().is_some() {
                                entry.delete_selection();
                            }
                            // Keep the cursor right after the inserted character (like
                            // real typing); jumping to the end appended later keys after
                            // a preselected extension (`r` + `new` gave `n.txtew`).
                            let mut pos = entry.position();
                            entry.insert_text(&c.to_string(), &mut pos);
                            entry.set_position(pos);
                        }
                        return;
                    }
                }
            }
            // Path prompt open (rename `r` / create)? Inject like the
            // zoxide prompt: Esc closes, Enter runs the prompt's
            // confirm closure (its real Enter path), characters type
            // the new name.
            if path_active {
                let (ppdialog, pentry) = controller_lock
                    .try_borrow()
                    .ok()
                    .and_then(|c| c.path_prompt.clone())
                    .map(|h| (Some(h.dialog), Some(h.entry)))
                    .unwrap_or((None, None));
                let Some(ppdialog) = ppdialog else {
                    return;
                };
                match keyval {
                    gdk::Key::Escape => {
                        glib::idle_add_local_once(move || {
                            ppdialog.close();
                        });
                        return;
                    }
                    gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::ISO_Enter => {
                        // The prompt's real confirm closure (the one the
                        // entry's activate handler calls) — `entry.activate()`
                        // is unreliable in smoke (focus/context dependency).
                        if let Some(h) = controller_lock
                            .try_borrow()
                            .ok()
                            .and_then(|c| c.path_prompt.clone())
                        {
                            let text = h.entry.text().to_string();
                            let confirm = h.confirm;
                            glib::idle_add_local_once(move || {
                                ppdialog.close();
                                // Dispatch AFTER close — the closed
                                // callback must release the controller
                                // first.
                                if let Some(lock) = controller.upgrade()
                                    && let Ok(mut this) = lock.try_borrow_mut()
                                {
                                    confirm(&mut this, text);
                                }
                            });
                        }
                        return;
                    }
                    gdk::Key::BackSpace => {
                        let Some(entry) = pentry else {
                            return;
                        };
                        if entry.selection_bounds().is_some() {
                            entry.delete_selection();
                        } else {
                            let pos = entry.position();
                            if pos > 0 {
                                entry.delete_text(pos - 1, pos);
                                entry.set_position(pos - 1);
                            }
                        }
                        return;
                    }
                    _ => {
                        if let Some(entry) = pentry
                            && let Some(c) = keyval.to_unicode()
                            && !c.is_control()
                        {
                            if entry.selection_bounds().is_some() {
                                entry.delete_selection();
                            }
                            // Keep the cursor right after the inserted character (like
                            // real typing); jumping to the end appended later keys after
                            // a preselected extension (`r` + `new` gave `n.txtew`).
                            let mut pos = entry.position();
                            entry.insert_text(&c.to_string(), &mut pos);
                            entry.set_position(pos);
                        }
                        return;
                    }
                }
            }
            if prompt_open {
                let entry = controller_lock.borrow().inline_prompt.entry().clone();
                if keyval == gdk::Key::Escape {
                    let mut ctl = controller_lock.borrow_mut();
                    let kind = ctl.inline_prompt_kind;
                    ctl.inline_prompt.close();
                    match kind {
                        PromptKind::FindForward | PromptKind::FindPrevious => {
                            ctl.state.find_last = None;
                            ctl.set_status(t0("y-find-cancelled"));
                        }
                        PromptKind::Filter => {
                            ctl.dispatch_noteless(Action::Filter { query: None });
                            ctl.refresh_list();
                            ctl.request_preview();
                            ctl.set_status(t0("y-filter-cleared"));
                        }
                        // Rename cancel in smoke: commit nothing.
                        PromptKind::TabRename => {}
                        // Shell cancel in smoke: execute nothing.
                        PromptKind::Shell => {}
                        // Compress cancel in smoke: execute nothing.
                        PromptKind::Compress => {}
                    }
                    ctl.list_pages[ctl.active_page].view.grab_focus();
                    return;
                }
                if keyval == gdk::Key::Return
                    || keyval == gdk::Key::KP_Enter
                    || keyval == gdk::Key::ISO_Enter
                {
                    // entry.activate() does not work reliably in the smoke test
                    // (focus/context dependency). Close directly —
                    // but first trigger the same effect as the real
                    // activate handler: rename commits the text.
                    let mut ctl = controller_lock.borrow_mut();
                    if ctl.inline_prompt_kind == PromptKind::TabRename {
                        let name = entry.text().to_string();
                        ctl.dispatch_noteless(Action::TabRenameCommit(name));
                    }
                    if ctl.inline_prompt_kind == PromptKind::Shell {
                        let command = entry.text().to_string();
                        if !command.trim().is_empty() {
                            ctl.dispatch_noteless(Action::Shell { command });
                        }
                    }
                    if ctl.inline_prompt_kind == PromptKind::Compress {
                        let name = entry.text().to_string();
                        if !name.trim().is_empty() {
                            let archive = PathBuf::from(name.trim());
                            ctl.dispatch_noteless(Action::Compress { archive });
                        }
                    }
                    ctl.inline_prompt.close();
                    ctl.list_pages[ctl.active_page].view.grab_focus();
                    return;
                }
                // Simulate backspace: delete the selection, otherwise the character
                // before the cursor. That covers scenarios like "rename field
                // empty + Enter = auto title" in smoke.
                if keyval == gdk::Key::BackSpace {
                    if entry.selection_bounds().is_some() {
                        entry.delete_selection();
                    } else {
                        let pos = entry.position();
                        if pos > 0 {
                            entry.delete_text(pos - 1, pos);
                            entry.set_position(pos - 1);
                        }
                    }
                    return;
                }
                if let Some(c) = keyval.to_unicode()
                    && !c.is_control()
                {
                    // Like real typing: an existing selection
                    // is replaced by the first character (rename prompt
                    // opens preselected).
                    if entry.selection_bounds().is_some() {
                        entry.delete_selection();
                    }
                    // Keep the cursor right after the inserted character (like
                    // real typing); jumping to the end appended later keys after
                    // a preselected extension (`r` + `new` gave `n.txtew`).
                    let mut pos = entry.position();
                    entry.insert_text(&c.to_string(), &mut pos);
                    entry.set_position(pos);
                }
                return;
            }
            let mut ctl = controller_lock.borrow_mut();
            ctl.handle_key(keyval, modifiers);
        });
    }

    window
}

impl Controller {
    /// Prints a compact state summary for UI smoke tests.
    fn current_page(&self) -> &ListPage {
        &self.list_pages[self.active_page]
    }

    fn smoke_report(&self) {
        let selected = self
            .state
            .current()
            .map(|entry| entry.name.as_str())
            .unwrap_or("<none>");
        // Additional selection visibility in smoke: count and list of the
        // selected basenames (keep it short).
        let sel_count = self.state.selected.len();
        let sel_names: Vec<String> = self
            .state
            .selected
            .iter()
            .take(3)
            .filter_map(|&i| self.state.entries.get(i).map(|e| e.name.clone()))
            .collect();
        let sel_preview = if sel_names.len() < sel_count {
            format!("{}…", sel_names.join("+"))
        } else {
            sel_names.join("+")
        };
        // Icon preference list of the cursor entry (most specific first);
        // which one is drawn depends on the icon theme.
        let cursor_icon = self
            .state
            .current()
            .map(|entry| icon_names(entry).join(","))
            .unwrap_or_else(|| "<none>".into());
        // Help screen: how many bindings the dialog renders (the LOADED
        // keymap — defaults + yazi import + the user's own keymap) and
        // how many of them are user-originated (non-preset source).
        // Noop bindings (yazi unbinds) are not shown and not counted.
        let (help_bindings, help_custom) = self.keymap.keymap.bindings.values().flatten().fold(
            (0usize, 0usize),
            |(total, custom), binding| {
                if binding.is_noop() {
                    return (total, custom);
                }
                let custom = custom + usize::from(!matches!(binding.source, BindingSource::Preset));
                (total + 1, custom)
            },
        );
        // Help dialog scroll position (0 = top); `<none>` while the
        // dialog is closed. Smoke-assertable proof for <C-n>/<C-p>.
        let help_scroll = self
            .help_scroll_adj
            .as_ref()
            .map(|adj| format!("{:.0}", adj.value()))
            .unwrap_or_else(|| "<none>".into());
        // Symlink target of the cursor entry (smoke check for the
        // `name -> target` listing display); `<none>` if not a symlink.
        let cursor_target = self
            .state
            .current()
            .and_then(|entry| entry.symlink_target.clone())
            .unwrap_or_else(|| "<none>".into());
        let preview_title = self.preview_title.text();
        let preview_subtitle = self.preview_subtitle.text();
        let preview_bytes = self.preview_buffer.char_count();
        let parent_cursor = self
            .parent_selected_name()
            .unwrap_or_else(|| "<none>".into());
        // File-info dialog (`i`): which entries are open (the name
        // for a single one, "N entries" for several) + how many rows
        // are filled (the placeholder counts as 1 row "…").
        let (fileinfo, fileinfo_rows) = match &self.active_fileinfo {
            Some(h) => {
                let mut n = 0u32;
                let mut child = h.rows_box.first_child();
                while let Some(c) = child {
                    n += 1;
                    child = c.next_sibling();
                }
                let name = if h.paths.len() == 1 {
                    h.paths[0]
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| h.paths[0].display().to_string())
                } else {
                    format!("{} entries", h.paths.len())
                };
                (name, n)
            }
            None => ("<none>".into(), 0u32),
        };
        let columns = format!(
            "{}/{}/{}",
            self.parent_view
                .parent()
                .map(|widget| widget.width())
                .unwrap_or(0),
            self.current_page()
                .view
                .parent()
                .map(|widget| widget.width())
                .unwrap_or(0),
            self.preview_stack.width()
        );
        eprintln!(
            "zuki-smoke: cwd={} parent_entries={} parent_cursor={} columns={} entries={} visible={} scroll={} filter={:?} cursor={} cursor_target={} selected={} sel_count={} sel={:?} hidden={} sort={:?}-{:?} status={:?} which_key={} which_key_entries={} prompt={} prompt_text={:?} preview={:?} ({}) highlight={} highlight_scheme={} page={:?} preview_scroll={} pdf_page={} preview_refreshes={} office_preview={} chars={} tabs={} active_tab={} tab_title={:?} tasks_open={} tasks={} tasks_running={} fileinfo={} fileinfo_rows={} dialogs_open={} config_problems={} status_info={:?} context_menu={} context_items={} help_bindings={} help_custom={} help_scroll={} noop_reloads={} icon={} location={:?} location_focus={} backend={} version={} clipboard={:?}",
            self.state.cwd.display(),
            self.parent_store.n_items(),
            parent_cursor,
            columns,
            self.state.entries.len(),
            self.state.visible_len(),
            self.current_page().scroll.vadjustment().value(),
            self.state.filter_query.as_deref().unwrap_or(""),
            self.state.cursor,
            cursor_target,
            selected,
            sel_count,
            sel_preview,
            self.state.show_hidden,
            self.state.sort_by,
            self.state.sort_order,
            self.state.status.text(),
            self.which_key.is_shown(),
            self.which_key.entry_count(),
            if self.inline_prompt.is_open() {
                match self.inline_prompt_kind {
                    PromptKind::FindForward => "find-fwd",
                    PromptKind::FindPrevious => "find-prev",
                    PromptKind::Filter => "filter",
                    PromptKind::TabRename => "tab-rename",
                    PromptKind::Shell => "shell",
                    PromptKind::Compress => "compress",
                }
            } else {
                "<none>"
            },
            if self.inline_prompt.is_open() {
                self.inline_prompt.entry().text().to_string()
            } else {
                String::new()
            },
            preview_title.as_str(),
            preview_subtitle.as_str(),
            // Which GtkSourceView language highlights the preview
            // ("none" = plain text) — smoke-checkable proof that the
            // language was actually applied to the buffer.
            self.preview_language.as_deref().unwrap_or("none"),
            // The style scheme that paints the preview's background —
            // empty when no scheme resolved (plain default).
            self.preview_scheme.as_deref().unwrap_or("<none>"),
            self.preview_stack.visible_child_name().as_deref(),
            // Text-preview scroll offset (yazi `seek` smoke check);
            // `<none>` on the image page (nothing to scroll).
            self.preview_view
                .vadjustment()
                .map(|adj| format!("{:.0}", adj.value()))
                .filter(|_| { self.preview_stack.visible_child_name().as_deref() == Some("text") })
                .unwrap_or_else(|| "<none>".into()),
            // PDF page position (`page/pages`, yazi `seek` smoke check);
            // `<none>` when the preview is not a PDF.
            self.preview_pdf
                .map(|pdf| match pdf.pages {
                    Some(pages) => format!("{}/{}", pdf.page, pages),
                    None => format!("{}/?", pdf.page),
                })
                .unwrap_or_else(|| "<none>".into()),
            self.preview_refreshes,
            if self.preview_limits.office {
                "on"
            } else {
                "off"
            },
            preview_bytes,
            self.state.tabs.len(),
            self.state.active_tab,
            self.state.title(),
            self.tasks_overlay.is_open(),
            self.tasks.len(),
            self.tasks.iter().filter(|t| t.running).count(),
            fileinfo,
            fileinfo_rows,
            self.open_dialogs,
            self.config_problems,
            self.info_label.text().to_string(),
            // Context menu: target + offered commands (sections `|`,
            // items `,`) — `<none>` while closed.
            match &self.context_menu {
                Some(handle) => match handle.target {
                    MenuTarget::Item => "item",
                    MenuTarget::Background => "background",
                },
                None => "<none>",
            },
            self.context_menu
                .as_ref()
                .map(|handle| {
                    handle
                        .sections
                        .iter()
                        .map(|section| section.iter().map(|c| c.id()).collect::<Vec<_>>().join(","))
                        .collect::<Vec<_>>()
                        .join("|")
                })
                .unwrap_or_else(|| "<none>".into()),
            help_bindings,
            help_custom,
            help_scroll,
            self.noop_reloads,
            cursor_icon,
            self.path_entry.text().to_string(),
            self.location_active || self.path_entry.is_focus(),
            // Which GDK backend the clipboard was written to — X11 and
            // Wayland keep separate clipboards, so this is the first
            // thing to check when a paste lands in the "wrong" place.
            // GDK's display "name" is "wayland" on Wayland but the X
            // display string (e.g. ":0") on X11 — normalize it.
            {
                let name =
                    gdk::prelude::DisplayExt::name(&gtk::prelude::WidgetExt::display(&self.window))
                        .to_string();
                if name.starts_with(':') {
                    "x11".to_string()
                } else {
                    name
                }
            },
            // Package version, shown right-aligned in the status bar.
            env!("CARGO_PKG_VERSION"),
            // Multi-line clipboard (several marked entries) must not
            // break the single-line report — escape the newlines.
            self.clipboard_text.replace('\n', "\\n"),
        );
    }

    fn start_initial_load(&mut self) {
        let effect = self.state.reload_effect();
        self.handle_effect(effect);
    }

    /// Keyboard in the Task-Manager overlay. Returns `true` if the key
    /// was consumed. The overlay is exclusive: no sequences, no
    /// Which-Key, no sequence buffer; only the keys from yazi `[tasks]`
    /// plus Esc/C-c/w for closing.
    fn handle_tasks_key(&mut self, keyval: gdk::Key, modifiers: gdk::ModifierType) -> bool {
        let rows = self.tasks.len();
        let ctrl = modifiers.contains(gdk::ModifierType::CONTROL_MASK);
        match keyval {
            gdk::Key::Escape | gdk::Key::w => {
                self.tasks_overlay.close();
                true
            }
            gdk::Key::c if ctrl => {
                self.tasks_overlay.close();
                true
            }
            // Emacs convention (`C-n`/`C-p`) as in the other dialogs.
            gdk::Key::n if ctrl => {
                self.tasks_overlay.move_selection(false, rows);
                self.render_tasks();
                true
            }
            gdk::Key::p if ctrl => {
                self.tasks_overlay.move_selection(true, rows);
                self.render_tasks();
                true
            }
            gdk::Key::j | gdk::Key::Down => {
                self.tasks_overlay.move_selection(false, rows);
                self.render_tasks();
                true
            }
            gdk::Key::k | gdk::Key::Up => {
                self.tasks_overlay.move_selection(true, rows);
                self.render_tasks();
                true
            }
            gdk::Key::x => {
                let sel = self.tasks_overlay.selection();
                // First cancel + fetch the label in a tighter borrow,
                // then UI calls with a free self.
                let cancelled_label = if let Some(task) = self.tasks.get_mut(sel) {
                    if task.running {
                        task.handle.cancel();
                        task.running = false;
                        Some(task.label.clone())
                    } else {
                        None
                    }
                } else {
                    None
                };
                self.prune_finished_tasks();
                if let Some(label) = cancelled_label {
                    self.render_tasks();
                    self.set_status(t("y-cancelled", &[("label", Value::str(label))]));
                }
                true
            }
            // Enter == Inspect in yazi — we don't have that; we
            // consume it silently, otherwise the key would fall through to the listing.
            gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::ISO_Enter => true,
            _ => false,
        }
    }

    fn handle_key(&mut self, keyval: gdk::Key, modifiers: gdk::ModifierType) -> bool {
        // While a modal dialog (prompt/alert) or the inline prompt
        // (find/filter) is open, keys belong to it — otherwise Enter
        // etc. lands twice (dialog + listing).
        if self.open_dialogs > 0 || self.inline_prompt.is_open() || self.context_menu.is_some() {
            return false;
        }

        // The Task-Manager overlay has its own keys (yazi `[tasks]`):
        // j/k/↑/↓ navigate, x aborts, Esc/w close; C-c reaches
        // us here as keyval 'c' with the Ctrl modifier — also
        // accepted for closing. While the overlay is open, nothing
        // goes to the global keymap (Yazi parity, own modal context `[tasks]`).
        if self.tasks_overlay.is_open() {
            return self.handle_tasks_key(keyval, modifiers);
        }

        // Location bar (GNOME/Nautilus convention): Ctrl+L focuses the
        // editable cwd display and preselects its text (the select-all
        // happens in the entry's own focus handler). While focused,
        // keys belong to the entry — routed through
        // `handle_location_key`, which also emulates typing (that is
        // what makes the bar smoke-injectable without a real Gdk focus
        // system).
        if self.location_active || self.path_entry.is_focus() {
            return self.handle_location_key(keyval, modifiers);
        }
        if modifiers.contains(gdk::ModifierType::CONTROL_MASK) && keyval == gdk::Key::l {
            if !self.pending_keys.is_empty() {
                let was_shown = self.which_key.is_shown();
                self.cancel_sequence();
                if was_shown {
                    self.set_status("");
                }
            }
            self.location_active = true;
            self.path_entry.grab_focus();
            self.path_entry.select_region(0, -1);
            // Overwrite a pending Which-Key hint: no action runs here.
            self.set_status(t0("y-prompt-location"));
            return true;
        }

        // Context menu from the keyboard (GNOME convention): the Menu key
        // or Shift+F10 open the item menu for the cursor entry.
        if keyval == gdk::Key::Menu
            || (keyval == gdk::Key::F10 && modifiers.contains(gdk::ModifierType::SHIFT_MASK))
        {
            if !self.pending_keys.is_empty() {
                self.cancel_sequence();
            }
            let pos = (!self.state.visible_is_empty()).then_some(self.state.cursor);
            self.open_context_menu(pos, None);
            return true;
        }

        let keyval_u32: u32 = keyval.into_glib();
        let Some(event) = from_keyval(keyval_u32, mods_from_gdk(modifiers)) else {
            return false;
        };

        // Esc aborts a running sequence before the regular escape
        // binding kicks in. Without a running sequence, Esc stays yazi `escape`.
        if event.key == Key::Esc && !self.pending_keys.is_empty() {
            self.cancel_sequence();
            self.set_status(t0("y-sequence-cancelled"));
            return true;
        }

        if self
            .pending_at
            .is_some_and(|at| at.elapsed() > SEQUENCE_TIMEOUT)
        {
            self.cancel_sequence();
        }
        self.pending_keys.push(event);
        self.pending_at = Some(Instant::now());

        let prefix = format_chord(&self.pending_keys);
        let (exact, continuations) = {
            let resolution = self.keymap.keymap.resolve(Context::Mgr, &self.pending_keys);
            let continuations = resolution
                .continuations
                .iter()
                .map(|continuation| {
                    (
                        continuation.next.to_string(),
                        continuation
                            .binding
                            .desc
                            .clone()
                            .unwrap_or_else(|| continuation.binding.action_string()),
                    )
                })
                .collect::<Vec<_>>();
            (resolution.exact.cloned(), continuations)
        };

        if let Some(binding) = exact {
            self.pending_keys.clear();
            self.pending_at = None;
            self.which_key.hide();
            let actions = actions_from_binding(&binding, &self.state.cwd, self.home.as_deref());
            if actions.is_empty() {
                // Fallback: the core does not know the Yazi action, but we can
                // catch it on the UI side (a/r prompts etc.).
                if !self.run_ui_fallback(&binding) {
                    self.set_status(t(
                        "y-not-implemented",
                        &[("action", Value::str(binding.action_string()))],
                    ));
                }
            }
            for action in actions {
                self.run_action(action);
            }
            return true;
        }

        if !continuations.is_empty() {
            let hints = continuations
                .iter()
                .map(|(key, _)| key.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            self.which_key.show(&prefix, &continuations);
            self.set_status(format!("… {hints}"));
            return true;
        }

        let chord = format_chord(&self.pending_keys);
        self.cancel_sequence();
        self.set_status(t("y-no-binding", &[("chord", Value::str(chord))]));
        false
    }

    /// Keys while the location bar has focus. Returns `true` if the key
    /// was consumed: the capture-phase window controller then keeps it
    /// away from the entry itself, so nothing lands twice. Keys we do
    /// not emulate (arrows, Home/End, C-w, …) are passed to the entry
    /// natively (dropped in smoke, which only injects what it needs).
    fn handle_location_key(&mut self, keyval: gdk::Key, modifiers: gdk::ModifierType) -> bool {
        match keyval {
            gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::ISO_Enter => {
                self.commit_location();
                true
            }
            gdk::Key::Escape => {
                self.location_active = false;
                self.revert_location();
                self.unfocus_location();
                // Back to the regular listing status.
                self.set_status(t(
                    "y-entries",
                    &[("n", Value::num(self.state.entries.len() as i64))],
                ));
                true
            }
            gdk::Key::l if modifiers.contains(gdk::ModifierType::CONTROL_MASK) => {
                // Re-select the (edited) text — same as a fresh Ctrl+L.
                self.path_entry.select_region(0, -1);
                true
            }
            gdk::Key::BackSpace => {
                let entry = &self.path_entry;
                if entry.selection_bounds().is_some() {
                    entry.delete_selection();
                } else {
                    let pos = entry.position();
                    if pos > 0 {
                        entry.delete_text(pos - 1, pos);
                        entry.set_position(pos - 1);
                    }
                }
                true
            }
            _ => {
                if modifiers.intersects(gdk::ModifierType::CONTROL_MASK)
                    || modifiers.intersects(gdk::ModifierType::ALT_MASK)
                {
                    false
                } else if let Some(c) = keyval.to_unicode()
                    && !c.is_control()
                {
                    // Like real typing: an existing selection (Ctrl+L
                    // opens the text preselected) is replaced by the
                    // first character.
                    let entry = &self.path_entry;
                    if entry.selection_bounds().is_some() {
                        entry.delete_selection();
                    }
                    // Keep the cursor right after the inserted character (like
                    // real typing); jumping to the end appended later keys after
                    // a preselected extension (`r` + `new` gave `n.txtew`).
                    let mut pos = entry.position();
                    entry.insert_text(&c.to_string(), &mut pos);
                    entry.set_position(pos);
                    true
                } else {
                    false
                }
            }
        }
    }

    /// Commits the location bar content: empty text reverts; otherwise
    /// expand (`~`, relative) and navigate via the usual `cd` action.
    /// The entry is unfocused first, so `sync_ui` may rewrite the text
    /// once the load settles (success: the new path; failure: the old
    /// path stays and the status shows the error).
    fn commit_location(&mut self) {
        self.location_active = false;
        let text = self.path_entry.text();
        let raw = text.trim();
        if raw.is_empty() {
            self.revert_location();
            self.unfocus_location();
            return;
        }
        let Some(path) = expand_path(raw, &self.state.cwd, self.home.as_deref()) else {
            // Only possible for `~` without a home directory.
            self.revert_location();
            self.unfocus_location();
            return;
        };
        self.unfocus_location();
        self.run_action(Action::Jump(path));
    }

    /// Restores the location bar text to the current path display
    /// (trash label in the trash view).
    fn revert_location(&mut self) {
        let path_text = if self.state.trash {
            t0("y-tab-trash")
        } else {
            self.state.cwd.display().to_string()
        };
        self.path_entry.set_text(&path_text);
    }

    /// Returns focus to the active listing so the keys immediately work
    /// on the file list again.
    fn unfocus_location(&mut self) {
        self.list_pages[self.active_page].view.grab_focus();
    }

    /// UI-side fallback for Yazi actions without a core mapping: rename/
    /// create prompts are built as `AdwDialog` with an input field and
    /// dispatch a real core action after confirmation.
    ///
    /// Returns `true` if the binding was handled.
    /// `a` / context menu "New File or Folder…": name prompt; a
    /// trailing `/` creates a directory.
    fn open_create_prompt(&mut self) {
        self.prompt_for_path(
            &t0("y-create-title"),
            &t0("y-create-subtitle"),
            "",
            move |this, raw| {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    this.set_status(t0("y-create-cancelled"));
                    return;
                }
                let is_dir = trimmed.ends_with('/');
                let name = trimmed.trim_end_matches('/');
                let path = this.state.cwd.join(name);
                this.dispatch_noteless(Action::Create { path, is_dir });
            },
        );
    }

    /// `r` / context menu "Rename…": rename prompt for the cursor entry.
    fn open_rename_prompt(&mut self) {
        let Some(entry) = self.state.current() else {
            self.set_status(t0("y-nothing-to-rename"));
            return;
        };
        let existing = entry.name.clone();
        self.prompt_for_path(
            &t0("y-rename-title"),
            &t0("y-rename-subtitle"),
            &existing,
            move |this, raw| {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    this.set_status(t0("y-rename-cancelled"));
                    return;
                }
                this.dispatch_noteless(Action::Rename(trimmed.to_string()));
            },
        );
    }

    fn run_ui_fallback(&mut self, binding: &zuki_config::Binding) -> bool {
        let primary_action = binding.actions.first().map(|a| a.name.as_str());
        match primary_action {
            Some("create") => {
                self.open_create_prompt();
                true
            }
            Some("rename") => {
                self.open_rename_prompt();
                true
            }
            Some("find") => {
                // Bindings: `find --smart` (from /) or `find --previous --smart` (from ?).
                let previous = binding
                    .actions
                    .first()
                    .map(|action| action.args.iter().any(|a| a == "--previous"))
                    .unwrap_or(false);
                self.open_inline_prompt(if previous {
                    PromptKind::FindPrevious
                } else {
                    PromptKind::FindForward
                });
                true
            }
            Some("filter") => {
                self.open_inline_prompt(PromptKind::Filter);
                true
            }
            _ => false,
        }
    }

    /// Opens the inline prompt (find/filter). The signal wiring
    /// happened once in `build()` — `connect_changed` handlers that we
    /// would register per open would get the `set_text("")`
    /// triggered by `open()` back synchronously on the sender and would
    /// borrow the just-locked controller twice (RefCell panic).
    fn open_inline_prompt(&mut self, kind: PromptKind) {
        self.inline_prompt_kind = kind;
        self.inline_prompt.open(kind);
    }

    /// Weak reference to the controller; null before `build()` is done.
    fn myself_weak(&self) -> Weak<RefCell<Controller>> {
        self.myself
            .clone()
            .expect("controller myself not wired; build() must set it")
    }

    /// Small prompt with a text field; on confirmation `on_ok(controller, text)`
    /// is called. `initial` prefills the field; the cursor lands before the
    /// file extension (Yazi: `--cursor=before_ext`).
    ///
    /// Confirmed via Enter in the field **or** the OK button; both paths
    /// share the same dispatch. Focus is directly in the text field.
    fn prompt_for_path<F>(&mut self, title: &str, placeholder: &str, initial: &str, on_ok: F)
    where
        F: Fn(&mut Controller, String) + Clone + 'static,
    {
        let dialog = adw::Dialog::builder()
            .title(title)
            .content_width(360)
            .build();

        let toolbar = adw::ToolbarView::new();
        let header = adw::HeaderBar::builder()
            .show_end_title_buttons(false)
            .build();
        let cancel_button = gtk::Button::builder()
            .label(t0("y-response-cancel"))
            .css_classes(["flat"])
            .build();
        let ok_button = gtk::Button::builder()
            .label(t0("y-response-ok"))
            .css_classes(["suggested-action"])
            .build();
        header.pack_start(&cancel_button);
        header.pack_end(&ok_button);
        toolbar.add_top_bar(&header);

        let entry = gtk::Entry::builder()
            .placeholder_text(placeholder)
            .text(initial)
            .margin_top(12)
            .margin_bottom(12)
            .margin_start(12)
            .margin_end(12)
            .width_chars(32)
            .build();
        toolbar.set_content(Some(&entry));
        dialog.set_child(Some(&toolbar));

        // Select the name WITHOUT its extension once focused (GNOME
        // convention; yazi's `--cursor=before_ext` intent): typing replaces
        // the name and keeps `.txt`. Done after `grab_focus`, which
        // otherwise selects everything. Character offsets — the former
        // byte offset put the cursor wrong for non-ASCII names.
        let stem = stem_char_len(initial);
        // Focus into the text field as soon as the dialog is mapped. The idle
        // callback only runs after the complete present, when the dialog is
        // able to take over the focus.
        entry.connect_map(move |entry| {
            let target = entry.clone();
            glib::idle_add_local_once(move || {
                target.grab_focus();
                if stem > 0 {
                    target.select_region(0, stem);
                }
            });
        });

        // Shared confirmation path: fetch the text, close the dialog, borrow
        // the controller and dispatch. A small helper closure avoids
        // duplicating between the Enter and OK button paths.
        let myself = self.myself_weak();
        let confirm = |entry: &gtk::Entry,
                       dialog: &adw::Dialog,
                       myself: Weak<RefCell<Controller>>,
                       on_ok: &F| {
            let text = entry.text().to_string();
            dialog.close();
            let Some(lock) = myself.upgrade() else {
                return;
            };
            // Defensive like all other callbacks: on re-entrant
            // window close events the program must not run into a
            // RefCell panic.
            let Ok(mut this) = lock.try_borrow_mut() else {
                return;
            };
            on_ok(&mut this, text);
        };

        // Enter in the field confirms.
        {
            let entry = entry.clone();
            let dialog = dialog.clone();
            let on_ok = on_ok.clone();
            let myself = myself.clone();
            entry.connect_activate(move |entry| {
                let myself = myself.clone();
                confirm(entry, &dialog, myself, &on_ok);
            });
        }
        // The OK button confirms as well.
        {
            let entry = entry.clone();
            let dialog = dialog.clone();
            let on_ok = on_ok.clone();
            let myself = myself.clone();
            ok_button.connect_clicked(move |_| {
                let myself = myself.clone();
                confirm(&entry, &dialog, myself, &on_ok);
            });
        }
        // Cancel aborts without dispatching.
        {
            let dialog = dialog.clone();
            cancel_button.connect_clicked(move |_| {
                dialog.close();
            });
        }

        // Track open/close for the keyboard guard (global keys must
        // not kick in while the dialog is open).
        self.open_dialogs += 1;
        // The confirm closure is stored so the smoke injector can run
        // the prompt's real Enter path (see `PathPromptHandles`).
        let confirm: PathPromptConfirm = std::rc::Rc::new(on_ok.clone());
        self.path_prompt = Some(PathPromptHandles {
            dialog: dialog.clone(),
            entry: entry.clone(),
            confirm,
        });
        {
            let myself = self.myself_weak();
            dialog.connect_closed(move |_| {
                if let Some(lock) = myself.upgrade()
                    && let Ok(mut this) = lock.try_borrow_mut()
                {
                    this.open_dialogs = this.open_dialogs.saturating_sub(1);
                    this.path_prompt = None;
                }
            });
        }
        dialog.present(Some(&self.window));
    }

    /// Confirmation dialog for `d`/`D`: lists the affected paths and
    /// dispatches the actual `Action::Remove` on OK.
    fn confirm_remove(&mut self, permanently: bool) {
        // Target set comes from the core (persistent selection > visual
        // range > cursor). `focused_paths` already delivers the right
        // set — we only need to derive the display names
        // from the path here.
        let paths = self.state.focused_paths();
        if paths.is_empty() {
            self.set_status(t0("y-nothing-to-remove"));
            return;
        }
        let names: Vec<String> = paths
            .iter()
            .map(|p| {
                p.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| p.display().to_string())
            })
            .collect();
        let count = paths.len();

        let mode = if permanently { "delete" } else { "trash" };
        let verb = if permanently {
            t0("y-response-delete")
        } else {
            t0("y-response-trash")
        };
        let title = t(
            "y-remove-heading",
            &[("mode", Value::str(mode)), ("n", Value::num(count as i64))],
        );
        let body = if count <= 6 {
            names.join("\n")
        } else {
            format!(
                "{}\n{}",
                names[..5].join("\n"),
                t("y-remove-more", &[("n", Value::num(count as i64 - 5))])
            )
        };

        let dialog = adw::AlertDialog::builder()
            .heading(&title)
            .body(&body)
            .content_width(400)
            .close_response("cancel")
            .default_response("remove")
            .build();
        dialog.add_response("cancel", &t0("y-response-cancel"));
        dialog.add_response("remove", &verb);
        // Destructive response in red (underscores the danger).
        dialog.set_response_appearance("remove", adw::ResponseAppearance::Destructive);

        let myself = self.myself_weak();
        let paths_for_response = paths.clone();
        dialog.connect_response(None, move |dialog, response| {
            dialog.close();
            if response != "remove" {
                return;
            }
            let Some(lock) = myself.upgrade() else {
                return;
            };
            let Ok(mut this) = lock.try_borrow_mut() else {
                return;
            };
            this.dispatch_noteless(Action::Remove {
                paths: paths_for_response.clone(),
                permanently,
            });
        });
        // Track open/close for the keyboard guard (global keys must
        // not kick in while the dialog is open); additionally we remember
        // dialog+payload so smoke tests can confirm directly
        // (without the real X11/Wayland input stack).
        self.open_dialogs += 1;
        {
            let myself = self.myself_weak();
            dialog.connect_closed(move |_| {
                if let Some(lock) = myself.upgrade()
                    && let Ok(mut this) = lock.try_borrow_mut()
                {
                    this.open_dialogs = this.open_dialogs.saturating_sub(1);
                    this.active_remove = None;
                }
            });
        }
        self.active_remove = Some(ActiveRemove {
            dialog: dialog.clone(),
            paths: paths.clone(),
            permanently,
        });
        dialog.present(Some(&self.window));
    }

    /// Open the trash bin (`g t`): load the `files` directory as the
    /// current directory. A missing trash is created (an empty trash
    /// is still worth a look). The `trash` tab flag is maintained in
    /// `apply_directory_batch` when the listing lands.
    fn open_trash_bin(&mut self) {
        let Some(dir) = trash::files_dir() else {
            self.set_status(t0("y-trash-unavailable"));
            return;
        };
        let _ = std::fs::create_dir_all(&dir);
        self.dispatch_noteless(Action::Jump(dir));
    }

    /// Confirmation dialog for `E` (empty trash): "Empty trash?
    /// N items?" — dispatches `Action::EmptyTrash` on OK. The entry
    /// count comes from a fresh listing of the trash directory (not
    /// from `state.entries`, which may be a different cwd).
    fn confirm_empty_trash(&mut self) {
        let Ok(names) = trash::list_names() else {
            self.set_status(t0("y-trash-unavailable"));
            return;
        };
        if names.is_empty() {
            self.set_status(t0("y-trash-empty"));
            return;
        }
        let count = names.len();
        let title = t0("y-empty-trash-heading");
        let body = t("y-empty-trash-body", &[("n", Value::num(count as i64))]);

        let dialog = adw::AlertDialog::builder()
            .heading(&title)
            .body(&body)
            .content_width(400)
            .close_response("cancel")
            .default_response("empty")
            .build();
        dialog.add_response("cancel", &t0("y-response-cancel"));
        dialog.add_response("empty", &t0("y-response-empty"));
        // Destructive response in red (underscores the danger).
        dialog.set_response_appearance("empty", adw::ResponseAppearance::Destructive);

        let myself = self.myself_weak();
        dialog.connect_response(None, move |dialog, response| {
            dialog.close();
            if response != "empty" {
                return;
            }
            let Some(lock) = myself.upgrade() else {
                return;
            };
            let Ok(mut this) = lock.try_borrow_mut() else {
                return;
            };
            this.dispatch_noteless(Action::EmptyTrash);
        });
        // Track open/close for the keyboard guard; remember the dialog
        // so smoke tests can confirm without the real input stack.
        self.open_dialogs += 1;
        {
            let myself = self.myself_weak();
            dialog.connect_closed(move |_| {
                if let Some(lock) = myself.upgrade()
                    && let Ok(mut this) = lock.try_borrow_mut()
                {
                    this.open_dialogs = this.open_dialogs.saturating_sub(1);
                    this.active_empty_trash = None;
                }
            });
        }
        self.active_empty_trash = Some(ActiveEmptyTrash {
            dialog: dialog.clone(),
        });
        dialog.present(Some(&self.window));
    }

    /// Smoke test helper: confirm the currently open remove or
    /// empty-trash dialog as if the user had activated the default
    /// response. Closes the dialog and dispatches the actual action
    /// (`Remove` with the remembered paths, or `EmptyTrash`).
    fn confirm_active_take_and_choose_default(&mut self) {
        if let Some(active) = self.active_remove.take() {
            // Close the dialog (fires `closed` → open_dialogs is
            // already decremented there and active_remove set to
            // None — no double bookkeeping here).
            active.dialog.close();
            self.dispatch_noteless(Action::Remove {
                paths: active.paths,
                permanently: active.permanently,
            });
            return;
        }
        if let Some(active) = self.active_empty_trash.take() {
            active.dialog.close();
            self.dispatch_noteless(Action::EmptyTrash);
        }
    }

    /// Simplified dispatcher without status feedback (e.g. from dialogs).
    fn dispatch_noteless(&mut self, action: Action) {
        let previous = self.state.current().map(|entry| entry.path.clone());
        let effects = reduce(&mut self.state, action);
        self.sync_selection();
        self.sync_ui();
        if self.state.current().map(|entry| entry.path.clone()) != previous {
            self.request_preview();
        }
        for effect in effects {
            self.handle_effect(effect);
        }
    }

    /// Discards a running key sequence along with its Which-Key menu.
    fn cancel_sequence(&mut self) {
        self.pending_keys.clear();
        self.pending_at = None;
        self.which_key.hide();
    }

    /// Hides the Which-Key menu if the sequence stayed open too long.
    fn check_sequence_timeout(&mut self) {
        if self
            .pending_at
            .is_some_and(|at| at.elapsed() > SEQUENCE_TIMEOUT)
        {
            let was_shown = self.which_key.is_shown();
            self.cancel_sequence();
            if was_shown {
                self.set_status("");
            }
        }
    }

    fn run_action(&mut self, action: Action) {
        // Location bar: `cd --interactive` (`g <Space>`) focuses it and
        // preselects the current path (same as Ctrl+L).
        if matches!(action, Action::CwdPrompt) {
            self.location_active = true;
            self.path_entry.grab_focus();
            self.path_entry.select_region(0, -1);
            // Overwrite a pending Which-Key hint: no action runs here.
            self.set_status(t0("y-prompt-location"));
            return;
        }
        // Trash view: Enter/Open puts the focused entries back at
        // their original location instead of opening/navigating (the
        // view is flat — there is nothing to open or descend into).
        if matches!(action, Action::Enter | Action::Open) && self.state.trash {
            let paths = self.state.focused_paths();
            if paths.is_empty() {
                self.set_status(t0("y-nothing-to-restore"));
            } else {
                self.dispatch_noteless(Action::Restore { paths });
            }
            return;
        }
        // Deleting deliberately goes through a dialog: the request action
        // is caught here and on confirmation re-dispatched as
        // `Action::Remove`. In the trash view `d` (trash) makes no
        // sense — force permanent deletion.
        if let Action::RemoveRequest { permanently } = action {
            self.confirm_remove(permanently || self.state.trash);
            return;
        }
        // Emptying the trash goes through a confirmation dialog too.
        if matches!(action, Action::EmptyTrashRequest) {
            self.confirm_empty_trash();
            return;
        }
        // Which actions must update the visible store?
        // - ToggleSelection currently affects only ONE row: we patch
        //   it precisely instead of reloading the whole list (otherwise
        //   the viewport would lose its scroll position — symptom: the
        //   file jumps up on selecting).
        // - All other mutating ones (SelectAll, Invert, visual commit,
        //   Clear) affect many rows → full refresh, because the store
        //   has to be rebuilt.
        let (is_toggle, needs_refresh) = match &action {
            Action::ToggleSelection => (true, false),
            Action::SelectAll
            | Action::InvertSelection
            | Action::CommitVisual
            | Action::ClearSelection => (false, true),
            _ => (false, false),
        };
        // For toggle: remember the row to change BEFORE the reducer,
        // because `arrow 1` then moves the cursor — we want the
        // previously selected entry, not the new cursor.
        let toggle_target = if is_toggle {
            Some(self.state.cursor)
        } else {
            None
        };
        let previous = self.state.current().map(|entry| entry.path.clone());
        let effects = reduce(&mut self.state, action);
        if let Some(idx) = toggle_target {
            self.patch_row_selection(idx);
        } else if needs_refresh {
            self.refresh_list();
        }
        self.sync_selection();
        self.sync_ui();
        if self.state.current().map(|entry| entry.path.clone()) != previous {
            self.request_preview();
        }
        for effect in effects {
            self.handle_effect(effect);
        }
    }

    fn handle_effect(&mut self, effect: Effect) {
        match effect {
            Effect::LoadDirectory { path } => self.load_directory(path),
            Effect::Open { path } => self.open_path(path),
            Effect::Yank { paths } => self.yank(paths),
            Effect::Paste {
                sources,
                dst,
                cut,
                force,
            } => self.run_paste(sources, dst, cut, force),
            Effect::Rename { from, to } => self.run_rename(from, to),
            Effect::Create { path, is_dir } => self.run_create(path, is_dir),
            Effect::Remove { paths, permanently } => self.run_remove(paths, permanently),
            Effect::TrashBin => self.open_trash_bin(),
            Effect::Restore { paths } => self.run_restore(paths),
            Effect::EmptyTrash => self.run_empty_trash(),
            Effect::OpenInteractive { path } => self.open_interactive_dialog(path),
            // Visibility changed (e.g. filter deleted via Esc or
            // tab switched) — refill the list, preview follows the cursor.
            // On tab switch, running listing/preview jobs of the
            // OLD tab must be aborted so their batches don't land in
            // the new tab. We bump the generations — late
            // completions recognize this and drop their results.
            Effect::RefreshList => {
                if let Some(job) = self.listing_job.take() {
                    job.cancel();
                }
                if let Some(job) = self.preview_job.take() {
                    job.cancel();
                }
                if let Some(job) = self.parent_job.take() {
                    job.cancel();
                }
                // Bump the generations: cancellation is cooperative, so a
                // task that already ran past its last cancellation check
                // can still send — late messages must not land in the new
                // tab's accumulator or clear its pending state.
                self.listing_generation += 1;
                self.parent_generation += 1;
                self.preview_generation += 1;
                self.pending_batches.clear();
                self.batch_dirty = false;
                self.batch_path = None;
                self.refresh_list();
                self.request_parent_list();
                self.request_preview();
            }
            // Tab switch (t 1..9 / [ / ] / swap): the switched-to tab may
            // show a STALE listing — external changes while it was in the
            // background never reach the FS monitor (inotify is not
            // retroactive), and the monitor still watches the PREVIOUS
            // tab's directory (it is only (re)installed by
            // `load_directory`). One in-place reload fixes both; the
            // no-op skip in `apply_directory_batch` makes the common
            // "nothing changed" case free.
            Effect::RefreshActiveTab => {
                // A navigation still pending in this tab (its result was
                // dropped by the generation guard while another tab was
                // active) is resumed as a navigation; otherwise the cwd
                // is re-read in place. Re-reading the old cwd instead
                // left the tab stuck in "Loading…".
                let target = self.state.reload_target();
                self.pending_reload_in_place = self.state.pending.is_none();
                self.load_directory(target);
            }
            // Zoxide prompt need: the UI shows the dialog with a live query.
            Effect::ZoxidePrompt => self.open_zoxide_prompt(),
            // Jump prompt ("z", fzf-like): the UI opens the dialog and
            // starts the background walker for the cwd subtree.
            Effect::JumpPrompt => self.open_jump_prompt(),
            // Tab rename: open the inline prompt prefilled with the current
            // title. Enter commits via `Action::TabRenameCommit`,
            // Esc closes without change.
            Effect::TabRenamePrompt => {
                let current = self.state.active().title();
                self.inline_prompt_kind = PromptKind::TabRename;
                self.inline_prompt
                    .open_with_initial(PromptKind::TabRename, &current);
            }
            Effect::ShellPrompt => {
                // Yazi `;`/`shell --interactive`: open the `>` prompt;
                // Enter commits the text as `Action::Shell`.
                self.inline_prompt_kind = PromptKind::Shell;
                self.inline_prompt.open(PromptKind::Shell);
            }
            // Yazi `seek` (J/K): scroll the text preview N lines.
            Effect::Seek { amount } => self.seek_preview(amount),
            // F1 / header menu: present the about dialog.
            Effect::About => self.open_about(),
            // `~`: present the help screen (keybinding overview).
            Effect::Help => self.open_help(),
            Effect::CompressPrompt { default_name } => {
                // `ca`: archive-name prompt prefilled with the cursor name
                // without extension (preselected → overwrite).
                self.inline_prompt_kind = PromptKind::Compress;
                self.inline_prompt
                    .open_with_initial(PromptKind::Compress, &default_name);
            }
            Effect::Compress {
                sources,
                dst,
                archive,
            } => self.run_compress(sources, dst, archive),
            Effect::Extract { src, dst } => self.run_extract(src, dst),
            // `i`: file-info dialog for `focused_paths` (marks > visual
            // > cursor). Single entry = details, several = combined
            // info; the facts arrive asynchronously (FileOps lane) via
            // WorkerMsg::FileInfo.
            Effect::FileInfo { paths } => self.open_fileinfo(paths),
            // `c …`: the reducer already built the text (pure,
            // `zuki_core::clip`) — here we only write the system
            // clipboard (X11/Wayland via gdk).
            Effect::CopyText { text } => self.set_clipboard(text),
            Effect::TasksOverlay => {
                self.tasks_overlay.open();
                self.render_tasks();
            }
            Effect::SearchOverlay { by_content } => {
                self.open_search_prompt(by_content);
            }
            // Yazi `spawn`: run an external command in cwd. Detached —
            // zuki does not block and does not wait (yazi `spawn` is also
            // fire-and-forget; only `shell --block` waits, which we
            // deliberately do not). Placeholders: PWD (cwd, additionally
            // set as working directory), SELECTED (marked paths,
            // individually shell-quoted, empty if none), CURRENT
            // (cursor file, shell-quoted; empty if a directory).
            Effect::Shell {
                command,
                cwd,
                selected,
                current,
            } => self.run_shell_command(&command, &cwd, &selected, current.as_deref()),
            // After successful navigation: zoxide learns the cwd too.
            Effect::ZoxideTrack { path } => {
                // We deliberately discard the result — if zoxide is missing
                // or exclusion lists kick in, that must not produce a toast;
                // the intention is "silent learning".
                self.scheduler
                    .submit(Lane::Process, Priority::Preload, move |token| {
                        let _ = zuki_zoxide::add(&path);
                        !token.is_cancelled()
                    });
            }
            Effect::Quit => self.window.close(),
        }
    }

    /// Opens the context menu. `pos` = visible position of the entry
    /// under the pointer (or the cursor for the keyboard), `None` =
    /// background menu. `point` = pointer position in list-view
    /// coordinates; `None` anchors the menu at the cursor row.
    fn open_context_menu(&mut self, pos: Option<usize>, point: Option<(f64, f64)>) {
        // A previous menu not shown yet (deferred popup) is left to its
        // idle, which sees that it was replaced and unparents it.
        if let Some(old) = self.context_menu.take()
            && old.popover.is_visible()
        {
            old.popover.popdown();
        }
        let marks_before = (self.state.selected.len(), self.state.visual_anchor);
        let previous = self.state.current().map(|entry| entry.path.clone());
        let target = match pos {
            Some(pos) if prepare_item_target(&mut self.state, pos) => MenuTarget::Item,
            _ => MenuTarget::Background,
        };
        // A right click outside the selection drops it: repaint the
        // marks and follow the cursor.
        if (self.state.selected.len(), self.state.visual_anchor) != marks_before {
            self.refresh_list_in_place();
        }
        self.sync_selection();
        self.sync_ui();
        if self.state.current().map(|entry| entry.path.clone()) != previous {
            self.request_preview();
        }

        let sections = context_menu(&self.state, target);
        let menu = gio::Menu::new();
        for section in &sections {
            let part = gio::Menu::new();
            for command in section {
                let label = t0(command.label_key(self.state.show_hidden));
                let item = gio::MenuItem::new(Some(&label), None);
                item.set_action_and_target_value(
                    Some("win.ctx-run"),
                    Some(&command.id().to_variant()),
                );
                // The key that does the same, from the LOADED keymap (so
                // user remaps show up) — the menu teaches the keys.
                if let Some(accel) = self.menu_accel(*command) {
                    item.set_attribute_value("accel", Some(&accel.to_variant()));
                }
                part.append_item(&item);
            }
            menu.append_section(None, &part);
        }
        // Parent = the list stack, not the (scrollable) list view: a
        // popover inside the scrollable got squeezed to a clipped
        // height. The point arrives in list-view coordinates.
        let view = self.list_pages[self.active_page].view.clone();
        let anchor_parent = self.list_stack.clone();
        let popover = gtk::PopoverMenu::from_model(Some(&menu));
        popover.set_parent(&anchor_parent);
        popover.set_has_arrow(false);
        popover.set_halign(gtk::Align::Start);
        let (x, y) = point.unwrap_or_else(|| self.cursor_row_anchor());
        let (x, y) = view
            .compute_point(
                &anchor_parent,
                &gtk::graphene::Point::new(x as f32, y as f32),
            )
            .map(|p| (f64::from(p.x()), f64::from(p.y())))
            .unwrap_or((x, y));
        popover.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        let myself = self.myself_weak();
        popover.connect_closed(move |popover| {
            if let Some(lock) = myself.upgrade()
                && let Ok(mut this) = lock.try_borrow_mut()
                && this
                    .context_menu
                    .as_ref()
                    .is_some_and(|handle| &handle.popover == popover)
            {
                this.context_menu = None;
            }
            // Unparent after the item's action has run (it activates
            // around the close); never while GTK is still in the signal.
            let popover = popover.clone();
            glib::idle_add_local_once(move || popover.unparent());
        });
        self.context_menu = Some(ContextMenuHandle {
            popover: popover.clone(),
            target,
            sections,
        });
        // Pop up one main-loop turn later. GtkMenuSectionBox shows the
        // separators between sections from an idle callback (priority
        // DEFAULT) after the model is bound; popping up right away
        // measured the menu WITHOUT them, and GTK never grows an open
        // popup — the menu came out ~13 px per separator too short and
        // had to be scrolled. A default-idle source runs after that sync.
        // If another menu replaced this one meanwhile, it is dropped.
        let myself = self.myself_weak();
        glib::idle_add_local_once(move || {
            let current = myself.upgrade().is_some_and(|lock| {
                lock.try_borrow().is_ok_and(|this| {
                    this.context_menu
                        .as_ref()
                        .is_some_and(|handle| handle.popover == popover)
                })
            });
            if current {
                popover.popup();
            } else {
                popover.unparent();
            }
        });
    }

    /// Asks GIO for the free space of the cwd's file system — async, so a
    /// slow network mount never blocks the main loop. The answer is
    /// dropped if the user has moved on to another directory.
    fn query_free_space(&mut self) {
        let path = self.state.cwd.clone();
        let myself = self.myself_weak();
        gio::File::for_path(&path).query_filesystem_info_async(
            gio::FILE_ATTRIBUTE_FILESYSTEM_FREE,
            glib::Priority::LOW,
            None::<&gio::Cancellable>,
            move |result| {
                let Ok(info) = result else {
                    return;
                };
                if !info.has_attribute(gio::FILE_ATTRIBUTE_FILESYSTEM_FREE) {
                    return;
                }
                let free = info.attribute_uint64(gio::FILE_ATTRIBUTE_FILESYSTEM_FREE);
                if let Some(lock) = myself.upgrade()
                    && let Ok(mut this) = lock.try_borrow_mut()
                    && this.state.cwd == path
                {
                    this.free_space = Some((path, free));
                    this.sync_status_info();
                }
            },
        );
    }

    /// Updates the right part of the status bar from the marks and the
    /// last free-space answer for the cwd.
    fn sync_status_info(&self) {
        self.info_label.set_text(&self.status_info());
    }

    fn status_info(&self) -> String {
        let marked = (!self.state.selected.is_empty()).then(|| {
            let mut bytes = 0u64;
            let mut folders = 0usize;
            for entry in self
                .state
                .selected
                .iter()
                .filter_map(|&i| self.state.entries.get(i))
            {
                if entry.is_dir() {
                    folders += 1;
                } else {
                    bytes += entry.size;
                }
            }
            (bytes, folders)
        });
        let free = self
            .free_space
            .as_ref()
            .filter(|(path, _)| *path == self.state.cwd)
            .map(|(_, free)| *free);
        status_info_text(marked, free)
    }

    /// GTK accelerator string of the single-key `[mgr]` binding that runs
    /// `command`, if any. Key sequences (`c c`, `c a`) cannot be shown as
    /// an accelerator and are skipped; a binding shadowed by an earlier
    /// one with the same key (it would never fire) does not count.
    fn menu_accel(&self, command: MenuCommand) -> Option<String> {
        let bindings = self.keymap.keymap.bindings.get(&Context::Mgr)?;
        let binding = bindings.iter().enumerate().find_map(|(index, binding)| {
            let shadowed = bindings[..index]
                .iter()
                .any(|earlier| earlier.chord == binding.chord);
            (binding.chord.len() == 1
                && !binding.is_noop()
                && !shadowed
                && binding_runs(&self.state, command, binding))
            .then_some(binding)
        })?;
        let mut event = binding.chord[0];
        let mut mods = mods_to_gdk(event.mods);
        // GTK renders every letter key in upper case ("O"), which would
        // make `o` and `O` look identical. Present an upper-case letter
        // the GTK way, as Shift + the letter ("Shift+O").
        if let Key::Char(c) = event.key
            && c.is_ascii_uppercase()
        {
            event.key = Key::Char(c.to_ascii_lowercase());
            mods |= gdk::ModifierType::SHIFT_MASK;
        }
        // SAFETY: `to_keyval` returns a valid GDK keyval.
        let keyval = unsafe { gdk::Key::from_glib(to_keyval(event)) };
        Some(gtk::accelerator_name(keyval, mods).to_string())
    }

    /// Point in list-view coordinates next to the cursor row (keyboard
    /// menu): the list is uniform, so row = upper / rows.
    fn cursor_row_anchor(&self) -> (f64, f64) {
        let page = &self.list_pages[self.active_page];
        let adj = page.scroll.vadjustment();
        let rows = self.state.visible_len().max(1) as f64;
        let row_height = (adj.upper() / rows).max(1.0);
        let y = self.state.cursor as f64 * row_height - adj.value() + row_height;
        let height = f64::from(page.view.height().max(1));
        (48.0, y.clamp(0.0, height))
    }

    /// Debounced in-place reload after an FS-watch event for `path`
    /// (`WatchEvent`, or `WatchFileChanged` on the cursor entry).
    fn schedule_watch_reload(&mut self, path: PathBuf) {
        // An event has arrived via the monitor callback.
        // Debounce: bump the generation, and via a 150 ms timeout
        // reload if the generation stayed stable until then (no
        // new event). This leads to a reload even
        // when path != state.cwd (tab swap) — the reload
        // then decides by cwd consistency itself.
        if path != self.state.cwd {
            return; // stale: watch on an old cwd
        }
        self.watch_generation = self.watch_generation.wrapping_add(1);
        let gen_now = self.watch_generation;
        let myself = self.myself_weak();
        let cwd_clone = self.state.cwd.clone();
        glib::timeout_add_local_once(Duration::from_millis(150), move || {
            let Some(ctl_lock) = myself.upgrade() else {
                return;
            };
            let Ok(mut ctl) = ctl_lock.try_borrow_mut() else {
                return;
            };
            if ctl.watch_generation == gen_now && ctl.state.cwd == cwd_clone {
                // In-place reload: no page flip, so the
                // ScrolledWindow viewport (scroll offset) and
                // the cursor position stay stable.
                ctl.pending_reload_in_place = true;
                ctl.load_directory(cwd_clone);
            }
        });
    }

    /// Mouse multi-selection (Ctrl/Shift+click on a row, see
    /// `zuki_core::mouse`): updates the marks, repaints only the rows
    /// whose mark changed and moves the cursor to the clicked row.
    fn mouse_select(&mut self, pos: usize, mode: ClickSelect) {
        let previous = self.state.current().map(|entry| entry.path.clone());
        let Some(changed) = apply_click(&mut self.state, pos, mode) else {
            return;
        };
        for idx in changed {
            self.patch_row_selection(idx);
        }
        self.sync_selection();
        self.sync_ui();
        if self.state.current().map(|entry| entry.path.clone()) != previous {
            self.request_preview();
        }
    }

    /// Runs a context menu command (`win.ctx-run`). Rename and "new"
    /// open their prompt; everything else goes through `run_action`,
    /// i.e. exactly the path a key binding takes (confirm dialogs,
    /// trash-view interception included).
    fn run_context_command(&mut self, id: &str) {
        let Some(command) = MenuCommand::from_id(id) else {
            return;
        };
        match command {
            MenuCommand::Rename => self.open_rename_prompt(),
            MenuCommand::NewEntry => self.open_create_prompt(),
            _ => {
                if let Some(action) = command_action(&self.state, command) {
                    self.run_action(action);
                }
            }
        }
    }

    /// Yazi `seek` (keymap `J`/`K`): scroll the TEXT preview by N
    /// lines (N>0 down, N<0 up), or turn ONE page of a PDF preview per
    /// key press (yazi's pdf previewer clamps the seek units to ±1 the
    /// same way). Other image previews have nothing to seek — silent
    /// no-op, like yazi. The line height comes from `line_yrange` (the
    /// on-screen height of one line; valid even mid-scroll, since the
    /// height is layout-derived, not position).
    fn seek_preview(&mut self, amount: i32) {
        if amount == 0 {
            return;
        }
        if let Some(pdf) = self.preview_pdf {
            let target = pdf_seek_target(pdf, amount);
            if target != pdf.page {
                // Optimistic: a second press before the render lands
                // must continue from the requested page.
                self.preview_pdf = Some(PdfPage {
                    page: target,
                    pages: pdf.pages,
                });
                self.request_preview_page(Some(target));
            }
            return;
        }
        if self.preview_stack.visible_child_name().as_deref() != Some("text") {
            return;
        }
        let Some(adj) = self.preview_view.vadjustment() else {
            return;
        };
        let line = self.preview_line_height();
        let max = (adj.upper() - adj.page_size()).max(0.0);
        adj.set_value((adj.value() + amount as f64 * line).clamp(0.0, max));
    }

    /// Height of one text line of the preview, from the font metrics of
    /// the view (monospace via CSS) plus the view's line spacing. Not
    /// from the layout: right after new text is set GtkTextView has not
    /// validated it yet and `line_yrange` returned garbage (~640 px —
    /// a `J` arriving then jumped to the end of the file).
    fn preview_line_height(&self) -> f64 {
        let metrics = self.preview_view.pango_context().metrics(None, None);
        // Rounded like the layout's lines (18.4 px metric → 18 px rows).
        let font = (f64::from(metrics.height()) / f64::from(gtk::pango::SCALE)).round();
        let spacing = self.preview_view.pixels_above_lines()
            + self.preview_view.pixels_below_lines()
            + self.preview_view.pixels_inside_wrap();
        (font + f64::from(spacing)).max(1.0)
    }

    /// `c …`: writes the reducer-built text to the system clipboard
    /// (X11 and Wayland alike, transparently via gdk). The read-back
    /// is asynchronous and updates `clipboard_text`, so the smoke
    /// report can assert on the actual clipboard content.
    fn set_clipboard(&self, text: String) {
        let display = gtk::prelude::WidgetExt::display(&self.window);
        let clipboard = display.clipboard();
        clipboard.set_text(&text);
        let myself = self.myself_weak();
        clipboard.read_text_async(None::<&gio::Cancellable>, move |result| {
            let Some(lock) = myself.upgrade() else {
                return;
            };
            let Ok(mut ctl) = lock.try_borrow_mut() else {
                return;
            };
            ctl.clipboard_text = result
                .ok()
                .flatten()
                .map(|g| g.to_string())
                .unwrap_or_default();
        });
    }

    /// Paste in the FileOps lane: copy or move of multiple sources.
    /// Registers a task in the Task-Manager with per-item progress.
    fn run_paste(&mut self, sources: Vec<PathBuf>, dst: PathBuf, cut: bool, force: bool) {
        if sources.is_empty() {
            self.set_status(t0("y-nothing-to-paste"));
            return;
        }
        let tx = self.tx.clone();
        let after = self.state.reload_effect();
        let total = sources.len();
        let task_id = self.next_task_seq;
        self.next_task_seq += 1;
        let verb = if cut { "move" } else { "copy" };
        // Label with escaped paths — comes into the overlay via set_markup.
        let label = t(
            "y-task-copy-move",
            &[
                ("verb", Value::str(verb)),
                ("n", Value::num(total as i64)),
                (
                    "dst",
                    Value::str(glib::markup_escape_text(&dst.display().to_string()).as_str()),
                ),
            ],
        );
        let handle = self
            .scheduler
            .submit(Lane::FileOps, Priority::User, move |token| {
                // Sends TaskFinished when the job ends — also when it
                // panics (the scheduler catches the unwind, but a send at
                // the end of the body never ran and the task hung as
                // "running" forever).
                let _finished = TaskFinishGuard {
                    tx: tx.clone(),
                    task_id,
                };
                let mut errors = Vec::new();
                let mut copied = 0usize;
                let mut targets = Vec::new();
                for (index, src) in sources.iter().enumerate() {
                    if token.is_cancelled() {
                        break;
                    }
                    let result = if cut {
                        move_entry(src, &dst, force)
                    } else {
                        copy_tree(src, &dst, force)
                    };
                    match result {
                        Ok(target) => {
                            copied += 1;
                            // The ACTUAL destination (collision suffixes,
                            // force-overwrites) — used for the paste focus.
                            targets.push(target);
                        }
                        Err(error) => {
                            errors.push(format!("{}: {}", display_name(src), error));
                        }
                    }
                    let _ = tx.send(WorkerMsg::TaskProgress {
                        task_id,
                        done: index + 1,
                        total,
                    });
                }
                let (message, error) = op_result_message(verb, copied, sources.len(), &errors);
                let _ = tx.send(WorkerMsg::Toast {
                    text: message,
                    error,
                });
                // Paste focus: the pasted entries become the selection
                // once the reload below has landed (apply_directory_batch).
                let _ = tx.send(WorkerMsg::PasteFocus {
                    path: dst.clone(),
                    targets,
                });
                // Reload of the current folder so the paste becomes visible.
                if let Effect::LoadDirectory { path } = after {
                    let _ = tx.send(WorkerMsg::ReloadDirectory { path });
                }
                !token.is_cancelled()
            });
        self.tasks.push(TaskRecord {
            label,
            handle,
            done: Some(0),
            total: Some(total),
            running: true,
            seq: task_id,
        });
        self.render_tasks();
    }

    /// Rename: `from` → `to` in the FileOps thread, then reload.
    /// Single-step task: progress is "…" until done.
    fn run_rename(&mut self, from: PathBuf, to: PathBuf) {
        let tx = self.tx.clone();
        let after = self.state.reload_effect();
        let task_id = self.next_task_seq;
        self.next_task_seq += 1;
        let label = t(
            "y-task-rename",
            &[
                (
                    "from",
                    Value::str(
                        glib::markup_escape_text(
                            from.file_name().and_then(|n| n.to_str()).unwrap_or("?"),
                        )
                        .as_str(),
                    ),
                ),
                (
                    "to",
                    Value::str(
                        glib::markup_escape_text(
                            to.file_name().and_then(|n| n.to_str()).unwrap_or("?"),
                        )
                        .as_str(),
                    ),
                ),
            ],
        );
        let handle = self
            .scheduler
            .submit(Lane::FileOps, Priority::User, move |token| {
                // Sends TaskFinished when the job ends — also when it
                // panics (the scheduler catches the unwind, but a send at
                // the end of the body never ran and the task hung as
                // "running" forever).
                let _finished = TaskFinishGuard {
                    tx: tx.clone(),
                    task_id,
                };
                let (message, error) = match rename_entry(&from, &to, false) {
                    Ok(()) => (
                        t(
                            "y-renamed",
                            &[("path", Value::str(to.display().to_string()))],
                        ),
                        false,
                    ),
                    Err(error) => (
                        t(
                            "y-rename-failed",
                            &[
                                ("from", Value::str(from.display().to_string())),
                                ("error", Value::str(error.to_string())),
                            ],
                        ),
                        true,
                    ),
                };
                let _ = tx.send(WorkerMsg::Toast {
                    text: message,
                    error,
                });
                if let Effect::LoadDirectory { path } = after {
                    let _ = tx.send(WorkerMsg::ReloadDirectory { path });
                }
                !token.is_cancelled()
            });
        self.tasks.push(TaskRecord {
            label,
            handle,
            done: None,
            total: Some(1),
            running: true,
            seq: task_id,
        });
        self.render_tasks();
    }

    /// Create a file or directory with a reload afterwards.
    /// Single-step task.
    fn run_create(&mut self, path: PathBuf, is_dir: bool) {
        let tx = self.tx.clone();
        let after = self.state.reload_effect();
        let task_id = self.next_task_seq;
        self.next_task_seq += 1;
        let label = t(
            "y-task-create",
            &[(
                "name",
                Value::str(
                    glib::markup_escape_text(
                        path.file_name().and_then(|n| n.to_str()).unwrap_or("?"),
                    )
                    .as_str(),
                ),
            )],
        );
        let handle = self
            .scheduler
            .submit(Lane::FileOps, Priority::User, move |token| {
                // Sends TaskFinished when the job ends — also when it
                // panics (the scheduler catches the unwind, but a send at
                // the end of the body never ran and the task hung as
                // "running" forever).
                let _finished = TaskFinishGuard {
                    tx: tx.clone(),
                    task_id,
                };
                let (message, error) = match create_entry(&path, is_dir) {
                    Ok(()) => (
                        t(
                            "y-created",
                            &[
                                ("kind", Value::str(if is_dir { "dir" } else { "file" })),
                                ("path", Value::str(path.display().to_string())),
                            ],
                        ),
                        false,
                    ),
                    Err(error) => (
                        t(
                            "y-create-failed",
                            &[
                                ("path", Value::str(path.display().to_string())),
                                ("error", Value::str(error.to_string())),
                            ],
                        ),
                        true,
                    ),
                };
                let _ = tx.send(WorkerMsg::Toast {
                    text: message,
                    error,
                });
                if let Effect::LoadDirectory { path } = after {
                    let _ = tx.send(WorkerMsg::ReloadDirectory { path });
                }
                !token.is_cancelled()
            });
        self.tasks.push(TaskRecord {
            label,
            handle,
            done: None,
            total: Some(1),
            running: true,
            seq: task_id,
        });
        self.render_tasks();
    }

    /// Create an archive (`ca`): selection → ONE archive in cwd. Format
    /// comes from the extension of the name (`.zip` default, without an
    /// extension `.zip` is appended). Single-step task.
    fn run_compress(&mut self, sources: Vec<PathBuf>, dst: PathBuf, archive: PathBuf) {
        if sources.is_empty() {
            self.set_status(t0("y-nothing-to-compress"));
            return;
        }
        let tx = self.tx.clone();
        let after = self.state.reload_effect();
        let task_id = self.next_task_seq;
        self.next_task_seq += 1;
        // Ensure the extension (default `.zip`). The reducer passes
        // already absolute paths; the extension is attached to the
        // basename regardless, then the path is reassembled.
        let archive_name = ensure_archive_ext(
            archive
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
                .as_str(),
        );
        let parent = archive
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        let archive_path = parent.join(&archive_name);
        let label = t(
            "y-task-compress",
            &[
                ("n", Value::num(sources.len() as i64)),
                (
                    "target",
                    Value::str(glib::markup_escape_text(&archive_name).as_str()),
                ),
            ],
        );
        let handle = self
            .scheduler
            .submit(Lane::FileOps, Priority::User, move |token| {
                // Sends TaskFinished when the job ends — also when it
                // panics (the scheduler catches the unwind, but a send at
                // the end of the body never ran and the task hung as
                // "running" forever).
                let _finished = TaskFinishGuard {
                    tx: tx.clone(),
                    task_id,
                };
                let (message, error) = match compress(&sources, &dst, &archive_path) {
                    Ok(target) => {
                        let size = std::fs::metadata(&target).map(|m| m.len()).unwrap_or(0);
                        (
                            t(
                                "y-compressed",
                                &[
                                    ("target", Value::str(target.display().to_string())),
                                    ("size", Value::str(format_size(size))),
                                ],
                            ),
                            false,
                        )
                    }
                    Err(error) => (
                        t(
                            "y-compress-failed",
                            &[("error", Value::str(error.to_string()))],
                        ),
                        true,
                    ),
                };
                let _ = tx.send(WorkerMsg::Toast {
                    text: message,
                    error,
                });
                if let Effect::LoadDirectory { path } = after {
                    let _ = tx.send(WorkerMsg::ReloadDirectory { path });
                }
                !token.is_cancelled()
            });
        self.tasks.push(TaskRecord {
            label,
            handle,
            done: None,
            total: Some(1),
            running: true,
            seq: task_id,
        });
        self.render_tasks();
    }

    /// File info (`i`): modal dialog for `focused_paths`
    /// (marks > visual > cursor). A single path shows the details
    /// (`zuki_fs::fileinfo::query` + MIME via gio), several show the
    /// combined info (count, kind, total size — Yazi parity,
    /// `zuki_fs::fileinfo::common_rows`). Both run in the FileOps lane;
    /// the result comes back via `WorkerMsg::FileInfo`.
    fn open_fileinfo(&mut self, paths: Vec<PathBuf>) {
        // Only one dialog at a time — replace the old one.
        if let Some(old) = self.active_fileinfo.take() {
            old.dialog.close();
        }
        let title = match paths.len() {
            1 => t(
                "y-fileinfo-title-one",
                &[(
                    "name",
                    Value::str(
                        paths[0]
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| paths[0].display().to_string()),
                    ),
                )],
            ),
            n => t("y-fileinfo-title-many", &[("n", Value::num(n as i64))]),
        };
        let dialog = adw::Dialog::builder()
            .title(title)
            .content_width(520)
            .content_height(480)
            .build();
        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&adw::HeaderBar::new());
        dialog.set_child(Some(&toolbar));

        // Row container: `(field, value)` as two labels per row,
        // values don't wrap (the path row is long → selectable label).
        let rows_box = gtk::Box::new(gtk::Orientation::Vertical, 4);
        rows_box.set_margin_top(8);
        rows_box.set_margin_bottom(8);
        rows_box.set_margin_start(12);
        rows_box.set_margin_end(12);
        // Placeholder until the worker reply arrives.
        let loading_label = gtk::Label::builder().label("…").xalign(0.0).build();
        rows_box.append(&loading_label);
        let scroller = gtk::ScrolledWindow::builder()
            .hexpand(true)
            .vexpand(true)
            .child(&rows_box)
            .build();
        toolbar.set_content(Some(&scroller));

        // Keyboard: Esc/Enter/w closes (capture phase, so it works
        // without real focus — smoke-injected).
        {
            let key = gtk::EventControllerKey::new();
            key.set_propagation_phase(gtk::PropagationPhase::Capture);
            let dialog_weak = dialog.downgrade();
            key.connect_key_pressed(move |_, keyval, _, _| {
                let close_keys = [
                    gdk::Key::Escape,
                    gdk::Key::Return,
                    gdk::Key::KP_Enter,
                    gdk::Key::ISO_Enter,
                    gdk::Key::w,
                ];
                if close_keys.contains(&keyval)
                    && let Some(dialog) = dialog_weak.upgrade()
                {
                    dialog.close();
                    glib::Propagation::Stop
                } else {
                    glib::Propagation::Proceed
                }
            });
            dialog.add_controller(key);
        }

        // Worker: single path → details + MIME, several → combined
        // info. Both in one lane call (stat level, µs fast).
        let tx = self.tx.clone();
        let paths_worker = paths.clone();
        let single = paths_worker.len() == 1;
        self.scheduler
            .submit(Lane::FileOps, Priority::User, move |token| {
                let rows = if single {
                    let path = &paths_worker[0];
                    let display_name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| path.display().to_string());
                    let mut rows = zuki_fs::fileinfo::query(path, &display_name)
                        .map(|r| r.rows)
                        .map_err(|e| e.to_string());
                    // Insert the MIME in second position (after Type) — only
                    // if the query succeeded and a type was determined.
                    if let Ok(row_list) = &mut rows
                        && let Some(mime) = Self::mime_type_of(path)
                    {
                        // The row labels are translated, so look the type
                        // row up by its translated label.
                        let type_label = t0("y-fi-type");
                        let pos = row_list
                            .iter()
                            .position(|(k, _)| *k == type_label)
                            .map(|p| p + 1)
                            .unwrap_or(0);
                        row_list.insert(pos, (t0("y-mime"), mime));
                    }
                    rows
                } else {
                    Ok(zuki_fs::fileinfo::common_rows(&paths_worker))
                };
                let _ = tx.send(WorkerMsg::FileInfo {
                    paths: paths_worker,
                    rows,
                });
                !token.is_cancelled()
            });

        self.open_dialogs += 1;
        let myself_guard = self.myself_weak();
        let paths_for_close = paths.clone();
        dialog.connect_closed(move |_| {
            let myself = myself_guard.clone();
            let paths = paths_for_close.clone();
            glib::idle_add_local_once(move || {
                if let Some(lock) = myself.upgrade()
                    && let Ok(mut this) = lock.try_borrow_mut()
                {
                    this.open_dialogs = this.open_dialogs.saturating_sub(1);
                    if this
                        .active_fileinfo
                        .as_ref()
                        .is_some_and(|h| h.paths == paths)
                    {
                        this.active_fileinfo = None;
                    }
                }
            });
        });

        self.active_fileinfo = Some(FileInfoDialogHandles {
            dialog: dialog.clone(),
            rows_box: rows_box.clone(),
            paths: paths.clone(),
        });
        dialog.present(Some(&self.window));
    }

    /// MIME type via gio (runs in the FileOps lane; no GApplication
    /// needed for `query_info` on a plain file).
    fn mime_type_of(path: &Path) -> Option<String> {
        let file = gio::File::for_path(path);
        let info = file
            .query_info(
                gio::FILE_ATTRIBUTE_STANDARD_CONTENT_TYPE,
                gio::FileQueryInfoFlags::NONE,
                None::<&gio::Cancellable>,
            )
            .ok()?;
        info.attribute_string(gio::FILE_ATTRIBUTE_STANDARD_CONTENT_TYPE)
            .map(|s| s.to_string())
    }

    /// Extract an archive (`cx`/Enter): `src` into `dst` (== cwd) per
    /// yazi `tidy` rules. Single-step task.
    fn run_extract(&mut self, src: PathBuf, dst: PathBuf) {
        let tx = self.tx.clone();
        let after = self.state.reload_effect();
        let task_id = self.next_task_seq;
        self.next_task_seq += 1;
        let label = t(
            "y-task-extract",
            &[(
                "name",
                Value::str(
                    glib::markup_escape_text(
                        src.file_name().and_then(|n| n.to_str()).unwrap_or("?"),
                    )
                    .as_str(),
                ),
            )],
        );
        let handle = self
            .scheduler
            .submit(Lane::FileOps, Priority::User, move |token| {
                // Sends TaskFinished when the job ends — also when it
                // panics (the scheduler catches the unwind, but a send at
                // the end of the body never ran and the task hung as
                // "running" forever).
                let _finished = TaskFinishGuard {
                    tx: tx.clone(),
                    task_id,
                };
                let (message, error) = match extract(&src, &dst) {
                    Ok(target) => (
                        t(
                            "y-extracted",
                            &[("target", Value::str(target.display().to_string()))],
                        ),
                        false,
                    ),
                    Err(error) => (
                        t(
                            "y-extract-failed",
                            &[
                                ("path", Value::str(src.display().to_string())),
                                ("error", Value::str(error.to_string())),
                            ],
                        ),
                        true,
                    ),
                };
                let _ = tx.send(WorkerMsg::Toast {
                    text: message,
                    error,
                });
                if let Effect::LoadDirectory { path } = after {
                    let _ = tx.send(WorkerMsg::ReloadDirectory { path });
                }
                !token.is_cancelled()
            });
        self.tasks.push(TaskRecord {
            label,
            handle,
            done: None,
            total: Some(1),
            running: true,
            seq: task_id,
        });
        self.render_tasks();
    }

    /// Delete in the FileOps lane: `permanently = false` → trash via Gio
    /// (with a permanent fallback if the trash is not available),
    /// `true` → permanent removal. Then reload the cwd.
    fn run_remove(&mut self, paths: Vec<PathBuf>, permanently: bool) {
        if paths.is_empty() {
            return;
        }
        let tx = self.tx.clone();
        let after = self.state.reload_effect();
        let total = paths.len();
        let task_id = self.next_task_seq;
        self.next_task_seq += 1;
        let mode = if permanently { "delete" } else { "trash" };
        let label = t(
            "y-task-remove",
            &[("mode", Value::str(mode)), ("n", Value::num(total as i64))],
        );
        let handle = self
            .scheduler
            .submit(Lane::FileOps, Priority::User, move |token| {
                // Sends TaskFinished when the job ends — also when it
                // panics (the scheduler catches the unwind, but a send at
                // the end of the body never ran and the task hung as
                // "running" forever).
                let _finished = TaskFinishGuard {
                    tx: tx.clone(),
                    task_id,
                };
                let mut errors = Vec::new();
                let mut removed = 0usize;
                for (index, path) in paths.iter().enumerate() {
                    if token.is_cancelled() {
                        break;
                    }
                    let result = if permanently {
                        remove_entry(path).map_err(|error| error.to_string())
                    } else {
                        // Never a silent permanent delete: a refused
                        // trash leaves the entry in place (error toast).
                        move_to_trash(path).map_err(|error| error.to_string())
                    };
                    match result {
                        Ok(()) => removed += 1,
                        Err(message) => {
                            errors.push(format!("{}: {message}", display_name(path)));
                        }
                    }
                    let _ = tx.send(WorkerMsg::TaskProgress {
                        task_id,
                        done: index + 1,
                        total,
                    });
                }
                let (message, error) = op_result_message(mode, removed, paths.len(), &errors);
                let _ = tx.send(WorkerMsg::Toast {
                    text: message,
                    error,
                });
                if let Effect::LoadDirectory { path } = after {
                    let _ = tx.send(WorkerMsg::ReloadDirectory { path });
                }
                !token.is_cancelled()
            });
        self.tasks.push(TaskRecord {
            label,
            handle,
            done: Some(0),
            total: Some(total),
            running: true,
            seq: task_id,
        });
        self.render_tasks();
    }

    /// Restore in the FileOps lane: each trashed entry is moved back
    /// to its original location (`.trashinfo` decides; missing parent
    /// or a foreign entry → home; same-kind name collision → `-1`, …
    /// suffix) and the `.trashinfo` is deleted. Then the trash view
    /// is reloaded. The success toast names the first target.
    fn run_restore(&mut self, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        let tx = self.tx.clone();
        let after = self.state.reload_effect();
        let total = paths.len();
        let task_id = self.next_task_seq;
        self.next_task_seq += 1;
        let label = t("y-task-restore", &[("n", Value::num(total as i64))]);
        let handle = self
            .scheduler
            .submit(Lane::FileOps, Priority::User, move |token| {
                // Sends TaskFinished when the job ends — also when it
                // panics (the scheduler catches the unwind, but a send at
                // the end of the body never ran and the task hung as
                // "running" forever).
                let _finished = TaskFinishGuard {
                    tx: tx.clone(),
                    task_id,
                };
                let mut errors = Vec::new();
                let mut restored = 0usize;
                let mut first_target: Option<PathBuf> = None;
                for (index, path) in paths.iter().enumerate() {
                    if token.is_cancelled() {
                        break;
                    }
                    match trash::restore_entry(path) {
                        Ok(target) => {
                            restored += 1;
                            if first_target.is_none() {
                                first_target = Some(target);
                            }
                        }
                        Err(error) => {
                            errors.push(format!("{}: {error}", display_name(path)));
                        }
                    }
                    let _ = tx.send(WorkerMsg::TaskProgress {
                        task_id,
                        done: index + 1,
                        total,
                    });
                }
                let (message, error) = if errors.is_empty() {
                    let target = first_target
                        .map(|path| path.display().to_string())
                        .unwrap_or_default();
                    (
                        t(
                            "y-restored",
                            &[
                                ("n", Value::num(restored as i64)),
                                ("target", Value::str(target)),
                            ],
                        ),
                        false,
                    )
                } else {
                    op_result_message("restore", restored, paths.len(), &errors)
                };
                let _ = tx.send(WorkerMsg::Toast {
                    text: message,
                    error,
                });
                if let Effect::LoadDirectory { path } = after {
                    let _ = tx.send(WorkerMsg::ReloadDirectory { path });
                }
                !token.is_cancelled()
            });
        self.tasks.push(TaskRecord {
            label,
            handle,
            done: Some(0),
            total: Some(total),
            running: true,
            seq: task_id,
        });
        self.render_tasks();
    }

    /// Empty the trash in the FileOps lane: the entries are listed
    /// freshly from the trash directory (never from `state.entries`)
    /// and permanently deleted together with their `.trashinfo`
    /// files. Then the trash view is reloaded.
    fn run_empty_trash(&mut self) {
        let tx = self.tx.clone();
        let after = self.state.reload_effect();
        let task_id = self.next_task_seq;
        self.next_task_seq += 1;
        let label = t0("y-task-empty-trash");
        let handle = self
            .scheduler
            .submit(Lane::FileOps, Priority::User, move |token| {
                // Sends TaskFinished when the job ends — also when it
                // panics (the scheduler catches the unwind, but a send at
                // the end of the body never ran and the task hung as
                // "running" forever).
                let _finished = TaskFinishGuard {
                    tx: tx.clone(),
                    task_id,
                };
                let names = trash::list_names().unwrap_or_default();
                let total = names.len();
                let mut errors = Vec::new();
                let mut erased = 0usize;
                for (index, name) in names.iter().enumerate() {
                    if token.is_cancelled() {
                        break;
                    }
                    match trash::erase(name) {
                        Ok(()) => erased += 1,
                        Err(error) => errors.push(format!("{name}: {error}")),
                    }
                    let _ = tx.send(WorkerMsg::TaskProgress {
                        task_id,
                        done: index + 1,
                        total,
                    });
                }
                let (message, error) = if errors.is_empty() {
                    (t0("y-empty-trash-done"), false)
                } else {
                    op_result_message("delete", erased, total, &errors)
                };
                let _ = tx.send(WorkerMsg::Toast {
                    text: message,
                    error,
                });
                if let Effect::LoadDirectory { path } = after {
                    let _ = tx.send(WorkerMsg::ReloadDirectory { path });
                }
                !token.is_cancelled()
            });
        self.tasks.push(TaskRecord {
            label,
            handle,
            done: Some(0),
            total: None,
            running: true,
            seq: task_id,
        });
        self.render_tasks();
    }

    fn open_path(&mut self, path: PathBuf) {
        let tx = self.tx.clone();
        self.scheduler
            .submit(Lane::Process, Priority::User, move |token| {
                if token.is_cancelled() {
                    return false;
                }
                if let Err(message) = open_with_default(&path) {
                    let _ = tx.send(WorkerMsg::Toast {
                        text: t(
                            "y-cannot-open",
                            &[
                                ("path", Value::str(path.display().to_string())),
                                ("message", Value::str(message.to_string())),
                            ],
                        ),
                        error: true,
                    });
                }
                true
            });
    }

    /// "Open with …" dialog (`O` in yazi): lists all apps that know the MIME
    /// type, plus a "generic" choice. The selection starts the app
    /// asynchronously with the file.
    fn open_interactive_dialog(&mut self, path: PathBuf) {
        // The GIO query must run on the main thread; the filesystem
        // delivers the MIME type synchronously (for normal files no regex,
        // but a header sniff in gio).
        let file = gio::File::for_path(&path);
        let info = match file.query_info(
            gio::FILE_ATTRIBUTE_STANDARD_CONTENT_TYPE,
            gio::FileQueryInfoFlags::NONE,
            None::<&gio::Cancellable>,
        ) {
            Ok(info) => info,
            Err(error) => {
                self.set_status(t(
                    "y-cannot-open",
                    &[
                        ("path", Value::str(path.display().to_string())),
                        ("message", Value::str(error.to_string())),
                    ],
                ));
                return;
            }
        };
        let content_type = info
            .attribute_string(gio::FILE_ATTRIBUTE_STANDARD_CONTENT_TYPE)
            .unwrap_or_default();
        let default_app = gio::AppInfo::default_for_type(&content_type, false);
        let apps = gio::AppInfo::all_for_type(&content_type);

        // adw::Dialog instead of adw::Window: SwayFX does not recognize
        // adw::Window as transient to the parent and dims the dialog
        // even though it has focus. `adw::Dialog` + `present(parent)` is
        // recognized by the compositor as a modal dialog and exempted from inactive dimming.
        let dialog = adw::Dialog::builder()
            .title(t0("y-open-with-title"))
            .content_width(440)
            .content_height(420)
            .build();
        let toolbar = adw::ToolbarView::new();
        // Header without the window buttons; those come on adw::Dialog
        // top right of the window, we don't want them doubled here.
        let header = adw::HeaderBar::builder()
            .show_end_title_buttons(false)
            .show_start_title_buttons(false)
            .build();
        toolbar.add_top_bar(&header);
        dialog.set_child(Some(&toolbar));

        let list = gtk::ListBox::new();
        list.set_selection_mode(gtk::SelectionMode::Single);
        list.add_css_class("boxed-list");
        let scroller = gtk::ScrolledWindow::builder()
            .hexpand(true)
            .vexpand(true)
            .child(&list)
            .build();
        toolbar.set_content(Some(&scroller));

        if apps.is_empty() {
            let row = adw::ActionRow::builder()
                .title(t0("y-open-with-none"))
                .subtitle(content_type.to_string())
                .build();
            list.append(&row);
        } else {
            for app in apps {
                let icon = app
                    .icon()
                    .map(|icon| gtk::Image::from_gicon(&icon))
                    .unwrap_or_default();
                let is_default = default_app.as_ref().is_some_and(|d| d.id() == app.id());
                let title = if is_default {
                    t(
                        "y-open-with-default",
                        &[("name", Value::str(app.name().as_str()))],
                    )
                } else {
                    app.name().to_string()
                };
                let row = adw::ActionRow::builder()
                    .title(&title)
                    .activatable(true)
                    .build();
                row.add_prefix(&icon);
                if let Some(desc) = app.description() {
                    row.set_subtitle(&desc);
                }
                // Closure: a click activates this app with the file.
                let app = app.clone();
                let file_uri = file.uri().to_string();
                let dialog_weak = dialog.downgrade();
                let tx = self.tx.clone();
                row.connect_activated(move |_| {
                    // launch_uris_async returns `()`; errors arrive in the
                    // callback. Signature: &[&str].
                    app.launch_uris_async(
                        &[file_uri.as_str()],
                        None::<&gio::AppLaunchContext>,
                        None::<&gio::Cancellable>,
                        {
                            let tx = tx.clone();
                            move |result| {
                                if let Err(error) = result {
                                    let _ = tx.send(WorkerMsg::Toast {
                                        text: t(
                                            "y-launch-failed",
                                            &[("error", Value::str(error.to_string()))],
                                        ),
                                        error: true,
                                    });
                                }
                            }
                        },
                    );
                    if let Some(dialog) = dialog_weak.upgrade() {
                        dialog.close();
                    }
                });
                list.append(&row);
            }
        }

        // Keyboard control in the dialog (Yazi parity): `j`/`k` move the
        // selection, `l`/Enter activates it, `h`/Esc closes. We catch
        // the keys in the capture phase on the dialog so the ListBox
        // doesn't process them itself (arrow keys would otherwise move
        // twice).
        {
            let key = gtk::EventControllerKey::new();
            key.set_propagation_phase(gtk::PropagationPhase::Capture);
            let list_handle = list.clone();
            let dialog_weak_for_key = dialog.downgrade();
            key.connect_key_pressed(move |_, keyval, _, modifiers| {
                let Some(dialog) = dialog_weak_for_key.upgrade() else {
                    return glib::Propagation::Proceed;
                };
                let ctrl = modifiers.contains(gdk::ModifierType::CONTROL_MASK);
                let current = list_handle.selected_row();
                let count = list_handle
                    .first_child()
                    .map(|first| {
                        let mut n = 0;
                        let mut w = Some(first);
                        while let Some(widget) = w {
                            n += 1;
                            w = widget.next_sibling();
                        }
                        n
                    })
                    .unwrap_or(0);
                if count == 0 {
                    return glib::Propagation::Proceed;
                }
                // Navigation (select/scroll) and activation/close are
                // disjoint: the former via j/k, C-n/C-p (Emacs) and
                // arrow keys; the latter via l/Enter resp. h/Esc.
                let move_selection = |delta: i32| {
                    let next_idx = current
                        .map(|row| (row.index() + delta).clamp(0, count - 1))
                        .unwrap_or(0);
                    if let Some(row) = list_handle.row_at_index(next_idx) {
                        list_handle.select_row(Some(&row));
                        row.grab_focus();
                    }
                };
                match keyval {
                    // Emacs convention as in the zoxide/jump prompt.
                    gdk::Key::n if ctrl => {
                        move_selection(1);
                        glib::Propagation::Stop
                    }
                    gdk::Key::p if ctrl => {
                        move_selection(-1);
                        glib::Propagation::Stop
                    }
                    gdk::Key::j | gdk::Key::Down => {
                        move_selection(1);
                        glib::Propagation::Stop
                    }
                    gdk::Key::k | gdk::Key::Up => {
                        move_selection(-1);
                        glib::Propagation::Stop
                    }
                    gdk::Key::l | gdk::Key::Return | gdk::Key::KP_Enter => {
                        if let Some(row) = list_handle.selected_row() {
                            row.activate();
                            // activate() closes the dialog via the
                            // row's connect_activated closure.
                        }
                        glib::Propagation::Stop
                    }
                    gdk::Key::h | gdk::Key::Escape => {
                        dialog.close();
                        glib::Propagation::Stop
                    }
                    _ => glib::Propagation::Proceed,
                }
            });
            dialog.add_controller(key);
        }

        // Dialog guard: modal dialog blocks global keys. `adw::Dialog`
        // has `closed` (not `close-request` like `adw::Window`); the signal
        // fires after closing — we decrement open_dialogs there.
        self.open_dialogs += 1;
        let myself = self.myself_weak();
        dialog.connect_closed(move |_| {
            if let Some(lock) = myself.upgrade()
                && let Ok(mut this) = lock.try_borrow_mut()
            {
                this.open_dialogs = this.open_dialogs.saturating_sub(1);
            }
        });
        // present() with the parent — otherwise SwayFX dimming falls
        // back on the dialog, because the compositor doesn't recognize it
        // as transient to the main window.
        dialog.present(Some(&self.window));
        // Mark the first row directly so `l`/Enter works without a prior `j`
        // (Yazi default: the default app is on top).
        if let Some(first) = list.row_at_index(0) {
            list.select_row(Some(&first));
        }
    }

    /// Opens the fzf-like jump dialog (yazi `z`). Differs from
    /// the zoxide prompt in the data source: instead of a subprocess,
    /// a `zuki_jump::JumpWalker` thread below streams the cwd subtree.
    /// The UI filters client-side — no latency while typing.
    /// Shell search (yazi `s` for file names via fd, `S` for content via rg).
    /// Modal dialog with entry + live hit list. Query changes run
    /// as a subprocess with 150 ms debounce; results of stale
    /// queries are dropped via a generation counter.
    ///
    /// Keyboard: arrows + C-n/C-p navigate the selection, Enter picks,
    /// Esc/C-c closes. The selection dispatches `Action::SearchSelect(path,
    /// is_dir)` — the reducer performs the jump (`JumpTo`).
    fn open_search_prompt(&mut self, by_content: bool) {
        let (title, placeholder, tool) = if by_content {
            (
                t0("y-search-content-title"),
                t0("y-search-content-placeholder"),
                "rg",
            )
        } else {
            (
                t0("y-search-files-title"),
                t0("y-search-files-placeholder"),
                "fd",
            )
        };

        let dialog = adw::Dialog::builder()
            .title(title)
            .content_width(620)
            .content_height(440)
            .build();
        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&adw::HeaderBar::new());
        dialog.set_child(Some(&toolbar));

        let main_box = gtk::Box::new(gtk::Orientation::Vertical, 6);
        main_box.set_margin_top(6);
        main_box.set_margin_bottom(6);
        main_box.set_margin_start(6);
        main_box.set_margin_end(6);

        let entry = gtk::Entry::builder().placeholder_text(placeholder).build();
        main_box.append(&entry);

        let list = gtk::ListBox::new();
        list.set_selection_mode(gtk::SelectionMode::Single);
        list.add_css_class("boxed-list");
        let scroller = gtk::ScrolledWindow::builder()
            .hexpand(true)
            .vexpand(true)
            .child(&list)
            .build();
        main_box.append(&scroller);
        toolbar.set_content(Some(&main_box));

        // The generation counter guards against race conditions from the
        // debounce: if the query changes before the subprocess is done,
        // we drop the outcome.
        let generation = Rc::new(Cell::new(0u64));
        // Last query + result vec — we hold it in the controller state
        // of the dialog separately, not in AppState, because it is pure
        // UI state (unlike zoxide_query_id, which is used multiple times).
        let hits: Rc<RefCell<Vec<zuki_search::SearchHit>>> = Rc::new(RefCell::new(Vec::new()));
        let cwd = self.state.cwd.clone();
        let show_hidden = self.state.show_hidden;
        let myself = self.myself_weak();
        let tx = self.tx.clone();
        // The cancel flag of the CURRENTLY RUNNING fd/rg worker. Each
        // query generation gets its own flag; a superseding query or
        // closing the dialog sets the flag, which kills the child
        // within ~20 ms.
        let active_flag: Rc<RefCell<Option<Arc<AtomicBool>>>> = Rc::new(RefCell::new(None));

        // Helper: renders hits + the "querying …" cell into the ListBox.
        fn render_hits(
            list: &gtk::ListBox,
            hits: &Rc<RefCell<Vec<zuki_search::SearchHit>>>,
            pending: bool,
        ) {
            while let Some(first) = list.first_child() {
                list.remove(&first);
            }
            if pending {
                let row = gtk::ListBoxRow::builder()
                    .child(
                        &gtk::Label::builder()
                            .label(t0("y-searching"))
                            .xalign(0.0)
                            .margin_start(10)
                            .margin_top(6)
                            .margin_bottom(6)
                            .build(),
                    )
                    .activatable(false)
                    .selectable(false)
                    .build();
                list.append(&row);
                return;
            }
            let hits_guard = hits.borrow();
            if hits_guard.is_empty() {
                let row = gtk::ListBoxRow::builder()
                    .child(
                        &gtk::Label::builder()
                            .label(t0("y-no-matches"))
                            .xalign(0.0)
                            .margin_start(10)
                            .margin_top(6)
                            .margin_bottom(6)
                            .build(),
                    )
                    .activatable(false)
                    .selectable(false)
                    .build();
                list.append(&row);
                return;
            }
            for hit in hits_guard.iter() {
                let name = hit
                    .path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("?")
                    .to_string();
                let parent = hit
                    .path
                    .parent()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default();
                let title_label = if hit.line > 0 {
                    t(
                        "y-search-line",
                        &[
                            ("name", Value::str(name.to_string())),
                            ("line", Value::num(hit.line as i64)),
                        ],
                    )
                } else if hit.path.is_dir() {
                    format!("{name}/")
                } else {
                    name
                };
                let subtitle = if hit.line > 0 && !hit.text.is_empty() {
                    // rg: show the hit text.
                    hit.text.clone()
                } else {
                    parent
                };
                let escaped_title = glib::markup_escape_text(&title_label).to_string();
                let escaped_sub = glib::markup_escape_text(&subtitle).to_string();
                let label = gtk::Label::builder()
                    .label(format!("{escaped_title}\n<small>{escaped_sub}</small>"))
                    .xalign(0.0)
                    .margin_start(10)
                    .margin_end(10)
                    .margin_top(4)
                    .margin_bottom(4)
                    .build();
                label.set_use_markup(true);
                let row = gtk::ListBoxRow::builder().child(&label).build();
                list.append(&row);
            }
            // Preselect the first row.
            if let Some(first) = list.row_at_index(0) {
                list.select_row(Some(&first));
            }
        }

        // Initial: empty state.
        render_hits(&list, &hits, false);

        // Spawn: after the debounce timeout fd/rg runs in a spawn_blocking,
        // the result comes back via the glib channel. We use an
        // mpsc::sync_channel — simpler and more direct than going
        // through the scheduler lanes.
        let spawn_search = {
            let hits = hits.clone();
            let list = list.clone();
            let generation = generation.clone();
            let tx = tx.clone();
            let cwd = cwd.clone();
            let myself = myself.clone();
            let active_flag = active_flag.clone();
            move |query: String| {
                let gen_id = generation.get().wrapping_add(1);
                generation.set(gen_id);
                // This query supersedes the previous one: kill its
                // still-running fd/rg worker (the old thread sees its
                // own flag set within ~20 ms and kills the child).
                if let Some(previous) = active_flag.borrow_mut().take() {
                    previous.store(true, Ordering::Relaxed);
                }
                let flag = Arc::new(AtomicBool::new(false));
                *active_flag.borrow_mut() = Some(flag.clone());
                let cwd = cwd.clone();
                let (search_tx, search_rx) = std::sync::mpsc::sync_channel::<
                    Result<Vec<zuki_search::SearchHit>, zuki_search::SearchError>,
                >(1);
                std::thread::spawn(move || {
                    // catch_unwind: a panic in fd/rg parsing would
                    // abort the process (thread root).
                    let result =
                        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            if by_content {
                                zuki_search::search_files_by_content(&cwd, &query, 200, &flag)
                            } else {
                                zuki_search::search_files_by_name(
                                    &cwd,
                                    &query,
                                    show_hidden,
                                    200,
                                    &flag,
                                )
                            }
                        })) {
                            Ok(result) => result,
                            Err(payload) => Err(zuki_search::SearchError::Panic {
                                message: panic_payload_message(&payload),
                            }),
                        };
                    let _ = search_tx.send(result);
                });
                let hits = hits.clone();
                let list = list.clone();
                let generation = generation.clone();
                let tx = tx.clone();
                let myself = myself.clone();
                // Poll whether the result is there — the 20 ms interval does
                // not perceptibly delay, but avoids callback
                // nesting in the subprocess thread.
                glib::timeout_add_local(Duration::from_millis(20), move || {
                    match search_rx.try_recv() {
                        Ok(result) => {
                            // Only adopt if the generation is still current.
                            if generation.get() != gen_id {
                                return glib::ControlFlow::Break;
                            }
                            match result {
                                Ok(new_hits) => {
                                    *hits.borrow_mut() = new_hits;
                                    render_hits(&list, &hits, false);
                                }
                                Err(err) => {
                                    if matches!(err, zuki_search::SearchError::Cancelled) {
                                        // The user closed the dialog or
                                        // refined the query — nothing
                                        // to report.
                                    } else {
                                        let _ = tx.send(WorkerMsg::Toast {
                                            text: t(
                                                "y-tool-failed",
                                                &[
                                                    ("tool", Value::str(tool)),
                                                    ("error", Value::str(err.to_string())),
                                                ],
                                            ),
                                            error: true,
                                        });
                                    }
                                    render_hits(&list, &hits, false);
                                }
                            }
                            // Controller-borrow friendly: we do NOT call
                            // into the controller, we only update
                            // our dialog widgets. Hence no
                            // myself upgrade needed.
                            let _ = &myself; // keep weak alive
                            glib::ControlFlow::Break
                        }
                        Err(std::sync::mpsc::TryRecvError::Empty) => {
                            // No result yet; keep polling until
                            // the dialog is gone.
                            if !list.is_mapped() {
                                glib::ControlFlow::Break
                            } else {
                                glib::ControlFlow::Continue
                            }
                        }
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                            glib::ControlFlow::Break
                        }
                    }
                });
            }
        };

        // Debounce 150 ms: query after each `changed`, but only
        // after quiet in the subprocess. The pending flag shows a "searching …"
        // label in the list.
        // Debounce 150 ms: query after each `changed`, but only
        // after quiet in the subprocess. The pending flag shows a "searching …"
        // label in the list.
        // Note: `timeout_add_local_once` removes the source AFTER the
        // firing automatically. `src.remove()` on an already fired
        // source ID would panic (GLib CRITICAL → unwrap Err). Therefore
        // we carry a shared flag that the closure itself sets and
        // skip `remove()` in that case.
        let debounce_source: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));
        let debounce_fired = Rc::new(Cell::new(false));
        {
            let spawn_search = spawn_search.clone();
            let hits_change = hits.clone();
            let list_change = list.clone();
            let debounce_slot = debounce_source.clone();
            let debounce_fired = debounce_fired.clone();
            entry.connect_changed(move |e| {
                // Drop the old pending source, BUT only if it has
                // not fired yet. Otherwise the ID is invalid and
                // src.remove() would panic.
                let old = debounce_slot.borrow_mut().take();
                if !debounce_fired.get()
                    && let Some(src) = old
                {
                    src.remove();
                }
                debounce_fired.set(false);
                let query = e.text().to_string();
                if query.trim().is_empty() {
                    // Empty = clear the list, don't fire a search.
                    hits_change.borrow_mut().clear();
                    render_hits(&list_change, &hits_change, false);
                    return;
                }
                // Mark as pending.
                render_hits(&list_change, &hits_change, true);
                let spawn_search2 = spawn_search.clone();
                let debounce_fired_inner = debounce_fired.clone();
                let src = glib::timeout_add_local_once(Duration::from_millis(150), move || {
                    debounce_fired_inner.set(true);
                    spawn_search2(query);
                });
                *debounce_slot.borrow_mut() = Some(src);
            });
        }

        // Keyboard: C-n/C-p/arrows navigate, Enter activates, Esc/C-c closes.
        {
            let list_key = list.clone();
            let hits_key = hits.clone();
            let dialog_weak = dialog.downgrade();
            let myself_key = self.myself_weak();
            let key = gtk::EventControllerKey::new();
            key.set_propagation_phase(gtk::PropagationPhase::Capture);
            key.connect_key_pressed(move |_, keyval, _, modifiers| {
                let Some(dialog) = dialog_weak.upgrade() else {
                    return glib::Propagation::Proceed;
                };
                let ctrl = modifiers.contains(gdk::ModifierType::CONTROL_MASK);
                let current = list_key.selected_row();
                let count = {
                    let mut n = 0;
                    let mut w = list_key.first_child();
                    while let Some(widget) = w {
                        n += 1;
                        w = widget.next_sibling();
                    }
                    n
                };
                let move_selection = |delta: i32| {
                    if count == 0 {
                        return;
                    }
                    let next_idx = current
                        .map(|row| (row.index() + delta).clamp(0, count - 1))
                        .unwrap_or(0);
                    if let Some(row) = list_key.row_at_index(next_idx) {
                        list_key.select_row(Some(&row));
                        row.grab_focus();
                    }
                };
                match keyval {
                    gdk::Key::Escape => {
                        dialog.close();
                        glib::Propagation::Stop
                    }
                    gdk::Key::c if ctrl => {
                        dialog.close();
                        glib::Propagation::Stop
                    }
                    gdk::Key::n if ctrl => {
                        move_selection(1);
                        glib::Propagation::Stop
                    }
                    gdk::Key::p if ctrl => {
                        move_selection(-1);
                        glib::Propagation::Stop
                    }
                    gdk::Key::Down => {
                        move_selection(1);
                        glib::Propagation::Stop
                    }
                    gdk::Key::Up => {
                        move_selection(-1);
                        glib::Propagation::Stop
                    }
                    gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::ISO_Enter => {
                        let row = list_key.selected_row().or_else(|| list_key.row_at_index(0));
                        if let Some(row) = row {
                            let hits_g = hits_key.borrow();
                            if let Some(hit) = hits_g.get(row.index() as usize) {
                                let path = hit.path.clone();
                                let is_dir = hit.path.is_dir();
                                drop(hits_g);
                                if let Some(lock) = myself_key.upgrade()
                                    && let Ok(mut this) = lock.try_borrow_mut()
                                {
                                    this.dispatch_noteless(Action::SearchSelect { path, is_dir });
                                }
                            }
                        }
                        dialog.close();
                        glib::Propagation::Stop
                    }
                    _ => glib::Propagation::Proceed,
                }
            });
            dialog.add_controller(key);
        }

        // Modal guard + focus into the entry + catch the handles for smoke.
        self.open_dialogs += 1;
        self.active_search = Some(SearchDialogHandles {
            dialog: dialog.clone(),
            entry: entry.clone(),
            list: list.clone(),
            hits: hits.clone(),
        });
        let myself_close = self.myself_weak();
        let active_flag_close = active_flag.clone();
        let debounce_close = debounce_source.clone();
        let debounce_fired_close = debounce_fired.clone();
        dialog.connect_closed(move |_| {
            // A debounced search still pending must not start fd/rg
            // AFTER the close (its fresh cancel flag would never be set,
            // so the search ran to completion unobserved). Remove the
            // source if it has not fired yet (removing a fired one panics).
            if let Some(src) = debounce_close.borrow_mut().take()
                && !debounce_fired_close.get()
            {
                src.remove();
            }
            // Kill the fd/rg worker that is still running (Esc, Enter
            // on a hit, or any other close path all go through here).
            if let Some(flag) = active_flag_close.borrow_mut().take() {
                flag.store(true, Ordering::Relaxed);
            }
            if let Some(lock) = myself_close.upgrade()
                && let Ok(mut this) = lock.try_borrow_mut()
            {
                this.open_dialogs = this.open_dialogs.saturating_sub(1);
                this.active_search = None;
            }
        });
        dialog.present(Some(&self.window));
        let e = entry.clone();
        glib::idle_add_local_once(move || {
            e.grab_focus();
        });
    }

    fn open_jump_prompt(&mut self) {
        let dialog = adw::Dialog::builder()
            .title(t0("y-jump-title"))
            .content_width(560)
            .content_height(420)
            .build();
        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&adw::HeaderBar::new());
        dialog.set_child(Some(&toolbar));

        let main_box = gtk::Box::new(gtk::Orientation::Vertical, 6);
        main_box.set_margin_top(6);
        main_box.set_margin_bottom(6);
        main_box.set_margin_start(6);
        main_box.set_margin_end(6);

        let entry = gtk::Entry::builder()
            .placeholder_text(t0("y-jump-placeholder"))
            .build();
        main_box.append(&entry);

        let list = gtk::ListBox::new();
        list.set_selection_mode(gtk::SelectionMode::Single);
        list.add_css_class("boxed-list");
        let empty_label = gtk::Label::builder()
            .label(t0("y-jump-walking"))
            .xalign(0.0)
            .margin_top(6)
            .margin_bottom(6)
            .margin_start(10)
            .build();
        let empty_row = gtk::ListBoxRow::builder()
            .child(&empty_label)
            .activatable(false)
            .selectable(false)
            .build();
        list.append(&empty_row);

        let scroller = gtk::ScrolledWindow::builder()
            .hexpand(true)
            .vexpand(true)
            .child(&list)
            .build();
        main_box.append(&scroller);
        toolbar.set_content(Some(&main_box));

        // Walker state: all hits collected so far in their original
        // order. The filter is substring on the relative path.
        let all_entries: Rc<RefCell<Vec<zuki_jump::JumpEntry>>> = Rc::new(RefCell::new(Vec::new()));
        // Cached display labels, one (display, lower) pair per
        // all_entries index. Computed once per entry when the walker
        // delivers it — apply_jump_filter re-runs on every keystroke
        // AND every walker tick, and recomputing strip_prefix +
        // to_lowercase for 10k+ entries on each pass was the hot
        // path of the jump prompt.
        let jump_labels: Rc<RefCell<Vec<(String, String)>>> = Rc::new(RefCell::new(Vec::new()));
        // Visible projection: indices into all_entries. The hit-index list
        // is light, cloning is cheap.
        let visible: Rc<RefCell<Vec<usize>>> = Rc::new(RefCell::new(Vec::new()));
        let root = self.state.cwd.clone();
        let walker = Rc::new(zuki_jump::JumpWalker::start(root.clone()));

        // Poll loop: drain the walker, update the list. While the walker
        // is not done yet, we reschedule ourselves. As soon as the
        // dialog is closed, the loop breaks (weak upgrade yields None).
        let tick = {
            let list = list.clone();
            let all = all_entries.clone();
            let labels = jump_labels.clone();
            let vis = visible.clone();
            let walker = walker.clone();
            let dialog_weak = dialog.downgrade();
            let entry_weak = entry.downgrade();
            let root_for_tick = root.clone();
            move || {
                let Some(dialog) = dialog_weak.upgrade() else {
                    return false; // Loop beenden
                };
                let done = {
                    let mut guard = all.borrow_mut();
                    let before = guard.len();
                    let done = walker.drain_into(&mut guard);
                    // Cache the display labels of the new entries
                    // (see the `jump_labels` doc above).
                    let mut label_guard = labels.borrow_mut();
                    for entry in &guard[before..] {
                        let display = entry.display_label(&root_for_tick);
                        let lower = display.to_lowercase();
                        label_guard.push((display, lower));
                    }
                    done
                };
                // Re-filter on new hits (only if the entry is not empty).
                let query = entry_weak
                    .upgrade()
                    .map(|e| e.text().to_string())
                    .unwrap_or_default();
                Self::apply_jump_filter(&list, &labels, &vis, &query);
                let _keep = dialog;
                !done
            }
        };
        let tick_clone = tick.clone();
        glib::timeout_add_local(Duration::from_millis(80), move || {
            if tick_clone() {
                glib::ControlFlow::Continue
            } else {
                glib::ControlFlow::Break
            }
        });

        // Entry filter: instant, no debounce needed (no I/O in the way).
        {
            let list_ref = list.clone();
            let labels_ref = jump_labels.clone();
            let vis_ref = visible.clone();
            entry.connect_changed(move |e| {
                let query = e.text().to_string();
                Self::apply_jump_filter(&list_ref, &labels_ref, &vis_ref, &query);
            });
        }

        // Enter in the entry: activate the marked row (or the first).
        let list_for_activate = list.clone();
        entry.connect_activate(move |_| {
            let row = list_for_activate
                .selected_row()
                .or_else(|| list_for_activate.row_at_index(0));
            if let Some(row) = row {
                row.activate();
            }
        });

        // Row activation via click/Enter: hit path from all_entries
        // via the visible index.
        let dialog_weak_for_row = dialog.downgrade();
        let myself_for_row = self.myself_weak();
        let all_for_row = all_entries.clone();
        let vis_for_row = visible.clone();
        list.connect_row_activated(move |_, row| {
            let Some(lock) = myself_for_row.upgrade() else {
                return;
            };
            let Ok(mut this) = lock.try_borrow_mut() else {
                return;
            };
            let Some(dialog) = dialog_weak_for_row.upgrade() else {
                return;
            };
            let idx = row.index();
            if idx < 0 {
                return;
            }
            let idx = idx as usize;
            let item = vis_for_row
                .borrow()
                .get(idx)
                .copied()
                .and_then(|i| all_for_row.borrow().get(i).cloned());
            if let Some(jump_entry) = item {
                this.dispatch_noteless(Action::JumpTo {
                    path: jump_entry.path,
                    is_dir: jump_entry.is_dir,
                });
                dialog.close();
            }
        });

        // Keyboard: like zoxide — arrows + C-n/C-p navigate, Enter activates,
        // Esc closes. Focus stays in the entry; scroll magic manual.
        let scroller_handle = scroller.clone();
        let list_handle = list.clone();
        {
            let key = gtk::EventControllerKey::new();
            key.set_propagation_phase(gtk::PropagationPhase::Capture);
            let dialog_weak_for_key = dialog.downgrade();
            key.connect_key_pressed(move |_, keyval, _keycode, state| {
                let Some(dialog) = dialog_weak_for_key.upgrade() else {
                    return glib::Propagation::Proceed;
                };
                let ctrl = state.contains(gdk::ModifierType::CONTROL_MASK);
                let scroll_to_row = |row: &gtk::ListBoxRow| {
                    let adjustment = scroller_handle.vadjustment();
                    let Some(viewport_child) = scroller_handle.child() else {
                        return;
                    };
                    let Some(point) =
                        row.compute_point(&viewport_child, &gtk::graphene::Point::new(0.0, 0.0))
                    else {
                        return;
                    };
                    let rel_y = point.y() as f64;
                    let row_height = row.height() as f64;
                    let page = adjustment.page_size();
                    let current = adjustment.value();
                    if rel_y < 0.0 {
                        adjustment.set_value(current + rel_y);
                    } else if rel_y + row_height > page {
                        adjustment.set_value(current + rel_y + row_height - page);
                    }
                };
                let step = |delta: i32| {
                    let current_idx = list_handle
                        .selected_row()
                        .map(|row| row.index())
                        .unwrap_or(-1);
                    let next_idx = current_idx + delta;
                    if next_idx < 0 {
                        return;
                    }
                    if let Some(row) = list_handle.row_at_index(next_idx) {
                        list_handle.select_row(Some(&row));
                        scroll_to_row(&row);
                    }
                };
                match keyval {
                    gdk::Key::Down if !ctrl => {
                        step(1);
                        glib::Propagation::Stop
                    }
                    gdk::Key::Up if !ctrl => {
                        step(-1);
                        glib::Propagation::Stop
                    }
                    gdk::Key::n if ctrl => {
                        step(1);
                        glib::Propagation::Stop
                    }
                    gdk::Key::p if ctrl => {
                        step(-1);
                        glib::Propagation::Stop
                    }
                    gdk::Key::Return | gdk::Key::KP_Enter => {
                        let row = list_handle
                            .selected_row()
                            .or_else(|| list_handle.row_at_index(0));
                        if let Some(row) = row {
                            row.activate();
                        }
                        glib::Propagation::Stop
                    }
                    gdk::Key::Escape => {
                        dialog.close();
                        glib::Propagation::Stop
                    }
                    _ => glib::Propagation::Proceed,
                }
            });
            dialog.add_controller(key);
        }

        // Dialog guard.
        self.open_dialogs += 1;
        // Smoke-injectable handles (like the zoxide prompt): set now,
        // cleared on close.
        self.jump_dialog = Some(dialog.clone());
        self.jump_entry = Some(entry.clone());
        self.jump_list = Some(list.clone());
        let myself_guard = self.myself_weak();
        dialog.connect_closed(move |_| {
            let myself = myself_guard.clone();
            glib::idle_add_local_once(move || {
                if let Some(lock) = myself.upgrade()
                    && let Ok(mut this) = lock.try_borrow_mut()
                {
                    this.open_dialogs = this.open_dialogs.saturating_sub(1);
                    this.jump_dialog = None;
                    this.jump_entry = None;
                    this.jump_list = None;
                }
            });
        });

        dialog.present(Some(&self.window));
        entry.grab_focus();
    }

    /// Substring filter over the buffered hit list. No I/O, only
    /// allocation for the new row widgets — that is fast enough
    /// even for 10k hits (with ~100 visible).
    fn apply_jump_filter(
        list: &gtk::ListBox,
        labels: &Rc<RefCell<Vec<(String, String)>>>,
        vis: &Rc<RefCell<Vec<usize>>>,
        query: &str,
    ) {
        let query_lower = query.to_lowercase();
        let keywords: Vec<&str> = query_lower.split_whitespace().collect();

        // Clear the list.
        while let Some(first) = list.first_child() {
            list.remove(&first);
        }
        vis.borrow_mut().clear();

        let labels_borrowed = labels.borrow();
        const MAX_ROWS: usize = 100;
        let mut shown = 0;
        for (idx, (display, label_lower)) in labels_borrowed.iter().enumerate() {
            if shown >= MAX_ROWS {
                break;
            }
            // Substring match: every keyword must appear in the path
            // (fzf-like, without a fuzzy score). The lowercased label
            // comes from the cache (see `jump_labels`), not from a
            // per-keystroke recompute.
            if !keywords.iter().all(|kw| label_lower.contains(kw)) {
                continue;
            }
            vis.borrow_mut().push(idx);
            let label_widget = gtk::Label::builder()
                .label(display)
                .xalign(0.0)
                .hexpand(true)
                .ellipsize(gtk::pango::EllipsizeMode::Middle)
                .margin_top(4)
                .margin_bottom(4)
                .margin_start(10)
                .margin_end(10)
                .build();
            let row = gtk::ListBoxRow::builder()
                .child(&label_widget)
                .activatable(true)
                .build();
            list.append(&row);
            shown += 1;
        }
        if shown == 0 {
            let hint = if keywords.is_empty() && labels_borrowed.is_empty() {
                t0("y-jump-walking")
            } else if labels_borrowed.is_empty() {
                t0("y-jump-walking-files")
            } else {
                t0("y-jump-no-match")
            };
            let label = gtk::Label::builder()
                .label(hint)
                .xalign(0.0)
                .margin_top(6)
                .margin_bottom(6)
                .margin_start(10)
                .build();
            let row = gtk::ListBoxRow::builder()
                .child(&label)
                .activatable(false)
                .selectable(false)
                .build();
            list.append(&row);
        }
        // Mark the first hit — Enter without arrows jumps directly.
        if let Some(first) = list.row_at_index(0) {
            list.select_row(Some(&first));
        }
    }

    /// Opens the `zoxide` prompt: an `Entry` for keywords on top, below it
    /// a logged result list. Every key press (with a 100 ms
    /// debounce) fires a background query; Enter jumps to the marked
    /// hit. `j`/`k`/arrows move the selection, Esc closes.
    ///
    /// We remember `zoxide_query_id` so that late-arriving results
    /// do not rewrite an earlier, already replaced prompt.
    fn open_zoxide_prompt(&mut self) {
        // `adw::Dialog` is semantically the right widget for modal helper
        // windows: it sends the xdg toplevel parent mapping cleanly to the
        // compositor (some compositors, e.g. SwayFX with inactive dim,
        // do not reliably respect `adw::Window`+transient_for and
        // show the window greyed out despite focus).
        let dialog = adw::Dialog::builder()
            .title(t0("y-zoxide-title"))
            .content_width(560)
            .content_height(420)
            .build();
        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&adw::HeaderBar::new());
        dialog.set_child(Some(&toolbar));

        let main_box = gtk::Box::new(gtk::Orientation::Vertical, 6);
        main_box.set_margin_top(6);
        main_box.set_margin_bottom(6);
        main_box.set_margin_start(6);
        main_box.set_margin_end(6);

        let entry = gtk::Entry::builder()
            .placeholder_text(t0("y-zoxide-placeholder"))
            .build();
        main_box.append(&entry);

        let list = gtk::ListBox::new();
        list.set_selection_mode(gtk::SelectionMode::Single);
        list.add_css_class("boxed-list");
        // Empty-state row until the first results arrive — as
        // Label+ListBoxRow so update_zoxide_list expects the same
        // widget type everywhere.
        let empty_label = gtk::Label::builder()
            .label(t0("y-jump-type-hint"))
            .xalign(0.0)
            .margin_top(6)
            .margin_bottom(6)
            .margin_start(10)
            .build();
        let empty_row = gtk::ListBoxRow::builder()
            .child(&empty_label)
            .activatable(false)
            .selectable(false)
            .build();
        list.append(&empty_row);

        let scroller = gtk::ScrolledWindow::builder()
            .hexpand(true)
            .vexpand(true)
            .child(&list)
            .build();
        main_box.append(&scroller);
        toolbar.set_content(Some(&main_box));

        // Mutable UI state for the prompt. `list` and `entry` live in the
        // closures, `results` we hold in an `Rc<RefCell<_>>` because several
        // handlers (changed, activate, row-activated) must read them.
        let results: Rc<RefCell<Vec<zuki_zoxide::ZoxideEntry>>> = Rc::new(RefCell::new(Vec::new()));
        let query_counter: Rc<Cell<u64>> = Rc::new(Cell::new(0));
        // The cancel flag of the CURRENTLY RUNNING zoxide query worker.
        // Each query generation gets its own flag; a superseding query
        // or closing the prompt sets the flag, which kills the child
        // within ~20 ms.
        let zoxide_active: Rc<RefCell<Option<Arc<AtomicBool>>>> = Rc::new(RefCell::new(None));

        // Update the query on every edit. We debounce 120 ms — otherwise
        // a subprocess runs on every key press, and that cost perceptibly
        // time (subprocess start ~10–15 ms + building 100 action rows).
        // With debounce + the 100 max cap, reopening the dialog stays smooth.
        let counter_for_changed = query_counter.clone();
        let list_for_changed = list.clone();
        let results_for_changed = results.clone();
        let zoxide_active_changed = zoxide_active.clone();
        entry.connect_changed(move |e| {
            let query = e.text().to_string();
            counter_for_changed.set(counter_for_changed.get() + 1);
            let my_query_id = counter_for_changed.get();

            let list = list_for_changed.clone();
            let results = results_for_changed.clone();
            let counter = counter_for_changed.clone();
            let zoxide_active = zoxide_active_changed.clone();
            glib::timeout_add_local_once(Duration::from_millis(120), move || {
                // A later keystroke already superseded this shot: the
                // newer shot spawns the query.
                if counter.get() != my_query_id {
                    return;
                }
                Self::spawn_zoxide_query(&list, &results, &counter, &zoxide_active, query);
            });
        });

        // Worker completion: we receive it in `handle_worker_msg` (below).
        // That is the only place that may update the `results` in state,
        // so the UI needs no further `RefCell<Vec<_>>`
        // cache. We still lay down `results` here as the
        // authoritative source for the row callbacks and fill it in
        // `handle_zoxide_results()`.

        // UI activation: Enter in the entry activates the currently marked row
        // (or the first, if nothing is marked).
        let list_for_activate = list.clone();
        entry.connect_activate(move |_| {
            // We emit `row-activated` on the list so the same
            // dispatch logic runs as on a real click.
            let row = list_for_activate
                .selected_row()
                .or_else(|| list_for_activate.row_at_index(0));
            if let Some(row) = row {
                row.activate();
            }
        });

        // Row activation via click: we read the hit index from the
        // row position and then jump via the reducer.
        let dialog_weak_for_row = dialog.downgrade();
        let myself_for_row = self.myself_weak();
        let results_for_row = results.clone();
        list.connect_row_activated(move |_, row| {
            let Some(lock) = myself_for_row.upgrade() else {
                return;
            };
            let Ok(mut this) = lock.try_borrow_mut() else {
                return;
            };
            let Some(dialog) = dialog_weak_for_row.upgrade() else {
                return;
            };
            let idx = row.index();
            if idx < 0 {
                return;
            }
            let idx = idx as usize;
            let entry = results_for_row.borrow().get(idx).map(|e| e.path.clone());
            if let Some(path) = entry {
                this.dispatch_noteless(Action::ZoxideJump(PathBuf::from(path)));
                dialog.close();
            }
        });

        // Keyboard: arrow keys and `C-n`/`C-p` (Emacs convention, GTK-usual)
        // navigate the hit list, Enter activates, Esc closes.
        // `j`/`k`/etc. stay free — they belong to the entry, you want to
        // type them.
        //
        // Focus behavior: the standard pattern of fzf/Spotlight/GNOME Shell
        // search — focus stays IN the entry, the selection only moves visually.
        // That lets you keep typing/refining mid-navigation without
        // the cursor jumping away. The auto-scrolling of the selected row
        // we do manually via the ScrolledWindow viewport.
        let scroller_handle = scroller.clone();
        let list_handle = list.clone();
        {
            let key = gtk::EventControllerKey::new();
            key.set_propagation_phase(gtk::PropagationPhase::Capture);
            let dialog_weak_for_key = dialog.downgrade();
            key.connect_key_pressed(move |_, keyval, keycode, state| {
                let Some(dialog) = dialog_weak_for_key.upgrade() else {
                    return glib::Propagation::Proceed;
                };
                let ctrl = state.contains(gdk::ModifierType::CONTROL_MASK);
                let _ = keycode;
                // Manual viewport scroll: we compute the Y position of the
                // selected row and set the adjustment so that
                // the row is at least visible. No grab_focus(), so that
                // the typing widget keeps the focus.
                let scroll_to_row = |row: &gtk::ListBoxRow| {
                    let adjustment = scroller_handle.vadjustment();
                    // Row → viewport coordinates. `translate_coordinates`
                    // is deprecated since GTK 4.12; `compute_point` delivers
                    // the same conversion. We translate to the viewport
                    // child of the scroller (that is either the ListBox
                    // directly or an auto-generated GtkViewport); the
                    // adjustment value is in ListBox coordinates.
                    let Some(viewport_child) = scroller_handle.child() else {
                        return;
                    };
                    let Some(point) =
                        row.compute_point(&viewport_child, &gtk::graphene::Point::new(0.0, 0.0))
                    else {
                        return;
                    };
                    // point.y() is relative to the visible viewport — we
                    // compute with it directly, without normalizing the
                    // adjustment value. Visible means: 0 ≤ y ≤ page_size - height.
                    let rel_y = point.y() as f64;
                    let row_height = row.height() as f64;
                    let page = adjustment.page_size();
                    let current = adjustment.value();
                    if rel_y < 0.0 {
                        adjustment.set_value(current + rel_y);
                    } else if rel_y + row_height > page {
                        adjustment.set_value(current + rel_y + row_height - page);
                    }
                };
                let step = |delta: i32| {
                    let current_idx = list_handle
                        .selected_row()
                        .map(|row| row.index())
                        .unwrap_or(-1);
                    let next_idx = current_idx + delta;
                    if next_idx < 0 {
                        return;
                    }
                    if let Some(row) = list_handle.row_at_index(next_idx) {
                        list_handle.select_row(Some(&row));
                        scroll_to_row(&row);
                    }
                };
                match keyval {
                    gdk::Key::Down if !ctrl => {
                        step(1);
                        glib::Propagation::Stop
                    }
                    gdk::Key::Up if !ctrl => {
                        step(-1);
                        glib::Propagation::Stop
                    }
                    gdk::Key::n if ctrl => {
                        step(1);
                        glib::Propagation::Stop
                    }
                    gdk::Key::p if ctrl => {
                        step(-1);
                        glib::Propagation::Stop
                    }
                    gdk::Key::Return | gdk::Key::KP_Enter => {
                        // Enter activates the marked row (or the first
                        // visible one, if nothing is marked).
                        let row = list_handle
                            .selected_row()
                            .or_else(|| list_handle.row_at_index(0));
                        if let Some(row) = row {
                            row.activate();
                        }
                        glib::Propagation::Stop
                    }
                    gdk::Key::Escape => {
                        dialog.close();
                        glib::Propagation::Stop
                    }
                    _ => {
                        // Text input is caught by the entry itself — everything
                        // else is handed to its default.
                        glib::Propagation::Proceed
                    }
                }
            });
            dialog.add_controller(key);
        }

        // State for the prompt: which query ID is active, which UI widgets
        // belong to the prompt. We keep them in the controller so that
        // `dispatch_noteless(Action::ZoxideJump)` can also close the dialog from
        // the `confirm_zoxide_current` closure cleanly.
        self.zoxide_query_id = query_counter.clone();
        self.zoxide_list = Some(list.clone());
        self.zoxide_entry = Some(entry.clone());
        self.zoxide_dialog = Some(dialog.clone());
        self.zoxide_results = results.clone();

        // Dialog guard: open_dialogs must go back down even if the
        // borrow is currently blocked. We run the cleanup through the
        // main loop so no try_borrow_mut conflict arises.
        self.open_dialogs += 1;
        let myself_guard = self.myself_weak();
        let results_for_close = results.clone();
        let zoxide_active_close = zoxide_active.clone();
        let counter_for_close = query_counter.clone();
        // `adw::Dialog` has `closed` (no signal return like close_request) —
        // from there we clean up as soon as the dialog is done.
        dialog.connect_closed(move |_| {
            // Supersede a debounced query still pending: its shot sees a
            // newer counter and does not spawn zoxide after the close.
            counter_for_close.set(counter_for_close.get() + 1);
            // Kill the zoxide worker that is still running (Esc, Enter
            // on a hit, or any other close path all go through here).
            if let Some(flag) = zoxide_active_close.borrow_mut().take() {
                flag.store(true, Ordering::Relaxed);
            }
            let myself = myself_guard.clone();
            let results = results_for_close.clone();
            glib::idle_add_local_once(move || {
                if let Some(lock) = myself.upgrade()
                    && let Ok(mut this) = lock.try_borrow_mut()
                {
                    this.open_dialogs = this.open_dialogs.saturating_sub(1);
                    this.zoxide_list = None;
                    this.zoxide_entry = None;
                    this.zoxide_dialog = None;
                    results.borrow_mut().clear();
                }
            });
        });

        dialog.present(Some(&self.window));

        // Initial query: an empty string yields the whole database —
        // on a worker thread, so a large ZODB does not stall the
        // presentation.
        Self::spawn_zoxide_query(
            &list,
            &results,
            &query_counter,
            &zoxide_active,
            String::new(),
        );

        entry.grab_focus();
    }

    /// Runs `zoxide query` for `query` on a worker thread and applies the
    /// result to the prompt list via a 20 ms poll. `query_list` is a
    /// subprocess (`Command::output`) and must never block the main
    /// loop — the initial whole-database query is the worst case. The
    /// generation counter (bumped per query) drops results of runs
    /// superseded by a newer keystroke: with the old synchronous call
    /// that check could never fire, with the worker thread it is the
    /// real guard.
    fn spawn_zoxide_query(
        list: &gtk::ListBox,
        results: &Rc<RefCell<Vec<zuki_zoxide::ZoxideEntry>>>,
        counter: &Rc<Cell<u64>>,
        active: &Rc<RefCell<Option<Arc<AtomicBool>>>>,
        query: String,
    ) {
        let my_query_id = counter.get().wrapping_add(1);
        counter.set(my_query_id);
        // This query supersedes the previous one: kill its still-running
        // zoxide worker (the old thread sees its own flag set within
        // ~20 ms and kills the child).
        if let Some(previous) = active.borrow_mut().take() {
            previous.store(true, Ordering::Relaxed);
        }
        let flag = Arc::new(AtomicBool::new(false));
        *active.borrow_mut() = Some(flag.clone());
        let keywords: Vec<String> = query.split_whitespace().map(ToString::to_string).collect();
        let (query_tx, query_rx) =
            std::sync::mpsc::sync_channel::<Result<Vec<zuki_zoxide::ZoxideEntry>, String>>(1);
        std::thread::spawn(move || {
            let refs: Vec<&str> = keywords.iter().map(String::as_str).collect();
            // catch_unwind: a panic in the query worker would abort the
            // process (thread root).
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                zuki_zoxide::query_list(&refs, &flag)
            }))
            .unwrap_or_else(|payload| {
                Err(format!(
                    "zoxide query panicked: {}",
                    panic_payload_message(&payload)
                ))
            });
            let _ = query_tx.send(result);
        });
        let list = list.clone();
        let results = results.clone();
        let counter = counter.clone();
        glib::timeout_add_local(Duration::from_millis(20), move || {
            match query_rx.try_recv() {
                Ok(result) => {
                    // A newer query superseded this run (or the dialog
                    // is already gone): drop the result.
                    if counter.get() != my_query_id || !list.is_mapped() {
                        return glib::ControlFlow::Break;
                    }
                    Self::update_zoxide_list(
                        &list,
                        &results,
                        my_query_id,
                        &counter,
                        &query,
                        result,
                    );
                    glib::ControlFlow::Break
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    if list.is_mapped() {
                        glib::ControlFlow::Continue
                    } else {
                        glib::ControlFlow::Break
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => glib::ControlFlow::Break,
            }
        });
    }

    /// Refill the listbox in the zoxide prompt with the current hits.
    /// Static helper function so we can call it from the `changed` closure
    /// (without dragging `&mut self` through the whole callback
    /// closure state).
    fn update_zoxide_list(
        list: &gtk::ListBox,
        results: &Rc<RefCell<Vec<zuki_zoxide::ZoxideEntry>>>,
        query_id: u64,
        active_id: &Rc<Cell<u64>>,
        query: &str,
        new: Result<Vec<zuki_zoxide::ZoxideEntry>, String>,
    ) {
        if query_id != active_id.get() {
            return;
        }
        // Remove everything (contains the empty-state row and old hits).
        while let Some(first) = list.first_child() {
            list.remove(&first);
        }
        results.borrow_mut().clear();

        match new {
            Ok(entries) if !entries.is_empty() => {
                // Performance: 100 `adw::ActionRow`s cost ~150–200 ms build time.
                // A plain `gtk::Label` in `gtk::ListBoxRow` is ~10× faster —
                // under 20 ms for the whole list at 100 hits. That makes
                // live typing perceptibly snappier.
                const MAX_ROWS: usize = 100;
                let total = entries.len();
                // Store exactly what is rendered below: the row-index →
                // results mapping (Enter/click) never looks past the last
                // rendered row, so an uncapped vec would only grow.
                results
                    .borrow_mut()
                    .extend(entries.iter().take(MAX_ROWS).cloned());
                for e in entries.into_iter().take(MAX_ROWS) {
                    let label_text = e.display_label();
                    let label = gtk::Label::builder()
                        .label(&label_text)
                        .xalign(0.0)
                        .hexpand(true)
                        .ellipsize(gtk::pango::EllipsizeMode::End)
                        .margin_top(6)
                        .margin_bottom(6)
                        .margin_start(10)
                        .margin_end(10)
                        .build();
                    let row = gtk::ListBoxRow::builder()
                        .child(&label)
                        .activatable(true)
                        .build();
                    list.append(&row);
                }
                if total > MAX_ROWS {
                    let note = gtk::Label::builder()
                        .label(t(
                            "y-zoxide-more",
                            &[("n", Value::num((total - MAX_ROWS) as i64))],
                        ))
                        .xalign(0.0)
                        .hexpand(true)
                        .margin_top(4)
                        .margin_bottom(4)
                        .margin_start(10)
                        .build();
                    note.add_css_class("dim-label");
                    let note_row = gtk::ListBoxRow::builder()
                        .child(&note)
                        .activatable(false)
                        .selectable(false)
                        .build();
                    list.append(&note_row);
                }
                // Mark the first hit — Enter without arrows jumps directly.
                if let Some(first) = list.row_at_index(0) {
                    list.select_row(Some(&first));
                }
            }
            Ok(_) => {
                let hint = if query.is_empty() {
                    t0("y-jump-empty-db")
                } else {
                    t0("y-jump-no-matches")
                };
                let label = gtk::Label::builder()
                    .label(hint)
                    .xalign(0.0)
                    .margin_top(6)
                    .margin_bottom(6)
                    .margin_start(10)
                    .build();
                let row = gtk::ListBoxRow::builder()
                    .child(&label)
                    .activatable(false)
                    .selectable(false)
                    .build();
                list.append(&row);
            }
            Err(message) => {
                let label = gtk::Label::builder()
                    .label(t(
                        "y-tool-failed",
                        &[
                            ("tool", Value::str("zoxide")),
                            ("error", Value::str(message.to_string())),
                        ],
                    ))
                    .xalign(0.0)
                    .margin_top(6)
                    .margin_bottom(6)
                    .margin_start(10)
                    .build();
                let row = gtk::ListBoxRow::builder()
                    .child(&label)
                    .activatable(false)
                    .selectable(false)
                    .build();
                list.append(&row);
            }
        }
    }

    fn yank(&mut self, paths: Vec<PathBuf>) {
        let text = paths
            .iter()
            .map(|path| path.display().to_string())
            .collect::<Vec<_>>()
            .join("\n");
        if let Some(display) = gdk::Display::default() {
            display.clipboard().set_text(&text);
        }
        self.set_status(t("y-yanked", &[("n", Value::num(paths.len() as i64))]));
    }

    fn load_directory(&mut self, path: PathBuf) {
        if let Some(job) = self.listing_job.take() {
            job.cancel();
        }
        // Supersede every previous run: its (possibly in-flight) batches
        // carry the old generation and are dropped by the worker
        // message handler. Reset the accumulator for the new run (a
        // reload of the same path would otherwise keep stale growth).
        self.listing_generation += 1;
        let generation = self.listing_generation;
        // "In place" belongs to THIS run only. As a loose flag it leaked
        // into the next navigation when the reload failed or was
        // superseded (no crossfade, the old scroll offset restored onto
        // the new listing).
        self.in_place_generation =
            std::mem::take(&mut self.pending_reload_in_place).then_some(generation);
        // A press position from the previous listing must not drive a
        // drag in the new one.
        self.drag_press_pos = None;
        self.batch_path = Some(path.clone());
        self.pending_batches.clear();
        self.batch_dirty = false;
        // FS watch (re)set: let the old monitor be dropped via RAII
        // (drop stops the watcher), then monitor the new cwd.
        // For remote paths (smb://) or permissions that fails — we
        // log via stdout, but the app stays usable (just without
        // auto-reload), the reload button stays the fallback.
        self.watch = monitor_directory(&path, self.tx.clone());
        let options = ListingOptions {
            show_hidden: self.state.show_hidden,
            sort_by: self.state.sort_by,
            sort_order: self.state.sort_order,
        };
        let tx = self.tx.clone();
        let job = self
            .scheduler
            .submit(Lane::Listing, Priority::Listing, move |token| {
                let batch_tx = tx.clone();
                let path_inner = path.clone();
                let result = read_directory_incremental(&path, &options, move |entries, done| {
                    // Cooperative cancellation: stop sending once the
                    // run is superseded (the generation guard on the
                    // receiving side is the backstop).
                    if token.is_cancelled() {
                        return false;
                    }
                    let _ = batch_tx.send(WorkerMsg::DirectoryBatch {
                        path: path_inner.clone(),
                        entries,
                        done,
                        generation,
                    });
                    !token.is_cancelled()
                })
                .map_err(|error| error.to_string());
                if let Err(message) = result
                    && !token.is_cancelled()
                {
                    let _ = tx.send(WorkerMsg::DirectoryFailed {
                        path,
                        message,
                        generation,
                    });
                }
                !token.is_cancelled()
            });
        self.listing_job = Some(job);
    }

    /// Loads the parent directory for the left Miller column.
    fn request_parent_list(&mut self) {
        if let Some(job) = self.parent_job.take() {
            job.cancel();
        }
        self.parent_generation += 1;
        let generation = self.parent_generation;

        let Some(parent) = self.state.cwd.parent().map(std::path::Path::to_path_buf) else {
            self.refresh_parent_list(Vec::new());
            return;
        };
        let options = ListingOptions {
            show_hidden: self.state.show_hidden,
            sort_by: self.state.sort_by,
            sort_order: self.state.sort_order,
        };
        let tx = self.tx.clone();
        let job = self
            .scheduler
            .submit(Lane::Listing, Priority::Listing, move |token| {
                let result = read_directory_incremental(&parent, &options, {
                    let tx = tx.clone();
                    let parent_inner = parent.clone();
                    move |entries, done| {
                        if done {
                            let _ = tx.send(WorkerMsg::ParentDirectory {
                                path: parent_inner.clone(),
                                generation,
                                result: Ok(entries),
                            });
                        }
                        !token.is_cancelled()
                    }
                })
                .map_err(|error| error.to_string());
                if let Err(message) = result
                    && !token.is_cancelled()
                {
                    let _ = tx.send(WorkerMsg::ParentDirectory {
                        path: parent,
                        generation,
                        result: Err(message),
                    });
                }
                !token.is_cancelled()
            });
        self.parent_job = Some(job);
    }

    fn refresh_parent_list(&mut self, entries: Vec<FsEntry>) {
        self.updating.set(true);
        self.parent_store.remove_all();
        if !entries.is_empty() {
            let items: Vec<glib::Object> = entries
                .into_iter()
                .map(|entry| glib::BoxedAnyObject::new(file_entry(entry)).upcast())
                .collect();
            self.parent_store.splice(0, 0, &items);
        }
        self.updating.set(false);
        self.sync_parent_selection();
    }

    /// Marks the current `cwd` in the parent column and scrolls there.
    fn sync_parent_selection(&mut self) {
        let index = self.parent_index();
        self.updating.set(true);
        match index {
            Some(index) => {
                self.parent_selection.set_selected(index);
                self.parent_view
                    .scroll_to(index, gtk::ListScrollFlags::NONE, None);
            }
            None => self
                .parent_selection
                .set_selected(gtk::INVALID_LIST_POSITION),
        }
        self.updating.set(false);
    }

    fn parent_index(&self) -> Option<u32> {
        let cwd = &self.state.cwd;
        (0..self.parent_store.n_items()).find_map(|index| {
            let object = self.parent_store.item(index)?;
            let boxed = object.downcast::<glib::BoxedAnyObject>().ok()?;
            let entry = boxed.try_borrow::<FileEntry>().ok()?;
            (entry.path == *cwd).then_some(index)
        })
    }

    fn parent_selected_name(&self) -> Option<String> {
        let position = self.parent_selection.selected();
        if position == gtk::INVALID_LIST_POSITION {
            return None;
        }
        let object = self.parent_store.item(position)?;
        let boxed = object.downcast::<glib::BoxedAnyObject>().ok()?;
        let entry = boxed.try_borrow::<FileEntry>().ok()?;
        Some(entry.name.clone())
    }

    fn on_parent_selection(&mut self, position: u32) {
        if position == gtk::INVALID_LIST_POSITION {
            return;
        }
        let Some(entry) = self.parent_entry(position) else {
            return;
        };
        if !entry.is_dir() {
            // Files in the parent column are not navigation targets.
            self.sync_parent_selection();
            return;
        }
        self.run_action(Action::Jump(entry.path));
    }

    fn parent_entry(&self, position: u32) -> Option<FileEntry> {
        let object = self.parent_store.item(position)?;
        let boxed = object.downcast::<glib::BoxedAnyObject>().ok()?;
        boxed
            .try_borrow::<FileEntry>()
            .ok()
            .map(|entry| entry.clone())
    }

    fn request_preview(&mut self) {
        self.request_preview_page(None);
    }

    /// The cursor file changed on disk: re-render it without the
    /// loading state, at the same PDF page, and restore the text
    /// scroll position once the new text is in (`show_preview`).
    fn refresh_preview_in_place(&mut self) {
        let page = self.preview_pdf.map(|pdf| pdf.page).unwrap_or(1);
        self.preview_keep_line = None;
        if self.preview_stack.visible_child_name().as_deref() == Some("text")
            && let Some(adj) = self.preview_view.vadjustment()
        {
            let (iter, _) = self.preview_view.line_at_y(adj.value() as i32);
            self.preview_keep_line = Some(iter.line());
        }
        self.preview_refreshes += 1;
        self.request_preview_page(Some(page));
    }

    /// Requests the preview of the cursor entry. `pdf_page = None` is
    /// the regular request (fresh entry: the pane is reset to the
    /// loading state, PDFs start at page 1). `Some(page)` re-renders
    /// the SAME entry at another PDF page (page seek): the current
    /// page stays on screen until the new one arrives — no flicker
    /// through the loading state on every page turn.
    fn request_preview_page(&mut self, pdf_page: Option<u64>) {
        if let Some(job) = self.preview_job.take() {
            job.cancel();
        }
        self.preview_generation += 1;
        let generation = self.preview_generation;
        if pdf_page.is_none() {
            self.preview_pdf = None;
        }
        self.preview_waiting = false;

        let Some(entry) = self.state.current().cloned() else {
            self.preview_title.set_text(&t0("y-no-selection"));
            self.preview_subtitle.set_text("");
            self.preview_buffer.set_text("");
            self.preview_picture.set_paintable(None::<&gdk::Paintable>);
            self.preview_stack.set_visible_child_name("text");
            return;
        };

        if pdf_page.is_none() {
            self.preview_title.set_text(&entry.name);
            self.preview_subtitle.set_text(&t0("y-preview-loading"));
            self.preview_buffer.set_text("");
            self.preview_picture.set_paintable(None::<&gdk::Paintable>);
            self.preview_stack.set_visible_child_name("text");
            // Slow previews (office conversion, big PDFs, video probe)
            // get a spinner after a short delay — fast ones never see
            // it. Page seeks keep the current page on screen instead.
            self.preview_waiting = true;
            let myself = self.myself_weak();
            glib::timeout_add_local_once(PREVIEW_SPINNER_DELAY, move || {
                if let Some(lock) = myself.upgrade()
                    && let Ok(this) = lock.try_borrow()
                    && this.preview_waiting
                    && this.preview_generation == generation
                {
                    this.preview_stack.set_visible_child_name("loading");
                }
            });
        }

        let page = pdf_page.unwrap_or(1);
        let limits = self.preview_limits.clone();
        let path = entry.path;
        let show_hidden = self.state.show_hidden;
        // Effective color scheme for the font specimen palette; captured
        // on the main thread (the preview job runs on a worker).
        let dark = adw::StyleManager::default().is_dark();
        let tx = self.tx.clone();
        let request_path = path.clone();
        let job = self
            .scheduler
            .submit(Lane::Preview, Priority::Preview, move |token| {
                if token.is_cancelled() {
                    return false;
                }
                // The cancel probe lets the office conversion kill
                // LibreOffice as soon as the cursor moves on.
                let preview = preview_path_with(&path, show_hidden, &limits, dark, page, &|| {
                    token.is_cancelled()
                });
                let _ = tx.send(WorkerMsg::Preview {
                    path: request_path,
                    generation,
                    preview,
                });
                !token.is_cancelled()
            });
        self.preview_job = Some(job);
    }

    /// Helper method: final batch integration. Resets `state.entries` from
    /// the whole listing (via `apply_event`) and updates the UI
    /// (refresh_list, sync_ui, preview, parent). Intermediate batches
    /// don't come in here — they are only accumulated.
    fn apply_directory_batch(&mut self, path: PathBuf, entries: Vec<FsEntry>, done: bool) {
        debug_assert!(done, "intermediate batch reached apply_directory_batch");
        let converted = entries.into_iter().map(file_entry).collect::<Vec<_>>();
        let in_place = self.in_place_generation.take() == Some(self.listing_generation);
        // No-op guard for watch-triggered in-place reloads: transient
        // files (tool sockets, lock files, temp files) are created and
        // deleted within the 150 ms debounce window, so the re-read
        // usually yields exactly the old listing. Rebuilding the store
        // for unchanged content collapses and re-expands the list on
        // every external churn — visible as whole-app jitter plus a
        // busy main thread. A navigation batch never reaches the skip:
        // for it `path` is the target, not the current cwd.
        if in_place && path == self.state.cwd && entries_unchanged(&self.state.entries, &converted)
        {
            self.noop_reloads += 1;
            return;
        }
        let cursor_before = self.state.current().cloned();
        // Reload = the current directory again, no navigation pending
        // (watch, task end, tab switch) — the core's definition.
        let is_reload = self.state.pending.is_none() && path == self.state.cwd;
        let event = CoreEvent::DirectoryLoaded {
            path: path.clone(),
            entries: converted,
        };
        let effects = apply_event(&mut self.state, event);
        // Trash-view flag: the tab/window titles show the trash label
        // while the cwd is the trash `files` directory.
        self.state.active_mut().trash = trash::is_files_dir(&self.state.cwd);
        // Paste focus: if a paste task just finished, the pasted
        // entries become the selection (Nautilus/Explorer semantics).
        // Only when this batch is the reload of the paste destination
        // AND that directory is still the active cwd — otherwise the
        // user moved on and the (stale) focus is simply dropped.
        if let Some((dst, targets)) = self.pending_paste_focus.take()
            && path == dst
            && self.state.cwd == dst
            && let Some((selected, cursor)) =
                paste_focus(&self.state.entries, &self.state.visible_indices, &targets)
        {
            self.state.selected = selected;
            self.state.cursor = cursor;
        }
        if in_place {
            self.refresh_list_in_place();
        } else {
            self.refresh_list();
        }
        self.sync_ui();
        self.request_parent_list();
        // The preview only follows a reload when the cursor entry is
        // new or changed on disk — a file appearing next door must not
        // reset the preview (flicker, lost PDF page / scroll).
        match preview_refresh(cursor_before.as_ref(), self.state.current(), in_place) {
            PreviewRefresh::Keep => {}
            PreviewRefresh::InPlace => self.refresh_preview_in_place(),
            PreviewRefresh::Fresh => self.request_preview(),
        }
        for effect in effects {
            self.handle_effect(effect);
        }
        self.query_free_space();
        // Same rule as the core: a reload keeps an unseen error (e.g. the
        // failed task reloads the folder right after its error toast).
        if !(is_reload && self.state.status.is_error()) {
            self.set_status(t(
                "y-entries",
                &[("n", Value::num(self.state.entries.len() as i64))],
            ));
        }
    }

    /// Batches that are still left over during the poll are
    /// appended (not final). Called at the end of the 8 ms poll loop.
    fn flush_listing_batches(&mut self) {
        if !self.batch_dirty || self.batch_path.is_none() {
            return;
        }
        // We only collect anymore — state.entries is set only on the final
        // batch. Here only a status preview so the user sees
        // that it is loading.
        let collect = self.pending_batches.len();
        if collect > 0 && !self.state.status.is_error() {
            self.set_status(t("y-entries-loaded", &[("n", Value::num(collect as i64))]));
        }
    }

    fn on_worker_message(&mut self, message: WorkerMsg) {
        match message {
            WorkerMsg::DirectoryBatch {
                path,
                entries,
                done,
                generation,
            } => {
                // Stale run (superseded navigation, tab switch, reload of
                // a directory the user already left): drop without touching
                // the accumulator. Cancellation is cooperative, so this
                // generation check — not the job cancel — is the guard.
                if generation != self.listing_generation {
                    return;
                }
                // Incremental merging: intermediate batches are
                // *only* accumulated. Only the final batch updates state
                // and store — that makes the 50k case O(n) instead of O(n²).
                let path_changed = self.batch_path.as_ref() != Some(&path);
                if path_changed {
                    // New load: reset the accumulator.
                    self.batch_path = Some(path.clone());
                    self.pending_batches.clear();
                    self.batch_dirty = false;
                    if done {
                        // Only a single batch: finalize directly.
                        self.batch_path = None;
                        self.apply_directory_batch(path, entries, true);
                        return;
                    }
                    // First intermediate batch: accumulate and give a status update.
                    self.pending_batches.extend(entries);
                    self.batch_dirty = true;
                    self.set_status(t(
                        "y-loading",
                        &[(
                            "path",
                            Value::str(self.batch_path.as_ref().unwrap().display().to_string()),
                        )],
                    ));
                    return;
                }

                // Same run.
                if done {
                    // The final batch comes back as a *fully sorted*
                    // complete list — the accumulator is thus superfluous.
                    self.pending_batches.clear();
                    self.batch_path = None;
                    self.batch_dirty = false;
                    self.apply_directory_batch(path, entries, true);
                } else {
                    self.pending_batches.extend(entries);
                    self.batch_dirty = true;
                }
            }
            WorkerMsg::DirectoryFailed {
                path,
                message,
                generation,
            } => {
                if generation != self.listing_generation {
                    return;
                }
                self.batch_path = None;
                self.pending_batches.clear();
                self.batch_dirty = false;

                let event = CoreEvent::DirectoryFailed { path, message };
                let effects = apply_event(&mut self.state, event);
                self.refresh_list();
                self.sync_ui();
                self.request_parent_list();
                self.request_preview();
                for effect in effects {
                    self.handle_effect(effect);
                }
            }
            WorkerMsg::ParentDirectory {
                path,
                generation,
                result,
            } => {
                if generation != self.parent_generation {
                    return;
                }
                if self.state.cwd.parent() != Some(path.as_path()) {
                    return;
                }
                self.refresh_parent_list(result.unwrap_or_default());
            }
            WorkerMsg::Preview {
                path,
                generation,
                preview,
            } => {
                if generation != self.preview_generation {
                    return;
                }
                if self.state.current().map(|entry| &entry.path) != Some(&path) {
                    return;
                }
                self.show_preview(preview);
            }
            WorkerMsg::Toast { text, error } => self.show_toast(&text, error),
            WorkerMsg::ReloadDirectory { path } => self.load_directory(path),
            WorkerMsg::PasteFocus { path, targets } => {
                // Remember where the paste landed; the reload (sent
                // right after this message) applies the focus in
                // `apply_directory_batch` when its batch arrives.
                self.pending_paste_focus = Some((path, targets));
            }
            WorkerMsg::WatchFileChanged { path, file } => {
                if path == self.state.cwd
                    && self.state.current().is_some_and(|entry| entry.path == file)
                {
                    self.schedule_watch_reload(path);
                }
            }
            WorkerMsg::WatchEvent { path } => self.schedule_watch_reload(path),
            WorkerMsg::TaskProgress {
                task_id,
                done,
                total,
            } => {
                if let Some(task) = self.tasks.iter_mut().find(|t| t.seq == task_id) {
                    task.done = Some(done);
                    task.total = Some(total);
                }
                self.render_tasks();
            }
            WorkerMsg::TaskFinished { task_id } => {
                if let Some(task) = self.tasks.iter_mut().find(|t| t.seq == task_id) {
                    task.running = false;
                    task.done = task.total.or(task.done);
                }
                self.prune_finished_tasks();
                self.render_tasks();
            }
            WorkerMsg::FileInfo { paths, rows } => {
                // Race guard: the dialog may have been closed or
                // replaced by a new one in the meantime (path guard).
                let Some(active) = self.active_fileinfo.clone() else {
                    return;
                };
                if active.paths != paths {
                    return;
                }
                // Remove the placeholder ("…") and possibly old children.
                let mut child = active.rows_box.first_child();
                while let Some(c) = child {
                    let next = c.next_sibling();
                    active.rows_box.remove(&c);
                    child = next;
                }
                match rows {
                    Ok(rows) => {
                        for (key, value) in rows {
                            let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
                            let key_label = gtk::Label::new(Some(&key));
                            key_label.add_css_class("dim-label");
                            key_label.set_xalign(0.0);
                            key_label.set_width_chars(12);
                            let value_label = gtk::Label::builder()
                                .label(&value)
                                .xalign(0.0)
                                .hexpand(true)
                                .build();
                            if value.len() > 60 {
                                // Long values (esp. the path) are copyable
                                // by mouse and wrap instead of running on.
                                value_label.set_selectable(true);
                                value_label.set_wrap(true);
                                value_label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
                            }
                            row.append(&key_label);
                            row.append(&value_label);
                            active.rows_box.append(&row);
                        }
                    }
                    Err(message) => {
                        let label = gtk::Label::builder()
                            .label(t(
                                "y-fileinfo-load-error",
                                &[("message", Value::str(message.to_string()))],
                            ))
                            .xalign(0.0)
                            .build();
                        label.add_css_class("error");
                        active.rows_box.append(&label);
                    }
                }
            }
        }
    }

    /// Task history cap: the list must not grow unboundedly in long
    /// sessions. Running tasks always stay; of the finished ones only
    /// the newest MAX entries remain (the vec is in seq order, so the
    /// oldest finished are dropped first).
    fn prune_finished_tasks(&mut self) {
        const MAX_FINISHED: usize = 100;
        let n_finished = self.tasks.iter().filter(|t| !t.running).count();
        if n_finished <= MAX_FINISHED {
            return;
        }
        let mut to_drop = n_finished - MAX_FINISHED;
        let mut keep = Vec::with_capacity(self.tasks.len());
        for task in self.tasks.drain(..) {
            if !task.running && to_drop > 0 {
                to_drop -= 1;
            } else {
                keep.push(task);
            }
        }
        self.tasks = keep;
    }

    /// Rebuilds the task overlay from the registry. Runs on every
    /// task status change (start, progress, finish, cancel).
    fn render_tasks(&mut self) {
        let rows: Vec<TaskRow> = self
            .tasks
            .iter()
            .map(|t| TaskRow {
                done: t.done,
                total: t.total,
                label: t.label.clone(),
                running: t.running,
            })
            .collect();
        self.tasks_overlay.render(&rows);
    }

    /// Applies the GtkSourceView style scheme matching the effective
    /// color scheme (`preferred_scheme_id`): the default SourceView
    /// scheme is light, so without this a dark theme shows a white
    /// preview box. Called for every preview and on live theme
    /// switches (see `connect_dark_notify` in `build`).
    fn apply_preview_style(&mut self) {
        let dark = adw::StyleManager::default().is_dark();
        let manager = sourceview::StyleSchemeManager::default();
        let scheme_ids = manager.scheme_ids();
        let ids: Vec<&str> = scheme_ids.iter().map(|id| id.as_str()).collect();
        let scheme = preferred_scheme_id(dark, &ids).and_then(|id| manager.scheme(id));
        self.preview_buffer.set_style_scheme(scheme.as_ref());
        self.preview_scheme = scheme.as_ref().map(|s| s.id().to_string());
    }

    fn show_preview(&mut self, preview: Preview) {
        self.preview_waiting = false;
        self.preview_title.set_text(&preview.title);
        let mut subtitle = preview.subtitle.clone();
        if preview.truncated {
            subtitle.push_str(" · ");
            subtitle.push_str(&t0("y-preview-output-truncated"));
        }
        self.preview_subtitle.set_text(&subtitle);
        // The page actually rendered (clamped by the preview crate);
        // `None` for everything that is not a PDF.
        self.preview_pdf = preview.pdf;

        if let Some(image) = preview.image {
            let format = if image.has_alpha {
                gdk::MemoryFormat::R8g8b8a8
            } else {
                gdk::MemoryFormat::R8g8b8
            };
            let bytes = glib::Bytes::from_owned(image.pixels);
            let texture =
                gdk::MemoryTexture::new(image.width, image.height, format, &bytes, image.rowstride);
            self.preview_picture.set_paintable(Some(&texture));
            self.preview_stack.set_visible_child_name("image");
        } else {
            self.preview_buffer
                .set_text(&truncate_for_display(&preview.body));
            // Syntax highlighting: Preview.language is a GtkSourceView
            // language id (zuki-preview::language_for); None for plain
            // text, which also resets a language left over from a
            // previous preview.
            let language = preview
                .language
                .as_deref()
                .and_then(|id| sourceview::LanguageManager::default().language(id));
            self.preview_buffer.set_language(language.as_ref());
            self.preview_language = language.as_ref().map(|l| l.id().to_string());
            // The style scheme must track the color scheme: the
            // SourceView default scheme is light (white background,
            // dark text), which would look like a foreign box on a
            // dark theme.
            self.apply_preview_style();
            self.preview_stack.set_visible_child_name("text");
            // In-place refresh: back to the line the user was reading.
            // scroll_to_mark is deferred by GtkTextView until the new
            // text is laid out (a plain adjustment value would be
            // clamped against the old/half-built layout).
            // `set_text` leaves the insert cursor at the END of the new
            // text, and GtkTextView may scroll a moved cursor into view
            // on its own — racing the scroll below and sometimes winning
            // (the refreshed preview jumped to the end, ~1 run in 5).
            // Park the cursor where the view should be: the kept line,
            // or the top for a fresh preview.
            let start = self.preview_buffer.start_iter();
            self.preview_buffer.place_cursor(&start);
            if let Some(line) = self.preview_keep_line.take() {
                let iter = self
                    .preview_buffer
                    .iter_at_line(line)
                    .unwrap_or_else(|| self.preview_buffer.end_iter());
                self.preview_buffer.place_cursor(&iter);
                let mark = match self.preview_buffer.mark("zuki-keep-line") {
                    Some(mark) => {
                        self.preview_buffer.move_mark(&mark, &iter);
                        mark
                    }
                    None => self
                        .preview_buffer
                        .create_mark(Some("zuki-keep-line"), &iter, true),
                };
                self.preview_view.scroll_to_mark(&mark, 0.0, true, 0.0, 0.0);
            }
        }
        self.preview_keep_line = None;
    }

    fn on_selection(&mut self, position: u32) {
        if position == gtk::INVALID_LIST_POSITION {
            return;
        }
        if self.state.select(position as usize) {
            self.sync_ui();
            self.request_preview();
        }
    }

    fn activate(&mut self, position: u32) {
        if position == gtk::INVALID_LIST_POSITION {
            return;
        }
        self.state.select(position as usize);
        self.run_action(Action::Enter);
    }

    fn refresh_list(&mut self) {
        self.refresh_list_inner(false);
    }

    /// In-place reload without page flip: used by the FS watch. That
    /// keeps the ScrolledWindow viewport + alphabetic placement consistent;
    /// the visual transition is an immediate swap (no crossfade).
    fn refresh_list_in_place(&mut self) {
        // Remember the viewport offset BEFORE the rebuild: `store.remove_all()`
        // collapses the list height to 0, the ScrolledWindow adjustment
        // gets clamped to 0 — without restoration the view
        // stays at the top after an FS watch reload.
        let page = &self.list_pages[self.active_page];
        let vadj = page.scroll.vadjustment();
        let offset = vadj.value();
        self.refresh_list_inner(true);
        // Restoration asynchronous: the row heights (and thus
        // `upper`) are only measured after the next layout cycle.
        // We poll via a 16 ms timeout until the content is tall
        // enough again (or ~200 ms have passed), then set_value(offset).
        // Without polling set_value() would be clamped to 0 immediately.
        let mut tries = 0u32;
        glib::timeout_add_local(Duration::from_millis(16), move || {
            tries += 1;
            let max = (vadj.upper() - vadj.page_size()).max(0.0);
            if offset <= max || tries >= 12 {
                vadj.set_value(offset.min(max));
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
    }

    fn refresh_list_inner(&mut self, in_place: bool) {
        let next = 1 - self.active_page;
        let had_focus = self.current_page().view.is_focus();

        // With an active filter (`state.filter_query`) we only serve the
        // visible entries — the visible list in the UI then mirrors
        // exactly `state.visible_indices`.
        self.updating.set(true);
        {
            let page = if in_place {
                &self.list_pages[self.active_page]
            } else {
                &self.list_pages[next]
            };
            page.store.remove_all();
            if !self.state.visible_is_empty() {
                // On rebuild, project the `selected` flag from AppState::selected
                // into the entry clones — only then does the row
                // binder see the state without dealing with the BTreeSet.
                let selected = &self.state.selected;
                let items: Vec<glib::Object> = self
                    .state
                    .visible_indices
                    .iter()
                    .map(|&i| {
                        let mut entry = self.state.entries[i].clone();
                        entry.selected = selected.contains(&i);
                        glib::BoxedAnyObject::new(entry).upcast()
                    })
                    .collect();
                page.store.splice(0, 0, &items);
                page.selection.set_selected(self.state.cursor as u32);
            } else {
                page.selection.set_selected(gtk::INVALID_LIST_POSITION);
            }
        }
        self.updating.set(false);

        if !in_place {
            // Original behavior: page flip with crossfade on nav switch.
            self.active_page = next;
            self.list_stack
                .set_visible_child_name(LIST_PAGE_NAMES[next]);
            if had_focus {
                self.list_pages[next].view.grab_focus();
            }
        } else if had_focus {
            // In-place: the active page was spliced, focus stays though.
            self.list_pages[self.active_page].view.grab_focus();
        }
        self.sync_selection();
    }

    /// Updates exactly ONE row in the store if its
    /// `selected` flag changed (toggle selection via space). Replaces
    /// the full refresh that would destroy the viewport scroll state.
    ///
    /// `idx` is the index into `state.entries` — with an active filter we
    /// map via `visible_indices` to the position in the store. If the
    /// index is not visible (filtered out), there is nothing to do.
    fn patch_row_selection(&mut self, idx: usize) {
        let visible_pos = self.state.visible_indices.iter().position(|&i| i == idx);
        let Some(visible_pos) = visible_pos else {
            return;
        };
        let page = &self.list_pages[self.active_page];
        let Some(obj) = page.store.item(visible_pos as u32) else {
            return;
        };
        let Ok(bo) = obj.downcast::<glib::BoxedAnyObject>() else {
            return;
        };
        let mut entry: zuki_core::FileEntry = bo.borrow::<zuki_core::FileEntry>().clone();
        let should_selected = self.state.selected.contains(&idx);
        if entry.selected == should_selected {
            return; // nichts zu tun
        }
        entry.selected = should_selected;
        // Replace: a splice at the same position removes+inserts; GTK
        // only re-renders this row, viewport/scroll stay stable.
        let items: Vec<glib::Object> = vec![glib::BoxedAnyObject::new(entry).upcast()];
        self.updating.set(true);
        page.store.splice(visible_pos as u32, 1, &items);
        self.updating.set(false);
    }

    fn sync_selection(&mut self) {
        if self.state.visible_is_empty() {
            return;
        }
        let cursor = self.state.cursor as u32;
        let page = &self.list_pages[self.active_page];
        if page.selection.selected() != cursor {
            self.updating.set(true);
            page.selection.set_selected(cursor);
            self.updating.set(false);
        }
        page.view
            .scroll_to(cursor, gtk::ListScrollFlags::NONE, None);
    }

    fn sync_ui(&mut self) {
        // The trash view shows the trash label instead of the raw
        // `…/Trash/files` path (it carries no navigational value).
        // While the location bar is being edited, its text is
        // user-owned — never clobber it mid-typing.
        if !self.location_active && !self.path_entry.is_focus() {
            let path_text = if self.state.trash {
                t0("y-tab-trash")
            } else {
                self.state.cwd.display().to_string()
            };
            self.path_entry.set_text(&path_text);
        }
        // Status line: mode ([VISUAL] / [SELECTED n]) + core status.
        // Yazi parity: "N selected" is prepended prominently so the
        // user always has the active multi-selection in view.
        let n_sel = self.state.selected.len();
        let status_text = if let Some(anchor) = self.state.visual_anchor {
            let (lo, hi) = if anchor <= self.state.cursor {
                (anchor, self.state.cursor)
            } else {
                (self.state.cursor, anchor)
            };
            let suffix = if n_sel > 0 {
                format!(
                    " {}",
                    t("y-tag-selected", &[("n", Value::num(n_sel as i64))])
                )
            } else {
                String::new()
            };
            format!(
                "{}{suffix} {}",
                t(
                    "y-tag-visual",
                    &[
                        ("lo", Value::num(lo as i64 + 1)),
                        ("hi", Value::num(hi as i64 + 1)),
                    ],
                ),
                self.state.status.text()
            )
        } else if n_sel > 0 {
            format!(
                "{} {}",
                t("y-tag-selected", &[("n", Value::num(n_sel as i64))]),
                self.state.status.text()
            )
        } else {
            self.state.status.text().to_string()
        };
        self.status_label.set_text(&status_text);
        if self.state.status.is_error() {
            self.status_label.add_css_class("error");
        } else {
            self.status_label.remove_css_class("error");
        }
        // Visual mode: accent color for the status bar.
        if self.state.visual_active() {
            self.status_label.add_css_class("accent");
        } else {
            self.status_label.remove_css_class("accent");
        }
        self.sync_status_info();
        self.back_button.set_sensitive(self.state.can_go_back());
        self.forward_button
            .set_sensitive(self.state.can_go_forward());
        let window_title = if self.state.trash {
            t0("y-tab-trash")
        } else {
            self.state.cwd.display().to_string()
        };
        self.window
            .set_title(Some(&format!("{window_title} — Zuki")));

        self.sync_tab_bar();
    }

    /// Rebuilds the tab strip: one pill per tab with title and close-X,
    /// and a "+" button at the end for new. Changes to the tabs happen
    /// exclusively via reducer actions. The rebuild is skipped when the
    /// tab state (count, active tab, titles) is unchanged since the
    /// last render — sync_ui runs on every keystroke, and tearing down
    /// and recreating the pills with their signal connections is the
    /// expensive part.
    fn sync_tab_bar(&mut self) {
        let signature = self
            .state
            .tabs
            .iter()
            .map(|tab| tab.title())
            .collect::<Vec<_>>()
            .join("\u{0}")
            + &format!("\u{1}{}", self.state.active_tab);
        if signature == self.tab_bar_signature {
            return;
        }
        self.tab_bar_signature = signature;
        while let Some(first) = self.tab_bar.first_child() {
            self.tab_bar.remove(&first);
        }
        if self.state.tabs.len() > 1 {
            let active = self.state.active_tab;
            let n_tabs = self.state.tabs.len();
            for (i, tab) in self.state.tabs.iter().enumerate() {
                // Title: custom name if set (t r),
                // otherwise cwd basename — logic in `TabState::title()`.
                let name = tab.title();
                // Pill: a box container with the title label and close-X
                // on the right. The title button switches, the X closes.
                let pill = gtk::Box::new(gtk::Orientation::Horizontal, 2);
                let title_button = gtk::Button::builder()
                    .label(format!("{} {}", i + 1, name))
                    .build();
                title_button.add_css_class("zuki-tab");
                if i == active {
                    title_button.add_css_class("zuki-tab-active");
                }
                let myself_for_switch = self.myself_weak();
                title_button.connect_clicked(move |_| {
                    if let Some(lock) = myself_for_switch.upgrade()
                        && let Ok(mut this) = lock.try_borrow_mut()
                    {
                        this.dispatch_noteless(Action::TabSwitch(i));
                    }
                });
                pill.append(&title_button);

                // Only show the close-X when there is more than 1 tab: prevents
                // a quit surprise (yazi rule: last tab = quit).
                if n_tabs > 1 {
                    let close_button = gtk::Button::builder().label("×").build();
                    close_button.add_css_class("zuki-tab-close");
                    close_button.set_tooltip_text(Some(&t0("y-tooltip-close-tab")));
                    let myself_for_close = self.myself_weak();
                    close_button.connect_clicked(move |_| {
                        if let Some(lock) = myself_for_close.upgrade()
                            && let Ok(mut this) = lock.try_borrow_mut()
                        {
                            // The tab index is known; we dispatch
                            // TabSwitch + TabClose directly, so the core
                            // gets the right index, even if the
                            // clicked tab is not the active one.
                            this.dispatch_noteless(Action::TabSwitch(i));
                            this.dispatch_noteless(Action::TabClose);
                        }
                    });
                    pill.append(&close_button);
                }
                self.tab_bar.append(&pill);
            }

            // "+" button at the end for a new tab (yazi `t t`).
            let new_button = gtk::Button::builder().label("+").build();
            new_button.add_css_class("zuki-tab-new");
            new_button.set_tooltip_text(Some(&t0("y-tooltip-new-tab")));
            let myself_for_new = self.myself_weak();
            new_button.connect_clicked(move |_| {
                if let Some(lock) = myself_for_new.upgrade()
                    && let Ok(mut this) = lock.try_borrow_mut()
                {
                    this.dispatch_noteless(Action::TabNew);
                }
            });
            self.tab_bar.append(&new_button);
        }
    }

    fn set_status(&mut self, status: impl Into<String>) {
        self.state.status = zuki_core::Status::Info(status.into());
        self.status_label.set_text(self.state.status.text());
    }

    /// Shows a non-intrusive toast message: successes 3 s, errors 6 s with
    /// high priority (overwrites running toasts) and a ⚠ prefix.
    /// No markup: paths in error messages could otherwise contain
    /// `%` characters and distort the display.
    fn show_toast(&mut self, text: &str, error: bool) {
        // Show errors additionally persistently in the status line (red); the
        // toast itself is fleeting.
        if error {
            self.state.status = zuki_core::Status::Error(text.to_string());
            self.status_label.set_text(text);
            self.status_label.add_css_class("error");
        }
        let title = if error {
            format!("⚠ {text}")
        } else {
            text.to_string()
        };
        // No Pango markup: titles carry raw file names and OS errors —
        // `Tom & Jerry.mp4` or a `<` would break the markup parse and
        // leave an empty toast (libadwaita parses titles by default).
        let toast = adw::Toast::builder()
            .title(title)
            .use_markup(false)
            .timeout(if error { 6 } else { 3 })
            .priority(if error {
                adw::ToastPriority::High
            } else {
                adw::ToastPriority::Normal
            })
            .build();
        self.toast_overlay.add_toast(toast);
    }

    /// About dialog with the bundled zuki logo, version and license.
    /// Custom `adw::Dialog` — the GNOME-standard about widgets
    /// (`adw::AboutWindow`, `adw::AboutDialog`) only accept an icon
    /// *name* from the icon theme, no custom image (no `logo`
    /// property on either class, verified against the installed
    /// libadwaita 1.10). Esc and the close button close it natively;
    /// the open dialog counts in `open_dialogs` (keyboard guard +
    /// smoke report) and in `about_dialog` (no double dialogs).
    fn open_about(&mut self) {
        if self.about_dialog.is_some() {
            return;
        }
        let bytes = glib::Bytes::from_static(include_bytes!("../../../data/zuki-logo.png"));
        let stream = gio::MemoryInputStream::from_bytes(&bytes);
        let logo = gdk_pixbuf::Pixbuf::from_stream(&stream, None::<&gio::Cancellable>)
            .expect("the bundled logo must decode");
        let texture = gdk::Texture::for_pixbuf(&logo);
        let picture = gtk::Picture::builder()
            .paintable(&texture)
            .content_fit(gtk::ContentFit::Contain)
            .build();
        picture.set_size_request(128, 128);
        picture.set_halign(gtk::Align::Center);
        let name = gtk::Label::builder().label("Zuki").build();
        name.add_css_class("title-1");
        name.set_halign(gtk::Align::Center);
        let version = gtk::Label::builder()
            .label(format!("v{}", env!("CARGO_PKG_VERSION")))
            .build();
        version.add_css_class("dim-label");
        version.set_halign(gtk::Align::Center);
        let comments = gtk::Label::builder().label(t0("y-about-comments")).build();
        comments.set_wrap(true);
        comments.set_justify(gtk::Justification::Center);
        comments.set_max_width_chars(30);
        comments.add_css_class("dim-label");
        comments.set_halign(gtk::Align::Center);
        let license = gtk::Label::builder().label(t0("y-about-license")).build();
        license.add_css_class("dim-label");
        license.set_halign(gtk::Align::Center);
        license.set_margin_top(16);

        let vbox = gtk::Box::new(gtk::Orientation::Vertical, 8);
        vbox.set_margin_top(24);
        vbox.set_margin_bottom(24);
        vbox.set_margin_start(24);
        vbox.set_margin_end(24);
        vbox.append(&picture);
        vbox.append(&name);
        vbox.append(&version);
        vbox.append(&comments);
        vbox.append(&license);
        let about = adw::Dialog::builder()
            .title(t0("y-about-menu"))
            .content_width(340)
            .child(&vbox)
            .build();
        self.open_dialogs += 1;
        let myself = self.myself_weak();
        about.connect_closed(move |_| {
            if let Some(lock) = myself.upgrade()
                && let Ok(mut this) = lock.try_borrow_mut()
            {
                this.open_dialogs = this.open_dialogs.saturating_sub(1);
                this.about_dialog = None;
            }
        });
        self.about_dialog = Some(about.clone());
        about.present(Some(&self.window));
    }

    /// Opens the help screen (`~`): a modal dialog listing every
    /// binding of the LOADED keymap — defaults plus the yazi import
    /// and the user's own `keymap.toml` — grouped by context.
    /// Non-preset bindings are marked so custom keys stand out. Esc
    /// closes (adw::Dialog default; under smoke the injector routes
    /// it, see the smoke key loop). Tracked in `help_dialog` (no
    /// double dialogs) and counted in `open_dialogs` (keyboard guard
    /// + `dialogs_open=` in the smoke report).
    fn open_help(&mut self) {
        if self.help_dialog.is_some() {
            return;
        }
        let list_box = gtk::ListBox::builder().build();
        for (context, bindings) in self.keymap.keymap.bindings.iter() {
            // Friendly section label (the raw context keys like "mgr"
            // are config-file terms, not UI text).
            let header_label = match context {
                Context::Mgr => t0("y-help-ctx-mgr"),
                Context::Tasks => t0("y-help-ctx-tasks"),
                Context::Spot => t0("y-help-ctx-spot"),
                Context::Pick => t0("y-help-ctx-pick"),
                Context::Input => t0("y-help-ctx-input"),
                Context::Confirm => t0("y-help-ctx-confirm"),
                Context::Cmp => t0("y-help-ctx-cmp"),
                Context::Help => t0("y-help-ctx-help"),
            };
            let header = gtk::Label::builder().label(header_label).build();
            header.add_css_class("title-3");
            header.set_xalign(0.0);
            header.set_margin_top(8);
            header.set_margin_bottom(4);
            // Non-selectable row: a plain appended label becomes a
            // selectable ListBoxRow and the first one carries the
            // selection highlight (the blue bar on the header).
            let header_row = gtk::ListBoxRow::builder().child(&header).build();
            header_row.set_selectable(false);
            list_box.append(&header_row);
            for binding in bindings {
                if binding.is_noop() {
                    // `noop` unbinds a key (yazi); nothing to show.
                    continue;
                }
                let is_custom = !matches!(binding.source, BindingSource::Preset);
                let key = gtk::Label::builder().label(binding.chord_string()).build();
                key.add_css_class("monospace");
                key.set_xalign(0.0);
                key.set_width_chars(12);
                let desc = gtk::Label::builder()
                    .label(binding.desc.clone().unwrap_or_else(|| "–".to_string()))
                    .build();
                desc.add_css_class("dim-label");
                desc.set_xalign(0.0);
                desc.set_hexpand(true);
                let row_box = gtk::Box::new(gtk::Orientation::Horizontal, 12);
                row_box.append(&key);
                row_box.append(&desc);
                if is_custom {
                    let tag = gtk::Label::builder().label(t0("y-help-custom")).build();
                    tag.add_css_class("dim-label");
                    row_box.append(&tag);
                }
                let row = gtk::ListBoxRow::builder().child(&row_box).build();
                row.set_selectable(false);
                list_box.append(&row);
            }
        }
        let scrolled = gtk::ScrolledWindow::builder().child(&list_box).build();
        // Breathing room: the dialog's own padding is thin, so the
        // list sat flush against the edges ("eingequetscht" report).
        scrolled.set_margin_start(16);
        scrolled.set_margin_end(16);
        scrolled.set_margin_top(8);
        scrolled.set_margin_bottom(12);
        // Size negotiation: the adw::Dialog takes the child's MINIMUM
        // size (a vexpand ScrolledWindow collapses its natural height,
        // which squeezed the dialog to one row — that was the
        // "only shows Enter" bug). So clamp with a near-fixed content
        // height: min 440 (the default keymap has ~265 bindings, so
        // scrolling is unavoidable anyway; ~17 rows visible), max 480.
        scrolled.set_min_content_height(440);
        scrolled.set_max_content_height(480);
        let help = adw::Dialog::builder()
            .title(t0("y-help-title"))
            .content_width(620)
            .child(&scrolled)
            .build();
        self.open_dialogs += 1;
        let myself = self.myself_weak();
        help.connect_closed(move |_| {
            if let Some(lock) = myself.upgrade()
                && let Ok(mut this) = lock.try_borrow_mut()
            {
                this.open_dialogs = this.open_dialogs.saturating_sub(1);
                this.help_dialog = None;
                this.help_scroll_adj = None;
            }
        });
        // Emacs scrolling (project convention for modal dialogs):
        // <C-n> / <C-p> move the list one step. The capture-phase
        // controller sees real key events; smoke keys are routed by
        // the injector instead (same step constant).
        let key = gtk::EventControllerKey::new();
        key.set_propagation_phase(gtk::PropagationPhase::Capture);
        let scrolled_weak = scrolled.downgrade();
        key.connect_key_pressed(move |_, keyval, _, modifiers| {
            let Some(scrolled) = scrolled_weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let ctrl = modifiers.contains(gdk::ModifierType::CONTROL_MASK);
            let delta = match keyval {
                // Emacs: <C-n>/<C-p>; Vi: plain j/k — and the shifted
                // J/K (yazi's preview-seek keys, common muscle memory).
                gdk::Key::n if ctrl => HELP_SCROLL_STEP,
                gdk::Key::p if ctrl => -HELP_SCROLL_STEP,
                gdk::Key::j | gdk::Key::J if !ctrl => HELP_SCROLL_STEP,
                gdk::Key::k | gdk::Key::K if !ctrl => -HELP_SCROLL_STEP,
                _ => return glib::Propagation::Proceed,
            };
            let adj = scrolled.vadjustment();
            let max = (adj.upper() - adj.page_size()).max(0.0);
            adj.set_value((adj.value() + delta).clamp(0.0, max));
            glib::Propagation::Stop
        });
        help.add_controller(key);
        self.help_dialog = Some(help.clone());
        self.help_scroll_adj = Some(scrolled.vadjustment());
        help.present(Some(&self.window));
    }

    /// Runs an external command (yazi `spawn`) detached via `sh -c`.
    /// Stdout/Err/In land in `/dev/null`, so e.g. `kitty` spawns don't
    /// create pipe blocks. It is not waited for at zuki exit.
    fn run_shell_command(
        &mut self,
        command: &str,
        cwd: &Path,
        selected: &[PathBuf],
        current: Option<&Path>,
    ) {
        let child = spawn_shell_command(command, cwd, selected, current)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        match child {
            Ok(_) => {}
            Err(error) => {
                let message = t(
                    "y-spawn-failed",
                    &[("error", Value::str(error.to_string()))],
                );
                self.show_toast(&message, true);
            }
        }
    }
}

/// The PDF page a `seek` lands on: one page per key press in the
/// direction of `amount` (yazi parity — its pdf previewer clamps the
/// seek units to ±1), clamped to the document. Without a known page
/// count there is nothing to turn to.
fn pdf_seek_target(pdf: PdfPage, amount: i32) -> u64 {
    let Some(pages) = pdf.pages else {
        return pdf.page;
    };
    let last = pages.max(1);
    match amount.signum() {
        1 => pdf.page.saturating_add(1).min(last),
        -1 => pdf.page.saturating_sub(1).max(1),
        _ => pdf.page,
    }
}

/// Builds the `sh -c` command with the spawn environment contract:
/// - `PWD`/`CWD` = active cwd (additionally as working directory)
/// - `SELECTED` = marked paths, shell-quoted (empty if none)
/// - `CURRENT` = cursor path, shell-quoted (empty if a directory)
fn spawn_shell_command(
    command: &str,
    cwd: &Path,
    selected: &[PathBuf],
    current: Option<&Path>,
) -> std::process::Command {
    let selected_quoted: Vec<String> = selected
        .iter()
        .map(|p| shell_quote(p.to_string_lossy().as_ref()))
        .collect();
    let current_quoted = current.map(|p| shell_quote(p.to_string_lossy().as_ref()));
    let mut cmd = std::process::Command::new("sh");
    cmd.arg("-c")
        .arg(command)
        .current_dir(cwd)
        .env("PWD", cwd.as_os_str())
        .env("CWD", cwd.as_os_str())
        .env("SELECTED", selected_quoted.join(" "))
        .env("CURRENT", current_quoted.unwrap_or_default());
    cmd
}

/// POSIX single-quote: wraps `value` in '...' and escapes embedded
/// ' as '\'' — the only shell-safe variant that does not
/// trigger interpretation by `sh -c`. Yazi does it identically
/// (see `quote` in yazi-core/src/fm/tasks/).
fn shell_quote(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('\'');
    for c in value.chars() {
        if c == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(c);
        }
    }
    out.push('\'');
    out
}

/// Qdata key on the [`gtk::ListView`] — stores the page index as a
/// 'static str tag ("0"/"1") for the click gesture traversal.
const PAGE_TAG_KEY: &str = "zuki-page-idx";
const PAGE_TAG_LEFT: &str = "0";
const PAGE_TAG_RIGHT: &str = "1";

/// Qdata key on the row widget (`gtk::Box` from `factory.connect_setup`)
/// — stores `item.position()` (u32), set in `connect_bind`. The
/// click handler reads the value without introspection (see crash history
/// 18f4f96/0216006 with GtkListItemWidget).
const ROW_POS_KEY: &str = "zuki-position";

/// Visible position of the row under (`x`, `y`) in `view` coordinates,
/// `None` on the empty area. Walks up from the picked widget to the row
/// box that carries the `ROW_POS_KEY` qdata (set in `connect_bind`).
fn row_position_at(view: &gtk::Widget, x: f64, y: f64) -> Option<usize> {
    let mut widget = view.pick(x, y, gtk::PickFlags::DEFAULT);
    while let Some(current) = widget {
        if &current == view {
            return None;
        }
        // SAFETY: only our row boxes carry ROW_POS_KEY, always as u32.
        if let Some(pos) = unsafe { current.data::<u32>(ROW_POS_KEY) } {
            return Some(unsafe { *pos.as_ref() } as usize);
        }
        widget = current.parent();
    }
    None
}

/// Qdata key on the row widget for the weak RefCell<Controller> ref.
/// Connect_setup runs before the controller exists; we set the
/// weak after controller init via install_row_click_gesture_in_factory.
const ROW_CLICK_CONTROLLER_KEY: &str = "zuki-row-week-ctl";

/// Installs the controller weak on all row widgets built via the factory
/// at bind time. Called once AFTER controller init;
/// sets the weak on existing (bind-time) and future (setup_2) rows.
fn install_row_click_gesture_in_factory(
    factory: &gtk::SignalListItemFactory,
    weak: Weak<RefCell<Controller>>,
) {
    // --- For existing rows: connect_bind is hit directly at
    // bind time; we hook in via the qdata property as
    // bindings.
    let weak2 = weak.clone();
    factory.connect_bind(move |_, object| {
        let Some(item) = object.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let Some(row) = item
            .child()
            .and_then(|widget| widget.downcast::<gtk::Box>().ok())
        else {
            return;
        };
        unsafe {
            row.set_data(ROW_CLICK_CONTROLLER_KEY, weak2.clone());
        }
    });
    // --- For rows built after this call: setup_2.
    factory.connect_setup(move |_, object| {
        let Some(item) = object.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let Some(row) = item
            .child()
            .and_then(|widget| widget.downcast::<gtk::Box>().ok())
        else {
            return;
        };
        unsafe {
            row.set_data(ROW_CLICK_CONTROLLER_KEY, weak.clone());
        }
    });
}

/// Which [`ListPage`] this row widget hosts — "0" or "1" as a
/// tag string (stable). Set on the `GtkListView` in `build_list_page`
/// and read by the factory click gesture via ancestor traversal
/// to distinguish between the active and the background page.
fn build_list_page(factory: &gtk::SignalListItemFactory, tag: &'static str) -> ListPage {
    let store = gio::ListStore::new::<glib::BoxedAnyObject>();
    let selection = gtk::SingleSelection::new(Some(store.clone()));
    selection.set_autoselect(true);
    selection.set_can_unselect(false);
    selection.set_selected(gtk::INVALID_LIST_POSITION);

    let view = gtk::ListView::new(Some(selection.clone()), Some(factory.clone()));
    view.add_css_class("navigation-sidebar");
    // Anchor the tag string on the ListView; the factory gesture reads it later.
    // 'static str on qdata: VALUE_PTR with a static string has no
    // allocation, only a pointer copy on save/load.
    unsafe {
        view.set_data(PAGE_TAG_KEY, tag);
    }
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .width_request(360)
        .child(&view)
        .build();

    ListPage {
        store,
        selection,
        view,
        scroll,
    }
}

fn open_with_default(path: &std::path::Path) -> Result<(), String> {
    let file = gio::File::for_path(path);
    gio::AppInfo::launch_default_for_uri(&file.uri(), None::<&gio::AppLaunchContext>)
        .map_err(|error| error.to_string())
}

/// Result toast for a multi-item file operation (paste/remove): the
/// success message, or the partial count plus the first error cause.
/// `verb` is the catalog tag (`copy` | `move` | `trash` | `delete`).
fn op_result_message(verb: &str, done: usize, total: usize, errors: &[String]) -> (String, bool) {
    let Some(first) = errors.first() else {
        return (
            t(
                "y-op-done",
                &[("verb", Value::str(verb)), ("n", Value::num(done as i64))],
            ),
            false,
        );
    };
    let mut message = t(
        "y-op-partial",
        &[
            ("verb", Value::str(verb)),
            ("done", Value::num(done as i64)),
            ("total", Value::num(total as i64)),
            ("first", Value::str(first.clone())),
        ],
    );
    if errors.len() > 1 {
        message.push(' ');
        message.push_str(&t(
            "y-op-more",
            &[("n", Value::num(errors.len() as i64 - 1))],
        ));
    }
    (message, true)
}

/// Status bar facts: `12.4 KiB selected (+ 2 folders) · 120.3 GiB free`.
/// `marked` = (bytes of the marked files, marked folders) — folder
/// contents are not summed (that would need a recursive walk), they are
/// counted instead. Empty when nothing is known.
fn status_info_text(marked: Option<(u64, usize)>, free: Option<u64>) -> String {
    let mut parts = Vec::new();
    if let Some((bytes, folders)) = marked {
        parts.push(t(
            "y-status-marked-size",
            &[
                ("size", Value::str(format_size(bytes))),
                ("folders", Value::num(folders as i64)),
            ],
        ));
    }
    if let Some(free) = free {
        parts.push(t(
            "y-status-free",
            &[("size", Value::str(format_size(free)))],
        ));
    }
    parts.join(" · ")
}

/// Length in CHARACTERS of `name` without its last extension (the whole
/// name when it has none, or for dotfiles like `.bashrc`).
fn stem_char_len(name: &str) -> i32 {
    let stem = match name.rfind('.') {
        Some(dot) if dot > 0 => &name[..dot],
        _ => name,
    };
    stem.chars().count() as i32
}

/// Sends `WorkerMsg::TaskFinished` for `task_id` when dropped — at the
/// normal end of a file task and during the unwind of a panicking one.
struct TaskFinishGuard {
    tx: Sender<WorkerMsg>,
    task_id: u64,
}

impl Drop for TaskFinishGuard {
    fn drop(&mut self) {
        let _ = self.tx.send(WorkerMsg::TaskFinished {
            task_id: self.task_id,
        });
    }
}

/// Short name for error lists in toasts: the file name (the full path
/// pushed the actual error text out of the one-line toast).
fn display_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

fn mods_to_gdk(mods: Modifiers) -> gdk::ModifierType {
    let mut state = gdk::ModifierType::empty();
    if mods.contains(Modifiers::CONTROL) {
        state |= gdk::ModifierType::CONTROL_MASK;
    }
    if mods.contains(Modifiers::ALT) {
        state |= gdk::ModifierType::ALT_MASK;
    }
    if mods.contains(Modifiers::SHIFT) {
        state |= gdk::ModifierType::SHIFT_MASK;
    }
    if mods.contains(Modifiers::SUPER) {
        state |= gdk::ModifierType::SUPER_MASK;
    }
    state
}

fn mods_from_gdk(state: gdk::ModifierType) -> Modifiers {
    let mut mods = Modifiers::empty();
    if state.contains(gdk::ModifierType::CONTROL_MASK) {
        mods |= Modifiers::CONTROL;
    }
    if state.contains(gdk::ModifierType::ALT_MASK) {
        mods |= Modifiers::ALT;
    }
    if state.contains(gdk::ModifierType::SHIFT_MASK) {
        mods |= Modifiers::SHIFT;
    }
    if state.contains(gdk::ModifierType::SUPER_MASK) {
        mods |= Modifiers::SUPER;
    }
    mods
}

fn file_entry(entry: FsEntry) -> FileEntry {
    FileEntry {
        name: entry.name,
        path: entry.path,
        kind: match entry.kind {
            zuki_fs::EntryKind::Directory => zuki_core::EntryKind::Directory,
            zuki_fs::EntryKind::File => zuki_core::EntryKind::File,
            zuki_fs::EntryKind::Symlink => zuki_core::EntryKind::Symlink,
            zuki_fs::EntryKind::Other => zuki_core::EntryKind::Other,
        },
        size: entry.size,
        modified: entry.modified,
        selected: false,
        symlink_target: entry.symlink_target,
    }
}

fn truncate_for_display(text: &str) -> String {
    if text.len() <= MAX_DISPLAY_CHARS {
        return text.to_string();
    }
    let mut end = MAX_DISPLAY_CHARS;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = text[..end].to_string();
    out.push_str("\n\n");
    out.push_str(&t0("y-preview-display-truncated"));
    out.push('\n');
    out
}

/// Picks a GtkSourceView style scheme for the effective color scheme:
/// Adwaita variants preferred, classic as fallback. `None` when the
/// manager offers neither (the buffer stays on the default scheme).
fn preferred_scheme_id<'a>(dark: bool, available: &'a [&'a str]) -> Option<&'a str> {
    let candidates: &[&str] = if dark {
        &["Adwaita-dark", "classic-dark"]
    } else {
        &["Adwaita", "classic"]
    };
    candidates.iter().copied().find(|id| available.contains(id))
}

/// FS monitor for auto-reload: watches exactly one directory (not
/// recursively). On Create/Delete/Move/Attribute-Change we fire a
/// `WorkerMsg::WatchEvent` through the controller channel; the debounce
/// runs in `Controller::on_worker_message`.
///
/// Errors while monitoring (network shares, missing rights) are
/// logged in the callback — the app stays usable, auto-reload is
/// simply missing; the reload button keeps working.
fn monitor_directory(path: &PathBuf, tx: Sender<WorkerMsg>) -> Option<gio::FileMonitor> {
    let file = gio::File::for_path(path);
    let monitor = file
        .monitor_directory(gio::FileMonitorFlags::empty(), None::<&gio::Cancellable>)
        .ok()?;
    let path_captured = path.clone();
    let tx_captured = tx.clone();
    monitor.connect_changed(move |_monitor, changed_file, _other, event| {
        // Content written and closed (an editor saving in place, `>`
        // redirection, a finished download): report the file — the
        // controller only reloads when it is the cursor entry, so a
        // log growing next door does not rebuild the list every time.
        if event == gio::FileMonitorEvent::ChangesDoneHint {
            if let Some(file) = changed_file.path() {
                let _ = tx_captured.send(WorkerMsg::WatchFileChanged {
                    path: path_captured.clone(),
                    file,
                });
            }
            return;
        }
        if !matches!(
            event,
            gio::FileMonitorEvent::Created
                | gio::FileMonitorEvent::Deleted
                | gio::FileMonitorEvent::Moved
                | gio::FileMonitorEvent::Renamed
        ) {
            return;
        }
        // Path extraction: changed_file points to the changed file;
        // we report the monitored directory (path_captured), because
        // the watch event later triggers a complete reload — the
        // individual file is irrelevant for that.
        let _ = tx_captured.send(WorkerMsg::WatchEvent {
            path: path_captured.clone(),
        });
    });
    Some(monitor)
}

#[cfg(test)]
mod highlight_tests {
    use super::preferred_scheme_id;

    #[test]
    fn scheme_prefers_adwaita_variants() {
        let ids = ["Adwaita", "Adwaita-dark", "classic", "classic-dark"];
        assert_eq!(preferred_scheme_id(true, &ids), Some("Adwaita-dark"));
        assert_eq!(preferred_scheme_id(false, &ids), Some("Adwaita"));
    }

    #[test]
    fn scheme_falls_back_to_classic() {
        let ids = ["classic", "classic-dark", "tango"];
        assert_eq!(preferred_scheme_id(true, &ids), Some("classic-dark"));
        assert_eq!(preferred_scheme_id(false, &ids), Some("classic"));
    }

    #[test]
    fn scheme_none_available() {
        assert_eq!(preferred_scheme_id(true, &["tango"]), None);
        assert_eq!(preferred_scheme_id(false, &["tango"]), None);
    }
}

#[cfg(test)]
mod task_guard_tests {
    use super::{TaskFinishGuard, WorkerMsg};

    #[test]
    fn a_panicking_task_still_reports_finished() {
        let (tx, rx) = std::sync::mpsc::channel();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _finished = TaskFinishGuard { tx, task_id: 7 };
            panic!("job body panics");
        }));
        assert!(result.is_err());
        assert!(matches!(
            rx.try_recv(),
            Ok(WorkerMsg::TaskFinished { task_id: 7 })
        ));
    }
}

#[cfg(test)]
mod stem_tests {
    use super::stem_char_len;

    #[test]
    fn stem_length_counts_characters() {
        assert_eq!(stem_char_len("notes.md"), 5);
        // "Ärger" is 5 characters but 6 bytes.
        assert_eq!(stem_char_len("Ärger.txt"), 5);
        assert_eq!(stem_char_len("Makefile"), 8);
        assert_eq!(stem_char_len(".bashrc"), 7);
        assert_eq!(stem_char_len("a.tar.gz"), 5);
        assert_eq!(stem_char_len(""), 0);
    }
}

#[cfg(test)]
mod status_info_tests {
    use super::status_info_text;

    #[test]
    fn status_info_combines_marked_size_and_free_space() {
        assert_eq!(status_info_text(None, None), "");
        assert_eq!(status_info_text(None, Some(2048)), "2.0 KiB free");
        assert_eq!(
            status_info_text(Some((1536, 0)), Some(2048)),
            "1.5 KiB selected · 2.0 KiB free"
        );
        assert_eq!(
            status_info_text(Some((0, 2)), None),
            "0 B selected (+ 2 folders)"
        );
        assert_eq!(
            status_info_text(Some((10, 1)), None),
            "10 B selected (+ 1 folder)"
        );
    }
}

#[cfg(test)]
mod pdf_seek_tests {
    use super::{PdfPage, pdf_seek_target};

    #[test]
    fn pdf_seek_turns_one_page_and_clamps() {
        let at = |page| PdfPage {
            page,
            pages: Some(120),
        };
        // yazi `J`/`K` are `seek 5` / `seek -5`: one page per press.
        assert_eq!(pdf_seek_target(at(1), 5), 2);
        assert_eq!(pdf_seek_target(at(7), -5), 6);
        assert_eq!(pdf_seek_target(at(7), 1), 8);
        // Clamped at both ends.
        assert_eq!(pdf_seek_target(at(1), -5), 1);
        assert_eq!(pdf_seek_target(at(120), 5), 120);
        // Unknown page count: stay put.
        let unknown = PdfPage {
            page: 1,
            pages: None,
        };
        assert_eq!(pdf_seek_target(unknown, 5), 1);
    }
}

#[cfg(test)]
mod shell_tests {
    use super::spawn_shell_command;
    use std::path::{Path, PathBuf};

    #[test]
    fn provides_pwd_and_cwd_of_the_active_directory() {
        let out = spawn_shell_command(
            "printf '%s|%s' \"$PWD\" \"$CWD\"",
            Path::new("/tmp"),
            &[],
            None,
        )
        .output()
        .expect("sh must spawn");
        assert!(out.status.success());
        assert_eq!(String::from_utf8_lossy(&out.stdout), "/tmp|/tmp");
    }

    #[test]
    fn selected_and_current_env_is_shell_quoted() {
        let out = spawn_shell_command(
            "printf '%s|%s' \"$SELECTED\" \"$CURRENT\"",
            Path::new("/tmp"),
            &[PathBuf::from("/tmp/a b.txt"), PathBuf::from("/tmp/c'd.txt")],
            Some(Path::new("/tmp/c d.txt")),
        )
        .output()
        .expect("sh must spawn");
        assert!(out.status.success());
        // Space-joined, POSIX single-quoted (see shell_quote).
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            "'/tmp/a b.txt' '/tmp/c'\\''d.txt'|'/tmp/c d.txt'"
        );
    }

    #[test]
    fn quoted_selection_survives_shell_reparse() {
        // The point of the quoting: re-parsing the values as shell
        // source (what `eval` does) must yield the original paths.
        let out = spawn_shell_command(
            "eval \"printf '[%s]|' $SELECTED $CURRENT\"",
            Path::new("/tmp"),
            &[PathBuf::from("/tmp/a b.txt"), PathBuf::from("/tmp/c'd.txt")],
            Some(Path::new("/tmp/c d.txt")),
        )
        .output()
        .expect("sh must spawn");
        assert!(out.status.success());
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            "[/tmp/a b.txt]|[/tmp/c'd.txt]|[/tmp/c d.txt]|"
        );
    }

    #[test]
    fn empty_selection_and_directory_cursor_yield_empty_vars() {
        let out = spawn_shell_command(
            "printf '[%s] [%s]' \"$SELECTED\" \"$CURRENT\"",
            Path::new("/tmp"),
            &[],
            None,
        )
        .output()
        .expect("sh must spawn");
        assert!(out.status.success());
        assert_eq!(String::from_utf8_lossy(&out.stdout), "[] []");
    }
}
