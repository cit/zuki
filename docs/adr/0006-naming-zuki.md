# ADR-0006: Naming — Zuki

- **Status:** Accepted
- **Date:** 2026-11-28
- **Context:** Renaming before GitHub publication (supersedes the name
  decision of [`ADR-0001`](0001-fundamental-decisions.md), section 2,
  which recorded the working title "Yazi GTK" (`yzg`))
- **Affected documents:** all (project name, crate names, binary,
  configuration directory, docs)

## Context

The project ran under the working title "Yazi GTK" with the abbreviation
`yzg`. Before publication we wanted a name that (a) keeps the yazi
lineage, (b) is a word that is easy to type and pronounce in any
locale, and (c) is free on crates.io and GitHub.

Candidates checked on 2026-11-28 (crates.io API + GitHub search):

| Candidate | crates.io | GitHub | Verdict |
|---|---|---|---|
| `yazig` (yazi + G) | free | – | good, but an obvious derivative |
| `tsuki` (月) | taken (3.2k DL) | 2,889 repos | no |
| **`zuki`** | **free** | **731 repos, none in file management** | **chosen** |

`zuki` reads as the **z of yaZi** plus **uki** — the yazi thread stays
in the name without making it a derivative. Secondary reading (brand
story only): Japanese 続く (*zuku*, "to continue, to carry on") — zuki
as the carrying-on of yazi's workflow in GTK.

## Decisions

1. **Project / binary / repository name: `zuki`** (no `-gtk`
   suffix — the name stands on its own; `zuki-gtk` was
   checked and free on crates.io, but not needed).
2. Crates: `zuki-core`, `zuki-config`, `zuki-fs`, `zuki-jump`,
   `zuki-preview`, `zuki-scheduler`, `zuki-search`, `zuki-ui`,
   `zuki-zoxide` (workspace prefix `zuki`).
3. **Configuration directory: `~/.config/zuki/`**
   (`$XDG_CONFIG_HOME/zuki/`); the imported yazi directory
   (`~/.config/yazi/`) is unchanged — it belongs to upstream Yazi.
4. Smoke report prefix: `zuki-smoke:` (CI asserts it); debug prefixes
   follow (`zuki-dbg-*`).
5. i18n catalogs renamed `yzg.ftl` → `zuki.ftl`; the i18n **keys**
   keep their `y-` prefix (yazi lineage, internal identifier — a
   rename would touch every call site for no user-visible gain).
6. `ADR-0001` section 2 is superseded in its name decision only; it is
   kept as a historical record.
