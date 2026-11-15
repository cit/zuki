//! Benutzerabsichten und Effekte, die der Reducer erzeugt.

use std::path::{Path, PathBuf};

use crate::state::{SortBy, SortOrder};
use yzg_config::Binding;

/// Eine Benutzerabsicht. Wird von der Keymap oder der UI erzeugt und vom
/// Reducer in [`crate::state::AppState`]-Änderungen und [`Effect`]s übersetzt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    MovePrev,
    MoveNext,
    MoveTop,
    MoveBottom,
    PageUp,
    PageDown,
    Enter,
    Leave,
    Back,
    Forward,
    ToggleHidden,
    Reload,
    Jump(PathBuf),
    Open,
    /// „Öffnen mit …“-Menü (`O`/`Shift+Enter` in yazi): Die UI fragt
    /// registrierte Apps für den MIME-Typ des Cursor-Eintrags ab und
    /// zeigt eine Auswahl. Der Reducer setzt nur einen Status.
    OpenInteractive,
    Yank,
    Cut,
    /// Paste; `force = true` bedeutet Überschreiben (Yazis `P`).
    Paste {
        force: bool,
    },
    Rename(String),
    Create {
        path: PathBuf,
        is_dir: bool,
    },
    /// Löschen anfordern: die UI zeigt einen Bestätigungsdialog und
    /// dispatchet anschließend `Action::Remove`.
    RemoveRequest {
        permanently: bool,
    },
    /// Löschen (bestätigt): `permanently = false` → Papierkorb (Trash),
    /// `true` → unwiderrufliches Entfernen.
    Remove {
        paths: Vec<PathBuf>,
        permanently: bool,
    },
    SetSort(SortBy, SortOrder),
    VisualToggle,
    ExitVisual,
    /// Space: Cursor-Eintrag togglen (persistent). Yazis
    /// `[ "toggle", "arrow 1" ]` ist eine zweitaktige Kette — das `arrow 1`
    ///-Binding mappen wir separat; `<Space>` emittiert ToggleSelection und
    /// MoveNext in dieser Reihenfolge.
    ToggleSelection,
    /// C-a: alle visible (nicht alle entries!) selektieren.
    SelectAll,
    /// C-r: Selektion über dem aktuell sichtbaren Bereich invertieren.
    InvertSelection,
    /// Von der UI getriggert, wenn der Visual-Mode verlassen wird:
    /// Visual-Bereich als persistente Selektion sichern.
    CommitVisual,
    /// Selektion komplett löschen (z. B. yazi-Befehl oder Esc-Fall).
    ClearSelection,
    /// `z`: fzf-artige Datei/Ordner-Suche im cwd-Subtree öffnen.
    /// Imitiert Yazis `plugin fzf`-Aufruf; die UI baut den Dialog selbst.
    JumpQuery,
    /// `Z`: zoxide-Jump-Prompt öffnen (UI-Fall — der Reducer setzt nur
    /// einen Status; Live-Query liefert die UI über Subprozess).
    ZoxideQuery,
    /// Sprungziel gewählt: cd zu diesem Pfad.
    ZoxideJump(PathBuf),
    /// fzf-Dialog: User hat einen Treffer gewählt. Bei Verzeichnis: cd;
    /// bei Datei: öffnen (Default-App) und im Listing den Pfad markieren.
    JumpTo {
        path: PathBuf,
        is_dir: bool,
    },
    /// Neuen Tab anlegen (yazi-`t t`). cwd kommt vom aktuellen aktiven Tab
    /// (Yazi-Default: „create a new tab in CWD").
    TabNew,
    /// Tab schliessen. Wenn nur ein Tab uebrig waere, entspricht das
    /// „Quit" (yazi-Paritaet: close aktiven Tab, sonst nichts).
    TabClose,
    /// Direkt-Switch auf Index (0-basiert; yazi `1`..`9`).
    TabSwitch(usize),
    /// Wrap-around relativ: `+1` = next, `-1` = prev. Boundaries clammen
    /// nicht — wir drehen durch (yazi `[`/`]`).
    TabSwitchRelative(i32),
    /// Tabs vertauschen (yazi `{`/`}`).
    TabSwap(i32),
    /// Interaktiver Rename: UI öffnet einen Prompt mit dem aktuellen Titel,
    /// Enter schickt `TabRenameCommit`. Entspricht yazi `tab_rename
    /// --interactive` (`t r`).
    TabRenamePrompt,
    /// Rename bestätigt. Leerer String = Custom-Name löschen, zurück zum
    /// automatischen cwd-Titel (Yazi-Verhalten bei leerem Input).
    TabRenameCommit(String),
    /// Shell-Suche: UI oeffnet einen modalen Dialog mit Live-Ergebnissen.
    /// `by_content = false` → fd (Dateinamen), `true` → rg (Inhalt).
    SearchPrompt {
        by_content: bool,
    },
    /// User hat einen Such-Treffer gewaehlt: Verhalten haengt vom Typ ab.
    /// - Dir: cd hinein.
    /// - File (via fd): parent-cd + select (yazi-Paritaet, kein Auto-Open).
    /// - File (via rg): parent-cd + select; die Treffer-Zeile geht via
    ///   Status sichtbar in den Kernstatus („texti.txt:24").
    SearchSelect {
        path: PathBuf,
        is_dir: bool,
    },
    /// Task-Manager anzeigen (yazi `w` im mgr, `show --tasks`).
    TasksShow,
    /// Markierten Task abbrechen (yazi `x` im tasks-Kontext). Der Index ist
    /// die Position im sichtbaren Task-Overlay (0-basiert).
    TaskCancel(usize),
    /// Live-Find: springt zum ersten Eintrag ab Cursor, der den Query
    /// enthält (smart-case). `previous` = Rückwärtssuche (`?`), sonst `/`.
    Find {
        query: String,
        previous: bool,
    },
    /// Nächster/voriger Treffer der letzten Find-Query (`n`/`N` in yazi).
    FindArrow {
        previous: bool,
    },
    /// Filter-Anfrage: die UI öffnet den Inline-Filterprompt, Tippen
    /// dispatchet `Action::Filter` mit dem aktuellen Text.
    FilterRequest,
    /// Live-Filterung: `Some(query)` filtert, `None` oder leeres Query
    /// zeigt alle Einträge wieder an.
    Filter {
        query: Option<String>,
    },
    /// Externes Kommando aus der Keymap ausführen (yazi `spawn`).
    /// `command` ist der verbliebene Teil der `run`-Zeile (ohne `spawn`),
    /// z. B. `kitty --start-directory "$PWD"`. Die UI führt es via
    /// `sh -c` im aktiven cwd aus, mit den Umgebungsvariablen
    /// `PWD` (aktuelles cwd), `SELECTED` (markierte Pfade,
    /// shell-quoted, leer wenn keine) und `CURRENT` (Cursor-Pfad,
    /// shell-quoted, leer wenn keine Datei). Nicht blockierend: das
    /// Kind wird detached.
    Shell {
        command: String,
    },
    /// Interaktives Shell-Prompt (yazi `;`/`shell --interactive`): die
    /// UI öffnet den Inline-Prompt (`>`), der eingegebene Text wird
    /// beim Enter als `Action::Shell` mit `command = eingegebener Text`
    /// ausgeführt.
    ShellPrompt,
    /// `ca`: Archiv-Namen-Prompt öffnen (vorbefüllt: Cursor-Name ohne
    /// Extension). Enter committet den Namen als `Action::Compress`.
    /// (Aktuelles yazi hat kein Compress-Binding; `ca` ist yzg's
    /// Chord in der freien `c`-Familie.)
    CompressPrompt,
    /// Auswahl (Marks/Visual/Cursor — `focused_paths`) in EINEM Archiv
    /// im cwd komprimieren. `archive` ist ein Name relativ zum cwd oder
    /// ein absoluter Pfad; das Format kommt aus der Extension
    /// (`.zip`, `.7z`, `.tar.xz`, …), ohne Extension wird `.zip`
    /// angehängt.
    Compress {
        archive: PathBuf,
    },
    /// `cx` bzw. Enter auf einem Archiv (yazi-Parität: die Open-Table
    /// macht aus Enter auf Archiv ein Extract): den Eintrag unter dem
    /// Cursor in seinem Elternverzeichnis (== cwd) entpacken.
    Extract,
    /// `i`: Datei-Infos-Dialog für den Eintrag unter dem Cursor öffnen
    /// (Modus, Owner/Gruppe, Zeitstempel, Inode, Symlink-Ziel, …).
    /// Die UI sammelt die Fakten asynchron (FileOps-Lane) und zeigt sie
    /// in einem modalen Dialog.
    FileInfo,
    Quit,
}

