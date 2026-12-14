# Security Review — zuki

Date: 2026-11-28 · Basis: `main` @ `94315e2` · Scope: v1 codebase
Method: code review of all untrusted-input paths + **empirical extraction tests**
(symlink-escape payloads against the installed tar/UnZip/7-Zip 26.06).

Mapped against `REQUIREMENTS.md` §3.3 (SEC-001…SEC-008) and `PLAN.md` §5.1
(shell injection, zip slip, symlink traversal, IPC, secret leaks).

## Threat model

zuki is a local, single-user file manager without network access in v1.
Untrusted inputs:

1. **Untrusted archive content** (zip slip, symlink escape, bombs).
2. **Untrusted file names on disk** (markup/shell escaping, option injection).
3. **Untrusted media/image/PDF/font files** (preview parsers).
4. **Malicious local apps** (drag & drop URI lists).

Trusted by design (user-owned, documented): `config.toml`, keymaps
(`spawn <cmd>`/`shell <cmd>` execute arbitrary commands — yazi parity),
inline `;` shell prompt (explicit user typing).

## Verified protections (with evidence)

### Shell injection (SEC-001, SEC-003) — OK

- The only `sh -c` in the codebase executes **user keymap commands**
  (`spawn`/`shell`, yazi parity). Filesystem values reaching that shell are
  environment variables: `SELECTED`/`CURRENT` are POSIX single-quote escaped
  (`zuki_ui::window::shell_quote`, `'` → `'\''`), `PWD`/`CWD` are env values
  (never shell-interpreted).
- Every other subprocess — `fd`, `rg`, `tar`, `unzip`, `7z`, `gzip`/`xz`/
  `zstd`/`bzip2`, `pdftoppm`, `pdfinfo`, `zoxide` — is spawned with separate
  argv entries, no shell.
- Archive **creation** uses `--` option separation for tar sources
  (option-like source names like `--remove-files` are safe).

### Archive extraction (SEC-002) — OK, one residual (SR-4)

- **Pre-extraction entry validation** (`zuki_fs::archive::validate_entries`):
  every entry name is checked for `..` components before any write —
  zip via `unzip -Z1`, 7z/rar via parsed `7z l -slt` (`Path = ` lines),
  tar wrappers via `tar -tf`. Leading slashes are tolerated (the tools
  strip them); a single `..` component rejects the whole archive.
- Extraction target is an **exclusively created, 0700 temp dir**
  (`.zuki-extract-<pid>`, atomic `create_dir`); all created temp dirs are
  cleaned up on failure.
- **Symlink escape, empirically verified 2026-11-28** (this machine):
  payload = symlink member `evil → <victim dir>` + member `evil/pwned.txt`.
  - GNU tar: extraction **fails** (`ENOTDIR`, RC=2), victim untouched.
  - UnZip: extraction **fails** (explicit `checkdir error`), victim untouched.
  - 7-Zip 26.06 (current release): **follows symlinks when adding**
    (stores `evil/data.txt` as a regular file — it cannot create the
    dangerous member structure locally). Extraction-side behavior for
    foreign archives containing symlink members was not testable with
    the local tool → **residual risk SR-4**.
- Single-file decompression (gz/xz/zst/bz2) writes through stdout into a
  named file inside the 0700 temp dir, with a 10-minute backstop timeout;
  partially written output is removed on failure.
- Compression refuses self-referencing archive names and sources starting
  with `-`; 10-minute timeout on the compressing tool.

### Preview parsers (SEC-006) — OK

- All previews run on scheduler worker lanes; worker bodies are wrapped in
  `catch_unwind` (a panicking preview degrades to the binary fallback, the
  process survives).
- Size caps: text 16 MiB, JSON 8 MiB, archive listing 4 GiB (**header-only**,
  no decompression), compressed-text **output** 16 MiB (streamed cap — a
  gzip bomb is truncated, not exploded), image 64 MiB file *plus* a pixel
  budget (scaled **before** decoding via `connect_size_prepared`,
  re-checked after), video/audio 16 GiB, font 32 MiB, directory listing
  500 entries.
