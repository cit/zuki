# ADR-0001: Fundamental Decisions for Yazi GTK

- **Status:** Accepted
- **Date:** 2026-11-05
- **Context:** Initial planning, before M0
- **Affected documents:** [`PLAN.md`](../PLAN.md), [`REQUIREMENTS.md`](../REQUIREMENTS.md)

## Context

The goal is a native GTK4 file manager with the functional scope of
Yazi 26.9.1. Before the first product code, the stack, compatibility
level, platform focus, and license must be settled, as they strongly
influence the architecture and milestones.

## Decisions

### 1. Stack: Rust + gtk4-rs + libadwaita

Rust (Edition 2024) with gtk4-rs 0.11, libadwaita, Tokio/`async-channel`,
`serde`/`toml`/`toml_edit`, `mlua` (Lua 5.5), `tracing`, and `clap`.

**Rationale:** Yazi's performance is built on asynchronous I/O and worker
pools; Rust mirrors this directly. `mlua` enables plugin compatibility,
gtk4-rs provides native GIO/GVfs/GSettings/Flatpak integration, and a
single binary has no runtime dependency.

**Alternatives:** Python/PyGObject (faster prototype, but GIL/async,
performance, and packaging drawbacks), Vala (smaller ecosystem), C++/gtkmm
(more effort, weaker memory safety), Yazi fork with a GTK frontend
(tight coupling to Ratatui/TUI).

### 2. Name: Working title "Yazi GTK" (`yzg`)

The name remains a working title. A trademark/name check happens before M3;
until then, renaming of crates and binary is allowed.

### 3. Configuration: own directory with import

Primary `$XDG_CONFIG_HOME/yazi-gtk/`; additionally the app optionally reads
`yazi.toml`, `keymap.toml`, `theme.toml`, `vfs.toml`, and `init.lua` from
`$XDG_CONFIG_HOME/yazi/`. An import assistant takes over existing configs
with a preview. App-specific options live in `yazi-gtk.toml`.

**Rationale:** No write conflicts with a parallel Yazi installation; full
control over app options; compatibility stays opt-in.

### 4. Plugin parity: functionally compatible + new GTK UI API

Function plugins (`entry`), previewers (`peek`/`seek`), preloaders
(`preload`), and `init.lua` are kept largely Yazi-compatible, including a
`ya.*` subset. UI plugins that draw via Ratatui are not supported 1:1;
instead, there is a declarative GTK UI API (`ui.box`, `ui.label`,
`ui.image`, `ui.list`, `ui.button`). No raw GTK access from Lua.

**Rationale:** Large practical intersection with substantially lower effort
and better fault isolation. Unsupported APIs return clear errors.

### 5. Platforms: Linux first

Primarily Linux with Wayland and X11. Windows/macOS are possible after 1.0;
the architecture stays portable, but M1–M3 are not burdened by platform
porting.

### 6. Yazi crates: spike instead of upfront commitment

The M0 spike checks whether `yazi-fs`, `yazi-vfs`, and `yazi-dds` can be
used cleanly as libraries. If yes, they are used behind own ports
(`yzg-fs`, `yzg-vfs`, `yzg-dds`). The public API remains independent; no
coupling to `yazi-core`, `yazi-tui`, or Ratatui.

**Result (2026-11-05):** The crates pull in `yazi-term`/`yazi-tty`/Ratatui
and are only available on crates.io in 26.5.6. Decision: clean-room ports,
see [ADR-0003](0003-yazi-crates.md).

### 7. M1 preview: text/image/folder/JSON/binary

PDF, archive, and video follow in M2. M1 focuses on a fast, reliable daily
driver and avoids backend risks in the MVP.

### 8. License: MIT with attribution

The project is MIT. Adopted Yazi data (default keymap, theme, icon, and
opener rules) is attributed with copyright/license notice.

## Consequences

- The Cargo workspace is built around `yzg-*` crates; GTK stays out of
  `yzg-core` and the service crates.
- The parity harness loads Yazi's default configs; non-implementable items
  land in `unsupported.toml` with justification.
- UI plugins need their own documentation and examples; Yazi UI plugins are
  tracked as "not 1:1" in the compatibility matrix.
- The CI matrix starts with Arch and Ubuntu 24.04 (GTK minimum version),
  Wayland and X11.
- Before 1.0, a name/trademark check and the Flatpak app ID must be planned.

## Remaining Detail Decisions

- final product name and trademark check,
- Flatpak app ID and desktop file name,
- cache quota and RAM budget in detail,
- feature gates for GTK versions beyond 4.14.
