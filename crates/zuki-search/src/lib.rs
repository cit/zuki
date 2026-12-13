//! Shell search via `fd` (file names) and `rg`/`ripgrep` (file contents) —
//! subprocess-based, callable synchronously; the caller decides about
//! async/backgrounding (in `zuki-ui` on a worker thread).
//!
//! Both search paths **stream** stdout line by line: the result cap
//! (`max`) kills the child as soon as enough hits arrived (instead of
//! buffering rg's full output first), and a shared cancel flag
//! (`&Arc<AtomicBool>`, set by the UI on Esc / superseding query) kills
//! the child within ~20 ms — even when the child produces no output.
//! The UI filters the hits client-side further (substring) — a search
//! that has already been narrowed down by `fd`/`rg`.

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// A hit. For `fd`, `line` is always 0 — only `path` relevant.
/// For `rg`, `line` shows the line number (1-based) and `text` contains
/// a snippet of the matching context.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchHit {
    pub path: PathBuf,
    pub line: u32,
    pub text: String,
}

#[derive(Debug, thiserror::Error)]
pub enum SearchError {
    /// fd or rg is not installed / not in the PATH.
    #[error("search tool not available: {tool}: {source}")]
    Spawn {
        tool: &'static str,
        source: std::io::Error,
    },
    /// fd/rg exited with an error code.
    #[error("{tool} exited with {status}: {stderr}")]
    Failed {
        tool: &'static str,
        status: std::process::ExitStatus,
        stderr: String,
    },
    /// Empty search term — supposed to be caught by the caller.
    #[error("empty query")]
    EmptyQuery,
    /// The caller requested cancellation (dialog closed, new query).
    /// Not an error for the user — the UI must not report it.
    #[error("search cancelled")]
    Cancelled,
    /// The search worker thread panicked (caught by `catch_unwind`).
    #[error("search panicked: {message}")]
    Panic { message: String },
}

/// Searches file names via `fd`.
///
/// - `cwd` is the root directory.
/// - `query` is the fd pattern (substring-regexp; we do not escape —
///   yazi leaves the pattern to the user).
/// - `hidden`: include hidden files (`--hidden` in fd).
/// - `max`: hard upper limit on hits (fd stops after `max` results,
///   and we stop reading at `max` lines).
/// - `cancel`: shared flag; when set, the fd child is killed and the
///   call returns [`SearchError::Cancelled`] (also checked before
///   spawning, so an already superseded query never starts).
///
/// Hides the whole subprocess aspect; a synchronous call that
/// reports stderr as text on error.
pub fn search_files_by_name(
    cwd: &Path,
    query: &str,
    hidden: bool,
    max: usize,
    cancel: &Arc<AtomicBool>,
) -> Result<Vec<SearchHit>, SearchError> {
    let query = query.trim();
    if query.is_empty() {
        return Err(SearchError::EmptyQuery);
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(SearchError::Cancelled);
    }
    let mut cmd = Command::new("fd");
    cmd.current_dir(cwd);
    // --color=never keeps the parsing simple. --follow: symlink expedition.
    // --max-results instead of computing the limit ourselves.
    // --type l: symlinks show up in the results (fd classifies them as
    // their own type, not as their target — without it they would be
    // invisible to the name search).
    cmd.arg("--color=never")
        .arg("--max-results")
        .arg(max.to_string())
        .arg("--absolute-path")
        .arg("--type")
        .arg("f")
        .arg("--type")
        .arg("l")
        .arg("--type")
        .arg("d");
    if hidden {
        cmd.arg("--hidden");
    }
    // `--`: a query starting with `-` is a pattern, not an option.
    cmd.arg("--").arg(query);

    let result = run_streaming(&mut cmd, "fd", max, cancel, |line| {
        let path = PathBuf::from(line.trim());
        if path.as_os_str().is_empty() {
            return None;
        }
        Some(SearchHit {
            path,
            line: 0,
            text: String::new(),
        })
    })?;
    if let Some(status) = result.status
        && !status.success()
    {
        return Err(SearchError::Failed {
            tool: "fd",
            status,
            stderr: result.stderr,
        });
    }
    Ok(result.hits)
}

