# @locale de
#
# zuki — German catalog. Must contain the same keys and placeholders as
# `en/zuki.ftl` (the reference catalog; parity is enforced by tests).
# Same conventions as the en catalog: $verb = "copy" | "move" | "trash" |
# "delete", plurals as inline selects or y-count-* messages, `*` marks
# the default variant.

# ---------------------------------------------------------------------------
# Counts (shared messages)
# ---------------------------------------------------------------------------

y-count-file =
    { $n ->
        [one] 1 Datei
        *[other] { $n } Dateien
    }

y-count-directory =
    { $n ->
        [one] 1 Verzeichnis
        *[other] { $n } Verzeichnisse
    }

y-count-symlink =
    { $n ->
        [one] 1 Symlink
        *[other] { $n } Symlinks
    }

y-count-other =
    { $n ->
        [one] 1 Sonstiges
        *[other] { $n } weitere
    }

# ---------------------------------------------------------------------------
# Status line (core reducer + window)
# ---------------------------------------------------------------------------

y-ready = Bereit

y-loading = Lade { $path } …

y-opening = Öffne { $name } …

y-open-with = Öffne { $name } mit …

y-extracting = Entpacke { $name } …

y-nothing-to-open = Nichts zu öffnen

y-use-enter-folders = Enter drücken, um Verzeichnisse zu öffnen

y-nothing-to-extract = Nichts zu entpacken

y-nothing-to-paste = Nichts zum Einfügen

y-nothing-to-rename = Nichts zum Umbenennen

y-nothing-to-remove = Nichts zu entfernen

y-nothing-to-restore = Nichts wiederherzustellen

y-jump-newest-none = Keine Einträge mit Änderungszeit

y-nothing-to-compress = Nichts zu komprimieren

y-nothing-to-copy = Nichts zu kopieren

y-shell-prompt = $ { $command }

y-shell = shell

y-compress = Komprimieren

y-compressing =
    Komprimiere { $n ->
        [one] 1 Element
        *[other] { $n } Elemente
    } → { $target }

y-info-one = Info: { $name }

y-info-many =
    Info: { $n ->
        [one] 1 Eintrag
        *[other] { $n } Einträge
    }

y-hidden-shown = Versteckte Dateien werden angezeigt

y-hidden-hidden = Versteckte Dateien werden ausgeblendet

y-sorted =
    Sortiert nach { $by ->
        *[name] Name
        [extension] Endung
        [modified] Änderungsdatum
        [size] Größe
    } ({ $order ->
        *[asc] aufsteigend
        [desc] absteigend
    })

y-yanked =
    { $n ->
        [one] 1 Element
        *[other] { $n } Elemente
    } in die Zwischenablage kopiert

y-cut =
    { $n ->
        [one] 1 Element
        *[other] { $n } Elemente
    } zum Löschen markiert

y-copied =
    { $n ->
        [one] 1 Eintrag
        *[other] { $n } Einträge
    } in die Zwischenablage kopiert

y-pasting =
    { $verb ->
        *[copy] Kopiere
        [move] Verschiebe
    } { $n ->
        [one] 1 Element
        *[other] { $n } Elemente
    } → { $dst }

y-removing =
    { $verb ->
        *[trash] Verschiebe { $n ->
            [one] 1 Element
            *[other] { $n } Elemente
        } in den Papierkorb
        [delete] Lösche { $n ->
            [one] 1 Element
            *[other] { $n } Elemente
        } dauerhaft
    } …

y-restoring =
    Stelle { $n ->
        [one] 1 Element
        *[other] { $n } Elemente
    } wieder her …

y-invalid-name = Ungültiger Name

y-no-parent = Das Stammverzeichnis hat kein übergeordnetes Verzeichnis

y-renaming = Umbenenne in { $name } …

y-remove-needs-confirm = Entfernen erfordert Bestätigung

y-empty-trash-needs-confirm = Leeren des Papierkorbs erfordert Bestätigung

y-emptying-trash = Leere den Papierkorb …

y-trash-empty = Papierkorb ist bereits leer

y-trash-unavailable = Papierkorb nicht verfügbar

y-normal-mode = Normalmodus

y-visual-mode = Visueller Modus

y-empty-directory = Leeres Verzeichnis

y-selection-cleared = Auswahl gelöscht

y-selected-one = 1 ausgewählt

y-selected = { $n } ausgewählt

y-entries =
    { $n ->
        [one] 1 Eintrag
        *[other] { $n } Einträge
    }

y-found = Gefunden: { $name }

y-not-found = Nicht gefunden: { $query }

y-no-active-find = Keine aktive Suche

y-no-more-matches = Keine weiteren Treffer für: { $query }

y-tab = Tab { $n }

