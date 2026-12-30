# Backlog

Ideas and open work that are not scheduled yet. Each entry says what
it is, why it would help, and what is already known about doing it, so
it can be picked up without the original discussion. Done items move to
the CHANGELOG and are removed here.

## Previews

### pcap / pcapng preview (FR-PRV-014)

Show what a network capture contains instead of the hex dump.
Discussed 2026-12-13, parked by the user.

Two ways, recommended order A then (optionally) B:

- **A — own parser in Rust (no external tool).** Read the `.pcap` /
  `.pcapng` headers and the first few hundred packets, show a summary
  plus a packet list:

  ```
  pcapng · Ethernet · 1 284 packets · 00:02:13 · 1.8 MiB

    #   time       source              destination         proto  len
    1   0.000000   192.168.1.10:51234  93.184.216.34:443   TCP    74
    2   0.012345   93.184.216.34:443   192.168.1.10:51234  TCP    74
    3   0.013001   192.168.1.10        192.168.1.1         DNS    82
  ```

  Decode only the basic layers (Ethernet, IPv4/IPv6, TCP, UDP, ICMP,
  ARP; ports; DNS by port). Bounded parser (packet cap, size cap, every
  length field checked), hermetic hand-built test fixtures, instant.
  Rendered as text, so `J`/`K` already scroll it. Candidate crates:
  `pcap-parser` (MIT/Apache) and `etherparse` (MIT/Apache) — or a small
  own reader; the formats are simple (pcap: 24-byte global header +
  16-byte record headers; pcapng: blocks with type/length).
- **B — `tshark` as an optional upgrade** (like LibreOffice for office
  files): the real Wireshark packet list with the info column (DNS
  queries, HTTP methods, TLS handshakes …), `capinfos` for the
  statistics. Needs a timeout + the loading spinner, and — like SR-8 —
  it hands untrusted files to large dissectors on hover (Wireshark
  dissectors have had CVEs with crafted captures): a `[preview] pcap`
  switch in `config.toml` and a SECURITY-REVIEW entry. Same shape as
  `zuki-preview/src/office.rs` (subprocess, process group, cancel).

### Smaller preview items (from the code review of 2026-12-13)

- Time / decompressed-bytes budget for listing big compressed tars
  (`.tar.xz` decompresses everything up to the entry cap; not
  cancellable today — pass `is_cancelled` down like office).
- Decompression-bomb guard for PNG and other loaders that do not scale
  natively (unverified risk): abort in `size-prepared` above a hard
  pixel limit.
- Office preview fallback without LibreOffice: show the zip entry list
  for odt/docx instead of the hex dump (the archive listing is
  extension-gated today).
- Playback in the preview (space plays video/audio instead of the
  still frame / waveform).

## UI

- **B8 — drag & drop semantics:** drop = move, Ctrl+drag = copy (today
  every drop copies), with a drop marker.
- **Column headers, sort by click** (README "still missing").
- **B9 — sidebar** with bookmarks, drives and the trash.
- **Session restore** (FR-SES-002): window size, open tabs, last folder.
- **Progress in the header** for running file operations (Nautilus
  style), not only in the task manager (`w`).
- **Narrow windows:** hide the preview below a width; the log shows
  `AdwBottomSheet exceeds AdwBreakpointBin height` warnings at small
  heights — check the layout.
- **Breadcrumb path bar** (clickable folder buttons) next to / instead
  of the text location bar.
- **C12 — thumbnails in the list** (with a cache), **B10 — icon view**.
- **B11 — browse into archives** like folders.

### Git information (FR-SYS-004)

Discussed 2026-12-29. Via the `git` CLI, three steps:

1. **Status:** a marker per file at the right edge of the list (`M`,
   `A`, `?`, `!` conflict; ignored files dimmed), a dot on folders with
   changes inside, branch and ahead/behind in the status bar.
2. **Diff in the preview**, toggled by a key.
3. **Stage/unstage** by key and context menu. No commit/branch/push
   (lazygit does that).

Known: `git status --porcelain=v2 --branch -z` took 4–20 ms in most of
12 local repos, 270 ms in the slowest, so it runs in the background and
the markers arrive after the list. Two catches: a foreign `.git/config`
can start programs on `git status` (`core.fsmonitor` can be overridden;
filters need a solution), so add a `config.toml` switch; and `git add`
or a commit in a terminal changes nothing in the shown folder, so
`.git` has to be watched too.

## Packaging

- **nixpkgs** pull request (`nix/package.nix` as the base), so
  `nixpkgs#zuki` works.
- **`zuki-git`** AUR package that builds `main`.
- **CI:** validate the desktop/metainfo files and build the flake.

## Structure and quality

- **Split `window.rs`** (≈ 7 300 lines) step by step into `src/window/`
  — done: `smoke.rs` (injector + report). Next, from the code review's
  plan: shared `spawn_file_task` for the 8 file tasks, `dialogs/` with
  one dialog guard for the close bookkeeping, `list_view.rs`,
  `preview_pane.rs`, `header.rs`, `worker.rs`. Verify each step with
  the smoke matrix (reports byte-identical before/after).
- **Core:** newtypes for visible position vs entry index
  (`ViewIdx`/`EntryIdx`) and a `Listing` type that owns entries,
  visibility, marks and cursor.
- **One subprocess helper** shared by preview, archive, search and
  zoxide (stdin closed, timeout, cancel, byte-safe output, process
  group).
- **CI:** `cargo deny` (licenses, duplicate versions — toml 0.9 next
  to 1.x pulls two `toml_datetime`/`winnow`), more smoke scenarios
  (extract, trash).
- **C14 — more `config.toml` options:** preview limits, default sort,
  hidden files.
- **Packaging:** AUR PKGBUILD; C15 CI on Fedora/Ubuntu.
- `office.rs` kills the process group via the `kill` binary — use
  `libc::kill` directly.

## Undecided

- Track only real navigations in zoxide (today every loaded directory).
- Remote locations (SSH/SFTP).
