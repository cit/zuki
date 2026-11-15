# Spike Report: Keymap Parser

- **Milestone:** M0
- **Date:** 2026-11-05
- **Status:** completed
- **Code:** [`spikes/keymap-parser/`](../spikes/keymap-parser/) (throwaway code)
- **Question:** Can Yazi 26.9.1's keymap data model (notation, sequences,
  merge rules, Which-Key) be fully modeled in Rust, and how can GTK key
  events get into it losslessly?

## 1. Setup

The spike is deliberately independent of the later product:

- **Core** (`src/key.rs`, `src/action.rs`, `src/config.rs`) depends only on
  `bitflags`, `serde`, `toml`, and `thiserror` — no GTK, no Tokio.
- **CLI** (`src/main.rs`) loads the preset and an optional user keymap, and
  prints statistics, diagnostics, the action inventory, and Which-Key
  resolutions.
- **Fixture** is the unmodified preset keymap from Yazi v26.9.1
  (SHA-256 `6308baf2…f2f6b46`, see
  [`fixtures/NOTICE.md`](../spikes/keymap-parser/fixtures/NOTICE.md)).
- **17 integration tests** run against the real preset file, not against
  synthetic mini keymaps.
- **Cross-check against the source:** The merge and platform semantics were
  additionally verified directly against `yazi-config` from v26.9.1
  (`keymap/section.rs`, `keymap/chord.rs`, `platform.rs`), not only against
  the documentation.

## 2. Data model

| Type | Meaning |
|---|---|
| `Modifiers` | Bitflags for `C-`, `A-`, `S-`, `D-` (Super) |
| `Key` | Character, special keys, `F1..F24` |
| `KeyEvent` | Key + modifier, canonically normalized |
| `Action` | Name + quoting-safe tokenized arguments |
| `Binding` | Chord (1..n keys) + 1..n actions + description + origin |
| `Context` | `mgr`, `tasks`, `spot`, `pick`, `input`, `confirm`, `cmp`, `help` |
| `TargetOs` | `all`, `linux`, `macos`, `windows`, `android`, `unix` |
| `BindingSource` | `preset`, `prepend`, `replace`, `append` for diagnostics |
| `Keymap` | Context → bindings, plus `resolve()` and `duplicates()` |

The resolution returns exact hits **and** possible continuations. This makes
Which-Key possible without a second data structure; the order matches the
binding order and thus Yazi (first hit wins).

## 3. Coverage of the real Yazi keymap

| Metric | Value |
|---|---:|
| Contexts | 8 |
| Bindings | 254 |
| of which sequences | 35 |
| individual key presses (chord keys) | 289 |
| unique actions | 58 |
| multi-action bindings | 19 |
| duplicate chords in the preset | 0 |

Distribution: `mgr` 116, `tasks` 12, `spot` 15, `pick` 10, `input` 68,
`confirm` 12, `cmp` 11, `help` 10.

All 46 distinct `<…>` notations of the preset are parsed, 120 different key
tokens in total. Sequences like `g g`, `m s`, `c C` and `, m` are correctly
composed as chord arrays.

## 4. Cross-checked Yazi semantics

Verified against the source and implemented in the spike:

1. **`keymap` replaces** the base of the context; the remaining contexts
   are left untouched.
2. **`prepend_keymap` overrides** preset bindings, **`append_keymap` fills
   only free slots**. An append to an already occupied key is discarded,
   instead of creating a duplicate entry.
3. **Slot = first two keys** of a sequence. When overriding, Yazi does not
   compare the whole chord, only this dispatch slot.
4. **`run = "noop"` frees** a key: the slot is removed, and the Noop entry
   itself does not remain in the keymap.
5. **`for`** knows `all`, `linux`, `macos`, `windows`, `android`, `unix`;
   `unix` includes Linux/macOS/Android, not Windows. If `for` is missing,
   `all` applies.
6. **`on` and `run`** accept a string or a string array. Multiple `run` entries
   are executed in sequence.
7. **Action arguments** are tokenized with single and double quotes as well
   as backslash escapes; the display re-quotes them correctly.

