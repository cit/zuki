# ADR-0003: Yazi crates are not integrated (clean-room ports)

- **Status:** Accepted
- **Date:** 2026-11-05
- **Context:** M0 decision "reuse yazi crates or clean-room"
- **Affected documents:** [`PLAN.md`](../PLAN.md), [`ADR-0001`](0001-fundamental-decisions.md)

## Context

[ADR-0001](0001-fundamental-decisions.md) §6 stated that during the M0 spike it should be
checked whether `yazi-fs`, `yazi-vfs`, and `yazi-dds` can be used as libraries —
behind our own ports, without coupling to `yazi-core`/`yazi-tui`/Ratatui.

Checked were the crate dependencies of tag `v26.9.1` and
availability on crates.io.

## Finding

| Crate (v26.9.1) | Relevant dependencies | Coupling |
|---|---|---|
| `yazi-fs` | `yazi-shared`, `yazi-binding`, `yazi-ffi`, `yazi-codegen` | `yazi-shared` → `yazi-term` → `yazi-tty` (terminal events, raw mode, signal handling) |
| `yazi-vfs` | `yazi-config`, `yazi-fs`, `yazi-runner`, `yazi-sftp` | `yazi-config` → `ratatui-core`, `ratatui-widgets`, `yazi-widgets` |
| `yazi-dds` | `yazi-boot`, `yazi-fs`, `yazi-shared`, `yazi-version` | `yazi-boot` → `yazi-vfs` → `yazi-config` (i.e. Ratatui) |

Further points:

- **Version state:** on crates.io the series **26.5.6** is published,
  the target is **26.9.1**. Mixing crates.io versions with
  v26.9.1 data/behavior produces silent semantic deviations (keymap, theme,
  VFS rules).
- **License:** all crates are MIT — the decision is technical, not
  license-related.
- **API surface:** the crates are tailored to the yazi process
  (global registries, `inventory`, event-loop assumptions, terminal types).
  No stable, documented library API for third parties exists.

## Decision

`zuki` implements **its own ports** (`zuki-fs`, `zuki-vfs`, `zuki-dds`) and
adopts from yazi only:

1. **Data and formats:** default keymap, theme, icon/opener/VFS rules,
   `yazi.toml` schema, Lua plugin conventions.
2. **Behavior as reference:** sorting, filtering, path resolution, merge rules,
   DDS message formats — verified against the source of v26.9.1 and
   pinned down with fixtures.
3. **Tests/fixtures:** e.g. the keymap file with SHA-256 and the
   yazi counts as regression tests.

There is **no git/path dependency** on the yazi repository and **no
crates.io dependency** on `yazi-*`.

## Alternatives

| Alternative | Rejected because |
|---|---|
| Integrate `yazi-fs`/`yazi-vfs`/`yazi-dds` directly | pulls `yazi-term`/`yazi-tty`/Ratatui and the terminal event loop into the GTK binary |
| Git pin to `v26.9.1` instead of crates.io | does not resolve the TUI coupling, increases build/API risk |
| Integrate only `yazi-fs` | `yazi-shared` → `yazi-term` remains the back door to the terminal |
| Fork of `yazi-fs` | maintenance effort, diverging semantics, same coupling |

## Consequences

- More own implementation in M1/M2, but in return a clean, GTK-free core and
  controllable dependencies (Tokio, `serde`, `url`, `libc`/`rustix`).
- Yazi behavior is secured via fixtures and parity tests, not via code
  sharing. Deviations are documented (e.g. `S-` canonicalization in the
  keymap spike).
- The yazi version is pinned in `COMPAT.md`; on every version bump
  data and counts are updated.
- A later selective reuse of individual, isolated algorithms (e.g.
  sort/priority logic) remains possible — with attribution and its own port.
