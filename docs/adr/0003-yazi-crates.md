# ADR-0003: Yazi-Crates werden nicht eingebunden (clean-room Ports)

- **Status:** Accepted
- **Datum:** 2026-11-05
- **Kontext:** M0-Entscheidung „Yazi-Crates wiederverwenden oder clean-room“
- **Betroffene Dokumente:** [`PLAN.md`](../PLAN.md), [`ADR-0001`](0001-grundsatzentscheidungen.md)

## Kontext

[ADR-0001](0001-grundsatzentscheidungen.md) §6 hielt fest, im M0-Spike zu
prüfen, ob `yazi-fs`, `yazi-vfs` und `yazi-dds` als Bibliotheken nutzbar sind –
hinter eigenen Ports, ohne Kopplung an `yazi-core`/`yazi-tui`/Ratatui.

Geprüft wurden die Crate-Abhängigkeiten des Tags `v26.9.1` und die
Verfügbarkeit auf crates.io.

## Befund

| Crate (v26.9.1) | Relevante Abhängigkeiten | Kopplung |
|---|---|---|
| `yazi-fs` | `yazi-shared`, `yazi-binding`, `yazi-ffi`, `yazi-codegen` | `yazi-shared` → `yazi-term` → `yazi-tty` (Terminal-Events, Raw-Mode, Signal-Handling) |
| `yazi-vfs` | `yazi-config`, `yazi-fs`, `yazi-runner`, `yazi-sftp` | `yazi-config` → `ratatui-core`, `ratatui-widgets`, `yazi-widgets` |
| `yazi-dds` | `yazi-boot`, `yazi-fs`, `yazi-shared`, `yazi-version` | `yazi-boot` → `yazi-vfs` → `yazi-config` (also Ratatui) |

Weitere Punkte:

- **Versionsstand:** Auf crates.io ist die Serie **26.5.6** veröffentlicht,
  Ziel ist **26.9.1**. Ein Mischen von crates.io-Versionen und
  v26.9.1-Daten/Verhalten erzeugt stille Semantikabweichungen (Keymap, Theme,
  VFS-Regeln).
- **Lizenz:** Alle Crates sind MIT – die Entscheidung ist technisch, nicht
  lizenzrechtlich.
- **API-Zuschnitt:** Die Crates sind auf den Yazi-Prozess zugeschnitten
  (globale Registries, `inventory`, Event-Loop-Annahmen, Terminal-Typen).
  Eine stabile, dokumentierte Bibliotheks-API für Dritte existiert nicht.

## Entscheidung

`yzg` implementiert **eigene Ports** (`yzg-fs`, `yzg-vfs`, `yzg-dds`) und
übernimmt von Yazi nur:

1. **Daten und Formate:** Default-Keymap, Theme, Icon-/Opener-/VFS-Regeln,
   `yazi.toml`-Schema, Lua-Plugin-Konventionen.
2. **Verhalten als Referenz:** Sortierung, Filter, Pfadauflösung, Merge-Regeln,
   DDS-Nachrichtenformate – verifiziert gegen den Quelltext von v26.9.1 und
   mit Fixtures abgesichert.
3. **Tests/Fixtures:** z. B. die Keymap-Datei mit SHA-256 und die
   Yazi-Zählwerte als Regressionstest.

Es gibt **keine Git-/Path-Abhängigkeit** auf das Yazi-Repository und **keine
crates.io-Abhängigkeit** auf `yazi-*`.

## Alternativen

| Alternative | Verworfen, weil |
|---|---|
| `yazi-fs`/`yazi-vfs`/`yazi-dds` direkt einbinden | zieht `yazi-term`/`yazi-tty`/Ratatui und den Terminal-Event-Loop ins GTK-Binary |
| Git-Pin auf `v26.9.1` statt crates.io | löst die TUI-Kopplung nicht, erhöht Build-/API-Risiko |
| Nur `yazi-fs` einbinden | `yazi-shared` → `yazi-term` bleibt die Hintertür zum Terminal |
| Fork von `yazi-fs` | Wartungsaufwand, divergierende Semantik, gleiche Kopplung |

## Konsequenzen

- Mehr Eigenimplementierung in M1/M2, dafür ein sauberer, GTK-freier Kern und
  kontrollierbare Abhängigkeiten (Tokio, `serde`, `url`, `libc`/`rustix`).
- Yazi-Verhalten wird über Fixtures und Parity-Tests abgesichert, nicht über
  Code-Sharing. Abweichungen werden dokumentiert (z. B. `S-`-Kanonisierung im
  Keymap-Spike).
- Die Yazi-Version wird in `COMPAT.md` gepinnt; bei jedem Versionssprung
  werden Daten und Zählwerte aktualisiert.
- Ein späteres Selektiv-Reuse einzelner, isolierter Algorithmen (z. B.
  Sortier-/Prioritätslogik) bleibt möglich – mit Attribution und eigenem Port.