- Timeouts: `pdftoppm` 3 s, `pdfinfo` 2 s, GStreamer probes 5 s internal
  deadline + 8 s receive bound (worker joined afterwards), compress/decompress
  10 min, zoxide queries cancellable (20 ms poll of a cancel flag, child
  killed within ~20 ms).
- PDF temp dir: per-call, exclusively created 0700, `pid`+counter naming,
  removed after use — a pre-planted symlink at the path is ineffective.
- libarchive FFI: bounded stream reads; any error falls back to the hex
  preview (never an empty/broken preview).
- GStreamer: a malicious media file can at most crash inside a GStreamer C
  plugin (SR-6, residual; mitigated by caps + deadlines).
- Office preview (added after the review, since `feat/office-preview`):
  moving the cursor onto an odt/docx/xlsx/… hands the file to
  LibreOffice (`soffice --headless --convert-to pdf`) without further
  user action. Containment: separate process in its own process group
  (killed as a group on cancel or after the 15 s timeout), private
  per-process profile in the cache dir, 256 MiB input cap, output
  written to an exclusive 0700 temp dir and renamed into the cache,
  arguments passed without a shell, absolute input paths only. Not
  verified with malicious samples: LibreOffice's macro security (no
  macros on load by default) and whether linked external content is
  fetched during conversion (SR-8).

### UI injection — OK

- Pango markup: the dynamic `set_markup` call sites (task overlay title,
  tab marker) receive either **escaped** path values
  (`glib::markup_escape_text` at all six task-label construction sites) or
  static strings. Everything else uses plain `set_text`.
- Task labels, toasts, status line, preview titles: no markup.

### File operations — OK (one fix applied, SR-1)

- `rename`: empty and separator-containing names are rejected in the core
  reducer; **since `fix/security-review`: `.`/`..` are rejected too**
  (previously `..` resolved to the grandparent directory — currently
  harmless because the rename runs with `force=false`, but a latent
  hole: a future force-overwrite would have deleted the target directory).
- `copy_tree` copies symlinks **as links** (no following → no symlink
  loops, no amplification).
- Trash restore: percent-decoded `Path=`, `..` components rejected as a
  whole, fallback-directory rules unit-tested (see AGENTS.md, trash bullet).
- Remove and empty-trash sit behind confirmation dialogs. **Overwrite
  is NOT confirmed:** `P` (`paste --force`, yazi parity) overwrites
  without a dialog — the earlier claim here was wrong. Since
  `fix/data-safety` (code review 2026-12-13, SR-9) the overwrite itself
  is safe: atomic replace (old target renamed aside, restored on
  failure), target = source → numbered copy / no-op, a folder into
  itself → refused, special files → refused, collision checks never
  follow symlinks.
- Trash: a refused trash never falls back to a permanent delete
  (SR-10).

### Requirements mapping

| Req | Status |
|---|---|
| SEC-001 shell injection | **met** (see above) |
| SEC-002 zip slip / symlink escape | **met** for tar + UnZip (empirical); 7z extraction-side = SR-4 residual |
| SEC-003 quoting-safe expansion | **met** (single-quote env contract, yazi parity) |
| SEC-004 DDS socket | **n/a** in v1 — zuki has no IPC/sockets |
| SEC-005 secrets in logs | **met** — log surface is `eprintln!` diagnostics (keymap parse errors, tool stderr with file names, smoke report); no secrets exist in v1 (no network, no credentials) |
| SEC-006 parsers with limits/timeouts/isolation | **met** (caps, deadlines, worker isolation, catch_unwind) |
| SEC-007 plugin privileges | n/a in v1 (no plugin system yet; M3 item) |
| SEC-008 cargo audit/deny | **met** (audit) — `cargo audit` 0.23.0, RUSTSEC DB 2026-11-28: **0 vulnerabilities** in 142 deps; 1 warning: `ttf-parser 0.25.1` unmaintained (RUSTSEC-2026-0192, no fixed upgrade) — accepted: pure Rust, 32 MiB cap, worker isolation. `cargo deny` = CI task (PLAN §5.2) |

## Findings