y-tab-trash = Papierkorb

y-load-error = { $path }: { $message }

y-find-cancelled = Suche abgebrochen

y-filtered = { $visible } von { $total } Einträgen (gefiltert)

y-filter-cleared = Filter gelöscht

y-cancelled = Abgebrochen: { $label }

y-sequence-cancelled = Sequenz abgebrochen

y-not-implemented = Nicht implementiert: { $action }

y-no-binding = Keine Zuordnung für { $chord }

y-create-cancelled = Erstellen abgebrochen: leerer Name

y-rename-cancelled = Umbenennen abgebrochen: leerer Name

y-cannot-open = { $path } kann nicht geöffnet werden: { $message }

y-no-selection = Keine Auswahl

y-folder = Ordner

y-entries-loaded = … { $n } Einträge geladen

y-tag-selected = [AUSWAHL { $n }]

y-tag-visual = [VISUELL { $lo }..{ $hi }]

# ---------------------------------------------------------------------------
# Dialogs
# ---------------------------------------------------------------------------

y-remove-heading =
    { $mode ->
        *[trash] { $n ->
            [one] 1 Element in den Papierkorb verschieben?
            *[other] { $n } Elemente in den Papierkorb verschieben?
        }
        [delete] { $n ->
            [one] 1 Element dauerhaft löschen?
            *[other] { $n } Elemente dauerhaft löschen?
        }
    }

y-remove-more = … und { $n } weitere

y-response-cancel = Abbrechen

y-response-ok = OK

y-response-trash = In den Papierkorb

y-response-delete = Dauerhaft löschen

y-response-empty = Papierkorb leeren

y-empty-trash-heading = Papierkorb leeren?

y-empty-trash-body =
    { $n ->
        [one] 1 Element
        *[other] { $n } Elemente
    } werden dauerhaft gelöscht.

y-create-title = Erstellen

y-create-subtitle = Name (endet mit / für Verzeichnis)

y-rename-title = Umbenennen

y-rename-subtitle = Neuer Name

y-open-with-title = Öffnen mit …

y-open-with-none = Keine Apps für diesen Dateityp registriert

y-open-with-default = { $name } (Standard)

y-search-content-title = Inhalt suchen — rg

y-search-content-placeholder = Dateiinhalte durchsuchen …

y-search-files-title = Dateien suchen — fd

y-search-files-placeholder = Dateinamen durchsuchen …

y-no-matches = keine Treffer

y-searching = suche …

y-search-line = { $name } —  Zeile { $line }

y-tool-failed = { $tool } fehlgeschlagen: { $error }

y-jump-title = Springen — Datei/Verzeichnis im aktuellen Verzeichnis

y-jump-placeholder = Dateien/Verzeichnisse filtern …

y-zoxide-title = zoxide — Zu Verzeichnis springen

y-zoxide-placeholder = zoxide-Suche …

y-zoxide-more = … { $n } weitere (weitertippen zum Eingrenzen)

y-jump-type-hint = Eingeben, um die zoxide-Datenbank zu durchsuchen

y-jump-empty-db = Noch keine Verzeichnisse in der zoxide-Datenbank

y-jump-no-matches = Keine passenden Verzeichnisse

y-jump-walking = Durchsuche aktuelles Verzeichnis …

y-jump-walking-files = noch keine Dateien — Durchsuchung läuft

y-jump-no-match = kein Treffer

y-fileinfo-title-one = Datei-Infos — { $name }

y-fileinfo-title-many = Datei-Infos — { $n } Einträge

y-fileinfo-load-error = Infos konnten nicht geladen werden: { $message }

y-mime = MIME

y-launch-failed = Start fehlgeschlagen: { $error }

y-spawn-failed = Starten fehlgeschlagen: { $error }

# ---------------------------------------------------------------------------
# Tasks and toasts (worker results)
# ---------------------------------------------------------------------------

y-task-rename = Umbenennen { $from } → { $to }

y-renamed = Umbenannt in { $path }

y-rename-failed = { $from } konnte nicht umbenannt werden: { $error }

y-task-create = Erstellen { $name }

y-created =
    { $kind ->
        *[dir] Verzeichnis { $path } erstellt
        [file] Datei { $path } erstellt
    }

y-create-failed = { $path } konnte nicht erstellt werden: { $error }

y-task-copy-move =
    { $verb ->
        *[copy] Kopieren
        [move] Verschieben
    } { $n ->
        [one] 1 Element
        *[other] { $n } Elemente
    } → { $dst }

y-task-compress =
    Komprimieren { $n ->
        [one] 1 Element
        *[other] { $n } Elemente
    } → { $target }

y-compressed = { $target } erstellt ({ $size })

