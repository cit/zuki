# ADR-0002: Preview-Backends und Lizenzgrenzen

- **Status:** Accepted
- **Datum:** 2026-11-05
- **Kontext:** M0-Preview-Spike ([SPIKE-REPORT-preview.md](../SPIKE-REPORT-preview.md))
- **Betroffene Dokumente:** [`PLAN.md`](../PLAN.md), [`ADR-0001`](0001-grundsatzentscheidungen.md)

## Kontext

Der Preview-Spike hat fünf Backends unter Wayland und X11 gemessen. Zwei
Ergebnisse ändern die Planung: Poppler ist als Linkziel mit der MIT-Lizenz
unvereinbar, und die gemessenen Speicherspitzen bei großen Bildern und
Textdateien verlangen harte Budgets. Außerdem zeigte sich, dass der
`libarchive2`-Crate für Distributionen ungeeignet ist.

## Entscheidungen

### 1. Preview-Arbeit läuft immer im Worker

Kein Backend decodiert im UI-Thread. Der UI-Thread erhält fertige
`GdkTexture`-/`GtkSourceBuffer`-/Modell-Snapshots. Das gilt auch für kleine
Dateien, damit es keinen zweiten Codepfad gibt.

**Begründung:** 10 MiB Text kosten 87 ms, ein 48-MP-PNG 1053 ms im UI-Thread.
Beides verletzt das 8-ms-Frame-Budget aus PLAN §6.

### 2. Text: GtkSourceView mit Dateigrößenlimit

GtkSourceView 5 bleibt das Text-Backend. Default-Limit: 16 MiB; darüber wird
gekürzt geladen und sichtbar markiert. Laden in Chunks mit Idle-Priorität,
`max_undo_levels = 0`, Highlighting nur innerhalb des Limits.

**Begründung:** ~8,5 ms/MiB Ladezeit und ~2,7–2,9× Dateigröße RSS. Kleine
Dateien (< 1 MiB) liegen mit 11 ms weit unter dem Budget.

### 3. Bilder: Pixel-Budget und formatabhängiger Decode

`GdkTexture` für normale Größen, `GdkPixbuf` mit Zielgröße oberhalb des
Budgets. Default-Budget: 40 MP, danach auf Viewport × Device-Scale
herunterskalieren. Die Downscale-Strategie wird pro Format gemessen.

**Begründung:** JPEG 6000×4000: 30 ms. PNG 8000×6000: 1053 ms und 453 MiB
RSS; skaliert 775 ms und 103 MiB. Ein pauschaler Pixbuf-Pfad ist für JPEG
sogar langsamer (194 ms).

### 4. PDF: Poppler wird ausgeschlossen

Der `PdfRenderer`-Port wird mit **pdfium** (BSD-3, `pdfium-render` +
`pdfium-bundled`) implementiert. Fallback für Umgebungen ohne pdfium ist ein
externer `pdftoppm`-Prozess. Poppler und MuPDF werden nicht gelinkt.

**Begründung:** Poppler ist GPL-2.0/GPL-3.0 (mit Teilen unter LGPL/MIT), MuPDF
ist AGPL-3.0. Eine MIT-App darf beide nicht einbinden. pdfium ist BSD-3 und
damit die lizenzkompatible In-Process-Alternative; Renderqualität und
Bundle-Größe werden vor M2 verifiziert.

**Offen:** Bundle-Größe, ARM64 und Flatpak-Integration von pdfium werden vor
M2 geprüft. Der Port bleibt unabhängig von der konkreten Bibliothek.

### 5. Archiv: System-libarchive mit eigener Streaming-FFI

Archiv-Listen laufen über eine schmale eigene FFI-Schicht auf
System-libarchive (`archive_read_*`). Einträge werden gestreamt: erste ~200
sofort, Rest inkrementell; harte Kappung bei 100k Einträgen. `libarchive2`
wird nicht verwendet.

**Begründung:** libarchive ist BSD-2 und auf allen Ziel-Distributionen
vorhanden. `libarchive2` bündelt libarchive per CMake, linkt ohne `libb2`
nicht und bietet keinen System-Build. `compress-tools` liefert keine
Streaming-API.

### 6. Video: GStreamer, Playback über `gtk4paintablesink`

Standbilder/Thumbnails über `playbin` + `appsink` (58 ms für 1080p). Für
Wiedergabe in M2 `gtk4paintablesink` bzw. `GtkVideo` statt manuellem
Frame-Kopieren.

**Begründung:** GStreamer ist LGPL-2.1-or-later, GTK-nah und in Flatpak
beherrschbar. ffmpeg wird nicht gelinkt.

## Alternativen

| Thema | Verworfen | Grund |
|---|---|---|
| PDF | Poppler einlinken | GPL, unvereinbar mit MIT |
| PDF | MuPDF | AGPL-3.0 |
| PDF | nur `pdftoppm` | Prozess-Overhead; bleibt Fallback |
| Archiv | `libarchive2` | CMake-Bundling, Linkerfehler, keine Systemwahl |
| Archiv | `compress-tools` | keine Streaming-/Abbruch-API |
| Bild | nur `GdkTexture` | 453 MiB Spitze bei 48 MP |
| Video | ffmpeg/libav einlinken | zusätzliche ABI-/Lizenzfläche, GStreamer reicht |

## Konsequenzen

- `yzg-preview` bekommt die Ports `PdfRenderer`, `ArchiveReader` und
  `ImageDecoder`; die Backends sind austauschbar und einzeln testbar.
- Die CI prüft die Preview-Budgets (Text-Limit, Pixel-Budget, Archiv-Kappung)
  als Regressionstests.
- Die Lizenzprüfung wird Teil des Release-Checklists: keine GPL-/AGPL-Links,
  LGPL nur dynamisch.
- Das Messharness aus `spikes/preview-backend/` wandert als Benchmark-Harness
  in den Workspace, nicht der Spike-Code selbst.

## Verbleibende Detailentscheidungen

- pdfium-Bundle vs. `pdftoppm`-Fallback als Default,
- exakte Pixel-/Byte-Budgets pro Dateityp,
- GStreamer-Plugin-Satz für Flatpak,
- Passwortdialog und Timeouts für verschlüsselte Archive.
