# ADR-0005: Internationalization with Fluent

- **Status:** Accepted
- **Date:** 2026-11-19
- **Context:** UX-007 / NFR-I18N-001 (UI in English and German)
- **Affected documents:** [`REQUIREMENTS.md`](../REQUIREMENTS.md),
  [`ADR-0001`](0001-fundamental-decisions.md)

## Context

All user-visible strings were hardcoded in English. The requirements
originally named a gettext catalog. The strings are produced in several
crates, most of them GTK-free (`zuki-core` reducer, `zuki-fs`,
`zuki-preview`), and many need plural forms or a word order that differs
between languages ("Yanked 2 items" / "2 Elemente in die Zwischenablage
kopiert").

## Decisions

### 1. Fluent instead of gettext

Translations are [Fluent](https://projectfluent.org) catalogs
(`fluent-bundle`), one file per locale: `data/i18n/<locale>/zuki.ftl`.

- Plurals and variants are part of the message (select expressions), so
  the code passes numbers and locale-independent tags instead of
  assembling sentences.
- No build-time tooling (`msgfmt`, `.mo` files) and no runtime lookup
  path: the catalogs are embedded with `include_str!`, which keeps the
  single binary from ADR-0001.

### 2. The translator lives in `zuki-core`

`zuki_core::i18n` has no GTK dependency, so the reducer and the I/O crates
can translate their own strings and stay unit-testable. Error types that
reach the UI (`zuki_fs::OpError`, `FsError`) implement `Display` through
the catalog instead of `thiserror` attributes.

### 3. `en` is reference and fallback

`en` reproduces the previous strings byte for byte, so existing tests and
smoke assertions are unchanged. A key missing in `de` falls back to `en`;
a missing key or a mismatched argument renders the key itself, so the
defect is visible. Tests enforce that both catalogs have the same keys
and the same placeholders per message.

### 4. Locale selection

`language` in `config.toml` (`system` | `en` | `de`) wins over the
environment. For `system` the first variable that is set among `LC_ALL`,
`LC_MESSAGES`, `LANG` decides (POSIX precedence); every language other
than `de` resolves to `en`. The locale is fixed once at startup.

## Consequences

- fluent-rs 0.16 restrictions shape the catalogs: hyphenated keys,
  multi-line select expressions with an explicit default variant, and no
  parameterized terms (plural selects are inlined per message).
- Adding a language means adding a catalog, embedding it in
  `zuki_core::i18n` and extending `resolve_locale`.
- Out of scope: locale-dependent date/size formatting (NFR-I18N-003),
  RTL, switching the language at runtime, and translating low-level
  error details (OS errors, external tool output), the CLI help and the
  smoke report.