y-compress-failed = Komprimieren fehlgeschlagen: { $error }

y-task-extract = Entpacken { $name }

y-extracted = Entpackt nach { $target }

y-extract-failed = { $path } konnte nicht entpackt werden: { $error }

y-task-remove =
    { $mode ->
        *[trash] In den Papierkorb:
        [delete] Dauerhaft löschen:
    } { $n ->
        [one] 1 Element
        *[other] { $n } Elemente
    }

y-task-restore =
    Wiederherstellen { $n ->
        [one] 1 Element
        *[other] { $n } Elemente
    }

y-restored =
    { $n ->
        [one] 1 Element
        *[other] { $n } Elemente
    } nach { $target } wiederhergestellt

y-task-empty-trash = Papierkorb leeren

y-empty-trash-done = Papierkorb geleert

y-op-done =
    { $verb ->
        *[copy] Kopiert
        [move] Verschoben
        [trash] In den Papierkorb verschoben
        [delete] Dauerhaft gelöscht
        [restore] Wiederhergestellt
    } { $n ->
        [one] 1 Element
        *[other] { $n } Elemente
    }

y-op-partial =
    { $verb ->
        *[copy] Kopiert
        [move] Verschoben
        [trash] In den Papierkorb verschoben
        [delete] Dauerhaft gelöscht
        [restore] Wiederhergestellt
    } { $done }/{ $total } — { $first }

y-op-more = (+{ $n } weitere)

y-tasks-title = Aufgaben

y-no-tasks = Keine Aufgaben

y-tasks-summary = { $running } laufend · { $total } gesamt

y-esc-cancel = Esc zum Abbrechen

# ---------------------------------------------------------------------------
# Toolbar / tooltips
# ---------------------------------------------------------------------------

y-tooltip-back = Zurück (H)

y-tooltip-forward = Weiter (L)

y-tooltip-reload = Aktualisieren

y-tooltip-hidden = Versteckte Dateien umschalten (.)

y-tooltip-parent = Übergeordnetes Verzeichnis — klicken zum Springen

y-tooltip-close-tab = Tab schließen (C-c)

y-tooltip-new-tab = Neuer Tab (t t)

y-tooltip-location = Aktuelles Verzeichnis (Strg+L zum Bearbeiten)

# ---------------------------------------------------------------------------
# Inline prompt placeholders
# ---------------------------------------------------------------------------

y-prompt-find = Suchmuster …

y-prompt-filter = Filtermuster …

y-prompt-tab = Tab-Name (leer = automatisch) …

y-prompt-shell = Shell-Befehl (leer = abbrechen) …

y-prompt-compress = Archivname (leer = abbrechen) …

y-prompt-pattern = Muster …

y-prompt-location = Pfad eingeben …

# ---------------------------------------------------------------------------
# File info dialog
# ---------------------------------------------------------------------------

y-fi-type = Typ

y-fi-type-value = { $name } — { $kind }

y-fi-link-target = Link-Ziel

y-fi-target-type = Zieltyp

y-fi-target = Ziel

y-fi-dangling = verwaist (Ziel fehlt)

y-fi-mode = Modus

y-fi-owner = Besitzer

y-fi-group = Gruppe

y-fi-entries = Einträge

y-fi-unreadable = nicht lesbar

y-fi-unreadable-row = Nicht lesbar

y-fi-size = Größe

y-fi-modified = Geändert

y-fi-created = Erstellt

y-fi-hard-links = Hardlinks

y-fi-inode = Inode

y-fi-path = Pfad

y-fi-of-which = Davon

y-fi-total-size = Gesamtgröße

y-fi-missing = { $n } fehlen

y-kind-directory = Verzeichnis

y-kind-file = Datei

y-kind-symlink = Symlink

y-kind-other = Sonstiges

# ---------------------------------------------------------------------------
# Preview subtitles
# ---------------------------------------------------------------------------

y-preview-error = Fehler

y-preview-not-regular = keine reguläre Datei

y-preview-loading = Lade …

y-preview-output-truncated = Ausgabe abgeschnitten

y-preview-display-truncated = … Vorschau für die Anzeige gekürzt (siehe Worker-Limits)

y-preview-empty-file = (leere Datei)

y-preview-json = JSON · { $size }

y-preview-text = { $lang } · { $size }

y-preview-text-truncated = { $lang } · abgeschnitten · { $size }

y-preview-compressed = { $lang } · { $codec } · { $size }

y-preview-compressed-truncated = { $lang } · { $codec } · abgeschnitten · { $size }

y-preview-directory =
    Verzeichnis · { $n ->
        [one] 1 Eintrag
        *[other] { $n } Einträge
    }

y-preview-directory-capped = Verzeichnis · { $n }+ Einträge