| ID | Sev | Finding | Status |
|---|---|---|---|
| SR-1 | low (latent) | Rename accepted `.`/`..` names → target resolves outside the parent dir (grandparent); a force overwrite would delete that directory | **fixed** in `fix/security-review` (reducer + 3 unit tests; UI smoke: `r` + `.`/`..` + Enter → `Invalid name`, no rename) |
| SR-2 | low | Container extraction has no size cap, no timeout, and cancellation is only observed between entries (the tool call blocks) — a huge/corrupt archive keeps the task running until the tool exits (self-DoS, explicit user action) | accepted for v1; candidate for a cap in a later pass |
| SR-3 | info | TOCTOU: the archive file could be swapped between `validate_entries` and the tool run | accepted (a local attacker with write access to the file is a higher threat class than the archive content) |
| SR-4 | info | 7z: extracting *foreign* archives that contain symlink members is untested locally (the local 7-Zip 26.06 follows links on add, so the payload cannot be produced here) | residual; 7-Zip is on a current release with upstream symlink protections — re-test if the tool changes |
| SR-5 | info | A malicious local app can drop a URI list onto zuki; GDK decodes it and zuki would **copy** that file into the cwd | accepted (copy only, local threat class) |
| SR-6 | info | GStreamer C plugins processing malicious media | accepted (caps + deadlines; inherent to the backend choice) |
| SR-8 | info | Office preview parses untrusted documents with LibreOffice on cursor hover (large C++ parser surface; macro and external-link behaviour during headless conversion not verified with malicious samples) | accepted, optional feature (absent without LibreOffice); mitigated by process isolation, timeout, size cap; opt-out `[preview] office = false` in `config.toml` (since `feat/config-office-switch`) |
| SR-9 | high | Paste/move with `force` onto the source deleted the source; a folder copied into its own subfolder nested until ENAMETOOLONG; an overwrite deleted the target before writing (lost on failure); a dangling symlink at the target was written through (outside the destination); a FIFO in a copied tree blocked the worker; compress deleted an existing file with the archive name (also on a failing request) | **fixed** in `fix/data-safety` (`zuki_fs` copy/move/rename rework + 13 regression tests, 3 of them confirmed failing on the old code) |
| SR-10 | high | `d` (trash) fell back to a **permanent delete** whenever the trash failed (removable drive without trash, permissions) — silently, with a success toast | **fixed** in `fix/data-safety` (`zuki_fs::move_to_trash`, no fallback; error toast says nothing was deleted) |
| SR-7 | info | `cargo audit` run: 0 vulnerabilities; `ttf-parser` unmaintained warning (no fixed upgrade — accepted); `cargo deny` + CI wiring outstanding | **done**: `cargo audit` runs in CI since `chore/ci-hardening` (fails on vulnerabilities; it immediately found 3 in serde_json 1.0.154 — updated to 1.0.157, plus yanked serde/pin-project-lite); `cargo deny` still open |

## Reproducing the symlink-escape tests

```sh
# tar payload (GNU tar refused, RC=2, victim untouched):
python3 - <<'EOF'
import tarfile, io
V="/tmp/victim"                      # dir with data.txt
with tarfile.open("evil2.tar","w") as t:
    ti=tarfile.TarInfo("evil"); ti.type=tarfile.SYMTYPE; ti.linkname=V
    t.addfile(ti)
    ti2=tarfile.TarInfo("evil/pwned.txt"); ti2.size=6
    t.addfile(ti2, io.BytesIO(b"pwned\n"))
EOF
mkdir out && tar -xf evil2.tar -C out   # → "evil/pwned.txt: … Ist kein Verzeichnis", RC=2

# zip payload (UnZip refused with "checkdir error"):
python3 - <<'EOF'
import zipfile
with zipfile.ZipFile("evil.zip","w") as z:
    zi=zipfile.ZipInfo("evil"); zi.create_system=3
    zi.external_attr=0xA0000000|(0o777<<16)
    z.writestr(zi, b"/tmp/victim")
    z.writestr("evil/pwned.txt", b"pwned\n")
EOF
mkdir out && unzip -q evil.zip -d out   # → "checkdir error: evil exists but is not directory", RC=2
```
