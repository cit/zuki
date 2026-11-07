# Spike-Report: Preview-Backends

- **Meilenstein:** M0
- **Datum:** 2026-11-05
- **Status:** abgeschlossen (mit einer Lizenz-Entscheidung, siehe §7)
- **Code:** [`spikes/preview-backend/`](../spikes/preview-backend/) (Wegwerf-Code)
- **Frage:** Tragen GtkSourceView, `GdkTexture`, Poppler, libarchive und
  GStreamer die Preview-Pipeline aus [PLAN §3.8](PLAN.md), und welche
  Ladezeiten, Speicherkosten und Lizenzgrenzen ergeben sich?

## 1. Aufbau

Ein GTK4-Harness lädt genau eine Vorschau, zeigt sie in einem Fenster und
protokolliert Ladezeit, First Tick und RSS. Danach beendet er sich selbst
(`--hold` hält das Fenster offen). Fünf Backends:

| Backend | Umsetzung im Spike | Gemessene Größe |
|---|---|---|
| Text | `sourceview5` 0.11 (GtkSourceView 5) | `set_text` + Syntax-Highlighting |
| Bild | `GdkTexture::from_filename`, optional `GdkPixbuf` mit Zielgröße | Decode + Upload |
| PDF | `poppler-rs` 0.26 → `cairo::ImageSurface` → `MemoryTexture` | Open + Seitenrender |
| Archiv | `libarchive2` 0.2 (`ReadArchive::next_entry`) | Listing ohne Extraktion |
| Video | GStreamer 0.25 (`playbin` + `videoconvert` + `appsink`) | erster Frame, 1080p |

Fixtures werden mit [`fixtures/generate.sh`](../spikes/preview-backend/fixtures/generate.sh)
reproduzierbar erzeugt (nicht eingecheckt):

| Fixture | Größe | Zweck |
|---|---:|---|
| `image-6000x4000.jpg` | 1,3 MiB | 24-MP-Foto, Baseline-JPEG |
| `image-8000x6000.png` | 538 KiB | 48-MP-PNG, Worst Case für Decode/RAM |
| `document-120p.pdf` | 146 KiB | 120 Seiten mit Text und Vektoren |
| `archive-20000.zip` | 3,0 MiB | 20.000 Einträge, deflate |
| `archive-20000.tar.gz` | 498 KiB | 20.000 Einträge, gzip |
| `archive-2000.7z` | 6,2 KiB | 2.050 Einträge (inkl. Verzeichnisse) |
| `video-1080p.mp4` | 14 MiB | 20 s H.264, 30 fps |

## 2. Messmethodik

- **Median aus drei Läufen** je Fall und Sitzung.
- **Wayland:** nativer Sway-Session (`GDK_BACKEND=wayland`).
- **X11:** `xvfb-run -a env GDK_BACKEND=x11` (Headless-Vergleich).
- **`load_ms`:** Zeit um den Backend-Aufbau inkl. Decode/Render, ohne
  Fenster-Present.
- **`first_tick_ms`:** ab Prozessstart bis zum ersten Frame-Callback; enthält
  GTK-Init, Fensteraufbau und Present.
- **`rss_mib`:** `VmRSS` aus `/proc/self/status` im ersten Frame.
- **Umgebung:** AMD Ryzen 7 PRO 7840U (16 Threads), 29 GiB RAM, Linux 7.2.14,
  SwayFX 0.6, GTK 4.24.1, GtkSourceView 5.22.0, Poppler-GLib 26.10.0,
  libarchive 3.8.11, GStreamer 1.28.8, Rust 1.95.
- **Einschränkungen:** synthetische Fixtures, keine GPU-Zeitmessung, kein
  Warm-Cache-Tuning, kein Speicherprofiling über RSS hinaus. RSS enthält den
  GTK-Grundverbrauch (siehe Baseline).

## 3. Baseline (leeres Fenster)

| Sitzung | `load_ms` | `first_tick_ms` | RSS |
|---|---:|---:|---:|
| Wayland | 0,1 | 63,5 | 86,6 MiB |
| X11 (Xvfb) | 0,1 | 76,3 | 108,1 MiB |

Die Baseline ist die Referenz für alle folgenden Werte: Der X11-Stack kostet
unter Xvfb rund 13 ms mehr Startzeit und 21 MiB mehr RSS. Die Differenz ist
ein Umgebungsartefakt (Xlib/Xvfb), kein Backend-Effekt.

## 4. Ergebnisse

### 4.1 Text (GtkSourceView)