/// Seiteneffekt, den die UI ausführen muss (Worker-Job, Fenster schließen).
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
    /// Dateioperationen: Quellen → Zielverzeichnis. `cut=true` = Verschieben,
    /// `force=true` = Ziel bei Konflikt überschreiben.
    Paste {
        sources: Vec<PathBuf>,
        dst: PathBuf,
        cut: bool,
        force: bool,
    },
    /// `from` wird zu `to` umbenannt (Ziel ist absoluter Pfad).
    Rename {
        from: PathBuf,
        to: PathBuf,
    },
    /// Datei oder Verzeichnis anlegen (ist_dir entscheidet).
    Create {
        path: PathBuf,
        is_dir: bool,
    },
    /// Dateien/Verzeichnisse löschen (bestätigt). `permanently = false`
    /// bedeutet Papierkorb, `true` unwiderrufliches Entfernen.
    Remove {
        paths: Vec<PathBuf>,
        permanently: bool,
    },
    /// Die sichtbare Liste hat sich geändert (z. B. Filter gelöscht per
    /// Esc im Normalmodus). Die UI soll die Liste neu befüllen, ohne
    /// etwas anderes anzufassen.
    RefreshList,
    /// „Öffnen mit …“-Dialog für diesen Pfad: UI listet Apps und öffnet
    /// nach Auswahl. (Nicht aus dem Worker — braucht `gio::AppInfo`.)
    OpenInteractive {
        path: PathBuf,
    },
    /// `zoxide add <path>`: wird nach jeder Verzeichnis-Navigation in einer
    /// Background-Task abgesetzt, damit zoxide die neue CWD lernt.
    ZoxideTrack {
        path: PathBuf,
    },
    /// Aufforderung an die UI, den zoxide-Prompt mit Live-Query zu präsentieren.
    /// Kommt aus `Action::ZoxideQuery`; der eigentliche Query läuft in der UI,
    /// die zoxide-process-Calls macht.
    ZoxidePrompt,
    /// Aufforderung an die UI, den fzf-artigen Jump-Dialog zu präsentieren.
    /// Der Walk läuft via `yzg_jump::JumpWalker` im Hintergrund; das UI
    /// filtert clientseitig über den bisher gesammelten Buffer.
    JumpPrompt,
    /// Aufforderung an die UI, den Tab-Rename-Inline-Prompt mit dem
    /// aktuellen Titel des aktiven Tabs vorbefüllt zu öffnen. Enter
    /// dispatched `Action::TabRenameCommit`.
    TabRenamePrompt,
    /// Aufforderung an die UI, das Task-Manager-Overlay zu öffnen
    /// (Liste laufender Datei-Ops, j/k + x wie yazi `w`).
    TasksOverlay,
    /// Aufforderung an die UI, den Shell-Such-Dialog zu öffnen
    /// (Query-Entry + Live-Liste, via fd oder rg).
    SearchOverlay {
        by_content: bool,
    },
    /// Externes Kommando ausführen (yazi `spawn`-Binding). Die UI führt
    /// `sh -c command` detached im `cwd` aus und setzt die
    /// Umgebungsvariablen PWD (cwd), SELECTED (markierte Pfade,
    /// Shell-quoted) und CURRENT (Cursor-Pfad, Shell-quoted; leer wenn
    /// keine Datei). Fehler (sh nicht erreichbar, Command nicht
    /// gefunden) landen in einem Toast.
    Shell {
        command: String,
        cwd: PathBuf,
        selected: Vec<PathBuf>,
        current: Option<PathBuf>,
    },
    /// Aufforderung an die UI, das interaktive Shell-Prompt (`>`-Inline-
    /// Prompt) zu öffnen. Enter übernimmt den eingegebenen Text als
    /// `Action::Shell` (yazi `;` / `shell --interactive`).
    ShellPrompt,
    /// Aufforderung an die UI, das Archiv-Namen-Prompt (`?`-Inline-Prompt
    /// bzw. Kompress-Prefix) vorbefüllt mit dem Cursor-Namen ohne
    /// Extension zu öffnen. Enter dispatcht `Action::Compress`.
    CompressPrompt {
        default_name: String,
    },
    /// Auswahl in EINEM Archiv im `dst` (== cwd) komprimieren. `archive`
    /// ist das Ziel-Archiv als `PathBuf` (absolut oder relativ zu `dst`);
    /// das Format leitet die UI aus der Extension ab.
    Compress {
        sources: Vec<PathBuf>,
        dst: PathBuf,
        archive: PathBuf,
    },
    /// `src` (ein Archiv im cwd) in sein Elternverzeichnis (== cwd)
    /// entpacken. Die UI legt — wie yazi — erst einen Temp-Ordner an und
    /// „tidyt" das Ergebnis (einzelner Eintrag → rename, mehrere →
    /// Ordner `<trim_ext(name)>/`).
    Extract {
        src: PathBuf,
        dst: PathBuf,
    },
    /// Datei-Infos anzeigen (`i`). `paths` = `focused_paths`
    /// (Marks > Visual > Cursor), mindestens ein Eintrag. Einzel-Pfad
    /// zeigt die Details (`yzg_fs::fileinfo::query`), mehrere zeigen die
    /// gemeinsamen Infos (Anzahl, Art, Gesamtgröße — yazi-Parität,
    /// `yzg_fs::fileinfo::common_rows`). Die UI sammelt die Fakten
    /// asynchron (FileOps-Lane) und zeigt sie in einem modalen
    /// `adw::Dialog`.
    FileInfo {
        paths: Vec<PathBuf>,
    },
    Quit,
}

