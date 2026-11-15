//! Hauptfenster: Miller Columns, Preview, Statusleiste und Keymap-Controller.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::mpsc::{self, Sender};
use std::time::{Duration, Instant};

use gdk4 as gdk;
use glib::translate::{FromGlib, IntoGlib};
use gtk4 as gtk;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use yzg_config::{
    Context, Key, KeyEvent, KeymapConfig, Modifiers, format_chord, from_keyval, to_keyval,
};
use yzg_core::{
    Action, AppState, CoreEvent, Effect, FileEntry, actions_from_binding, apply_event, reduce,
};
use yzg_core::ensure_archive_ext;
use yzg_fs::archive::{compress, extract};
use yzg_fs::{
    FsEntry, ListingOptions, copy_tree, create_entry, format_size, move_entry,
    read_directory_incremental, remove_entry, rename_entry,
};
use yzg_preview::{Preview, PreviewLimits, preview_path};
use yzg_scheduler::{JobHandle, Lane, LaneConfig, Priority, Scheduler};

use crate::UiOptions;
use crate::bottom_menu::BottomMenu;
use crate::inline_prompt::{InlinePrompt, PromptKind};
use crate::tasks_overlay::{TaskRow, TasksOverlay};

const SEQUENCE_TIMEOUT: Duration = Duration::from_millis(3_000);
const MAX_DISPLAY_CHARS: usize = 512 * 1024;
const LIST_PAGE_NAMES: [&str; 2] = ["list-0", "list-1"];
const LIST_TRANSITION: Duration = Duration::from_millis(140);

/// Eine der beiden Listenflächen für den Crossfade beim Verzeichniswechsel.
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
    },
    DirectoryFailed {
        path: PathBuf,
        message: String,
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
    /// Nicht-störende Meldung als Toast: `(Text, ist_Fehler)`. Fehler bleiben
    /// länger stehen und zusätzlich in der (roten) Statuszeile sichtbar.
    Toast {
        text: String,
        error: bool,
    },
    /// Nach einer Datei-Op: cwd sollte erneut geladen werden.
    ReloadDirectory {
        path: PathBuf,
    },
    /// FS-Watch: Datei im watched-dir wurde erstellt/geloescht/verschoben.
    /// Controller debounced + re-loads via `Effect::ReloadCurrentDir`.
    WatchEvent {
        path: PathBuf,
    },
    /// Fortschritt einer Datei-Op: `done` Einheiten von `total` fertig.
    /// Gesendet pro verarbeitetem Item (Copy/Move/Delete sind chunkweise).
    TaskProgress {
        task_id: u64,
        done: usize,
        total: usize,
    },
    /// Task ist regulär zu Ende (beendet oder abgebrochen) — der
    /// TaskManager-Dialog markiert die Zeile als fertig.
    TaskFinished {
        task_id: u64,
    },
    /// Datei-Infos (aus der FileOps-Lane) sind bereit. `paths` muss zu
/// dem offenen Dialog passen (der kann inzwischen geschlossen
/// worden sein, wenn der Nutzer schnell weitergemacht hat).
    FileInfo {
        paths: Vec<PathBuf>,
        rows: Result<Vec<(String, String)>, String>,
    },
}

/// Laufende oder kürzlich gelaufene Datei-Op im Task-Manager.
struct TaskRecord {
    /// Anzeige (bereits markup-escaped), z. B. „Copy 2 items → /tmp".
    label: String,
    handle: JobHandle,
    done: Option<usize>,
    total: Option<usize>,
    running: bool,
    /// Monoton steigende Sichtbarkeits-Reihenfolge (ältere zuerst).
    seq: u64,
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
    path_label: gtk::Label,
    status_label: gtk::Label,
    preview_title: gtk::Label,
    preview_subtitle: gtk::Label,
    preview_buffer: gtk::TextBuffer,
    preview_stack: gtk::Stack,
    preview_picture: gtk::Picture,
    /// Toast-Overlay für nicht-störende Erfolg-/Fehlermeldungen von Datei-Ops.
    toast_overlay: adw::ToastOverlay,
    pending_keys: Vec<KeyEvent>,
    pending_at: Option<Instant>,
    preview_generation: u64,
    preview_job: Option<JobHandle>,
    listing_job: Option<JobHandle>,
    parent_job: Option<JobHandle>,
    parent_generation: u64,
    scheduler: Scheduler,
    tx: Sender<WorkerMsg>,
    updating: Rc<Cell<bool>>,
    /// Inkrementell eintreffende Listing-Batches, die noch nicht im UI
    /// verarbeitet wurden. Sie werden im 8-ms-Poll zu einem UI-Update
    /// zusammengeführt, statt pro Message den Store komplett neu zu bauen.
    pending_batches: Vec<FsEntry>,
    /// `true`, wenn bereits ein finaler Batch für den laufenden Load kam;
    /// verhindert Doppel-Refresh beim Zusammenführen.
    batch_dirty: bool,
    /// Pfad der laufenden inkrementellen Load; beim Abschluss (`done`)
    /// finalisieren wir State + UI.
    batch_path: Option<PathBuf>,
    /// Schwache Referenz auf den eigenen Controller, um aus Callbacks &
    /// Dialogen heraus Aktionen dispatchen zu können, ohne Zyklen zu bauen.
    myself: Option<Weak<RefCell<Controller>>>,
    /// Row-Position zuletzt per linkem Mausklick gedrueckt auf der aktiven
    /// Listing-Page (via factory_row-GestureClick mit Set-Data-Tag aus
    /// connect_bind). DragSource::prepare priorisiert das gegenueber
    /// state.cursor — Nautilus-Paritaet (Drag impliziert Click). None wenn
    /// noch nie geklickt oder nach inaktivem Seiten-Wechsel (Wert dann
    /// unbrauchbar).
    drag_press_pos: Option<usize>,
    /// Zählt aktuell offene modale Dialoge (Prompts/Alerts). Während Dialoge
    /// offen sind, darf der globale Key-Controller keine Tasten verarbeiten —
    /// sonst landet Enter o. ä. doppelt (Dialog + Listing).
    open_dialogs: usize,
    /// Inline-Prompt unten (Find `/`/`?` oder Filter `f`). Wenn offen,
    /// werden Tasten von handle_key zurückgewiesen — sie gehören dem Entry.
    inline_prompt: InlinePrompt,
    /// Was der Prompt gerade tut; steuert, welche Action beim Tippen geht.
    inline_prompt_kind: PromptKind,
    /// Solange ein Remove-Confirm-Dialog offen ist, halten wir Dialog UND
    /// seine Argumente — Smoke-Tests lösen die Default-Response direkt aus,
    /// ohne durch das echte Fenster-System zu gehen.
    active_remove: Option<ActiveRemove>,
    /// Analogen Handles für den Search-Dialog (fd/rg): Ermöglicht Smoke-
    /// Tests das Schließen per Esc-Injection und (später) Tippen ins
    /// Query-Entry ohne echtes Gdk-Fokus-System.
    active_search: Option<SearchDialogHandles>,
    /// Datei-Infos-Dialog (`i`): Dialog + Grid-Container (Zeilen werden
    /// asynchron via WorkerMsg::FileInfo eingefügt) + zugehöriger Pfad
    /// (Race-Guard: verspätete Infos für einen anderen Pfad werden
    /// verworfen) + MIME-Label (wird via gio in der FileOps-Lane
    /// nachgeliefert).
    active_fileinfo: Option<FileInfoDialogHandles>,
    /// zoxide-Prompt-Zustand: Zähler für die laufende Query (Race-Schutz)
    /// und Verweise auf die UI-Elemente des offenen Dialogs.
    zoxide_query_id: Rc<Cell<u64>>,
    zoxide_list: Option<gtk::ListBox>,
    zoxide_entry: Option<gtk::Entry>,
    zoxide_dialog: Option<adw::Dialog>,
    zoxide_results: Rc<RefCell<Vec<yzg_zoxide::ZoxideEntry>>>,
    /// Tab-Leisten-Container in der Header-Bar: wird bei jedem `sync_ui`
    /// neu befüllt mit Buttons pro Tab (Titel = cwd-Basename + Index).
    tab_bar: gtk::Box,
    /// Task-Manager (yazi `w`): Overlay + Registry laufender/kürzlich
    /// gelaufener Datei-Ops. Schlüssel ist eine lokale, monoton
    /// steigende Task-ID (nicht die Scheduler-JobId), damit wir die
    /// Holdings-Struktur frei von `yzg-scheduler`-Typen halten.
    tasks_overlay: TasksOverlay,
    tasks: Vec<TaskRecord>,
    next_task_seq: u64,
    /// Filesystem-Monitor auf dem cwd des aktiven Tabs: ruft bei
    /// Create/Delete/Move/Change eine Debounced Reload-Dispatch an.
    /// Wird bei jedem `load_directory` (Nav + Reload + Tab-Switch)
    /// ersetzt; das Drop des alten Monitors stopt das Watchen
    /// (RAII seitens gio::FileMonitor).
    watch: Option<gio::FileMonitor>,
    /// Debounce-Generation: Erhöht sich bei jedem Watch-Event; der
    /// Poll prueft 150ms spaeter, ob die Generation seitdem stabil
    /// blieb — nur dann wird ein Reload gefeuert (Event-Sturm-Guard
    /// gegen unzaehlige fsnotify-Events bei .tar-Extract o. ae.).
    watch_generation: u64,
    /// FS-Watch-Reload Flag: bei in-Place Reload (Watch-Event) wollen wir
    /// den Page-Flip vermeiden, damit ScrolledWindow-Viewport und
    /// Cursor stabil bleiben. Wird beim Watch-Event gesetzt und in
    /// apply_directory_batch konsumiert.
    pending_reload_in_place: bool,
}

/// Bundle für den offenen Remove-Dialog: Referenz plus Nutzdaten, damit
/// Smoke-Paths ohne GTK-Eingabe-mails bestätigen können.
struct ActiveRemove {
    dialog: adw::AlertDialog,
    paths: Vec<PathBuf>,
    permanently: bool,
}

/// Handles des offenen Search-Dialogs (fd/rg). Wird von `open_search_prompt`
/// gesetzt und im `connect_closed`-Callback auf None geräumt. Smoke-Tests
/// greifen darüber zu (Esc schließt, Enter wählt die aktuelle Selektion).
#[derive(Clone)]
struct SearchDialogHandles {
    dialog: adw::Dialog,
    entry: gtk::Entry,
    list: gtk::ListBox,
    hits: Rc<RefCell<Vec<yzg_search::SearchHit>>>,
}

/// Handles des offenen Datei-Infos-Dialogs (`i`). `rows_box` ist der
/// Box, in den die Zeilen asynchron eingefügt werden; `paths` dient
/// als Race-Guard (verschoben/geschlossener Dialog wird übersprungen).
#[derive(Clone)]
struct FileInfoDialogHandles {
    dialog: adw::Dialog,
    rows_box: gtk::Box,
    paths: Vec<PathBuf>,
}