| Fall | `load_ms` | davon `set_text` | `first_tick_ms` | RSS |
|---|---:|---:|---:|---:|
| 1 MiB, ohne HL | 11,3 | 7,0 | 86,4 | 99,5 MiB |
| 10 MiB, ohne HL | 97,4 | 87,2 | 190,4 | 122,8 MiB |
| 50 MiB, ohne HL | 409,1 | 379,3 | 514,7 | 228,8 MiB |
| 100 MiB, ohne HL | 849,1 | 792,9 | 975,8 | 358,9 MiB |
| 10 MiB, mit HL | 101,6 | 84,5 | 205,7 | 125,4 MiB |
| 50 MiB, mit HL | 431,6 | 394,5 | 561,5 | 231,5 MiB |

- Das Setzen des Buffers kostet **~8,5 ms pro MiB** und läuft synchron im
  UI-Thread.
- Der RSS-Bedarf wächst für große Dateien auf **~2,7–2,9× der Dateigröße**
  (100 MiB Text → 359 MiB RSS).
- Syntax-Highlighting verteuert 10 MiB nur um ~4 ms im Ladevorgang; der
  GtkSourceView-Highlighter arbeitet offenbar lazy. Bei 50 MiB sind es ~15 ms.
- X11 zeigt keine relevanten Laufzeitunterschiede (10 MiB: 93,8 ms / 187,3 ms),
  aber rund 16 MiB mehr RSS (138,8 MiB) durch den Xlib-/Xvfb-Stack.
- **Folgerung:** 1–10 MiB sind unkritisch. Für große Dateien braucht das
  Produkt ein Dateigrößenlimit (Default 16 MiB, konfigurierbar), Laden in
  Chunks mit Idle-Priorität und einen sichtbaren „gekürzt“-Hinweis. Ein
  100-MiB-Buffer im UI-Thread verletzt das 8-ms-Frame-Budget deutlich.

### 4.2 Bilder

| Fall | Decode | `load_ms` | `first_tick_ms` | RSS | Pixel |
|---|---:|---:|---:|---:|---|
| JPEG 6000×4000 | 29,9 | 30,0 | 95,7 | 156,0 MiB | 91,6 MiB dekodiert |
| PNG 8000×6000 | 1053,3 | 1053,4 | 1124,6 | 453,0 MiB | 183,1 MiB dekodiert |

Downscale über `GdkPixbuf::from_file_at_scale` (Wayland, Median aus 3):

| Fall | Ziel | Decode | RSS | Ergebnis |
|---|---|---:|---:|---|
| JPEG 6000×4000 | max. 1920 | 193,9 | 98,6 MiB | 1920×1280 |
| JPEG 6000×4000 | max. 3840 | 256,8 | 120,0 MiB | 3840×2560 |
| PNG 8000×6000 | max. 1920 | 774,5 | 103,0 MiB | 1920×1440 |
| PNG 8000×6000 | max. 3840 | 903,9 | 134,6 MiB | 3840×2880 |

- Das JPEG ist mit **30 ms** sehr schnell; das 48-MP-PNG braucht **1,05 s**
  und **453 MiB RSS**. Ohne Downscale ist das der größte Speicherposten im
  Spike.
- Skaliertes Laden senkt den RSS des PNG auf **103 MiB** (−77 %), kostet aber
  weiterhin ~775 ms, weil GdkPixbuf zuerst voll dekodiert und danach skaliert.
- Beim JPEG ist `GdkTexture::from_filename` **schneller** als der
  Pixbuf-Downscale-Pfad (30 ms vs. 194 ms), vermutlich wegen optimierter
  JPEG-Dekodierung im GDK-Pfad und eines zusätzlichen Skalierungsschritts.
- **Folgerung:** Decode grundsätzlich in einen Worker außerhalb des
  UI-Threads. Für die Anzeige eine Pixel-/Byte-Budget-Grenze setzen
  (z. B. 40 MP) und darüber herunterskalieren; die Strategie muss pro Format
  gemessen werden, nicht pauschal. Ein Pixel-Budget von 40 MP hätte das
  48-MP-PNG auf 3840×2880 reduziert (135 MiB RSS, 904 ms).

### 4.3 PDF (Poppler)

| Fall | `load_ms` | Open | Render | `first_tick_ms` | RSS | Pixel |
|---|---:|---:|---:|---:|---:|---|
| Seite 1, Scale 1,5 | 8,3 | 0,9 | 7,0 | 72,5 | 96,1 MiB | 893×1263 |
| Seite 60, Scale 1,5 | 10,0 | 0,9 | 8,1 | 73,1 | 96,1 MiB | 893×1263 |
| Seite 1, Scale 3,0 | 13,0 | 0,9 | 11,3 | 76,9 | 109,1 MiB | 1786×2526 |

- Dokument öffnen: **< 1 ms**; eine A4-Seite rendern: **7–11 ms**. Das liegt
  weit unter dem Budget von 500 ms.