### Deliberate deviations

| Topic | Yazi 26.9.1 | Spike / product decision | Reason |
|---|---|---|---|
| `<S-a>` | stays `<S-a>` and is distinct from the terminal event `A` | is canonized to `A` | GTK delivers `A`; otherwise the binding would be unreachable |
| `on = "ab"` | silently takes `a` | Error, binding is skipped with a warning | Make typos visible |
| Invalid user binding | entire file fails | binding is skipped, the rest loads | the editor stays usable |
| `for = ["macos", "linux"]` | schema/source allows only a single string | array accepted as an extension | more compact configs, backwards compatible |
| Extra names like `<lt>`, `<Bslash>` | not present | accepted | readability, superset |
| Modifier order | `D-C-A-S` | `D-C-A-S` (aligned) | identical display |

## 5. GTK integration (keyval mapping)

The spike contains a GTK-free mapping between `KeyEvent` and
GDK keyvals (`to_keyval` / `from_keyval`):

- printable characters: Unicode code point as keyval, above `0xff` with
  prefix `0x01000000`;
- special keys: `0xff08` Backspace … `0xff63` Insert, `0xffff` Delete,
  `F1 = 0xffbe`;
- **Shift+Tab** arrives on X11/Wayland as `ISO_Left_Tab` (`0xfe20`) and is
  normalized to `<S-Tab>`;
- unknown keyvals yield `None` instead of a guessed key.

**Roundtrip:** All 289 key presses of the preset are converted to keyval and
back and are bit-for-bit identical. Additionally tested: `€` (Unicode prefix),
`<S-Tab>` via `ISO_Left_Tab`, rejection of invalid code points.

## 6. Measurements

| Metric | Value |
|---|---:|
| Parsing the preset (Release, incl. 254 bindings) | **0.99 ms/op** |
| Throughput | ~1,015 ops/s |
| Test run (17 tests, Debug) | 0.01 s |
| Fixture size | 21.7 KiB |

The load time occurs once at app start and is not critical. It was measured
with `--bench-load 5000` on the development machine (not statistically
secured).

## 7. Tests

Covered:

- Notation: single characters, modifiers, `S-` canonization, `<C-[>`, `<C-->`,
  `<Space>`, `<F12>`, Unicode;
- Error cases: empty, multiple characters, unknown names, missing key;
- Action tokenizer incl. quotes, escapes and errors;
- complete preset (8 contexts, 254 bindings, 35 sequences, 58 actions);
- sequence resolution, multi-action, Which-Key continuations in preset order;
- Merge: Prepend, Append, Replace, combination of all three, OS filter,
  `all`/`unix`, `noop`, invalid bindings, unknown contexts;
- Keyval roundtrip over all preset keys.

## 8. Open items for the product

1. **Action registry:** The parser validates syntax, not whether an action
   exists. In the product, a registry (name → handler, argument schema)
   must report unknown actions at load time.
2. **GTK events:** `GtkEventControllerKey` provides keyval + modifier, but
   layout/IM quirks (AltGr, Compose, Dead Keys, Caps Lock) must be really
   tested on Sway and X11 in M1. The spike shows only the pure
   keyval mapping.
3. **Key repeat:** For held arrow keys, `key-pressed` with repeat must be
   accepted; `key-released` must not trigger an action.
4. **Which-Key UI:** The data is available; the display as a `GtkPopover`
   with groups and Desc-Radix still has to be designed (wireframes).
5. **Lua keymaps:** Dynamic changes at runtime (`ya.keymap` API) are not
   part of the spike and belong to the plugin phase.
6. **Diagnostics UI:** The parser delivers structured diagnostics; in the
   product a visible list is needed (configuration error dialog).

## 9. Recommendation

The model from `config.rs` is adopted into the workspace as the
`yzg-config` crate, augmented by an action registry and configuration
diagnostics. The keyval mapping moves to the UI layer (`yzg-ui`) so that the
core stays GTK-free. The fixture is kept as a regression test; with every
Yazi version jump it is updated and the counts in the test are adjusted.