/// Searches file contents via `rg`. Delivers line hits — `path` is
/// the file, `line` the line number (1-based), `text` the line itself.
///
/// `cwd` is taken as the search space (not the sources!).
/// `max` caps the number of result lines — rg is killed as soon as
/// `max` hits are collected, so a one-character pattern in a huge repo
/// cannot flood the reader with GB of matches.
/// `cancel`: see [`search_files_by_name`].
pub fn search_files_by_content(
    cwd: &Path,
    query: &str,
    max: usize,
    cancel: &Arc<AtomicBool>,
) -> Result<Vec<SearchHit>, SearchError> {
    let query = query.trim();
    if query.is_empty() {
        return Err(SearchError::EmptyQuery);
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(SearchError::Cancelled);
    }
    let mut cmd = Command::new("rg");
    cmd.current_dir(cwd);
    // --color=never + --no-heading: simple line format "path:line:text".
    // --with-filename forces the file prefix even for a single file.
    // The global hit limit is enforced by the streaming reader below
    // (rg has no global --max-results, only per-file --max-count).
    // --max-columns: a single line may be megabytes long (minified
    // JS) — cap it so the reader cannot allocate one huge String.
    cmd.arg("--color=never")
        .arg("--no-heading")
        .arg("--with-filename")
        .arg("--line-number")
        .arg("--max-columns")
        .arg("1024")
        .arg("--")
        .arg(query);
    // Explicitly search the cwd (".") — otherwise rg expects stdin when no
    // path is given.
    cmd.arg(".");

    let result = run_streaming(&mut cmd, "rg", max, cancel, |line| {
        // Format: <path>:<line>:<text>
        // the path itself can contain ':' → only take the first two splits;
        // the rest belongs to `text`.
        let mut parts = line.splitn(3, ':');
        let (Some(path), Some(line_no), Some(text)) = (parts.next(), parts.next(), parts.next())
        else {
            return None;
        };
        let Ok(line_no) = line_no.parse::<u32>() else {
            return None;
        };
        // make cwd-relative → absolute, so the UI can open() later.
        let path_abs = cwd.join(path.trim_start_matches("./"));
        Some(SearchHit {
            path: path_abs,
            line: line_no,
            text: text.trim_end().to_string(),
        })
    })?;
    // rg: exit code 1 = "no hits", not an error.
    if let Some(status) = result.status
        && !status.success()
        && status.code() != Some(1)
    {
        return Err(SearchError::Failed {
            tool: "rg",
            status,
            stderr: result.stderr,
        });
    }
    Ok(result.hits)
}

#[derive(Debug)]
struct StreamingResult {
    /// The child's real exit status — `None` when we killed a
    /// still-running child after reaching `max` (that status would be
    /// an artifact of the kill, not of the search).
    status: Option<std::process::ExitStatus>,
    stderr: String,
    hits: Vec<SearchHit>,
}