- Der Speicherbedarf entspricht der Zieloberfläche (Scale 3 → 4× Pixel →
  +13 MiB).
- **Aber:** Poppler ist **GPL** und damit für eine MIT-App als Linkziel
  ungeeignet (siehe §7). Die Messung belegt nur die Machbarkeit des
  Cairo→`MemoryTexture`-Pfads, nicht die Bibliothekswahl.

### 4.4 Archive (libarchive)

| Fall | Einträge | Listing | `load_ms` | `first_tick_ms` | RSS |
|---|---:|---:|---:|---:|---:|
| ZIP, 20.000 | 20.000 | 83,1 | 88,9 | 155,7 | 90,8 MiB |
| TAR.GZ, 20.000 | 20.000 | 23,4 | 29,8 | 97,6 | 90,9 MiB |
| 7z, 2.050 | 2.050 | 1,6 | 4,4 | 71,1 | 89,1 MiB |

- 20.000 ZIP-Einträge kosten **83 ms**; das ist für ein vollständiges Listing
  akzeptabel, aber zu lang für „sofort sichtbar“. Das Produkt muss die ersten
  Einträge streamen und den Rest nachladen.
- TAR.GZ ist trotz Dekompression schneller als ZIP (23 ms), weil das
  ZIP-Zentralverzeichnis zusätzlich gelesen wird.
- 7z wird von libarchive gelesen; 2.050 Einträge inkl. 50 Verzeichnissen in
  1,6 ms.
- **Linkerproblem:** `libarchive2` 0.2.1 bündelt libarchive 3.8.1 per CMake und
  referenziert `blake2sp_init/update/final`, ohne `libb2` zu linken. Der Spike
  löst das mit `cargo:rustc-link-lib=b2` in `build.rs`. Das ist ein
  Spike-Workaround, keine Produktlösung: Die Crate hat keine Option für
  System-libarchive und ist damit für Distributionen/Flatpak fragil.

### 4.5 Video (GStreamer)

| Fall | Decode erster Frame | `load_ms` | `first_tick_ms` | RSS |
|---|---:|---:|---:|---:|
| H.264 1080p | 57,5 | 79,0 | 141,3 | 108,7 MiB |

- `playbin` + `videoconvert` + `appsink` liefert den ersten Frame in **58 ms**;
  inklusive Pipeline-Aufbau 79 ms.
- Der Sink-Bin braucht ein Ghost-Pad, sonst bleibt die Pipeline ohne
  Verhandlung hängen (im Spike behoben).
- Für Standbilder/Thumbnails ist der `appsink`-Pfad ausreichend. Für echtes
  Abspielen in M2 sollte `gtk4paintablesink` bzw. `GtkVideo` genutzt werden,
  statt Frames manuell in Texturen zu kopieren.

## 5. Bewertung gegen die Budgets aus PLAN §6

| Budget | Ziel | Ergebnis | Status |
|---|---|---|---|
| Text-Preview, kleine Datei | < 50 ms | 1 MiB: 11 ms Backend-Ladezeit | erfüllt |
| Bild-Preview, Decode | < 250 ms (typische Fotos) | JPEG: 30 ms | erfüllt |
| Bild-Preview, Extremfall | – | PNG 48 MP: 1053 ms / 453 MiB | Risiko |
| PDF-Seite | < 500 ms | 8–13 ms | erfüllt |
| Archiv-Listing | – | 20k ZIP: 83 ms | teilweise |
| Video erster Frame | – | 58 ms | erfüllt |
| Idle-Speicher | < 150 MB | 86,6 MiB (Wayland) | erfüllt |
| Main-Thread-Arbeit/Frame | < 8 ms | Text/Decode synchron bis 1 s | **nicht erfüllt** |

Die letzten beiden Zeilen sind die zentralen Architekturaussagen: Der
GTK-Grundverbrauch ist unkritisch, aber **jeder Decode muss in den
Preview-Worker**. Der Spike hat bewusst synchron gemessen, um die reinen
Backend-Kosten zu isolieren.

## 6. Backend-Entscheidungen

| Typ | Entscheidung | Begründung |
|---|---|---|
| Text | GtkSourceView 5, `max_undo_levels = 0`, Highlighting optional | Syntaxfarben, gute Performance bis ~10 MiB |
| Bild | `GdkTexture` für normale Größen; darüber `GdkPixbuf` mit Zielgröße im Worker | 30 ms für 24 MP; Pixel-Budget schützt RAM |
| PDF | **nicht Poppler**; Port `PdfRenderer` mit pdfium (BSD-3), Fallback `pdftoppm` | Poppler ist GPL |
| Archiv | System-libarchive über eine schmale, eigene FFI-Schicht (Streaming) | BSD-2, Streaming, kein CMake-Bundling |
| Video | GStreamer (LGPL) | bereits GTK-nah, einheitliche Codec-/Flatpak-Integration |
| SVG | `resvg` (pure Rust) | kein zusätzliches C-Lib, in M1 zu messen |
| JSON/Binär/Ordner | reine Rust-Provider | kein Backend-Risiko |