/// Übersetzt die Aktionen einer Yazi-Bindung in Kern-Actions.
///
/// Unbekannte Aktionen (Plugins, Shell, Suche) werden für die erste
/// vertikale Scheibe ignoriert. `cwd` und `home` dienen der Expansion von
/// relativen `cd`-Argumenten und `~`.
pub fn actions_from_binding(binding: &Binding, cwd: &Path, home: Option<&Path>) -> Vec<Action> {
    let mut out = Vec::new();
    for action in &binding.actions {
        if action.name == "noop" {
            continue;
        }
        // `spawn` wird separat gehandhabt: er braucht den ROHEN Run-String
        // (Quotes, `$VARS`), nicht die tokenisierte Arg-Liste.
        if action.name == "spawn" {
            if let Some(shell) = action.raw.trim().strip_prefix("spawn") {
                let command = shell.trim();
                if !command.is_empty() {
                    out.push(Action::Shell {
                        command: command.to_string(),
                    });
                }
            }
            continue;
        }
        // `shell` wie `spawn`: braucht den ROHEN String (Quotes, $VARS).
        // `shell --interactive` (yazi `;`) öffnet den Prompt;
        // `shell --orphan/--confirm <cmd>` führt <cmd> detached aus
        // (Flags werden gefiltert, der Rest ist das Kommando).
        if action.name == "shell" {
            let rest = action.raw.trim().strip_prefix("shell").unwrap_or("").trim();
            let command = rest
                .split_whitespace()
                .filter(|t| {
                    !matches!(
                        *t,
                        "--orphan" | "--confirm" | "--block" | "--no-args" | "--interactive"
                    )
                })
                .collect::<Vec<_>>()
                .join(" ");
            if command.is_empty() {
                out.push(Action::ShellPrompt);
            } else {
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
            // Yazi-Parität: `arrow N` = N Schritte (N>0 runter, N<0 rauf).
            // Wird in `<Space>` (`["toggle", "arrow 1"]`) benutzt.
            Some("top") => Some(Action::MoveTop),
            Some("bot") => Some(Action::MoveBottom),
            Some("-50%") | Some("-100%") => Some(Action::PageUp),
            Some("50%") | Some("100%") => Some(Action::PageDown),
            Some(arg) => match arg.parse::<isize>() {
                Ok(n) if n > 0 => Some(Action::MoveNext), // grob
                Ok(n) if n < 0 => Some(Action::MovePrev), // grob
                _ => None,
            },
            None => None,
        },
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
            // `yank --cut` = Yazis x-Binding.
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
        // Selektion: `<Space>` togglet, `<C-a>` alles, `<C-r>` invertiert.
        // `toggle_all --state=on` wird wie `toggle_all` ohne Args gehandhabt
        // (wir selektieren ohnehin über dem Sichtbaren).
        "toggle" => Some(Action::ToggleSelection),
        // Tab-Verwaltung (yazi `t t` / `1..9` / `[`/`]` / `{`/`}` /
        // `<C-c>` im mgr-Kontext).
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
            // Yazi: `tab_rename <name>` setzt direkt, `--interactive`
            // oeffnet den Prompt. Wir unterstuetzen beides.
            if args.iter().any(|a| a == "--interactive") {
                Some(Action::TabRenamePrompt)
            } else {
                args.first()
                    .map(|name| Action::TabRenameCommit((*name).to_string()))
            }
        }
        // Yazi `<C-c>` im mgr: „Close the current tab, or quit if it's last".
        // Im tasks-Kontext wird `close` vom Overlay abgefangen, bevor eine
        // Action entsteht — dieser Arm ist der mgr-Fall.
        "close" => Some(Action::TabClose),
        // Task-Manager-Anzeige: `w` trägt in yazi `tasks:show`
        // (neuere Syntax), ältere Configs nutzen `show --tasks`.
        // Wir akzeptieren beide.
        "show" if args.iter().any(|a| a == "--tasks") => Some(Action::TasksShow),
        "tab_tasks" => Some(Action::TasksShow),
        "tasks:show" => Some(Action::TasksShow),
        "tasks_show" => Some(Action::TasksShow),
        // Yazi s/S: search --via=fd (Dateiname) bzw. --via=rg (Inhalt).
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
        // `z` in yazi-default: führt `plugin zoxide` aus. Wir haben zoxide
        // hart eingebaut — das Mapping geht direkt auf unsere Action.
        "zoxide" => Some(Action::ZoxideQuery),
        "toggle_all" => {
            // Argumentformen: `--state=on` = alles wählen; kein weiteres
            // Argument = invertieren. Yazis Variante mit `--state=off`
            // (alles abwählen) ist ein Randfall — wir mappen das auf
            // ClearSelection.
            match first {
                Some("on") | Some("--state=on") => Some(Action::SelectAll),
                Some("off") | Some("--state=off") => Some(Action::ClearSelection),
                _ => Some(Action::InvertSelection),
            }
        }
        "sort" => map_sort(args),
        "cd" => {
            let raw = first?;
            Some(Action::Jump(expand_path(raw, cwd, home)?))
        }
        // `plugin <name>`: wir haben zwei Plugins fest eingebaut, die in
        // yazi externe Lua-Skripte sind.
        "plugin" => match first {
            Some("fzf") => Some(Action::JumpQuery),
            Some("zoxide") => Some(Action::ZoxideQuery),
            _ => None,
        },
        // Archiv-Operationen: `compress` öffnet den Namen-Prompt,
        // `extract` entpackt den Cursor-Eintrag (yazi `task create
        // --compress` / `--extract`).
        "compress" => Some(Action::CompressPrompt),
        "extract" => Some(Action::Extract),
        // Datei-Infos: `fileinfo` öffnet den Inspector für den
        // Cursor-Eintrag (yzg-eigen, yazi hat nur mediainfo für Medien).
        "fileinfo" => Some(Action::FileInfo),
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
    // Häufige Änderung: Sortierungs-Toggle in `,sS` liefert `--reverse=yes`.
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

/// Expandiert `~`, absolute und relative Pfade; `None` bei leerem Argument.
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
    use yzg_config::{Action as YaziAction, Binding, BindingSource, parse_key};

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
    fn maps_spawn_to_shell_with_raw_command() {
        let cwd = Path::new("/work");
        let home = Path::new("/home/u");
        let spawn = |run: &str| {
            let action = yzg_config::Action::parse(run).unwrap();
            let mut binding = binding(&[("noop", &[])]);
            // Den Noop durch den geparsten Spawn-Action ersetzen; `raw`
            // trägt die Original-Run-Zeile (Quotes, $VARS) — das ist
            // der entscheidende Unterschied zur Token-Ansicht.
            binding.actions = vec![action];
            actions_from_binding(&binding, cwd, Some(home))
        };
        assert_eq!(
            spawn(r#"spawn kitty --start-directory "$PWD""#),
            [Action::Shell {
                command: r#"kitty --start-directory "$PWD""#.to_string()
            }]
        );
        // Platzhalter für Selektion: `$SELECTED`/`$CURRENT` bleiben
        // unverändert im String (die Shell expandiert sie).
        assert_eq!(
            spawn(r#"spawn echo "$SELECTED" "$CURRENT""#),
            [Action::Shell {
                command: r#"echo "$SELECTED" "$CURRENT""#.to_string()
            }]
        );
        // Leeres spawn (nur Name) → kein Action.
        assert_eq!(spawn("spawn"), []);
    }

    #[test]
    fn maps_shell_binding_to_shell_or_prompt() {
        let cwd = Path::new("/work");
        let home = Path::new("/home/u");
        let shell = |run: &str| {
            let action = yzg_config::Action::parse(run).unwrap();
            let mut binding = binding(&[("noop", &[])]);
            // `raw` trägt die Original-Run-Zeile — für `shell` ebenso
            // entscheidend wie für `spawn` (Quotes, $VARS).
            binding.actions = vec![action];
            actions_from_binding(&binding, cwd, Some(home))
        };
        // yazi `T`-Binding aus der User-Keymap: Flags werden gefiltert,
        // der Rest ist das Kommando für `sh -c`.
        assert_eq!(
            shell("shell --orphan --confirm kitty"),
            [Action::Shell { command: "kitty".to_string() }]
        );
        // Bloßes `shell` (yazi `;` = `shell --interactive`) → Prompt.
        assert_eq!(shell("shell"), [Action::ShellPrompt]);
        assert_eq!(shell("shell --interactive"), [Action::ShellPrompt]);
        // Kommando mit internen Quotes: der rohe Rest bleibt 1:1 erhalten.
        assert_eq!(
            shell(r#"shell --orphan sh -c 'echo "$PWD"'"#),
            [Action::Shell {
                command: r#"sh -c 'echo "$PWD"'"#.to_string()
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
        // yazi-z default: `plugin fzf` — in yzg haben wir das fest eingebaut
        // als nativer Jump-Dialog.
        let cwd = Path::new("/work");
        let mapped = actions_from_binding(&binding(&[("plugin", &["fzf"])]), cwd, None);
        assert_eq!(mapped, [Action::JumpQuery]);
    }

    #[test]
    fn multi_action_binding_keeps_order() {
        // `<Space>` in Yazi: `[ "toggle", "arrow 1" ]` — also erst Selektion
        // togglen, dann Cursor nach unten. Reihenfolge ist essenziell.
        let cwd = Path::new("/work");
        let mapped =
            actions_from_binding(&binding(&[("toggle", &[]), ("arrow", &["1"])]), cwd, None);
        assert_eq!(
            mapped,
            [Action::ToggleSelection, Action::MoveNext],
            "<Space>-Kette: toggle dann arrow down"
        );
    }
}