y-preview-archive =
    Archiv · { $n ->
        [one] 1 Eintrag
        *[other] { $n } Einträge
    }

y-preview-archive-capped = … weitere Einträge (begrenzt auf { $n})

y-preview-binary = Binärdatei · { $size }

y-preview-pdf = PDF · Seite { $page } · { $width }×{ $height } · { $size }

y-preview-pdf-paged = PDF · Seite { $page } von { $pages } · { $width }×{ $height } · { $size }

y-preview-office = { $format } · Seite { $page } · { $size }

y-preview-office-paged = { $format } · Seite { $page } von { $pages } · { $size }

y-preview-image = { $format } · { $width }×{ $height } · { $size }

y-preview-video = { $format } · { $duration } · { $width }×{ $height } · { $size }

y-preview-video-noduration = { $format } · { $width }×{ $height } · { $size }

y-preview-audio = { $format } · { $duration } · { $size }

y-preview-audio-noduration = { $format } · { $size }

y-preview-font = Schrift · { $family } · { $size }

# ---------------------------------------------------------------------------
# Filesystem errors (OpError)
# ---------------------------------------------------------------------------

y-err-io = I/O: { $message }

y-err-read-directory = Verzeichnis kann nicht gelesen werden: { $message }

y-err-not-directory = Pfad ist kein Verzeichnis: { $path }

y-err-target-exists = Ziel existiert bereits: { $path }

y-err-missing-name = Dateiname fehlt: { $path }

y-err-not-archive = kein Archiv: { $name }

y-err-cannot-compress-as = Komprimieren als { $name } nicht möglich

y-err-not-single-file = kein Single-File-Format: { $name }

y-err-tool-failed = { $program } fehlgeschlagen ({ $detail })

y-err-empty-sources = leere Quellenliste

y-err-archive-is-source = das Archiv ist eine der Quellen: { $name }

y-err-source-name-dash = Quellennamen, die mit "-" beginnen, werden nicht unterstützt: { $name }

y-err-unsafe-archive-entry = ungesicherer Archiv-Eintrag: { $entry }

y-err-trash-unavailable = Papierkorb nicht verfügbar, { $error }

y-err-into-itself = ein Ordner kann nicht in sich selbst kopiert oder verschoben werden: { $path }

y-err-special-file = Spezialdatei nicht kopiert (FIFO, Socket oder Gerät): { $path }

y-err-trash-failed = Papierkorb nicht möglich ({ $error }) — nichts wurde gelöscht; mit D endgültig löschen

y-about-menu = Über Zuki
y-about-license = MIT-Lizenz
y-tooltip-about = Über-Dialog öffnen
y-about-comments = Ein natives GTK4/libadwaita-Dateimanager mit yazi-Workflow.

y-help-title = Tastenkürzel
y-help-custom = eigene
y-help-ctx-mgr = Tastenkürzel
y-help-ctx-tasks = Aufgaben-Manager
y-help-ctx-spot = Spotlight
y-help-ctx-pick = Auswahl
y-help-ctx-input = Eingabe
y-help-ctx-confirm = Bestätigung
y-help-ctx-cmp = Vergleich
y-help-ctx-help = Hilfe

# Context menu (right click / Shift+F10)
y-ctx-open = Öffnen
y-ctx-open-with = Öffnen mit …
y-ctx-extract = Hier entpacken
y-ctx-copy = Kopieren
y-ctx-cut = Ausschneiden
y-ctx-paste = Einfügen
y-ctx-rename = Umbenennen …
y-ctx-compress = Komprimieren …
y-ctx-copy-path = Pfad kopieren
y-ctx-info = Datei-Info
y-ctx-trash = In den Papierkorb …
y-ctx-delete = Endgültig löschen …
y-ctx-restore = Wiederherstellen
y-ctx-new = Neue Datei oder neuer Ordner …
y-ctx-show-hidden = Versteckte Dateien anzeigen
y-ctx-hide-hidden = Versteckte Dateien ausblenden
y-ctx-empty-trash = Papierkorb leeren …

# Status bar facts (marked size, free space)
y-status-marked-size = { $size } markiert{ $folders ->
    [0] {""}
    [one] {" "}(+ { $folders } Ordner)
   *[other] {" "}(+ { $folders } Ordner)
}

y-status-free = { $size } frei

# Startup configuration problems
y-config-problems = { $n ->
    [one] Konfigurationsproblem
   *[other] { $n } Konfigurationsprobleme
}: { $first }

y-config-unknown-key = config.toml: unbekannter Schlüssel „{ $key }“ (ignoriert)

y-config-unreadable = config.toml nicht lesbar, Standardwerte aktiv: { $error }