## 7. Lizenzprüfung (kritischer Befund)

| Bibliothek | Lizenz (System) | Nutzung in MIT-App |
|---|---|---|
| GTK 4 / GdkPixbuf / GtkSourceView | LGPL-2.0/2.1-or-later | **ok** (dynamisch) |
| GStreamer | LGPL-2.1-or-later | **ok** (dynamisch) |
| libarchive | BSD-2-Clause (+ BSD-4-Clause-UC, Apache/CC0/OpenSSL) | **ok** |
| Poppler / Poppler-GLib | GPL-2.0-only, GPL-3.0-or-later, teils LGPL/MIT | **nicht ok** |
| pdfium | BSD-3-Clause | **ok** |
| MuPDF | AGPL-3.0 | **nicht ok** |

**Konsequenz:** `poppler-rs` war nur ein Machbarkeitsnachweis. Für das
Produkt wird Poppler ausgeschlossen. Optionen für M2:

1. **pdfium** in-process über `pdfium-render` + `pdfium-bundled` (BSD-3,
   vorkompilierte Binaries). Bevorzugt, weil schnell, thread-sicher und ohne
   externen Prozess; Bundle-Größe und Qualität werden vor M2 verifiziert.
2. **Externer `pdftoppm`-Prozess** (poppler-utils). Lizenzrechtlich sauber,
   weil separates Programm, aber Runtime-Abhängigkeit und Prozess-Overhead.
3. **MuPDF** scheidet wegen AGPL aus.

Die Entscheidung zwischen 1 und 2 fällt in M1/M2 anhand von
Flatpak-Größe, Cross-Distro-Verfügbarkeit und Renderqualität. Der
`PdfRenderer`-Port bleibt in beiden Fällen gleich.

## 8. Risiken und offene Punkte

1. **PDF-Lizenz** – blockiert die Poppler-Nutzung; pdfium muss vor M2
   evaluiert werden (Bundle-Größe, Flatpak, ARM64).
2. **libarchive-Bundling** – `libarchive2` linkt ohne `libb2` nicht und bietet
   keinen System-Build. Für das Produkt eigene, kleine FFI-Schicht oder ein
   gepflegtes System-Binding; Streaming und Abbruch müssen Teil der API sein.
3. **Speicherspitzen bei Bildern** – ohne Pixel-Budget sind 453 MiB für ein
   einzelnes PNG möglich. Budget, Downscale und harte Limits sind Pflicht.
4. **UI-Thread** – synchrone Decodes verletzen das Frame-Budget. Der
   Preview-Worker aus PLAN §3.8 ist nicht optional.
5. **GStreamer-Codecs** – H.264 funktionierte mit den installierten Plugins;
   für Flatpak muss der benötigte Plugin-Satz (good/bad/libav) mitgeliefert
   und lizenziert werden.
6. **Archiv-Verschlüsselung** – passwortgeschützte ZIP/7z wurden nicht
   getestet; libarchive kann sie lesen, die UI braucht einen Passwortdialog.
7. **Farbmanagement/HDR** – nicht untersucht; für M1 ausreichend, für M3
   (professionelle Bildvorschau) nachzuholen.
8. **SVG** – nicht im Spike; `resvg` ist pure Rust und unkritisch, aber
   Renderzeit für komplexe SVGs bleibt zu messen.

## 9. Empfehlung

1. Preview-Provider als Owner von **Worker + Budget + Cache** schneiden; die
   GTK-Widgets bekommen nur fertige `Texture`/`Buffer`/Modell-Snapshots.
2. Text auf **16 MiB Default-Limit** und chunked Loading auslegen; alles
   darüber gekürzt darstellen.
3. Bilder über ein **Pixel-Budget** (Default 40 MP) begrenzen und im Worker
   auf Viewport × Device-Scale herunterskalieren.
4. PDF über den `PdfRenderer`-Port abstrahieren und **pdfium** als
   Default-Kandidat evaluieren; Poppler nicht einlinken.
5. Archiv-Listing streamen (erste ~200 Einträge sofort, Rest nachladen) und
   bei 100k Einträgen kappen.
6. Video in M2 mit `gtk4paintablesink` statt manuellem Frame-Kopieren.
7. Die Fixtures und das Messharness als Regressionstest behalten, aber vor
   M1 durch reale Fotos/PDFs ergänzen.