/// Baut das Fenster; die zurückgegebene Referenz gehört der Anwendung.
pub fn build(app: &adw::Application, options: UiOptions) -> adw::ApplicationWindow {
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("Yazi GTK")
        .default_width(1180)
        .default_height(760)
        .build();

    let header = adw::HeaderBar::new();
    let back_button = gtk::Button::builder()
        .icon_name("go-previous-symbolic")
        .tooltip_text("Back (H)")
        .build();
    let forward_button = gtk::Button::builder()
        .icon_name("go-next-symbolic")
        .tooltip_text("Forward (L)")
        .build();
    let reload_button = gtk::Button::builder()
        .icon_name("view-refresh-symbolic")
        .tooltip_text("Reload")
        .build();
    let hidden_button = gtk::Button::builder()
        .icon_name("view-reveal-symbolic")
        .tooltip_text("Toggle hidden files (.)")
        .build();
    // Header-Bar-Inhalt: links Back/Forward, mitte Tab-Leiste + Pfad,
    // rechts Reload/Hidden. Wir bauen die Tab-Leiste als horizontale
    // „Pillen"-Leiste linker-hand; der Pfad kommt darunter.
    let path_label = gtk::Label::builder()
        .ellipsize(gtk::pango::EllipsizeMode::Middle)
        .build();
    let header_center = gtk::Box::new(gtk::Orientation::Vertical, 2);
    let tab_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    tab_row.set_halign(gtk::Align::Center);
    let tab_bar = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    tab_bar.set_halign(gtk::Align::Center);
    // Eigenes Styling via CSS; siehe `install_css` — Pille mit abgerundeten
    // Ecken, aktiver Tab prominent.
    tab_bar.add_css_class("yzg-tab-bar");
    tab_row.append(&tab_bar);
    header_center.append(&tab_row);
    header_center.append(&path_label);
    header.set_title_widget(Some(&header_center));
    header.pack_start(&back_button);
    header.pack_start(&forward_button);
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

        // Erster Slot: Marker für persistente Selektion. Ein festes,
        // breites Label („●" oder leer), damit der Text nicht springt.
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

        // Click-Gesture: merkt sich die Row-Position beim Maus-Press. Das
        // laeuft VOR DragSource::prepare — damit kann prepare beim Drag
        // die Mauszeile verwenden statt der Tastatur-Selection. Die
        // Row-Position steht im qdata-Tag ROW_POS_KEY (in connect_bind
        // mitgesetzt); kein Introspection auf interne GTK-Typen noetig
        // (gelernt aus 18f4f96/0216006: GtkListItemWidget hat kein
        // 'item'-Property more). Wir konsumieren den Click nicht — das
        // SelectionModel bekommt ihn weiterhin.
        //
        // Controller-Zugriff haengt in einem Weak an ROW_CLICK_CONTROLLER_KEY —
        // gesetzt NACH Controller-Init via install_row_click_gesture_in_factory.
        let click = gtk::GestureClick::new();
        click.set_button(1); // linke Maustaste
        click.connect_pressed(move |gesture, _n_press, _x, _y| {
            let Some(row) = gesture
                .widget()
                .and_then(|w| w.downcast::<gtk::Box>().ok())
            else {
                return;
            };
            // Controller weak aus qdata: das Rc-Objekt selbst wird ins
            // qdata gesteckt (glib kann Weak halten). Wenn noch nicht
            // gesetzt → kein Update.
            let weak = unsafe { row.data::<Weak<RefCell<Controller>>>(ROW_CLICK_CONTROLLER_KEY) }
                .map(|w| unsafe { (*w.as_ref()).clone() });
            let Some(weak) = weak else { return; };
            // qdata aus connect_bind lesen. Safety: wir setzen u32 selbst
            // in connect_bind — Typ konsistent, Key eindeutig, keine
            // Aliasing-Probleme (immutable snapshot).
            let pos = unsafe { row.data::<u32>(ROW_POS_KEY) }
                .map(|p| unsafe { *p.as_ref() } as usize);
            let Some(pos) = pos else { return; };
            let Some(ctl_lock) = weak.upgrade() else {
                return;
            };
            let Ok(mut ctl) = ctl_lock.try_borrow_mut() else {
                return;
            };
            // WICHTIG: Position ist nur verwertbar wenn die Row auf der
            // AKTIVEN Page liegt. bind auf inaktiver (Hintergrund-)Page
            // schreibt zwar denselben ROW_POS_KEY-Tag, aber das Position-
            // Semantik ist anders — active_page muss mit der Row's Page
            // matchen. Wir finden die Row's Page via Ancestor-Traversal.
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
            let Some(page_idx) = page_idx else { return; };
            if page_idx != ctl.active_page {
                return;
            }
            ctl.drag_press_pos = Some(pos);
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
        // Row-Position im qdata-Tag sichern, damit der Click-Gesture sie
        // spaeter ohne Introspection findet. `set_data` wird beim Gtk-
        // Destroy des Rows automatisch freigegeben (g_object_set_qdata_full
        // mit destroy-Notify, siehe glib::object::ObjectExt::set_data).
        unsafe {
            row.set_data(ROW_POS_KEY, item.position());
        }
        // Kinder in Reihenfolge: marker, icon, name, detail.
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

        // Marker: dickes gefülltes Quadrat (wie Yazis „* " für selektiert).
        // Das Marker-Label zeichnet unabhängig vom CSS-Support; Pango-
        // Styling via Markup kommt ohne CssProvider aus.
        if let Some(marker) = marker {
            if entry.selected {
                // Akzentfarbe über die CSS-Klasse, sonst default. Marker ist
                // breiter als das Symbol, damit nachfolgende Inhalte nicht
                // springen.
                marker.set_markup("<span weight='900' size='large'>●</span>");
            } else {
                marker.set_text("");
            }
        }
        // Zusätzlich CSS-Klasse auf der ganzen Row-Box für User-Theming.
        if entry.selected {
            row.add_css_class("yzg-selected");
        } else {
            row.remove_css_class("yzg-selected");
        }
        if let Some(icon) = icon {
            icon.set_icon_name(Some(icon_for(&entry)));
        }
        if let Some(name) = name {
            name.set_text(&entry.name);
        }
        if let Some(detail) = detail {
            detail.set_text(&if entry.is_dir() {
                "folder".to_string()
            } else {
                format_size(entry.size)
            });
        }
    });

    // Zwei identische Listenflächen; beim Verzeichniswechsel wird die
    // inaktive Fläche neu befüllt und per Crossfade eingeblendet.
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

    // Linke Miller-Spalte: Inhalt des Elternverzeichnisses. Der aktuelle
    // Ordner ist markiert; ein Klick springt in das gewählte Verzeichnis.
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
            icon.set_icon_name(Some(icon_for(&entry)));
        }
        if let Some(name) = name {
            name.set_text(&entry.name);
        }
    });

    let parent_view = gtk::ListView::new(Some(parent_selection.clone()), Some(parent_factory));
    parent_view.add_css_class("navigation-sidebar");
    parent_view.add_css_class("miller-parent");
    parent_view.set_tooltip_text(Some("Parent directory — click to jump"));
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
    let preview_buffer = gtk::TextBuffer::new(None);
    let preview_view = gtk::TextView::new();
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
    preview_picture.set_vexpand(true);
    preview_picture.set_margin_top(6);
    preview_picture.set_margin_bottom(12);
    preview_picture.set_margin_start(12);
    preview_picture.set_margin_end(12);

    let preview_stack = gtk::Stack::new();
    preview_stack.set_vexpand(true);
    preview_stack.add_named(&preview_scroll, Some("text"));
    preview_stack.add_named(&preview_picture, Some("image"));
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

    // Die Elternspalte bleibt optisch zurückhaltend, damit der Fokus auf der
    // mittleren Spalte liegt (wie bei Yazi).
    let which_key = BottomMenu::new();
    let inline_prompt = InlinePrompt::new();
    // Handle für Einmal-Verdrahtung der Signals in `build()` — `inline_prompt`
    // selbst wandert in den Controller, wir brauchen den Entry getrennt.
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
         /* Persistente Multi-Selection (Space/C-a/C-r): deutlich abgesetzt\n\
            mit kräftigem Hintergrund + dickem Akzent-Border. Unser Zeilen-\n\
            Widget ist eine GtkBox (child des ListItem); der ListItem-\n\
            Hintergrund gehört GTK. Wir zeichnen deshalb explizit die Box. */\n\
         box.yzg-selected {\n\
             background-color: alpha(@accent_bg_color, 0.30);\n\
             border-radius: 6px;\n\
             border: 2px solid @accent_bg_color;\n\
         }\n\
         box.yzg-selected label {\n\
             font-weight: 700;\n\
         }\n\
         .yzg-tab-bar button.yzg-tab {\n\
             border-radius: 999px;\n\
             padding: 2px 10px 2px 12px;\n\
             margin: 2px 0;\n\
             background-color: transparent;\n\
             border: 1px solid transparent;\n\
             font-weight: 500;\n\
             min-height: 22px;\n\
         }\n\
         .yzg-tab-bar button.yzg-tab:hover {\n\
             background-color: alpha(currentColor, 0.08);\n\
         }\n\
         .yzg-tab-bar button.yzg-tab.yzg-tab-active {\n\
             background-color: alpha(@accent_bg_color, 0.18);\n\
             color: @accent_bg_color;\n\
             font-weight: 700;\n\
         }\n\
         .yzg-tab-close {\n\
             min-width: 16px;\n\
             min-height: 16px;\n\
             padding: 0;\n\
             margin-left: 4px;\n\
             border-radius: 999px;\n\
             background-color: transparent;\n\
             color: alpha(currentColor, 0.6);\n\
             font-weight: 700;\n\
         }\n\
         .yzg-tab-close:hover {\n\
             background-color: alpha(currentColor, 0.15);\n\
             color: currentColor;\n\
         }\n\
         .yzg-tab-new {\n\
             min-width: 26px;\n\
             min-height: 22px;\n\
             padding: 0 6px;\n\
             border-radius: 999px;\n\
             background-color: transparent;\n\
             border: 1px dashed alpha(currentColor, 0.25);\n\
             color: alpha(currentColor, 0.6);\n\
         }\n\
         .yzg-tab-new:hover {\n\
             background-color: alpha(currentColor, 0.07);\n\
             color: currentColor;\n\
             border-color: alpha(currentColor, 0.5);\n\
         }\n\
         .yzg-tasks-summary {\n\
             color: alpha(currentColor, 0.6);\n\
             font-size: 0.9em;\n\
         }\n\
         row.yzg-tasks-selected {\n\
             background-color: alpha(@accent_bg_color, 0.18);\n\
         }\n\
         .yzg-tasks-list row {\n\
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
        .build();
    let status_bar = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    status_bar.set_margin_top(4);
    status_bar.set_margin_bottom(4);
    status_bar.set_margin_start(12);
    status_bar.set_margin_end(12);
    status_bar.append(&status_label);

    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&paned));
    overlay.add_overlay(which_key.widget());
    overlay.add_overlay(inline_prompt.widget());
    let tasks_overlay = TasksOverlay::new();
    overlay.add_overlay(tasks_overlay.widget());

    // Toasts für Datei-Ops-Ergebnisse: klein, unten, automatisch weg.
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
        path_label,
        status_label,
        preview_title,
        preview_subtitle,
        preview_buffer,
        preview_stack,
        preview_picture,
        toast_overlay,
        pending_keys: Vec::new(),
        pending_at: None,
        preview_generation: 0,
        preview_job: None,
        listing_job: None,
        parent_job: None,
        parent_generation: 0,
        scheduler,
        tx,
        updating: updating.clone(),
        pending_batches: Vec::new(),
        batch_dirty: false,
        batch_path: None,
        myself: None,
        drag_press_pos: None,
        open_dialogs: 0,
        active_search: None,
        active_fileinfo: None,
        inline_prompt,
        inline_prompt_kind: PromptKind::FindForward,
        active_remove: None,
        zoxide_query_id: Rc::new(Cell::new(0)),
        zoxide_list: None,
        zoxide_entry: None,
        zoxide_dialog: None,
        zoxide_results: Rc::new(RefCell::new(Vec::new())),
        tab_bar,
        tasks_overlay,
        tasks: Vec::new(),
        next_task_seq: 1,
        watch: None,
        watch_generation: 0,
        pending_reload_in_place: false,
    }));
    controller.borrow_mut().myself = Some(Rc::downgrade(&controller));

    // Click-Gesture am Row-Widget aus der Shared-Factory installieren.
    // Wir bauen eine frische Sub-Factory, deren setup den Controller-Zugriff
    // in einer Weak klebt — Callbacks ueber Weak, damit kein RefCell-Zyklus.
    // Die Existierende Factory ist statisch (connect_setup ohne Controller);
    // wir ergaenzen um connect_setup mit Controller-kontextuierter Factory.
    // Danach okay: connect_setup wird pro Row-Widget erneut aufgerufen.
    install_row_click_gesture_in_factory(&factory, Rc::downgrade(&controller));

    // Drag&Drop (Minimum-Version):
    //  - DragSource auf jeder ListPage: Drag des Cursor-Items als text/uri-list
    //    raus (Multi-Selection bewusst weggelassen).
    //  - DropTarget auf jeder ListPage: text/uri-list akzeptieren, Dateien
    //    in cwd kopieren (nicht moven — wir fragen nicht erst nach).
    //  Session-AGENTS.md sagt: Weak-Referenzen, try_borrow_mut.
    for (page_idx, page) in list_pages.iter().enumerate() {
        // ---- DragSource ----
        let drag_source = gtk::DragSource::new();
        drag_source.set_actions(gdk::DragAction::COPY);
        let controller_weak = Rc::downgrade(&controller);
        drag_source.connect_prepare(move |_src, _x, _y| {
            let ctl_lock = controller_weak.upgrade()?;
            let mut ctl = ctl_lock.try_borrow_mut().ok()?;
            // Nur auf der aktiven Page ist Drag sinnvoll — auf der
            // inaktiven gibt es kein sichtbares Feedback und der Cursor
            // zeigt sonstwohin.
            if ctl.active_page != page_idx {
                return None;
            }
            // Hierarchie (yazi-Paritaet: Marks sind DIE Auswahl):
            //   1) Space/Visual-Marks vorhanden → IMMER alle Marks,
            //      egal auf welcher Zeile der Drag startet. Ein Drag
            //      aendert die bestehende Markierung nicht implizit.
            //   2) Keine Marks + Maus-Press → die Zeile unter der Maus
            //   3) Keine Marks + kein Maus-Press → Tastatur-Cursor
            let press_pos = ctl.drag_press_pos.take(); // verbrauchen
            let paths: Vec<std::path::PathBuf> = if !ctl.state.selected.is_empty() {
                ctl.state.selected.iter()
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
            // text/uri-list nach RFC 2483: eine URI pro Zeile, CRLF-Terminated,
            // Kommentarzeilen mit # moeglich (hier keine).
            let mut payload = String::new();
            for path in &paths {
                let uri = glib::filename_to_uri(path, None).ok()?;
                payload.push_str(&uri);
                payload.push_str("\r\n");
            }
            let bytes = glib::Bytes::from(payload.as_bytes());
            Some(gdk::ContentProvider::for_bytes("text/uri-list", &bytes))
        });
        // Eigenes Drag-Icon bewusst weggelassen: korrektes Icon-Setup mit
        // WidgetPaintable ist fehleranfaellig (realize-Status); Default-
        // Icon des Systems ist ok für die Minimum-Version.
        page.view.add_controller(drag_source);

        // ---- DropTarget ----
        // Wir akzeptieren text/uri-list als gdk::FileList — das ist der
        // uebliche Content-Type wenn GNOME-Apps Dateien draggen. Sobald
        // etwas anderes (plain-String-URIs) ankommt, schlaegt der Value-
        // Extract fehl — wir lassen den Drop dann einfach fehlschlagen.
        let drop_target = gtk::DropTarget::new(
            gdk::FileList::static_type(),
            gdk::DragAction::COPY,
        );
        let controller_weak = Rc::downgrade(&controller);
        drop_target.connect_drop(move |_t, value, _x, _y| {
            let Ok(file_list) = value.get::<gdk::FileList>() else {
                return false;
            };
            let Some(ctl_lock) = controller_weak.upgrade() else { return false };
            let cwd = {
                let Ok(ctl) = ctl_lock.try_borrow() else { return false };
                ctl.state.cwd.clone()
            };
            let mut copied_any = false;
            for file in file_list.files() {
                let Some(src) = file.path() else { continue };
                let Some(name) = src.file_name() else { continue };
                let dst = cwd.join(name);
                // Gleiche-Datei / schon existiert → ueberspringen ohne
                // Fehlerhoelle (yazi-Verhalten wuerde confirmen, lassen wir
                // bewusst weg in Minimum-Version).
                if src == dst || dst.exists() {
                    continue;
                }
                if let Err(err) = std::fs::copy(&src, &dst) {
                    if let Ok(mut ctl) = ctl_lock.try_borrow_mut() {
                        ctl.set_status(format!(
                            "copy {}: {err}",
                            src.file_name().and_then(|n| n.to_str()).unwrap_or("?")
                        ));
                    }
                    continue;
                }
                copied_any = true;
            }
            if copied_any
                && let Ok(mut ctl) = ctl_lock.try_borrow_mut()
            {
                // Aktuelles Verzeichnis neu laden — Copy hat es
                // veraendert. Nicht via Action::Navigate, sonst
                // wuerden wir in die History schreiben.
                let cwd2 = ctl.state.cwd.clone();
                ctl.load_directory(cwd2);
            }
            copied_any
        });
        // Visuelles Feedback: DropTargetHighlighter ist Default-Handler.
        // CSS-Indikator-Style im .yzg-drop-hover waere ein Nice-to-have;
        // wir vertrauen GTKs Default-Highlight.
        page.view.add_controller(drop_target);
    }


    // Find-Prompt-Signale einmalig verdrahten. Hintergrund: `open()` setzt
    // den Entry-Text zurück, was synchron `changed` feuert — würden wir den
    // Handler in `open_find_prompt` installieren, liefe er noch im selben
    // Stack wie der auslösende `handle_key` und böre eine bereits gelockte
    // RefCell (Panik). Nach außen defensiv: überall `try_borrow_mut`.
    // Inline-Prompt einmalig verdrahten. Hintergrund: `open()` setzt den
    // Entry-Text, was synchron `changed` feuert — würden wir den Handler
    // erst beim Öffnen installieren, liefe er noch im selben Stack wie der
    // auslösende `handle_key` und böre eine bereits gelockte RefCell
    // (Panik). Nach außen defensiv: überall `try_borrow_mut`.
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
                    // Die sichtbare Liste hat sich geändert — refresh nötig.
                    this.refresh_list();
                    this.request_preview();
                }
                // Rename hat kein Live-Update — der Name geht erst mit
                // Enter in den Reducer (siehe connect_activate).
                PromptKind::TabRename => {}
                // Shell-Prompt hat ebenfalls kein Live-Update — erst
                // Enter führt das eingegebene Kommando aus.
                PromptKind::Shell => {}
                // Compress-Prompt: kein Live-Update — erst Enter
                // committet den Namen.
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
            // Enter im Rename-Prompt: Text committen, bevor wir schließen.
            // Leerer Text löst im Reducer das Zurücksetzen auf den
            // automatischen cwd-Titel aus (Yazi-Verhalten).
            if this.inline_prompt_kind == PromptKind::TabRename {
                let name = entry.text().to_string();
                this.dispatch_noteless(Action::TabRenameCommit(name));
            }
            // Enter im Shell-Prompt: eingegebenes Kommando ausführen
            // (leer = einfach schließen, nichts ausführen).
            if this.inline_prompt_kind == PromptKind::Shell {
                let command = entry.text().to_string();
                if !command.trim().is_empty() {
                    this.dispatch_noteless(Action::Shell { command });
                }
            }
            // Enter im Compress-Prompt: Namen committen (leer = cancel).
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

        // Esc innerhalb des Entries: Prompt schließen. Bei Find den State
        // löschen, bei Filter die volle Liste wiederherstellen.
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
                    this.set_status("Find cancelled");
                }
                PromptKind::Filter => {
                    // Filter-Cancel: volle Liste wiederherstellen.
                    this.dispatch_noteless(Action::Filter { query: None });
                    this.refresh_list();
                    this.request_preview();
                    this.set_status("Filter cleared");
                }
                // Rename-Cancel: nichts committen, nur schließen.
                PromptKind::TabRename => {}
                // Shell-Cancel (Esc): nichts ausführen, nur schließen.
                PromptKind::Shell => {}
                // Compress-Cancel (Esc): nichts ausführen, nur schließen.
                PromptKind::Compress => {}
            }
            this.list_pages[this.active_page].view.grab_focus();
            glib::Propagation::Stop
        });
        entry.add_controller(key_controller);
    }

    // Verzeichnis-Ergebnisse und Previews auf dem Main-Context einsammeln.
    {
        let controller = Rc::downgrade(&controller);
        glib::timeout_add_local(Duration::from_millis(8), move || {
            let Some(controller) = controller.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let mut controller = controller.borrow_mut();
            while let Ok(message) = rx.try_recv() {
                controller.on_worker_message(message);
            }
            // Coalescing: Wenn Batches hängen geblieben sind, einmal appenden.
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
            // `close_request` kann synchron ausgelöst werden, wenn wir selbst
            // `window.close()` aus einem Action-Handler rufen — der Controller
            // ist dann bereits geliehen (RefCell-Borrow). Wir räumen Jobs
            // deshalb nur dann hier ab, wenn wir den Borrow bekommen; sonst
            // passiert das beim Drop des Controllers ohnehin. `try_borrow`
            // verhindert den RefCell-Crash.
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
        // Shift+Zeichen (z. B. `<S-7>` auf DE-Layout für '/'): GDK würde in
        // echt den verschobenen Keyval '/' liefern plus SHIFT. Simulieren
        // wir: kann das Zeichen durch Shift „erreicht“ werden, sende direkt
        // das verschobene Zeichen plus SHIFT-Modifier — wie die echte
        // Tastatur das täte.
        let (keyval_raw, modifiers) = match event {
            KeyEvent {
                key: Key::Char(c),
                mods,
            } if mods.contains(Modifiers::SHIFT) && c.is_ascii_digit() => {
                // Layout-unabhängige Ziffer→Shift-Zeichen-Tabelle (DE/US üblich).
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
        // SAFETY: `to_keyval` liefert einen gültigen `GDK_KEY_*`-Keyval;
        // `Key` ist nur ein Newtype um genau diesen Wert.
        let keyval = unsafe { gdk::Key::from_glib(keyval_raw) };
        // Grösseres Intervall, damit Reloads zwischen sequenziellen
        // Bindings (z. B. y → l → p) greifen können.
        let delay = Duration::from_millis(350 + index as u64 * 450);
        glib::timeout_add_local_once(delay, move || {
            let Some(controller_lock) = controller.upgrade() else {
                return;
            };
            // Search-Dialog-specifisch abfangen BEVOR die allgemeine
            // "dialog_open + Enter → AlertDialog-Default"-Regel greift —
            // sonst bekäme ein Search-Enter nie seinen Treffer.
            let search_active = controller_lock
                .try_borrow()
                .map(|c| c.active_search.is_some())
                .unwrap_or(false);
            // Datei-Infos-Dialog (`i`) offen? Dann schliessen Esc/Enter/w
            // den Dialog. Vor der allgemeinen "dialog_open + Enter"-Regel
            // abfangen, sonst würde `confirm_active_take_and_choose_default`
            // das Enter frisst (die Remove-Confirm-Handles sind dann None,
            // es passierte einfach nichts sichtbares — Dialog bliebe offen).
            let fileinfo_active = controller_lock
                .try_borrow()
                .map(|c| c.active_fileinfo.is_some())
                .unwrap_or(false);
            if fileinfo_active
                && (keyval == gdk::Key::Escape
                    || keyval == gdk::Key::Return
                    || keyval == gdk::Key::KP_Enter
                    || keyval == gdk::Key::ISO_Enter
                    || keyval == gdk::Key::w)
            {
                // Kein borrow_mut halten: close feuert synchron `closed`,
                // dessen Cleanup braucht try_borrow_mut auf denselben RefCell.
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
            // Modal-Dialog (Remove/Confirm/etc.) offen + Enter? Dann ist die
            // Default-Response gemeint — Smoke injiziert nicht ins echte
            // Input-System, darum route' ich Enter direkt auf den Dialog.
            let dialog_open = controller_lock
                .try_borrow()
                .map(|c| {
                    c.open_dialogs > 0
                        && c.active_search.is_none()
                        && c.active_fileinfo.is_none()
                })
                .unwrap_or(false);
            if dialog_open
                && (keyval == gdk::Key::Return
                    || keyval == gdk::Key::KP_Enter
                    || keyval == gdk::Key::ISO_Enter)
            {
                // Suche den obersten sichtbaren modalen Alert-Dialog und
                // aktiviere seine Default-Response („remove“ bei Remove-
                // Confirm, sonst generell die Default). List Toplevels nach
                // vorne filtern: adw::AlertDialog ist kein gtk::Window, aber
                // ChoiceDialog/AlertDialog liegen als adw::Dialog/WL
                // vor — wir geben hier gezielt den Alert-Dialog der
                // Remove-Confirm ein eigenes Objekt im Controller, das
                // einfacher zu greifen ist.
                let mut ctl = controller_lock.borrow_mut();
                ctl.confirm_active_take_and_choose_default();
                return;
            }
            // Inline-Prompt offen? Dann gehen Smoke-Keys ans Entry (simuliert
            // echtes Tippen), erst wenn er zu ist, greift wieder handle_key.
            let prompt_open = controller_lock
                .try_borrow()
                .map(|c| c.inline_prompt.is_open())
                .unwrap_or(false);
            // Search-Dialog offen? (oben gesetzt). Dann Smoke-Keys an seine
            // Handles (Esc → close; Zeichen → ins Query-Entry; Enter → Row-
            // Aktivierung via Action::SearchSelect). Der EventControllerKey
            // im Dialog bekommt Smoke-Keys nicht zu sehen, weil wir direkt
            // injecten.
            if search_active {
                // Kein borrow_mut auf den Controller hier! Sonst schlaegt
                // try_borrow_mut() im connect_closed-Callback fehl (derselbe
                // RefCell, synchrones Signal) und der Dialog bliebe im
                // State gezaehlt. Wir clonen die Handles und dispatchen
                // die eigentliche Aktion via idle_add nach dem Borrow-
                // Release.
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
                                // Dispatch NACH close — closed-Callback muss
                                // zuerst den Controller freigeben.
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
                            let pos = entry.position();
                            entry.insert_text(&c.to_string(), &mut pos.clone());
                            entry.set_position(-1);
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
                            ctl.set_status("Find cancelled");
                        }
                        PromptKind::Filter => {
                            ctl.dispatch_noteless(Action::Filter { query: None });
                            ctl.refresh_list();
                            ctl.request_preview();
                            ctl.set_status("Filter cleared");
                        }
                        // Rename-Cancel im Smoke: nichts committen.
                        PromptKind::TabRename => {}
                        // Shell-Cancel im Smoke: nichts ausführen.
                        PromptKind::Shell => {}
                        // Compress-Cancel im Smoke: nichts ausführen.
                        PromptKind::Compress => {}
                    }
                    ctl.list_pages[ctl.active_page].view.grab_focus();
                    return;
                }
                if keyval == gdk::Key::Return
                    || keyval == gdk::Key::KP_Enter
                    || keyval == gdk::Key::ISO_Enter
                {
                    // entry.activate() funktioniert im Smoke-Test zuverlässig
                    // nicht (Focus/Context-Abhängigkeit). Direkt schließen —
                    // aber vorher den gleichen Effekt wie der echte
                    // activate-Handler auslösen: Rename committet den Text.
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
                // Backspace simulieren: Selektion löschen, sonst Zeichen
                // vor dem Cursor. Damit sind Szenarien wie „Rename-Feld
                // leeren + Enter = Auto-Titel" im Smoke abdeckbar.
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
                    // Wie echtes Tippen: eine bestehende Selektion
                    // wird vom ersten Zeichen ersetzt (Rename-Prompt
                    // öffnet vorselektiert).
                    if entry.selection_bounds().is_some() {
                        entry.delete_selection();
                    }
                    let pos = entry.position();
                    entry.insert_text(&c.to_string(), &mut pos.clone());
                    entry.set_position(-1);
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
    /// Gibt eine kompakte Zustandszusammenfassung für UI-Smoke-Tests aus.
    fn current_page(&self) -> &ListPage {
        &self.list_pages[self.active_page]
    }

    fn smoke_report(&self) {
        let selected = self
            .state
            .current()
            .map(|entry| entry.name.as_str())
            .unwrap_or("<none>");
        // Zusätzliche Selection-Sichtbarkeit im Smoke: Anzahl und Liste der
        // selektierten Basenamen (kurz halten).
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
        let preview_title = self.preview_title.text();
        let preview_subtitle = self.preview_subtitle.text();
        let preview_bytes = self.preview_buffer.char_count();
        let parent_cursor = self
            .parent_selected_name()
            .unwrap_or_else(|| "<none>".into());
        // Datei-Infos-Dialog (`i`): welche Einträge sind offen (Name
        // bei Einzel, „N entries" bei mehreren) + wie viele Zeilen
        // sind gefüllt (Platzhalter zählt als 1 Zeile „…").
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
            "yzg-smoke: cwd={} parent_entries={} parent_cursor={} columns={} entries={} visible={} scroll={} filter={:?} cursor={} selected={} sel_count={} sel={:?} hidden={} sort={:?}-{:?} status={:?} which_key={} which_key_entries={} prompt={} prompt_text={:?} preview={:?} ({}) page={:?} chars={} tabs={} active_tab={} tab_title={:?} tasks_open={} tasks={} tasks_running={} fileinfo={} fileinfo_rows={} dialogs_open={}",
            self.state.cwd.display(),
            self.parent_store.n_items(),
            parent_cursor,
            columns,
            self.state.entries.len(),
            self.state.visible_len(),
            self.current_page().scroll.vadjustment().value(),
            self.state.filter_query.as_deref().unwrap_or(""),
            self.state.cursor,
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
            self.preview_stack.visible_child_name().as_deref(),
            preview_bytes,
            self.state.tabs.len(),
            self.state.active_tab,
            self.state.name.as_deref().unwrap_or(""),
            self.tasks_overlay.is_open(),
            self.tasks.len(),
            self.tasks.iter().filter(|t| t.running).count(),
            fileinfo,
            fileinfo_rows,
            self.open_dialogs,
        );
    }

    fn start_initial_load(&mut self) {
        let effect = self.state.reload_effect();
        self.handle_effect(effect);
    }

    /// Tastatur im Task-Manager-Overlay. Liefert `true`, wenn die Taste
    /// konsumiert wurde. Overlay ist exklusiv: keine Sequenzen, kein
    /// Which-Key, kein Sequenz-Puffer; nur die Keys aus yazi `[tasks]`
    /// plus Esc/C-c/w zum Schließen.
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
            // Emacs-Konvention (`C-n`/`C-p`) wie in den anderen Dialogen.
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
                // Erst canceln + Label holen in einem engeren Borrow,
                // danach UI-Calls mit freiem self.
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
                if let Some(label) = cancelled_label {
                    self.render_tasks();
                    self.set_status(format!("Cancelled: {label}"));
                }
                true
            }
            // Enter == Inspect ist yazi — haben wir nicht; konsumieren
            // wir still, sonst fiele die Taste an's Listing durch.
            gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::ISO_Enter => true,
            _ => false,
        }
    }

    fn handle_key(&mut self, keyval: gdk::Key, modifiers: gdk::ModifierType) -> bool {
        // Solange ein modaler Dialog (Prompt/Alert) oder der Inline-Prompt
        // (Find/Filter) offen ist, gehören Tasten ihm — sonst landet Enter
        // o. ä. doppelt (Dialog + Listing).
        if self.open_dialogs > 0 || self.inline_prompt.is_open() {
            return false;
        }

        // Task-Manager-Overlay hat eigene Tasten (yazi `[tasks]`):
        // j/k/↑/↓ navigieren, x bricht ab, Esc/w schließen; C-c erreicht
        // uns hier als Keyval 'c' mit Ctrl-Modifier — wird auch zum
        // Schließen akzeptiert. Solange das Overlay offen ist, geht nichts
        // ans globale Keymap (Yazi-Parität, own modal context `[tasks]`).
        if self.tasks_overlay.is_open() {
            return self.handle_tasks_key(keyval, modifiers);
        }

        let keyval_u32: u32 = keyval.into_glib();
        let Some(event) = from_keyval(keyval_u32, mods_from_gdk(modifiers)) else {
            return false;
        };

        // Esc bricht eine laufende Sequenz ab, bevor die normale Escape-
        // Bindung greift. Ohne laufende Sequenz bleibt Esc yazi-`escape`.
        if event.key == Key::Esc && !self.pending_keys.is_empty() {
            self.cancel_sequence();
            self.set_status("Sequence cancelled");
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
                // Fall-Back: Kern kennt die Yazi-Aktion nicht, aber wir können
                // sie UI-seitig abfangen (a/r-Prompts etc.).
                if !self.run_ui_fallback(&binding) {
                    self.set_status(format!("Not implemented: {}", binding.action_string()));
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
        self.set_status(format!("No binding for {chord}"));
        false
    }

    /// UI-seitiges Fallback für Yazi-Aktionen ohne Kern-Mapping: Rename-/
    /// Create-Prompts werden als `AdwDialog` mit Eingabefeld gebaut und
    /// dispatchen eine echte Kern-Action nach der Bestätigung.
    ///
    /// Gibt `true` zurück, wenn die Bindung behandelt wurde.
    fn run_ui_fallback(&mut self, binding: &yzg_config::Binding) -> bool {
        let primary_action = binding.actions.first().map(|a| a.name.as_str());
        match primary_action {
            Some("create") => {
                self.prompt_for_path(
                    "Create",
                    "Name (ends with / for directory)",
                    "",
                    move |this, raw| {
                        let trimmed = raw.trim();
                        if trimmed.is_empty() {
                            this.set_status("Create cancelled: empty name");
                            return;
                        }
                        let is_dir = trimmed.ends_with('/');
                        let name = trimmed.trim_end_matches('/');
                        let path = this.state.cwd.join(name);
                        this.dispatch_noteless(Action::Create { path, is_dir });
                    },
                );
                true
            }
            Some("rename") => {
                let Some(entry) = self.state.current() else {
                    self.set_status("Nothing to rename");
                    return true;
                };
                let existing = entry.name.clone();
                self.prompt_for_path("Rename", "New name", &existing, move |this, raw| {
                    let trimmed = raw.trim();
                    if trimmed.is_empty() {
                        this.set_status("Rename cancelled: empty name");
                        return;
                    }
                    this.dispatch_noteless(Action::Rename(trimmed.to_string()));
                });
                true
            }
            Some("find") => {
                // Bindings: `find --smart` (von /) oder `find --previous --smart` (von ?).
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

    /// Öffnet den Inline-Prompt (Find/Filter). Die Signal-Verdrahtung
    /// passierte einmalig in `build()` — `connect_changed`-Handler, die wir
    /// pro Öffnen registrieren würden, bekämen das von `open()` ausgelöste
    /// `set_text("")` direkt synchron auf den Sender zurück und würden den
    /// gerade gelockten Controller doppelt borgen (RefCell-Panik).
    fn open_inline_prompt(&mut self, kind: PromptKind) {
        self.inline_prompt_kind = kind;
        self.inline_prompt.open(kind);
    }

    /// Schwache Referenz auf den Controller; null, bevor `build()` fertig ist.
    fn myself_weak(&self) -> Weak<RefCell<Controller>> {
        self.myself
            .clone()
            .expect("controller myself not wired; build() must set it")
    }

    /// Kleiner Prompt mit Textfeld; bei Bestätigung wird `on_ok(controller, text)`
    /// aufgerufen. `initial` vorbefüllt das Feld; der Cursor landet vor der
    /// Dateiendung (Yazi: `--cursor=before_ext`).
    ///
    /// Bestätigt wird per Enter im Feld **oder** OK-Button; beide Wege teilen
    /// sich denselben Dispatch. Der Fokus steht direkt im Textfeld.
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
            .label("Cancel")
            .css_classes(["flat"])
            .build();
        let ok_button = gtk::Button::builder()
            .label("OK")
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

        // Cursor vor die Endung setzen (Yazi-Parität); ohne Punkt ans Ende.
        let cursor = match initial.rfind('.') {
            Some(dot) if dot > 0 => dot,
            _ => initial.chars().count(),
        } as i32;
        entry.set_position(cursor);

        // Fokus ins Textfeld, sobald der Dialog gemappt ist. Der Idle-Callback
        // läuft erst nach dem vollständigen Present, wenn der Dialog fähig ist,
        // den Fokus zu übernehmen.
        entry.connect_map(|entry| {
            let target = entry.clone();
            glib::idle_add_local_once(move || {
                target.grab_focus();
            });
        });

        // Geteilter Bestätigungspfad: Text holen, Dialog schließen, Controller
        // borgen und dispatchen. Ein kleiner Helfer-Closure vermeidet Duplikat
        // zwischen Enter- und OK-Button-Weg.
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
            // Defensiv wie alle anderen Callbacks: Bei re-entranten
            // Fenster-Schließungen darf das Programm nicht in eine
            // RefCell-Panik laufen.
            let Ok(mut this) = lock.try_borrow_mut() else {
                return;
            };
            on_ok(&mut this, text);
        };

        // Enter im Feld bestätigt.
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
        // OK-Button bestätigt ebenfalls.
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
        // Cancel bricht ab, ohne zu dispatchen.
        {
            let dialog = dialog.clone();
            cancel_button.connect_clicked(move |_| {
                dialog.close();
            });
        }

        // Track open/close für den Tastatur-Guard (globale Keys dürfen
        // nicht greifen, solange der Dialog offen ist).
        self.open_dialogs += 1;
        {
            let myself = self.myself_weak();
            dialog.connect_closed(move |_| {
                if let Some(lock) = myself.upgrade()
                    && let Ok(mut this) = lock.try_borrow_mut()
                {
                    this.open_dialogs = this.open_dialogs.saturating_sub(1);
                }
            });
        }
        dialog.present(Some(&self.window));
    }

    /// Bestätigungsdialog für `d`/`D`: listet die betroffenen Pfade und
    /// dispatchet bei OK die eigentliche `Action::Remove`.
    fn confirm_remove(&mut self, permanently: bool) {
        // Zielmenge kommt aus dem Kern (persistente Selektion > Visual-
        // Bereich > Cursor). `focused_paths` liefert bereits die richtige
        // Mengen — wir müssen hier nur noch die Namen für die Anzeige
        // aus dem Pfad ableiten.
        let paths = self.state.focused_paths();
        if paths.is_empty() {
            self.set_status("Nothing to remove");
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

        let verb = if permanently {
            "Permanently delete"
        } else {
            "Trash"
        };
        let title = if count == 1 {
            format!("{verb} 1 item?")
        } else {
            format!("{verb} {count} items?")
        };
        let body = if count <= 6 {
            names.join("\n")
        } else {
            format!("{}\n… and {} more", names[..5].join("\n"), count - 5)
        };

        let dialog = adw::AlertDialog::builder()
            .heading(&title)
            .body(&body)
            .content_width(400)
            .close_response("cancel")
            .default_response("remove")
            .build();
        dialog.add_response("cancel", "Cancel");
        dialog.add_response("remove", verb);
        // Destruktive Antwort in Rot (unterstreicht die Gefahr).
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
        // Track open/close für den Tastatur-Guard (globale Keys dürfen
        // nicht greifen, solange der Dialog offen ist); zusätzlich merken
        // wir uns Dialog+Nutzdaten, damit Smoke-Tests direkt bestätigen
        // können (ohne den echten X11/Wayland-Input-Stack).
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

    /// Smoke-Test-Hilfe: aktuell offenen Remove-Dialog bestätigen, als
    /// hätte der Nutzer die Default-Response aktiviert. Schließt den Dialog
    /// und dispatchet die eigentliche `Remove`-Action mit den gemerkten
    /// Pfaden.
    fn confirm_active_take_and_choose_default(&mut self) {
        let Some(active) = self.active_remove.take() else {
            return;
        };
        // Dialog schließen (löst `closed` aus → open_dialogs wird dort
        // bereits dekrementiert und active_remove auf None gesetzt — keine
        // doppelte Buchführung hier).
        active.dialog.close();
        self.dispatch_noteless(Action::Remove {
            paths: active.paths,
            permanently: active.permanently,
        });
    }

    /// Vereinfachter Dispatcher ohne Status-Feedback (z. B. aus Dialogen).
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

    /// Verwirft eine laufende Tastenfolge samt Which-Key-Menü.
    fn cancel_sequence(&mut self) {
        self.pending_keys.clear();
        self.pending_at = None;
        self.which_key.hide();
    }

    /// Blendet das Which-Key-Menü aus, wenn die Sequenz zu lange offen blieb.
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
        // Löschen läuft bewusst über einen Dialog: die Request-Action wird
        // hier abgefangen und bei Bestätigung als `Action::Remove` erneut
        // dispatchet.
        if let Action::RemoveRequest { permanently } = action {
            self.confirm_remove(permanently);
            return;
        }
        // Welche Actions muessen den sichtbaren Store aktualisieren?
        // - ToggleSelection betrifft aktuell nur EINE Zeile: wir patchen
        //   gezielt statt die ganze Liste neu zu laden (sonst wuerde der
        //   Viewport seine Scroll-Position verlieren — Symptom: Datei
        //   springt beim Selektieren nach oben).
        // - Alle anderen Mutierenden (SelectAll, Invert, Visual-Commit,
        //   Clear) betreffen viele Zeilen → Full-Refresh, weil der Store
        //   neu aufgebaut werden muss.
        let (is_toggle, needs_refresh) = match &action {
            Action::ToggleSelection => (true, false),
            Action::SelectAll
            | Action::InvertSelection
            | Action::CommitVisual
            | Action::ClearSelection => (false, true),
            _ => (false, false),
        };
        // Bei Toggle: die zu aendernde Zeile VOR dem Reducer merken, weil
        // `arrow 1` danach den Cursor verschiebt — wir wollen den
        // GETHOGGELTEN Eintrag ueberarbeiten, nicht den neuen Cursor.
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
            Effect::OpenInteractive { path } => self.open_interactive_dialog(path),
            // Sicht hat sich geändert (z. B. Filter per Esc gelöscht oder
            // Tab gewechselt) — Liste neu befüllen, Preview folgt dem Cursor.
            // Bei Tab-Wechsel sind zusätzlich laufende Listing-/Preview-Jobs
            // des ALTEN Tabs abzubrechen, damit deren Batches nicht im
            // neuen Tab landen. Wir erhöhen die Generationen — späte
            // Completions erkennen diese und droppen ihre Ergebnisse.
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
                self.pending_batches.clear();
                self.batch_dirty = false;
                self.batch_path = None;
                self.refresh_list();
                self.request_parent_list();
                self.request_preview();
            }
            // Zoxide-Prompt-Bedarf: UI zeigt Dialog mit Live-Query.
            Effect::ZoxidePrompt => self.open_zoxide_prompt(),
            // Jump-Prompt („z", fzf-artig): UI öffnet Dialog und startet
            // den Hintergrund-Walker für den cwd-Subtree.
            Effect::JumpPrompt => self.open_jump_prompt(),
            // Tab-Rename: Inline-Prompt mit aktuellem Titel vorbefüllt
            // öffnen. Enter committet via `Action::TabRenameCommit`,
            // Esc schließt ohne Änderung.
            Effect::TabRenamePrompt => {
                let current = self.state.active().title();
                self.inline_prompt_kind = PromptKind::TabRename;
                self.inline_prompt
                    .open_with_initial(PromptKind::TabRename, &current);
            }
            Effect::ShellPrompt => {
                // Yazi `;`/`shell --interactive`: `>`-Prompt öffnen;
                // Enter committet den Text als `Action::Shell`.
                self.inline_prompt_kind = PromptKind::Shell;
                self.inline_prompt.open(PromptKind::Shell);
            }
            Effect::CompressPrompt { default_name } => {
                // `ca`: Archiv-Namen-Prompt mit dem Cursor-Namen ohne
                // Extension vorbefüllen (vorselektiert → überschreiben).
                self.inline_prompt_kind = PromptKind::Compress;
                self.inline_prompt.open_with_initial(PromptKind::Compress, &default_name);
            }
            Effect::Compress {
                sources,
                dst,
                archive,
            } => self.run_compress(sources, dst, archive),
            Effect::Extract { src, dst } => self.run_extract(src, dst),
            // `i`: Datei-Infos-Dialog für `focused_paths` (Marks > Visual
            // > Cursor). Einzel-Eintrag = Details, mehrere = gemeinsame
            // Infos; die Fakten kommen asynchron (FileOps-Lane) per
            // WorkerMsg::FileInfo.
            Effect::FileInfo { paths } => self.open_fileinfo(paths),
            Effect::TasksOverlay => {
                self.tasks_overlay.open();
                self.render_tasks();
            }
            Effect::SearchOverlay { by_content } => {
                self.open_search_prompt(by_content);
            }
            // Yazi-`spawn`: externes Kommando im cwd ausführen. Detached —
            // yzg blockiert nicht und wartet nicht (yazi `spawn` ist auch
            // fire-and-forget; nur `shell --block` wartet, das haben wir
            // bewusst nicht). Platzhalter: PWD (cwd, wird zusätzlich als
            // Arbeitsverzeichnis gesetzt), SELECTED (markierte Pfade,
            // einzeln Shell-quoted, leer wenn keine), CURRENT
            // (Cursor-Datei, Shell-quoted; leer wenn Verzeichnis).
            Effect::Shell {
                command,
                cwd,
                selected,
                current,
            } => self.run_shell_command(&command, &cwd, &selected, current.as_deref()),
            // Nach erfolgreicher Navigation: zoxide lernt die cwd mit.
            Effect::ZoxideTrack { path } => {
                // Wir werfen das Ergebnis bewusst weg — wenn zoxide fehlt
                // oder exclusion-Lists greifen, darf das keinen Toast
                // produzieren; der Intention ist „still learning“.
                self.scheduler
                    .submit(Lane::Process, Priority::Preload, move |token| {
                        let _ = yzg_zoxide::add(&path);
                        !token.is_cancelled()
                    });
            }
            Effect::Quit => self.window.close(),
        }
    }

    /// Paste im FileOps-Lane: Kopieren oder Verschieben mehrerer Quellen.
    /// Registriert einen Task im Task-Manager mit Fortschritt pro Item.
    fn run_paste(&mut self, sources: Vec<PathBuf>, dst: PathBuf, cut: bool, force: bool) {
        if sources.is_empty() {
            self.set_status("Nothing to paste");
            return;
        }
        let tx = self.tx.clone();
        let after = self.state.reload_effect();
        let total = sources.len();
        let task_id = self.next_task_seq;
        self.next_task_seq += 1;
        let verb_inf = if cut { "Move" } else { "Copy" };
        // Label mit escaped Pfaden — kommt via set_markup ins Overlay.
        let label = format!(
            "{} {} item{} → {}",
            verb_inf,
            total,
            if total == 1 { "" } else { "s" },
            glib::markup_escape_text(&dst.display().to_string()),
        );
        let handle = self
            .scheduler
            .submit(Lane::FileOps, Priority::User, move |token| {
                let mut errors = Vec::new();
                let mut copied = 0usize;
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
                        Ok(_) => copied += 1,
                        Err(error) => {
                            errors.push(format!("{}: {}", src.display(), error));
                        }
                    }
                    let _ = tx.send(WorkerMsg::TaskProgress {
                        task_id,
                        done: index + 1,
                        total,
                    });
                }
                let verb = if cut { "Moved" } else { "Copied" };
                let (message, error) = if errors.is_empty() {
                    (
                        format!("{verb} {copied} item{}", if copied == 1 { "" } else { "s" }),
                        false,
                    )
                } else {
                    // Erste Fehlerursache in den Toast; Details zählen.
                    let first = errors.first().cloned().unwrap_or_default();
                    (
                        format!(
                            "{verb} {copied}/{} — {first}{}",
                            sources.len(),
                            if errors.len() > 1 {
                                format!(" (+{} more)", errors.len() - 1)
                            } else {
                                String::new()
                            }
                        ),
                        true,
                    )
                };
                let _ = tx.send(WorkerMsg::Toast {
                    text: message,
                    error,
                });
                // Reload des aktuellen Ordners, damit Paste sichtbar wird.
                if let Effect::LoadDirectory { path } = after {
                    let _ = tx.send(WorkerMsg::ReloadDirectory { path });
                }
                let _ = tx.send(WorkerMsg::TaskFinished { task_id });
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

    /// Umbenennen: `from` → `to` im FileOps-Thread, dann reload.
    /// Einstufiger Task: Fortschritt ist „…" bis Fertig.
    fn run_rename(&mut self, from: PathBuf, to: PathBuf) {
        let tx = self.tx.clone();
        let after = self.state.reload_effect();
        let task_id = self.next_task_seq;
        self.next_task_seq += 1;
        let label = format!(
            "Rename {} → {}",
            glib::markup_escape_text(from.file_name().and_then(|n| n.to_str()).unwrap_or("?")),
            glib::markup_escape_text(to.file_name().and_then(|n| n.to_str()).unwrap_or("?")),
        );
        let handle = self
            .scheduler
            .submit(Lane::FileOps, Priority::User, move |token| {
                let (message, error) = match rename_entry(&from, &to, false) {
                    Ok(()) => (format!("Renamed to {}", to.display()), false),
                    Err(error) => (format!("Cannot rename {}: {}", from.display(), error), true),
                };
                let _ = tx.send(WorkerMsg::Toast {
                    text: message,
                    error,
                });
                if let Effect::LoadDirectory { path } = after {
                    let _ = tx.send(WorkerMsg::ReloadDirectory { path });
                }
                let _ = tx.send(WorkerMsg::TaskFinished { task_id });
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

    /// Datei oder Verzeichnis anlegen mit anschließendem Reload.
    /// Einstufiger Task.
    fn run_create(&mut self, path: PathBuf, is_dir: bool) {
        let tx = self.tx.clone();
        let after = self.state.reload_effect();
        let task_id = self.next_task_seq;
        self.next_task_seq += 1;
        let label = format!(
            "Create {}",
            glib::markup_escape_text(path.file_name().and_then(|n| n.to_str()).unwrap_or("?")),
        );
        let handle = self
            .scheduler
            .submit(Lane::FileOps, Priority::User, move |token| {
                let (message, error) = match create_entry(&path, is_dir) {
                    Ok(()) => (
                        format!(
                            "Created {} {}",
                            if is_dir { "directory" } else { "file" },
                            path.display()
                        ),
                        false,
                    ),
                    Err(error) => (format!("Cannot create {}: {}", path.display(), error), true),
                };
                let _ = tx.send(WorkerMsg::Toast {
                    text: message,
                    error,
                });
                if let Effect::LoadDirectory { path } = after {
                    let _ = tx.send(WorkerMsg::ReloadDirectory { path });
                }
                let _ = tx.send(WorkerMsg::TaskFinished { task_id });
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

    /// Archiv erstellen (`ca`): Auswahl → EIN Archiv im cwd. Format kommt
    /// aus der Extension des Namens (`.zip` Default, ohne Extension wird
    /// `.zip` angehängt). Einstufiger Task.
    fn run_compress(&mut self, sources: Vec<PathBuf>, dst: PathBuf, archive: PathBuf) {
        if sources.is_empty() {
            self.set_status("Nothing to compress");
            return;
        }
        let tx = self.tx.clone();
        let after = self.state.reload_effect();
        let task_id = self.next_task_seq;
        self.next_task_seq += 1;
        // Extension sicherstellen (Default `.zip`). Der Reducer übergibt
        // schon absolute Pfade; die Extension wird unabhängig davon am
        // Basenamen nachgezogen, dann der Pfad neu zusammengesetzt.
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
        let label = format!(
            "Compress {} item{} → {}",
            sources.len(),
            if sources.len() == 1 { "" } else { "s" },
            glib::markup_escape_text(&archive_name),
        );
        let handle = self
            .scheduler
            .submit(Lane::FileOps, Priority::User, move |token| {
                let (message, error) = match compress(&sources, &dst, &archive_path) {
                    Ok(target) => {
                        let size = std::fs::metadata(&target).map(|m| m.len()).unwrap_or(0);
                        (
                            format!("Created {} ({})", target.display(), format_size(size)),
                            false,
                        )
                    }
                    Err(error) => (
                        format!("Cannot compress: {error}"),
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
                let _ = tx.send(WorkerMsg::TaskFinished { task_id });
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

    /// Datei-Infos (`i`): modaler Dialog für `focused_paths`
    /// (Marks > Visual > Cursor). Einzel-Pfad zeigt die Details
    /// (`yzg_fs::fileinfo::query` + MIME via gio), mehrere zeigen die
    /// gemeinsamen Infos (Anzahl, Art, Gesamtgröße — yazi-Parität,
    /// `yzg_fs::fileinfo::common_rows`). Beides läuft in der FileOps-Lane;
    /// das Ergebnis kommt per `WorkerMsg::FileInfo` zurück.
    fn open_fileinfo(&mut self, paths: Vec<PathBuf>) {
        // Nur ein Dialog gleichzeitig — neuen ersetzen.
        if let Some(old) = self.active_fileinfo.take() {
            old.dialog.close();
        }
        let title = match paths.len() {
            1 => format!(
                "Datei-Infos — {}",
                paths[0]
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| paths[0].display().to_string())
            ),
            n => format!("Datei-Infos — {n} Einträge"),
        };
        let dialog = adw::Dialog::builder()
            .title(title)
            .content_width(520)
            .content_height(480)
            .build();
        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&adw::HeaderBar::new());
        dialog.set_child(Some(&toolbar));

        // Zeilen-Container: `(Feld, Wert)` als zwei Labels pro Zeile,
        // Werte brechen nicht (Path-Zeile ist lang → Selectable-Label).
        let rows_box = gtk::Box::new(gtk::Orientation::Vertical, 4);
        rows_box.set_margin_top(8);
        rows_box.set_margin_bottom(8);
        rows_box.set_margin_start(12);
        rows_box.set_margin_end(12);
        // Platzhalter, bis die Worker-Antwort da ist.
        let loading_label = gtk::Label::builder()
            .label("…")
            .xalign(0.0)
            .build();
        rows_box.append(&loading_label);
        let scroller = gtk::ScrolledWindow::builder()
            .hexpand(true)
            .vexpand(true)
            .child(&rows_box)
            .build();
        toolbar.set_content(Some(&scroller));

        // Tastatur: Esc/Enter/w schließt (Capture-Phase, damit es auch
        // ohne echten Fokus funktioniert — Smoke-injiziert).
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

        // Worker: Einzel-Pfad → Details + MIME, mehrere → gemeinsame
        // Infos. Beides in einer Lane-Call (stat-level, µs-schnell).
        let tx = self.tx.clone();
        let paths_worker = paths.clone();
        let single = paths_worker.len() == 1;
        self.scheduler.submit(Lane::FileOps, Priority::User, move |token| {
            let rows = if single {
                let path = &paths_worker[0];
                let display_name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.display().to_string());
                let mut rows = yzg_fs::fileinfo::query(path, &display_name)
                    .map(|r| r.rows)
                    .map_err(|e| e.to_string());
                // MIME an zweiter Stelle (nach Type) einhängen — nur
                // wenn query erfolgreich war und ein Typ ermittelt.
                if let Ok(row_list) = &mut rows
                    && let Some(mime) = Self::mime_type_of(path)
                {
                    let pos = row_list
                        .iter()
                        .position(|(k, _)| k == "Type")
                        .map(|p| p + 1)
                        .unwrap_or(0);
                    row_list.insert(pos, ("MIME".into(), mime));
                }
                rows
            } else {
                Ok(yzg_fs::fileinfo::common_rows(&paths_worker))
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

    /// MIME-Typ via gio (läuft in der FileOps-Lane; kein GApplication
    /// nötig für `query_info` auf einer einfachen Datei).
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

    /// Archiv entpacken (`cx`/Enter): `src` in `dst` (== cwd) nach
    /// yazi-`tidy`-Regeln. Einstufiger Task.
    fn run_extract(&mut self, src: PathBuf, dst: PathBuf) {
        let tx = self.tx.clone();
        let after = self.state.reload_effect();
        let task_id = self.next_task_seq;
        self.next_task_seq += 1;
        let label = format!(
            "Extract {}",
            glib::markup_escape_text(
                src.file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("?"),
            ),
        );
        let handle = self
            .scheduler
            .submit(Lane::FileOps, Priority::User, move |token| {
                let (message, error) = match extract(&src, &dst) {
                    Ok(target) => (format!("Extracted to {}", target.display()), false),
                    Err(error) => (format!("Cannot extract {}: {error}", src.display()), true),
                };
                let _ = tx.send(WorkerMsg::Toast {
                    text: message,
                    error,
                });
                if let Effect::LoadDirectory { path } = after {
                    let _ = tx.send(WorkerMsg::ReloadDirectory { path });
                }
                let _ = tx.send(WorkerMsg::TaskFinished { task_id });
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

    /// Löschen im FileOps-Lane: `permanently = false` → Papierkorb via Gio
    /// (mit Permanent-Fallback, falls der Trash nicht verfügbar ist),
    /// `true` → unwiderrufliches Entfernen. Danach Reload der cwd.
    fn run_remove(&mut self, paths: Vec<PathBuf>, permanently: bool) {
        if paths.is_empty() {
            return;
        }
        let tx = self.tx.clone();
        let after = self.state.reload_effect();
        let total = paths.len();
        let task_id = self.next_task_seq;
        self.next_task_seq += 1;
        let verb_inf = if permanently { "Delete" } else { "Trash" };
        let label = format!(
            "{} {} item{}",
            verb_inf,
            total,
            if total == 1 { "" } else { "s" },
        );
        let handle = self
            .scheduler
            .submit(Lane::FileOps, Priority::User, move |token| {
                let mut errors = Vec::new();
                let mut removed = 0usize;
                for (index, path) in paths.iter().enumerate() {
                    if token.is_cancelled() {
                        break;
                    }
                    let result = if permanently {
                        remove_entry(path).map_err(|error| error.to_string())
                    } else {
                        trash_entry(path)
                    };
                    match result {
                        Ok(()) => removed += 1,
                        Err(message) => {
                            errors.push(format!("{}: {message}", path.display()));
                        }
                    }
                    let _ = tx.send(WorkerMsg::TaskProgress {
                        task_id,
                        done: index + 1,
                        total,
                    });
                }
                let verb = if permanently { "Deleted" } else { "Trashed" };
                let (message, error) = if errors.is_empty() {
                    (
                        format!(
                            "{verb} {removed} item{}",
                            if removed == 1 { "" } else { "s" }
                        ),
                        false,
                    )
                } else {
                    let first = errors.first().cloned().unwrap_or_default();
                    (
                        format!(
                            "{verb} {removed}/{} — {first}{}",
                            paths.len(),
                            if errors.len() > 1 {
                                format!(" (+{} more)", errors.len() - 1)
                            } else {
                                String::new()
                            }
                        ),
                        true,
                    )
                };
                let _ = tx.send(WorkerMsg::Toast {
                    text: message,
                    error,
                });
                if let Effect::LoadDirectory { path } = after {
                    let _ = tx.send(WorkerMsg::ReloadDirectory { path });
                }
                let _ = tx.send(WorkerMsg::TaskFinished { task_id });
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

    fn open_path(&mut self, path: PathBuf) {
        let tx = self.tx.clone();
        self.scheduler
            .submit(Lane::Process, Priority::User, move |token| {
                if token.is_cancelled() {
                    return false;
                }
                if let Err(message) = open_with_default(&path) {
                    let _ = tx.send(WorkerMsg::Toast {
                        text: format!("Cannot open {}: {message}", path.display()),
                        error: true,
                    });
                }
                true
            });
    }

    /// „Öffnen mit …“-Dialog (`O` in yazi): listet alle Apps, die den MIME-
    /// Typ kennen, plus eine „Generic“-Choice. Auswahl startet die App
    /// asynchron mit der Datei.
    fn open_interactive_dialog(&mut self, path: PathBuf) {
        // GIO-Abfrage muss auf dem Main-Thread laufen; das Dateisystem
        // liefert den MIME-Typ synchron (bei normalen Dateien kein Regex,
        // sondern ein Header-Sniff in gio).
        let file = gio::File::for_path(&path);
        let info = match file.query_info(
            gio::FILE_ATTRIBUTE_STANDARD_CONTENT_TYPE,
            gio::FileQueryInfoFlags::NONE,
            None::<&gio::Cancellable>,
        ) {
            Ok(info) => info,
            Err(error) => {
                self.set_status(format!("Cannot open {}: {error}", path.display()));
                return;
            }
        };
        let content_type = info
            .attribute_string(gio::FILE_ATTRIBUTE_STANDARD_CONTENT_TYPE)
            .unwrap_or_default();
        let default_app = gio::AppInfo::default_for_type(&content_type, false);
        let apps = gio::AppInfo::all_for_type(&content_type);

        // adw::Dialog statt adw::Window: SwayFX erkennt adw::Window nicht
        // als transient zum Parent und dimmt den Dialog, obwohl er Fokus
        // hat. `adw::Dialog` + `present(parent)` wird vom Compositor als
        // Modaldialog erkannt und vom Inaktiv-Dimming ausgenommen.
        let dialog = adw::Dialog::builder()
            .title("Open with …")
            .content_width(440)
            .content_height(420)
            .build();
        let toolbar = adw::ToolbarView::new();
        // Header ohne die Fenster-Buttons; die kommen bei adw::Dialog oben
        // rechts vom Fenster, die wollen wir hier nicht doppelt.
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
                .title("No apps registered for this file type")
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
                    format!("{} (default)", app.name())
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
                // Closure: Klick aktiviert diese App mit der Datei.
                let app = app.clone();
                let file_uri = file.uri().to_string();
                let dialog_weak = dialog.downgrade();
                let tx = self.tx.clone();
                row.connect_activated(move |_| {
                    // launch_uris_async gibt `()` zurück; Fehler kommen im
                    // Callback an. Signatur: &[&str].
                    app.launch_uris_async(
                        &[file_uri.as_str()],
                        None::<&gio::AppLaunchContext>,
                        None::<&gio::Cancellable>,
                        {
                            let tx = tx.clone();
                            move |result| {
                                if let Err(error) = result {
                                    let _ = tx.send(WorkerMsg::Toast {
                                        text: format!("Launch failed: {error}"),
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

        // Tastatursteuerung im Dialog (Yazi-Parität): `j`/`k` bewegen die
        // Auswahl, `l`/Enter aktiviert sie, `h`/Esc schließt. Wir fangen
        // die Keys in der Capture-Phase am Dialog ab, damit die ListBox
        // sie nicht selbst verarbeitet (Pfeiltasten würden sonst doppelt
        // bewegen).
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
                // Navigation (auswählen/scrollen) und Aktivierung/Schließen
                // sind disjunkt: Ersteres geht mit j/k, C-n/C-p (Emacs) und
                // Pfeiltasten; Letzteres mit l/Enter resp. h/Esc.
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
                    // Emacs-Konvention wie im zoxide-/Jump-Prompt.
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
                            // activate() schließt den Dialog über die
                            // connect_activated-Closure der Row.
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

        // Dialog-Guard: modaler Dialog blockiert globale Keys. `adw::Dialog`
        // hat `closed` (nicht `close-request` wie `adw::Window`); das Signal
        // feuert nach dem Schliessen — wir dekrementieren open_dialogs da.
        self.open_dialogs += 1;
        let myself = self.myself_weak();
        dialog.connect_closed(move |_| {
            if let Some(lock) = myself.upgrade()
                && let Ok(mut this) = lock.try_borrow_mut()
            {
                this.open_dialogs = this.open_dialogs.saturating_sub(1);
            }
        });
        // Mit Parent present() — sonst faellt SwayFX-Dimming wieder auf
        // den Dialog, weil ihn der Compositor nicht als transient zum
        // Hauptfenster erkennt.
        dialog.present(Some(&self.window));
        // Erste Zeile direkt markieren, damit `l`/Enter ohne voriges `j`
        // funktioniert (Yazi-Default: Default-App ist oben).
        if let Some(first) = list.row_at_index(0) {
            list.select_row(Some(&first));
        }
    }

    /// Öffnet den fzf-artigen Jump-Dialog (yazi-`z`). Unterscheidet sich
    /// vom zoxide-Prompt in der Datenquelle: statt Subprocess läuft unten
    /// ein `yzg_jump::JumpWalker`-Thread, der den cwd-Subtree streamt.
    /// Die UI filtert clientseitig — keine Latenz beim Tippen.
    /// Shell-Suche (yazi `s` für Dateinamen via fd, `S` für Inhalt via rg).
    /// Modal-Dialog mit Entry + Live-Trefferliste. Query-Aenderungen laufen
    /// mit 150 ms Debounce als Subprocess; Ergebnisse von veralteten
    /// Queries werden via Generation-Counter dropped.
    ///
    /// Tastatur: Pfeile + C-n/C-p navigieren Auswahl, Enter waehlt,
    /// Esc/C-c schließt. Auswahl dispatched `Action::SearchSelect(path,
    /// is_dir)` — der Reducer fuehrt den Sprung durch (`JumpTo`).
    fn open_search_prompt(&mut self, by_content: bool) {
        let (title, placeholder, tool) = if by_content {
            ("Search content — rg", "search file contents …", "rg")
        } else {
            ("Search files — fd", "search filenames …", "fd")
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

        // Generation-Counter guardt gegen Race-Conditions durch den
        // Debounce: Wenn die Query sich aendert bevor das Subprocess fertig
        // ist, droppen wir den Outcome.
        let generation = Rc::new(Cell::new(0u64));
        // Letzte Query + Ergebnis-Vec — wir halten ihn im Controller-State
        // des Dialogs separat, nicht in AppState, weil er reiner UI-Zustand
        // ist (anders als zoxide_query_id, der mehrfach benutzt wird).
        let hits: Rc<RefCell<Vec<yzg_search::SearchHit>>> = Rc::new(RefCell::new(Vec::new()));
        let cwd = self.state.cwd.clone();
        let show_hidden = self.state.show_hidden;
        let myself = self.myself_weak();
        let tx = self.tx.clone();

        // Helper: Rendert hits + "querying …"-Zelle in die ListBox.
        fn render_hits(
            list: &gtk::ListBox,
            hits: &Rc<RefCell<Vec<yzg_search::SearchHit>>>,
            pending: bool,
        ) {
            while let Some(first) = list.first_child() {
                list.remove(&first);
            }
            if pending {
                let row = gtk::ListBoxRow::builder()
                    .child(
                        &gtk::Label::builder()
                            .label("searching …".to_string())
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
                            .label("no matches")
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
                    format!("{} —  line {}", name, hit.line)
                } else if hit.path.is_dir() {
                    format!("{name}/")
                } else {
                    name
                };
                let subtitle = if hit.line > 0 && !hit.text.is_empty() {
                    // rg: zeige den Treffer-Text.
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
            // Erste Zeile vorselektieren.
            if let Some(first) = list.row_at_index(0) {
                list.select_row(Some(&first));
            }
        }

        // Initial: leerer Zustand.
        render_hits(&list, &hits, false);

        // Spawn: Nach Debounce-Timeout läuft fd/rg in einem spawn_blocking,
        // Ergebnis kommt via glib-channel zurueck. Wir verwenden einen
        // mpsc::sync_channel — einfacher und direkter als die Scheduler-
        // Lanes zu durchqueren.
        let spawn_search = {
            let hits = hits.clone();
            let list = list.clone();
            let generation = generation.clone();
            let tx = tx.clone();
            let cwd = cwd.clone();
            let myself = myself.clone();
            move |query: String| {
                let gen_id = generation.get().wrapping_add(1);
                generation.set(gen_id);
                let cwd = cwd.clone();
                let (search_tx, search_rx) = std::sync::mpsc::sync_channel::<
                    Result<Vec<yzg_search::SearchHit>, yzg_search::SearchError>,
                >(1);
                std::thread::spawn(move || {
                    let result = if by_content {
                        yzg_search::search_files_by_content(&cwd, &query, 200)
                    } else {
                        yzg_search::search_files_by_name(&cwd, &query, show_hidden, 200)
                    };
                    let _ = search_tx.send(result);
                });
                let hits = hits.clone();
                let list = list.clone();
                let generation = generation.clone();
                let tx = tx.clone();
                let myself = myself.clone();
                // Poll ob das Ergebnis da ist — 20 ms Intervall ist
                // spuerbar nicht verzoegert, vermeidet aber Callback-
                // Verschachtelung im Subprocess-Thread.
                glib::timeout_add_local(Duration::from_millis(20), move || {
                    match search_rx.try_recv() {
                        Ok(result) => {
                            // Nur uebernehmen, wenn Generation noch aktuell.
                            if generation.get() != gen_id {
                                return glib::ControlFlow::Break;
                            }
                            match result {
                                Ok(new_hits) => {
                                    *hits.borrow_mut() = new_hits;
                                    render_hits(&list, &hits, false);
                                }
                                Err(err) => {
                                    let _ = tx.send(WorkerMsg::Toast {
                                        text: format!("{tool} failed: {err}"),
                                        error: true,
                                    });
                                    render_hits(&list, &hits, false);
                                }
                            }
                            // Controller borrow-freundlich: wir rufen
                            // NICHT in den Controller, sondern updaten nur
                            // unsere Dialog-Widgets. Deshalb kein
                            // myself-Upgrade noetig.
                            let _ = &myself; // keep weak alive
                            glib::ControlFlow::Break
                        }
                        Err(std::sync::mpsc::TryRecvError::Empty) => {
                            // Noch kein Ergebnis; weiter pollen, bis
                            // Dialog weg ist.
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

        // Debounce 150 ms: Query nach jedem `changed`, aber erst nach
        // Ruhe in den Subprocess. Pending-Flag zeigt ein „searching …"-
        // Label in der Liste.
        // Debounce 150 ms: Query nach jedem `changed`, aber erst nach
        // Ruhe in den Subprocess. Pending-Flag zeigt ein „searching …"-
        // Label in der Liste.
        // Achtung: `timeout_add_local_once` entfernt die Source NACH dem
        // Feuern automatisch. `src.remove()` auf eine bereits gefeuerte
        // Source-ID wuerde paniken (GLib-CRITICAL → unwrap-Err). Deshalb
        // tragen wir ein Shared-Flag, das die Closure selbst setzt, und
        // ueberspringen `remove()` in dem Fall.
        let debounce_source: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));
        let debounce_fired = Rc::new(Cell::new(false));
        {
            let spawn_search = spawn_search.clone();
            let hits_change = hits.clone();
            let list_change = list.clone();
            let debounce_slot = debounce_source.clone();
            let debounce_fired = debounce_fired.clone();
            entry.connect_changed(move |e| {
                // Alte Pending-Source droppen, ABER nur wenn sie noch
                // nicht gefeuert hat. Sonst ist die ID ungültig und
                // src.remove() würde paniken.
                let old = debounce_slot.borrow_mut().take();
                if !debounce_fired.get()
                    && let Some(src) = old
                {
                    src.remove();
                }
                debounce_fired.set(false);
                let query = e.text().to_string();
                if query.trim().is_empty() {
                    // Leer = Liste leeren, keine Suche feuern.
                    hits_change.borrow_mut().clear();
                    render_hits(&list_change, &hits_change, false);
                    return;
                }
                // Pending markieren.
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

        // Tastatur: C-n/C-p/Pfeile navigieren, Enter aktiviert, Esc/C-c schliesst.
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

        // Modal-Guard + Fokus ins Entry + Handles für Smoke auffangen.
        self.open_dialogs += 1;
        self.active_search = Some(SearchDialogHandles {
            dialog: dialog.clone(),
            entry: entry.clone(),
            list: list.clone(),
            hits: hits.clone(),
        });
        let myself_close = self.myself_weak();
        dialog.connect_closed(move |_| {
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
            .title("Jump to — file/directory in cwd")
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
            .placeholder_text("filter files/dirs in cwd …")
            .build();
        main_box.append(&entry);

        let list = gtk::ListBox::new();
        list.set_selection_mode(gtk::SelectionMode::Single);
        list.add_css_class("boxed-list");
        let empty_label = gtk::Label::builder()
            .label("walking cwd …")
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

        // Walker-State: alle bisher gesammelten Treffer im Original-
        // Reihenfolge. Der Filter ist einfach Substring auf den relativen
        // Pfad — cheap genug für >10k Einträge.
        let all_entries: Rc<RefCell<Vec<yzg_jump::JumpEntry>>> = Rc::new(RefCell::new(Vec::new()));
        // Visible projection: indices in all_entries. Treffer-Index-Liste
        // ist light, clonen billig.
        let visible: Rc<RefCell<Vec<usize>>> = Rc::new(RefCell::new(Vec::new()));
        let root = self.state.cwd.clone();
        let walker = Rc::new(yzg_jump::JumpWalker::start(root.clone()));

        // Poll-Loop: Walker drainen, Liste aktualisieren. Solange der Walker
        // noch nicht fertig ist, schedulen wir uns selbst neu. Sobald der
        // Dialog geschlossen ist, bricht der Loop (weak-upgrade liefert None).
        let tick = {
            let list = list.clone();
            let all = all_entries.clone();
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
                    walker.drain_into(&mut guard)
                };
                // Re-filter bei neuen Treffern (nur wenn Entry nicht leer).
                let query = entry_weak
                    .upgrade()
                    .map(|e| e.text().to_string())
                    .unwrap_or_default();
                Self::apply_jump_filter(&list, &all, &vis, &root_for_tick, &query);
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

        // Entry-Filter: instant, kein debounce nötig (keine I/O im Weg).
        {
            let list_ref = list.clone();
            let all_ref = all_entries.clone();
            let vis_ref = visible.clone();
            let root_ref = root.clone();
            entry.connect_changed(move |e| {
                let query = e.text().to_string();
                Self::apply_jump_filter(&list_ref, &all_ref, &vis_ref, &root_ref, &query);
            });
        }

        // Enter im Entry: aktiviere markierte Row (oder erste).
        let list_for_activate = list.clone();
        entry.connect_activate(move |_| {
            let row = list_for_activate
                .selected_row()
                .or_else(|| list_for_activate.row_at_index(0));
            if let Some(row) = row {
                row.activate();
            }
        });

        // Row-Aktivierung per Klick/Enter: Treffer-Path aus all_entries
        // über visible-Index.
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

        // Tastatur: wie zoxide — Pfeile + C-n/C-p navigieren, Enter aktiviert,
        // Esc schließt. Fokus bleibt im Entry; Scroll-Magic manuell.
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

        // Dialog-Guard.
        self.open_dialogs += 1;
        let myself_guard = self.myself_weak();
        dialog.connect_closed(move |_| {
            let myself = myself_guard.clone();
            glib::idle_add_local_once(move || {
                if let Some(lock) = myself.upgrade()
                    && let Ok(mut this) = lock.try_borrow_mut()
                {
                    this.open_dialogs = this.open_dialogs.saturating_sub(1);
                }
            });
        });

        dialog.present(Some(&self.window));
        entry.grab_focus();
    }

    /// Substring-Filter über die gepufferte Treffer-Liste. Kein I/O, nur
    /// Allocation für die neuen Zeilen-Widgets — das geht schnell genug
    /// auch für 10k Treffer (bei ~100 sichtbaren).
    fn apply_jump_filter(
        list: &gtk::ListBox,
        all: &Rc<RefCell<Vec<yzg_jump::JumpEntry>>>,
        vis: &Rc<RefCell<Vec<usize>>>,
        root: &std::path::Path,
        query: &str,
    ) {
        let query_lower = query.to_lowercase();
        let keywords: Vec<&str> = query_lower.split_whitespace().collect();

        // Liste leeren.
        while let Some(first) = list.first_child() {
            list.remove(&first);
        }
        vis.borrow_mut().clear();

        let all_borrowed = all.borrow();
        const MAX_ROWS: usize = 100;
        let mut shown = 0;
        for (idx, entry) in all_borrowed.iter().enumerate() {
            if shown >= MAX_ROWS {
                break;
            }
            let label = entry.display_label(root);
            let label_lower = label.to_lowercase();
            // Substring-Match: jedes Keyword muss im Pfad auftauchen
            // (fzf-artig, ohne Fuzzy-Score).
            let matches = keywords.iter().all(|kw| label_lower.contains(kw));
            if !matches {
                continue;
            }
            vis.borrow_mut().push(idx);
            let label_widget = gtk::Label::builder()
                .label(&label)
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
            let hint = if keywords.is_empty() && all_borrowed.is_empty() {
                "walking cwd …"
            } else if all_borrowed.is_empty() {
                "no files yet — walker still scanning"
            } else {
                "no match"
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
        // Ersten Treffer markieren — Enter ohne Pfeil springt direkt.
        if let Some(first) = list.row_at_index(0) {
            list.select_row(Some(&first));
        }
    }

    /// Öffnet den `zoxide`-Prompt: oben ein `Entry` für Keywords, darunter
    /// eine mitgeloggte Ergebnis-Liste. Jeder Tastendruck (mit 100 ms
    /// Debounce) feuert eine Hintergrund-Query; Enter springt zum markierten
    /// Treffer. `j`/`k`/Pfeile bewegen die Auswahl, Esc schließt.
    ///
    /// Wir merken uns `zoxide_query_id`, damit spät eintreffende Ergebnisse
    /// ein früheres, bereits ersetztes Prompt nicht wiederbeschreiben.
    fn open_zoxide_prompt(&mut self) {
        // `adw::Dialog` ist semantisch das richtige Widget für modale Hilfs-
        // fenster: es sendet das xdg_toplevel-parent-Mapping sauber an den
        // Compositor (manche Compositoren, z. B. SwayFX mit Inaktiv-Dim,
        // respektieren `adw::Window`+transient_for nicht zuverlässig und
        // zeigen das Fenster dann trotz Fokus ausgegraut).
        let dialog = adw::Dialog::builder()
            .title("zoxide — Jump to directory")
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
            .placeholder_text("zoxide query …")
            .build();
        main_box.append(&entry);

        let list = gtk::ListBox::new();
        list.set_selection_mode(gtk::SelectionMode::Single);
        list.add_css_class("boxed-list");
        // Leere-State-Zeile, bis die ersten Ergebnisse da sind — als
        // Label+ListBoxRow, damit update_zoxide_list überall denselben
        // Widget-Typ erwartet.
        let empty_label = gtk::Label::builder()
            .label("Type to search zoxide database")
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

        // Mutable UI-State für den Prompt. `list` und `entry` leben in den
        // Closures, `results` halten wir im `Rc<RefCell<_>>`, weil mehrere
        // Handler (changed, activate, row-activated) sie lesen müssen.
        let results: Rc<RefCell<Vec<yzg_zoxide::ZoxideEntry>>> = Rc::new(RefCell::new(Vec::new()));
        let query_counter: Rc<Cell<u64>> = Rc::new(Cell::new(0));

        // Query aktualisieren bei jedem Edit. Wir debouncen 120 ms — sonst
        // läuft bei jedem Tastendruck ein Subprozess, und das kostete spürbar
        // Zeit (Subprozess-Start ~10–15 ms + 100 ActionRows bauen). Mit
        // Debounce + Max-100-Cap bleibt das Dialog-Reopen flüssig.
        let counter_for_changed = query_counter.clone();
        let list_for_changed = list.clone();
        let results_for_changed = results.clone();
        entry.connect_changed(move |e| {
            let query = e.text().to_string();
            counter_for_changed.set(counter_for_changed.get() + 1);
            let my_query_id = counter_for_changed.get();

            let list = list_for_changed.clone();
            let results = results_for_changed.clone();
            let counter = counter_for_changed.clone();
            glib::timeout_add_local_once(Duration::from_millis(120), move || {
                // Falls seitdem nochmal getippt wurde: dieser Schuss ist alt.
                if counter.get() != my_query_id {
                    return;
                }
                let keywords: Vec<&str> = query.split_whitespace().collect();
                let res = yzg_zoxide::query_list(&keywords);
                Self::update_zoxide_list(&list, &results, my_query_id, &counter, &query, res);
            });
        });

        // Worker-Completion: wir empfangen in `handle_worker_msg` (unten).
        // Das ist die einzige Stelle, die die `results` im State aktualisieren
        // darf — deshalb braucht die UI keinen weiteren `RefCell<Vec<_>>`
        // zwischenzuspeichern. Wir legen `results` hier trotzdem als
        // Auth-Source für die Row-Callbacks an und füllen sie in
        // `handle_zoxide_results()`.

        // UI-Activation: Enter im Entry aktiviert die aktuell markierte Row
        // (oder die erste, wenn nichts markiert ist).
        let list_for_activate = list.clone();
        entry.connect_activate(move |_| {
            // Wir lösen `row-activated` auf der Liste aus, damit dieselbe
            // Dispatch-Logik läuft wie bei echtem Klick.
            let row = list_for_activate
                .selected_row()
                .or_else(|| list_for_activate.row_at_index(0));
            if let Some(row) = row {
                row.activate();
            }
        });

        // Row-Aktivierung per Klick: wir lesen den Treffer-Index aus der
        // Row-Position und springen dann per Reducer.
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

        // Tastatur: Pfeiltasten und `C-n`/`C-p` (Emacs-Konvention, GTK-üblich)
        // navigieren durch die Trefferliste, Enter aktiviert, Esc schließt.
        // `j`/`k`/etc. bleiben frei — sie gehören dem Entry, man will sie
        // tippen können.
        //
        // Fokus-Verhalten: Standard-Pattern von fzf/Spotlight/GNOME-Shell-
        // Search — Fokus bleibt IM Entry, die Auswahl wandert nur visuell.
        // Damit kann man mitten in der Navigation weiter tippen/refinen, ohne
        // dass der Cursor wegspringt. Das Auto-Scrolling der selektierten Row
        // machen wir manuell über den ScrolledWindow-Viewport.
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
                // Manueller Viewport-Scroll: wir rechnen die Y-Position der
                // selektierten Row aus und setzen die Adjustment so, dass
                // die Row mindestens sichtbar ist. Kein grab_focus(), damit
                // das Tipp-Widget den Fokus behält.
                let scroll_to_row = |row: &gtk::ListBoxRow| {
                    let adjustment = scroller_handle.vadjustment();
                    // Row → Viewport-Koordinaten. `translate_coordinates`
                    // ist seit GTK 4.12 deprecated; `compute_point` liefert
                    // dieselbe Umrechnung. Wir übersetzen zum Viewport-
                    // Child des Scroller (das ist entweder die ListBox
                    // direkt oder ein auto-generierter GtkViewport); der
                    // Adjustment-Wert ist in ListBox-Koordinaten.
                    let Some(viewport_child) = scroller_handle.child() else {
                        return;
                    };
                    let Some(point) =
                        row.compute_point(&viewport_child, &gtk::graphene::Point::new(0.0, 0.0))
                    else {
                        return;
                    };
                    // point.y() ist relativ zum sichtbaren Viewport — wir
                    // rechnen damit direkt, ohne den Adjustment-Wert zu
                    // normieren. Sichtbar heißt: 0 ≤ y ≤ page_size - height.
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
                        // Enter aktiviert die markierte Row (oder die erste
                        // sichtbare, wenn nichts markiert ist).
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
                        // Texteingabe fängt der Entry selbst ab — alles
                        // andere an sein Default übergeben.
                        glib::Propagation::Proceed
                    }
                }
            });
            dialog.add_controller(key);
        }

        // State für den Prompt: welche Query-ID ist aktiv, welche UI-Widgets
        // gehören zum Prompt. Wir legen sie im Controller ab, damit
        // `dispatch_noteless(Action::ZoxideJump)` den Dialog auch aus der
        // `confirm_zoxide_current`-Closure sauber schließen kann.
        self.zoxide_query_id = query_counter.clone();
        self.zoxide_list = Some(list.clone());
        self.zoxide_entry = Some(entry.clone());
        self.zoxide_dialog = Some(dialog.clone());
        self.zoxide_results = results.clone();

        // Dialog-Guard: open_dialogs muss auch dann wieder runter, wenn der
        // Borrow gerade blockiert ist. Wir führen das Aufräumen über die
        // Main-Loop aus, damit kein try_borrow_mut-Konflikt entsteht.
        self.open_dialogs += 1;
        let myself_guard = self.myself_weak();
        let results_for_close = results.clone();
        // `adw::Dialog` hat `closed` (kein Signal-Return wie close_request) —
        // daraus räumen wir auf, sobald der Dialog fertig ist.
        dialog.connect_closed(move |_| {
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

        // Initiale Query: leerer String liefert die komplette Datenbank.
        query_counter.set(query_counter.get() + 1);
        let initial_id = query_counter.get();
        let initial_results = yzg_zoxide::query_list(&[]);
        Self::update_zoxide_list(
            &list,
            &results,
            initial_id,
            &query_counter,
            "",
            initial_results,
        );

        entry.grab_focus();
    }

    /// Listbox im zoxide-Prompt mit den aktuellen Treffern neu befüllen.
    /// Statische Hilfsfunktion, damit wir sie aus der `changed`-Closure
    /// heraus aufrufen können (ohne `&mut self` durch den ganzen Callback-
    /// Closure-State zu schleifen).
    fn update_zoxide_list(
        list: &gtk::ListBox,
        results: &Rc<RefCell<Vec<yzg_zoxide::ZoxideEntry>>>,
        query_id: u64,
        active_id: &Rc<Cell<u64>>,
        query: &str,
        new: Result<Vec<yzg_zoxide::ZoxideEntry>, String>,
    ) {
        if query_id != active_id.get() {
            return;
        }
        // Alles entfernen (enthält die Leere-State-Zeile und alte Treffer).
        while let Some(first) = list.first_child() {
            list.remove(&first);
        }
        results.borrow_mut().clear();

        match new {
            Ok(entries) if !entries.is_empty() => {
                // Performance: 100 `adw::ActionRow`s kosten ~150–200 ms Bauzeit.
                // Plain `gtk::Label` in `gtk::ListBoxRow` ist ~10× schneller —
                // bei 100 Treffern unter 20 ms für die ganze Liste. Das macht
                // das Live-Typing spürbar snappier.
                const MAX_ROWS: usize = 100;
                let total = entries.len();
                results.borrow_mut().extend(entries.iter().cloned());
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
                        .label(format!(
                            "… {} more (kept typing to narrow)",
                            total - MAX_ROWS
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
                // Ersten Treffer markieren — Enter ohne Pfeil springt direkt.
                if let Some(first) = list.row_at_index(0) {
                    list.select_row(Some(&first));
                }
            }
            Ok(_) => {
                let hint = if query.is_empty() {
                    "No directories in zoxide database yet"
                } else {
                    "No matching directories"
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
                    .label(format!("zoxide failed: {message}"))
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
        self.set_status(format!(
            "Yanked {} item{}",
            paths.len(),
            if paths.len() == 1 { "" } else { "s" }
        ));
    }

    fn load_directory(&mut self, path: PathBuf) {
        if let Some(job) = self.listing_job.take() {
            job.cancel();
        }
        // FS-Watch (re)setzen: altes Monitor per RAII droppen lassen
        // (Drop stopt den Watcher), dann auf das neue cwd monitoren.
        // Bei Fern-Pfaden (smb://) oder Permissions failt das — wir
        // loggen per stdout, aber die App bleibt nutzbar (nur ohne
        // Auto-Reload), reload-Taste bleibt der Fallback.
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
                    let _ = batch_tx.send(WorkerMsg::DirectoryBatch {
                        path: path_inner.clone(),
                        entries,
                        done,
                    });
                })
                .map_err(|error| error.to_string());
                if let Err(message) = result {
                    let _ = tx.send(WorkerMsg::DirectoryFailed { path, message });
                }
                !token.is_cancelled()
            });
        self.listing_job = Some(job);
    }

    /// Lädt das Elternverzeichnis für die linke Miller-Spalte.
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
                        if !done {
                            return;
                        }
                        let _ = tx.send(WorkerMsg::ParentDirectory {
                            path: parent_inner.clone(),
                            generation,
                            result: Ok(entries),
                        });
                    }
                })
                .map_err(|error| error.to_string());
                if let Err(message) = result {
                    let _ = tx.send(WorkerMsg::ParentDirectory {
                        path: parent,
                        generation: 0,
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

    /// Markiert das aktuelle `cwd` in der Elternspalte und scrollt dorthin.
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
            // Dateien in der Elternspalte sind keine Navigationsziele.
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
        if let Some(job) = self.preview_job.take() {
            job.cancel();
        }
        self.preview_generation += 1;
        let generation = self.preview_generation;

        let Some(entry) = self.state.current().cloned() else {
            self.preview_title.set_text("No selection");
            self.preview_subtitle.set_text("");
            self.preview_buffer.set_text("");
            self.preview_picture.set_paintable(None::<&gdk::Paintable>);
            self.preview_stack.set_visible_child_name("text");
            return;
        };

        self.preview_title.set_text(&entry.name);
        self.preview_subtitle.set_text("Loading …");
        self.preview_buffer.set_text("");
        self.preview_picture.set_paintable(None::<&gdk::Paintable>);
        self.preview_stack.set_visible_child_name("text");

        let path = entry.path;
        let show_hidden = self.state.show_hidden;
        let tx = self.tx.clone();
        let request_path = path.clone();
        let job = self
            .scheduler
            .submit(Lane::Preview, Priority::Preview, move |token| {
                if token.is_cancelled() {
                    return false;
                }
                let preview = preview_path(&path, show_hidden, &PreviewLimits::default());
                let _ = tx.send(WorkerMsg::Preview {
                    path: request_path,
                    generation,
                    preview,
                });
                !token.is_cancelled()
            });
        self.preview_job = Some(job);
    }

    /// Hilfsmethode: Finalbatch-Integration. Setzt `state.entries` aus dem
    /// Gesamt-Listing neu (via `apply_event`) und aktualisiert das UI
    /// (refresh_list, sync_ui, preview, parent). Zwischenbatches gehen hier
    /// nicht herein — sie werden nur akkumuliert.
    fn apply_directory_batch(&mut self, path: PathBuf, entries: Vec<FsEntry>, done: bool) {
        debug_assert!(done, "intermediate batch reached apply_directory_batch");
        let converted = entries.into_iter().map(file_entry).collect::<Vec<_>>();
        let event = CoreEvent::DirectoryLoaded {
            path,
            entries: converted,
        };
        let in_place = self.pending_reload_in_place;
        self.pending_reload_in_place = false;
        let effects = apply_event(&mut self.state, event);
        if in_place {
            self.refresh_list_in_place();
        } else {
            self.refresh_list();
        }
        self.sync_ui();
        self.request_parent_list();
        self.request_preview();
        for effect in effects {
            self.handle_effect(effect);
        }
        self.set_status(format!("{} entries", self.state.entries.len()));
    }

    /// Batches, die während des Polls noch hängen geblieben sind, werden
    /// angehängt (kein Finale). Wird am Ende des 8-ms-Poll-Loops aufgerufen.
    fn flush_listing_batches(&mut self) {
        if !self.batch_dirty || self.batch_path.is_none() {
            return;
        }
        // Wir sammeln nur noch — state.entries wird erst beim Finalbatch
        // gesetzt. Hier nur eine Status-Vorschau, damit der Nutzer sieht,
        // dass es lädt.
        let collect = self.pending_batches.len();
        if collect > 0 {
            self.set_status(format!("… {} entries loaded", collect));
        }
    }

    fn on_worker_message(&mut self, message: WorkerMsg) {
        match message {
            WorkerMsg::DirectoryBatch {
                path,
                entries,
                done,
            } => {
                // Inkrementelles Zusammenführen: Zwischenbatches werden
                // *nur* akkumuliert. Erst der Finalbatch aktualisiert State
                // und Store — das macht den 50k-Fall O(n) statt O(n²).
                let path_changed = self.batch_path.as_ref() != Some(&path);
                if path_changed {
                    // Neuer Load: Akkumulator zurücksetzen.
                    self.batch_path = Some(path.clone());
                    self.pending_batches.clear();
                    self.batch_dirty = false;
                    if done {
                        // Nur ein einziger Batch: direkt finalisieren.
                        self.batch_path = None;
                        self.apply_directory_batch(path, entries, true);
                        return;
                    }
                    // Erster Zwischenbatch: anhäufen und Status-Update geben.
                    self.pending_batches.extend(entries);
                    self.batch_dirty = true;
                    self.set_status(format!(
                        "Loading {} …",
                        self.batch_path.as_ref().unwrap().display()
                    ));
                    return;
                }

                // Gleicher Lauf.
                if done {
                    // Der finale Batch kommt als *vollständig sortierte*
                    // Gesamtliste zurück — der Akkumulator ist damit überflüssig.
                    self.pending_batches.clear();
                    self.batch_path = None;
                    self.batch_dirty = false;
                    self.apply_directory_batch(path, entries, true);
                } else {
                    self.pending_batches.extend(entries);
                    self.batch_dirty = true;
                }
            }
            WorkerMsg::DirectoryFailed { path, message } => {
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
            WorkerMsg::WatchEvent { path } => {
                // Event hat sich ueber den Monitor-Callback eingefunden.
                // Debounce: Generation erhöhen, und per timeout nach 150ms
                // reload wenn Generation bis dahin stabil (kein neuer
                // Event) geblieben ist. Dies fuehrt auch dann zum reload,
                // wenn path != state.cwd ist (tab-swap) — der Reload
                // entscheidet dann nach cwdConsistency selbst.
                if path != self.state.cwd {
                    return; // stale: Watch auf altem cwd
                }
                self.watch_generation = self.watch_generation.wrapping_add(1);
                let gen_now = self.watch_generation;
                let myself = self.myself_weak();
                let cwd_clone = self.state.cwd.clone();
                glib::timeout_add_local_once(
                    Duration::from_millis(150),
                    move || {
                        let Some(ctl_lock) = myself.upgrade() else {
                            return;
                        };
                        let Ok(mut ctl) = ctl_lock.try_borrow_mut() else {
                            return;
                        };
                        if ctl.watch_generation == gen_now
                            && ctl.state.cwd == cwd_clone
                        {
                            // In-Place Reload: kein Page-Flip, damit der
                            // ScrolledWindow-Viewport (Scroll-Offset) und
                            // die Cursor-Position stabil bleiben.
                            ctl.pending_reload_in_place = true;
                            ctl.load_directory(cwd_clone);
                        }
                    },
                );
            }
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
                self.render_tasks();
            }
            WorkerMsg::FileInfo { paths, rows } => {
                // Race-Guard: der Dialog kann inzwischen geschlossen oder
                // durch einen neuen ersetzt worden sein (Pfad-Guard).
                let Some(active) = self.active_fileinfo.clone() else {
                    return;
                };
                if active.paths != paths {
                    return;
                }
                // Platzhalter („…") und evtl. alte Kinder entfernen.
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
                                // Lange Werte (v. a. Path) sind per Mouse
                                // kopierbar und brechen statt zu laufen.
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
                            .label(format!(
                                "Info konnte nicht geladen werden: {message}"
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

    /// Baut das Task-Overlay neu aus der Registry. Läuft bei jeder
    /// Task-Status-Änderung (Start, Progress, Finish, Cancel).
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

    fn show_preview(&mut self, preview: Preview) {
        self.preview_title.set_text(&preview.title);
        let mut subtitle = preview.subtitle.clone();
        if preview.truncated {
            subtitle.push_str(" · output truncated");
        }
        self.preview_subtitle.set_text(&subtitle);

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
            self.preview_stack.set_visible_child_name("text");
        }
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

    /// In-Place-Reload ohne Page-Flip: wird vom FS-Watch benutzt. Damit
    /// bleibt ScrolledWindow-Viewport + alphabetic-placement konsistent;
    /// der visuelle Uebergang ist ein sofortiger Swap (kein Crossfade).
    fn refresh_list_in_place(&mut self) {
        // Viewport-Offset VOR dem Rebuild merken: `store.remove_all()`
        // kollabiert die Listenhoehze auf 0, der ScrolledWindow-Adjustment
        // wird darauf geclamped auf 0 — ohne Wiederherstellung bleibt
        // die Ansicht nach einem FS-Watch-Reload oben.
        let page = &self.list_pages[self.active_page];
        let vadj = page.scroll.vadjustment();
        let offset = vadj.value();
        self.refresh_list_inner(true);
        // Wiederherstellung asynchron: die Zeilen-Heights (und damit
        // `upper`) sind erst nach dem naechsten Layout-Zyklus gemessen.
        // Wir pollen per 16ms-Timeout, bis der Inhalt wieder hoehe genug
        // ist (oder ~200ms verstrichen), dann set_value(offset).
        // Ohne Polling wuerde set_value() sofort auf 0 geclamped.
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

        // Bei aktivem Filter (`state.filter_query`) liefern wir nur die
        // sichtbaren Einträge — die sichtbare Liste im UI spiegelt dann
        // genau `state.visible_indices` wider.
        self.updating.set(true);
        {
            let page = if in_place {
                &self.list_pages[self.active_page]
            } else {
                &self.list_pages[next]
            };
            page.store.remove_all();
            if !self.state.visible_is_empty() {
                // Beim Neuaufbau den `selected`-Flag aus AppState::selected
                // in die Entry-Klone projizieren — nur so sieht der Row-
                // Binder den Zustand, ohne mit dem BTreeSet umzugehen.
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
            // Original-Verhalten: Page-Flip mit Crossfade beim Nav-Switch.
            self.active_page = next;
            self.list_stack
                .set_visible_child_name(LIST_PAGE_NAMES[next]);
            if had_focus {
                self.list_pages[next].view.grab_focus();
            }
        } else if had_focus {
            // In-place: aktive Seite wurde saptic-ed, Fokus bleibt aber.
            self.list_pages[self.active_page].view.grab_focus();
        }
        self.sync_selection();
    }

    /// Aktualisiert genau EINE Zeile im Store, wenn sich ihr
    /// `selected`-Flag geaendert hat (ToggleSelection per Space). Ersetzt
    /// das full-refresh, das den Viewport-Scroll-State zerstoeren wuerde.
    ///
    /// `idx` ist der Index in `state.entries` — bei aktivem Filter mappen
    /// wir ueber `visible_indices` auf die Position im Store. Ist der
    /// Index nicht sichtbar (weil ausgefiltert), ist nichts zu tun.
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
        let mut entry: yzg_core::FileEntry = bo.borrow::<yzg_core::FileEntry>().clone();
        let should_selected = self.state.selected.contains(&idx);
        if entry.selected == should_selected {
            return; // nichts zu tun
        }
        entry.selected = should_selected;
        // Replace: splice an derselben Position loescht+fuegt ein; GTK
        // rendert nur diese Row neu, Viewport/Scroll bleiben stabil.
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
        self.path_label
            .set_text(&self.state.cwd.display().to_string());
        // Statuszeile: Modus ([VISUAL] / [SELECTED n]) + Kern-Status.
        // Yazi-Parität: „N selected“ wird prominent vorangestellt, damit
        // der Nutzer die aktive Multi-Selection immer im Blick hat.
        let n_sel = self.state.selected.len();
        let status_text = if let Some(anchor) = self.state.visual_anchor {
            let (lo, hi) = if anchor <= self.state.cursor {
                (anchor, self.state.cursor)
            } else {
                (self.state.cursor, anchor)
            };
            let suffix = if n_sel > 0 {
                format!(" [SELECTED {n_sel}]")
            } else {
                String::new()
            };
            format!(
                "[VISUAL {}..{}]{suffix} {}",
                lo + 1,
                hi + 1,
                self.state.status.text()
            )
        } else if n_sel > 0 {
            format!("[SELECTED {n_sel}] {}", self.state.status.text())
        } else {
            self.state.status.text().to_string()
        };
        self.status_label.set_text(&status_text);
        if self.state.status.is_error() {
            self.status_label.add_css_class("error");
        } else {
            self.status_label.remove_css_class("error");
        }
        // Visual Mode: Akzentfarbe für die Statusleiste.
        if self.state.visual_active() {
            self.status_label.add_css_class("accent");
        } else {
            self.status_label.remove_css_class("accent");
        }
        self.back_button.set_sensitive(self.state.can_go_back());
        self.forward_button
            .set_sensitive(self.state.can_go_forward());
        self.window
            .set_title(Some(&format!("{} — Yazi GTK", self.state.cwd.display())));

        // Tab-Leiste neu aufbauen: pro Tab eine Pille mit Titel und
        // Close-X, am Ende ein „+"-Button für Neu. Veränderungen an den
        // Tabs passieren ausschließlich über Reducer-Actions.
        while let Some(first) = self.tab_bar.first_child() {
            self.tab_bar.remove(&first);
        }
        if self.state.tabs.len() > 1 {
            let active = self.state.active_tab;
            let n_tabs = self.state.tabs.len();
            for (i, tab) in self.state.tabs.iter().enumerate() {
                // Titel: benutzerdefinierter Name falls gesetzt (t r),
                // sonst cwd-Basename — Logik in `TabState::title()`.
                let name = tab.title();
                // Pille: ein Box-Container mit Titel-Label und Close-X
                // rechts. Der Titel-Button switchted, das X schliesst.
                let pill = gtk::Box::new(gtk::Orientation::Horizontal, 2);
                let title_button = gtk::Button::builder()
                    .label(format!("{} {}", i + 1, name))
                    .build();
                title_button.add_css_class("yzg-tab");
                if i == active {
                    title_button.add_css_class("yzg-tab-active");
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

                // Close-X nur zeigen, wenn mehr als 1 Tab: verhindert
                // Quit-Überraschung (yazi-Regel: letzter Tab = Quit).
                if n_tabs > 1 {
                    let close_button = gtk::Button::builder().label("×").build();
                    close_button.add_css_class("yzg-tab-close");
                    close_button.set_tooltip_text(Some("Close tab (C-c)"));
                    let myself_for_close = self.myself_weak();
                    close_button.connect_clicked(move |_| {
                        if let Some(lock) = myself_for_close.upgrade()
                            && let Ok(mut this) = lock.try_borrow_mut()
                        {
                            // Tab_Idx ist bekannt; wir dispatchen direkt
                            // TabSwitch + TabClose, damit der Kern den
                            // richtigen Index erwischt, auch wenn der
                            // angeklickte Tab nicht der aktive ist.
                            this.dispatch_noteless(Action::TabSwitch(i));
                            this.dispatch_noteless(Action::TabClose);
                        }
                    });
                    pill.append(&close_button);
                }
                self.tab_bar.append(&pill);
            }

            // „+-Button am Ende für Neu-Tab (yazi `t t`).
            let new_button = gtk::Button::builder().label("+").build();
            new_button.add_css_class("yzg-tab-new");
            new_button.set_tooltip_text(Some("New tab (t t)"));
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
        self.state.status = yzg_core::Status::Info(status.into());
        self.status_label.set_text(self.state.status.text());
    }

    /// Zeigt eine nicht-störende Toast-Meldung: Erfolge 3 s, Fehler 6 s mit
    /// hoher Priorität (überschreibt laufende Toasts) und ⚠-Präfix.
    /// Kein Markup: Pfade in Fehlermeldungen könnten sonst `%`-Zeichen
    /// enthalten und die Anzeige verfälschen.
    fn show_toast(&mut self, text: &str, error: bool) {
        // Fehler zusätzlich dauerhaft in der Statuszeile (rot) zeigen; der
        // Toast selbst ist flüchtig.
        if error {
            self.state.status = yzg_core::Status::Error(text.to_string());
            self.status_label.set_text(text);
            self.status_label.add_css_class("error");
        }
        let title = if error {
            format!("⚠ {text}")
        } else {
            text.to_string()
        };
        let toast = adw::Toast::builder()
            .title(title)
            .timeout(if error { 6 } else { 3 })
            .priority(if error {
                adw::ToastPriority::High
            } else {
                adw::ToastPriority::Normal
            })
            .build();
        self.toast_overlay.add_toast(toast);
    }

    /// Führt ein externes Kommando (yazi-`spawn`) detached via `sh -c`
    /// aus. Die `sh`-Umwelt bekommt:
    /// - `PWD`/`CWD` = aktives cwd (zusaetzlich als Arbeitsverzeichnis)
    /// - `SELECTED` = markierte Pfade, shell-quoted (leer wenn keine)
    /// - `CURRENT` = Cursor-Pfad, shell-quoted (leer wenn Verzeichnis)
    ///
    /// `Command::spawn` laesst die `sh` ohne Warten zurueck; sie wird
    /// beim yzg-Exit nicht mitgewartet. Stdout/Err/In landen in
    /// `/dev/null`, damit z. B. `kitty`-Spawns keine Pipe-Blocks
    /// erzeugen.
    fn run_shell_command(
        &mut self,
        command: &str,
        cwd: &Path,
        selected: &[PathBuf],
        current: Option<&Path>,
    ) {
        let selected_quoted: Vec<String> =
            selected.iter().map(|p| shell_quote(p.to_string_lossy().as_ref())).collect();
        let current_quoted = current.map(|p| shell_quote(p.to_string_lossy().as_ref()));
        let child = std::process::Command::new("sh")
            .arg("-c")
            .arg(command)
            .current_dir(cwd)
            .env("CWD", cwd.as_os_str())
            .env("SELECTED", selected_quoted.join(" "))
            .env("CURRENT", current_quoted.unwrap_or_default())
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        match child {
            Ok(_) => {}
            Err(error) => {
                let message = format!("spawn fehlgeschlagen: {error}");
                self.show_toast(&message, true);
            }
        }
    }
}

/// POSIX-einzel-quote: wickelt `value` in `'...'` und escapt eingebettete
/// `'` als `'\''` — die einzige Shell-sichere Variante, die keine
/// Interpretation durch `sh -c` anstoesst. Yazi macht es identisch
/// (s. `quote` in yazi-core/src/fm/tasks/).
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

/// Qdata-Key auf dem [`gtk::ListView`] — speichert den Page-Index als
/// &'static str-Tag ("0"/"1") fuer die Click-Gesture-Traversal.
const PAGE_TAG_KEY: &str = "yzg-page-idx";
const PAGE_TAG_LEFT: &str = "0";
const PAGE_TAG_RIGHT: &str = "1";

/// Qdata-Key auf dem Row-Widget (`gtk::Box` aus `factory.connect_setup`)
/// — speichert `item.position()` (u32), gesetzt in `connect_bind`. Der
/// Click-Handler liest den Wert ohne Introspection (siehe Crash-History
/// 18f4f96/0216006 mit GtkListItemWidget).
const ROW_POS_KEY: &str = "yzg-position";

/// Qdata-Key auf dem Row-Widget fuer die Weak-RefCell<Controller>-Huge.
/// Connect_setup laeuft bevor der Controller existiert; wir setzen den
/// Weak nach Controller-Init via install_row_click_gesture_in_factory.
const ROW_CLICK_CONTROLLER_KEY: &str = "yzg-row-week-ctl";

/// Installiert den Controller-Weak auf alle via der Factory gebauten
/// Row-Widgets bei Bind-Time. Wird NACH Controller-Init einmal callsen;
/// setzt Weak auf existierende (bind,) AND kuenftige (setup_2) Rows.
fn install_row_click_gesture_in_factory(
    factory: &gtk::SignalListItemFactory,
    weak: Weak<RefCell<Controller>>,
) {
    // --- Fuer existierende Rows: connect_bind wird direkt beim
    // bind-time-Update geruht; wir haengen uns an via qdata-Property als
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
    // --- Fuer Rows die nach diesem Call gebaut werden: setup_2.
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

/// Welche [`ListPage`] dieses Row-Widget hostet — "0" oder "1" als
/// Tag-String (stabil). Wird in `build_list_page` an das `GtkListView`
/// gesetzt und von der Factory-Click-Gesture via Ancestor-Traversal
/// gelesen, um zwischen aktiver und Hintergrund-Page zu unterscheiden.
fn build_list_page(factory: &gtk::SignalListItemFactory, tag: &'static str) -> ListPage {
    let store = gio::ListStore::new::<glib::BoxedAnyObject>();
    let selection = gtk::SingleSelection::new(Some(store.clone()));
    selection.set_autoselect(true);
    selection.set_can_unselect(false);
    selection.set_selected(gtk::INVALID_LIST_POSITION);

    let view = gtk::ListView::new(Some(selection.clone()), Some(factory.clone()));
    view.add_css_class("navigation-sidebar");
    // Tag-String am ListView verankern; Factory-Gesture liest spaeter.
    // &'static str auf qdata: VALUE_PTR mit statischem String hat keine
    // Allokation, nur Pointer-Kopie beim save/load.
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

fn open_with_default(path: &std::path::Path) -> Result<(), String> {    let file = gio::File::for_path(path);
    gio::AppInfo::launch_default_for_uri(&file.uri(), None::<&gio::AppLaunchContext>)
        .map_err(|error| error.to_string())
}

/// Verschiebt den Pfad in den Papierkorb (Gio/GVFS-Trash). Fällt auf
/// unwiderrufliches Entfernen zurück, wenn der Trash nicht verfügbar ist
/// (z. B. Wechseldatenträger unter Linux ohne Trash-Unterstützung).
fn trash_entry(path: &std::path::Path) -> Result<(), String> {
    let file = gio::File::for_path(path);
    if file.trash(None::<&gio::Cancellable>).is_ok() {
        return Ok(());
    }
    remove_entry(path).map_err(|error| format!("trash unavailable, {error}"))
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

fn icon_for(entry: &FileEntry) -> &'static str {
    if entry.is_dir() {
        "folder-symbolic"
    } else if entry.kind == yzg_core::EntryKind::Symlink {
        "emblem-symbolic-link-symbolic"
    } else {
        "text-x-generic-symbolic"
    }
}

fn file_entry(entry: FsEntry) -> FileEntry {
    FileEntry {
        name: entry.name,
        path: entry.path,
        kind: match entry.kind {
            yzg_fs::EntryKind::Directory => yzg_core::EntryKind::Directory,
            yzg_fs::EntryKind::File => yzg_core::EntryKind::File,
            yzg_fs::EntryKind::Symlink => yzg_core::EntryKind::Symlink,
            yzg_fs::EntryKind::Other => yzg_core::EntryKind::Other,
        },
        size: entry.size,
        modified: entry.modified,
        selected: false,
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
    out.push_str("\n\n… preview truncated for display (see worker limits)\n");
    out
}

/// FS-Monitor fuer Auto-Reload: watcht genau ein Verzeichnis (nicht
/// rekursiv). Bei Create/Delete/Move/Attribute-Change feuern wir ein
/// `WorkerMsg::WatchEvent` durch den Controller-Channel; das Debounce
/// laeuft in `Controller::on_worker_message`.
///
/// Fehler beim Monitoren (Netzwerk-Shares, fehlende Rechte) werden
/// im Callback gelogst — App bleibt benutzbar, Auto-Reload fehlt
/// einfach; der Reload-Button funktioniert weiter.
fn monitor_directory(path: &PathBuf, tx: Sender<WorkerMsg>) -> Option<gio::FileMonitor> {
    let file = gio::File::for_path(path);
    let monitor = file
        .monitor_directory(gio::FileMonitorFlags::empty(), None::<&gio::Cancellable>)
        .ok()?;
    let path_captured = path.clone();
    let tx_captured = tx.clone();
    monitor.connect_changed(move |_monitor, _changed_file, _other, event| {
        if !matches!(
            event,
            gio::FileMonitorEvent::Created
                | gio::FileMonitorEvent::Deleted
                | gio::FileMonitorEvent::Moved
                | gio::FileMonitorEvent::Renamed
        ) {
            return;
        }
        // Pfad-Extraktion: changed_file zeigt auf die veraenderte Datei;
        // wir melden das gemonitorverte Verzeichnis (path_captured), weil
        // WatchEvent spaeter einen kompletten Reload ausloest — die
        // Einzeldatei ist dafuer irrelevant.
        let _ = tx_captured.send(WorkerMsg::WatchEvent {
            path: path_captured.clone(),
        });
    });
    Some(monitor)
}