/// Spawns `cmd` with piped stdout/stderr and streams stdout into hits
/// until the child exits, `max` hits are collected, or `cancel` is set
/// (the child is then killed and `Cancelled` returned).
///
/// stdout is read on a side thread and polled with a 20 ms timeout, so
/// the cancel flag is observed even when the child produces no output
/// at all (a `nomatch` query in a huge tree).
fn run_streaming(
    cmd: &mut Command,
    tool: &'static str,
    max: usize,
    cancel: &Arc<AtomicBool>,
    mut on_line: impl FnMut(&str) -> Option<SearchHit>,
) -> Result<StreamingResult, SearchError> {
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|source| SearchError::Spawn { tool, source })?;
    let stdout = child.stdout.take().expect("stdout was piped");
    let stderr = child.stderr.take().expect("stderr was piped");

    // stdout → line channel. The side thread must not be read directly
    // by the main loop: `lines()` blocks, which would mask `cancel`.
    let (line_tx, line_rx) = std::sync::mpsc::channel::<Result<String, std::io::Error>>();
    let stdout_thread = std::thread::spawn(move || {
        // Byte lines + lossy UTF-8: one non-UTF-8 line (a Latin-1 file
        // name or file content) used to end `lines()` with an error that
        // was taken as EOF — the child was killed and the whole search
        // reported as failed.
        let mut reader = BufReader::new(stdout);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            match reader.read_until(b'\n', &mut buf) {
                Ok(0) => break,
                Ok(_) => {
                    while matches!(buf.last(), Some(b'\n' | b'\r')) {
                        buf.pop();
                    }
                    let line = String::from_utf8_lossy(&buf).into_owned();
                    if line_tx.send(Ok(line)).is_err() {
                        break;
                    }
                }
                Err(error) => {
                    let _ = line_tx.send(Err(error));
                    break;
                }
            }
        }
    });
    // stderr on a side thread too: a full pipe buffer would stall the
    // child; error messages are short, so draining it all is cheap.
    let stderr_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let mut reader = BufReader::new(stderr);
        let _ = reader.read_to_end(&mut buf);
        String::from_utf8_lossy(&buf).into_owned()
    });

    let mut hits = Vec::new();
    let mut saw_eof = false;
    let mut cancelled = false;
    loop {
        if cancel.load(Ordering::Relaxed) {
            cancelled = true;
            break;
        }
        match line_rx.recv_timeout(Duration::from_millis(20)) {
            Ok(Ok(line)) => {
                if let Some(hit) = on_line(&line) {
                    hits.push(hit);
                    if hits.len() >= max {
                        break;
                    }
                }
            }
            // EOF or a broken pipe: the child finished writing; its
            // real exit status comes from wait() below.
            Ok(Err(_)) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                saw_eof = true;
                break;
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
    // The child may still be running (cap reached / aborting): kill it,
    // then reap so no zombie is left behind. The reader threads finish
    // as soon as the pipes close.
    // At EOF the child is about to exit on its own: let it, so its REAL
    // status is reported (killing first raced it and turned a normal end
    // into SIGKILL = "failed"). Otherwise (cap reached, cancelled) kill.
    let status = finish_child(&mut child, saw_eof && !cancelled);
    let stderr = stderr_thread.join().unwrap_or_default();
    let _ = stdout_thread.join();
    if cancelled {
        return Err(SearchError::Cancelled);
    }
    Ok(StreamingResult {
        status,
        stderr,
        hits,
    })
}

/// Reaps the child. `ended`: it closed stdout and should exit on its
/// own — wait up to 2 s for its real status (then kill). Otherwise kill
/// it right away and report no status.
fn finish_child(child: &mut std::process::Child, ended: bool) -> Option<std::process::ExitStatus> {
    if ended {
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while std::time::Instant::now() < deadline {
            match child.try_wait() {
                Ok(Some(status)) => return Some(status),
                Ok(None) => std::thread::sleep(Duration::from_millis(10)),
                Err(_) => break,
            }
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::sync::OnceLock;

    fn idle_cancel() -> Arc<AtomicBool> {
        Arc::new(AtomicBool::new(false))
    }

    fn test_env() -> &'static PathBuf {
        static ENV: OnceLock<PathBuf> = OnceLock::new();
        ENV.get_or_init(|| {
            let dir = std::env::temp_dir().join(format!("zuki-search-test-{}", std::process::id()));
            // Clean slate, otherwise the content from the previous run remains.
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("test dir");
            // Structure:
            //   dir/
            //     alpha.txt   ("hello world")
            //     beta.md     ("goodbye rust")
            //     sub/
            //       gamma.py  ("hello from python\nsecond hello line")
            //       .hidden   ("i am hidden")
            std::fs::write(dir.join("alpha.txt"), "hello world\n").unwrap();
            std::fs::write(dir.join("beta.md"), "goodbye rust\n").unwrap();
            let sub = dir.join("sub");
            std::fs::create_dir(&sub).unwrap();
            std::fs::write(
                sub.join("gamma.py"),
                "hello from python\nsecond hello line\n",
            )
            .unwrap();
            // Hidden file
            let mut f = std::fs::File::create(sub.join(".hidden")).unwrap();
            writeln!(f, "i am hidden").unwrap();
            dir
        })
    }

    #[test]
    fn fd_finds_by_filename_substring() {
        let dir = test_env();
        let hits = search_files_by_name(dir, "alpha", false, 100, &idle_cancel()).unwrap();
        assert_eq!(hits.len(), 1);
        assert!(hits[0].path.ends_with("alpha.txt"));
    }

    #[test]
    fn fd_includes_symlinks_via_type_l() {
        // Own dir (not test_env): the shared env asserts exact hit
        // counts that a symlink would break.
        let dir = std::env::temp_dir().join(format!("zuki-search-symlink-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("alpha.txt"), "hello\n").unwrap();
        std::os::unix::fs::symlink(dir.join("alpha.txt"), dir.join("alpha-link.txt")).unwrap();
        let hits = search_files_by_name(&dir, "alpha", false, 100, &idle_cancel()).unwrap();
        let names: Vec<&str> = hits
            .iter()
            .map(|hit| hit.path.file_name().unwrap().to_str().unwrap())
            .collect();
        // Regular file AND the symlink to it: fd classifies symlinks as
        // their own type (--type l), the target stays --type f.
        assert_eq!(names.len(), 2, "hits: {names:?}");
        assert!(names.contains(&"alpha-link.txt"));
    }

    #[test]
    fn fd_finds_files_and_dirs() {
        let dir = test_env();
        // "sub" hits the directory itself and not gamma.py (via fd).
        let hits = search_files_by_name(dir, "sub", false, 100, &idle_cancel()).unwrap();
        assert!(hits.iter().any(|h| h.path.ends_with("sub")));
    }

    #[test]
    fn fd_hidden_flag_controls_dotfile_visibility() {
        let dir = test_env();
        let without = search_files_by_name(dir, "hidden", false, 100, &idle_cancel()).unwrap();
        assert!(without.is_empty());
        let with = search_files_by_name(dir, "hidden", true, 100, &idle_cancel()).unwrap();
        assert_eq!(with.len(), 1);
        assert!(with[0].path.ends_with(".hidden"));
    }

    #[test]
    fn fd_empty_query_errors() {
        let dir = test_env();
        let err = search_files_by_name(dir, "", false, 100, &idle_cancel()).unwrap_err();
        assert!(matches!(err, SearchError::EmptyQuery));
    }

    #[test]
    fn rg_finds_text_with_line_and_snippet() {
        let dir = test_env();
        let hits = search_files_by_content(dir, "hello", 100, &idle_cancel()).unwrap();
        // alpha.txt: hello world
        // gamma.py lines 1+2
        assert_eq!(hits.len(), 3);
        let paths: Vec<_> = hits
            .iter()
            .map(|h| h.path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert!(paths.contains(&"alpha.txt".into()));
        assert_eq!(
            paths.iter().filter(|p| p.as_str() == "gamma.py").count(),
            2,
            "gamma.py occupies two hits (lines 1 and 2)"
        );
        // Line numbers are correct.
        let gamma_hits: Vec<_> = hits
            .iter()
            .filter(|h| h.path.ends_with("gamma.py"))
            .collect();
        assert_eq!(gamma_hits[0].line, 1);
        assert_eq!(gamma_hits[1].line, 2);
        assert!(gamma_hits[0].text.contains("hello from python"));
    }

    #[test]
    fn rg_survives_a_non_utf8_line() {
        // A Latin-1 file among UTF-8 ones: one non-UTF-8 output line used
        // to end the read with an error -> child killed -> the whole
        // search failed (unix_wait_status 9).
        let dir = std::env::temp_dir().join(format!("zuki-rg-latin1-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("latin1.txt"), b"needle caf\xe9\n").unwrap();
        std::fs::write(dir.join("utf8.txt"), "needle café\n").unwrap();
        let result = search_files_by_content(&dir, "needle", 100, &idle_cancel());
        let _ = std::fs::remove_dir_all(&dir);
        let hits = result.expect("search must not fail on non-UTF-8 output");
        assert_eq!(hits.len(), 2, "{hits:?}");
    }

    #[test]
    fn fd_takes_a_dash_query_as_pattern() {
        let dir = std::env::temp_dir().join(format!("zuki-fd-dash-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("-H-notes.txt"), "").unwrap();
        // Without `--`, fd read "-H" as its --hidden flag, searched with
        // no pattern and listed this file too.
        std::fs::write(dir.join("other.txt"), "").unwrap();
        let result = search_files_by_name(&dir, "-H", false, 100, &idle_cancel());
        let _ = std::fs::remove_dir_all(&dir);
        let hits = result.expect("a leading dash is a pattern");
        assert_eq!(hits.len(), 1, "{hits:?}");
    }

    #[test]
    fn rg_no_match_returns_empty() {
        let dir = test_env();
        let hits = search_files_by_content(dir, "nomatchxyz", 100, &idle_cancel()).unwrap();
        assert!(hits.is_empty());
    }

    #[test]
    fn rg_max_results_cap() {
        let dir = test_env();
        let all = search_files_by_content(dir, "hello", 100, &idle_cancel()).unwrap();
        assert_eq!(all.len(), 3);
        let capped = search_files_by_content(dir, "hello", 2, &idle_cancel()).unwrap();
        assert_eq!(capped.len(), 2);
    }

    #[test]
    fn rg_paths_are_absolute() {
        let dir = test_env();
        let hits = search_files_by_content(dir, "hello", 10, &idle_cancel()).unwrap();
        for hit in hits {
            assert!(hit.path.is_absolute(), "path should be abs: {:?}", hit.path);
        }
    }

    #[test]
    fn rg_empty_query_errors() {
        let dir = test_env();
        let err = search_files_by_content(dir, "   ", 100, &idle_cancel()).unwrap_err();
        assert!(matches!(err, SearchError::EmptyQuery));
    }

    #[test]
    fn rg_streams_a_large_match_set_and_stops_at_the_cap() {
        // A file with far more matching lines than `max`: the reader
        // must stop after `max` hits (the child is killed at that point).
        let dir = std::env::temp_dir().join(format!("zuki-search-stream-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut file = std::fs::File::create(dir.join("big.txt")).unwrap();
        for i in 1..=5000 {
            writeln!(file, "needle {i}").unwrap();
        }
        drop(file);

        let hits = search_files_by_content(&dir, "needle", 10, &idle_cancel()).unwrap();
        assert_eq!(hits.len(), 10, "capped at max");
        assert_eq!(hits[0].line, 1, "streaming keeps line order");
        assert_eq!(hits[9].line, 10);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cancel_before_spawn_returns_cancelled() {
        let dir = test_env();
        let cancel = Arc::new(AtomicBool::new(true));
        let err = search_files_by_name(dir, "alpha", false, 100, &cancel).unwrap_err();
        assert!(matches!(err, SearchError::Cancelled));
        let err = search_files_by_content(dir, "hello", 100, &cancel).unwrap_err();
        assert!(matches!(err, SearchError::Cancelled));
    }

    #[test]
    fn cancel_stops_a_silent_child() {
        // A child that produces no output for 2 seconds: the cancel
        // flag (set after 50 ms) is the only way the read loop can
        // stop early — this is the zero-output case a `nomatch` query
        // in a huge tree falls into.
        let cancel = Arc::new(AtomicBool::new(false));
        let canceller = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            canceller.store(true, Ordering::Relaxed);
        });
        let started = std::time::Instant::now();
        let result = run_streaming(
            Command::new("sh").arg("-c").arg("sleep 2"),
            "test",
            100,
            &cancel,
            |_| None,
        );
        let elapsed = started.elapsed();
        let err = result.unwrap_err();
        assert!(matches!(err, SearchError::Cancelled), "got: {err:?}");
        assert!(
            elapsed < Duration::from_millis(1500),
            "cancel did not stop the child in time: {elapsed:?}"
        );
    }
}
