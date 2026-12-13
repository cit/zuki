//! Read and write access to the zoxide database via the
//! `zoxide` CLI subprocess. We encapsulate the calls here, so that
//! zuki-ui does not need to know pipes and parsers — and so the whole
//! thing can be tested in isolation with test fixtures instead of a real zoxide.
//!
//! Design decisions:
//!
//! - **`zoxide query --list --score [keywords]`** delivers per line
//!   `<float> <absolute path>`. We parse tolerantly (score optional) —
//!   that makes us robust against version differences.
//! - **`zoxide add <path>`** is submitted asynchronously after every directory
//!   navigation; we swallow errors (zoxide uninstalled,
//!   exclude list applies, BFD) and only report them to the user on explicit
//!   call.
//! - No caching: zoxide is fast (subprocess start ~10–20 ms), an
//!   intermediate cache would undermine the auto-add semantics.

use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// A hit from `zoxide query --list --score`.
#[derive(Debug, Clone, PartialEq)]
pub struct ZoxideEntry {
    /// zoxide "frecency" score (higher = more relevant). Can be `None`,
    /// when the call ran without `--score` (compatibility path).
    pub score: Option<f64>,
    /// Absolute path from the database.
    pub path: String,
}

impl ZoxideEntry {
    /// Compact display for the UI: score rounded, path as the rest.
    pub fn display_label(&self) -> String {
        match self.score {
            Some(score) if score > 0.0 => format!("{:.1}  {}", score, self.path),
            _ => self.path.clone(),
        }
    }
}

/// Parses the output of `zoxide query --list --score`. The format since
/// zoxide 0.9 is `<score> <path>`, but we tolerate lines without a
/// score (pure paths, from `--list` without `--score`).
pub fn parse_query_output(text: &str) -> Vec<ZoxideEntry> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| {
            // Format: "<score> <path>" — the score ends at the first space,
            // the rest is the path. We trim the line on both sides first,
            // then split at the first whitespace.
            if let Some(space_idx) = line.find(' ') {
                let (left, right) = line.split_at(space_idx);
                if let Ok(score) = left.trim().parse::<f64>() {
                    return ZoxideEntry {
                        score: Some(score),
                        path: right.trim_start().to_string(),
                    };
                }
            }
            // No parseable score: whole line as path.
            ZoxideEntry {
                score: None,
                path: line.to_string(),
            }
        })
        .collect()
}

/// Lists all known directories from the zoxide database that match
/// the given `keywords`. With empty keywords the full
/// list comes back (sorted descending by score).
///
/// `cancel`: shared flag set by the UI when the prompt is closed or a
/// newer query supersedes this one — the zoxide child is killed within
/// ~20 ms (also checked before spawning).
///
/// Errors are delivered as `Err(String)` — e.g. when zoxide is not
/// installed or the call fails.
pub fn query_list(keywords: &[&str], cancel: &Arc<AtomicBool>) -> Result<Vec<ZoxideEntry>, String> {
    query_list_program(Path::new("zoxide"), keywords, cancel)
}

/// `query_list` with an explicit zoxide binary — the public wrapper
/// passes the plain name (PATH lookup), tests pass a fixture script.
fn query_list_program(
    program: &Path,
    keywords: &[&str],
    cancel: &Arc<AtomicBool>,
) -> Result<Vec<ZoxideEntry>, String> {
    if cancel.load(Ordering::Relaxed) {
        return Err("zoxide query cancelled".to_string());
    }
    let mut cmd = Command::new(program);
    cmd.arg("query").arg("--list").arg("--score");
    // `--`: a keyword starting with `-` is a keyword, not an option.
    cmd.arg("--");
    for kw in keywords {
        cmd.arg(kw);
    }
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|error| format!("zoxide not available: {error}"))?;
    let stdout = child.stdout.take().expect("stdout was piped");
    let stderr = child.stderr.take().expect("stderr was piped");

    // Stream stdout line by line (the database listing can be long),
    // observing `cancel` via a 20 ms poll timeout even when the child
    // is silent.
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
    let stderr_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let mut reader = BufReader::new(stderr);
        let _ = reader.read_to_end(&mut buf);
        String::from_utf8_lossy(&buf).into_owned()
    });

    let mut text = String::new();
    let mut cancelled = false;
    let mut ended = false;
    loop {
        if cancel.load(Ordering::Relaxed) {
            cancelled = true;
            break;
        }
        match line_rx.recv_timeout(std::time::Duration::from_millis(20)) {
            Ok(Ok(line)) => {
                text.push_str(&line);
                text.push('\n');
            }
            Ok(Err(_)) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                ended = true;
                break;
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
    // At EOF let zoxide exit on its own (its real status); killing first
    // raced it into SIGKILL = a reported failure. Cancelled: kill.
    let mut status = None;
    if ended && !cancelled {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while std::time::Instant::now() < deadline {
            match child.try_wait() {
                Ok(Some(exit)) => {
                    status = Some(exit);
                    break;
                }
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(10)),
                Err(_) => break,
            }
        }
    }
    if status.is_none() {
        let _ = child.kill();
        status = child.wait().ok();
    }
    let stderr = stderr_thread.join().unwrap_or_default();
    let _ = stdout_thread.join();
    if cancelled {
        return Err("zoxide query cancelled".to_string());
    }
    // Consistent with the fd/rg wrappers: a non-zero exit is an error
    // (fd: any non-zero; rg: non-zero except 1 = "no hits"). zoxide
    // exits 0 on no match and on an empty database (verified on
    // 0.10.0), so there is no "no hits" code to tolerate here — a
    // non-zero exit is a real failure (crash, bad DB, …) and must not
    // surface as a silent "no matches".
    if !status.is_some_and(|status| status.success()) {
        let detail = if stderr.trim().is_empty() {
            String::new()
        } else {
            format!(": {}", stderr.trim())
        };
        let status = status.map_or_else(|| "without status".to_string(), |s| s.to_string());
        return Err(format!("zoxide query exited {status}{detail}"));
    }
    Ok(parse_query_output(&text))
}

/// Registers `path` in the zoxide database ("add"). Errors are
/// deliberately swallowed and only reported as a string — the caller
/// decides whether to show a toast/status.
pub fn add(path: &Path) -> Result<(), String> {
    let output = Command::new("zoxide")
        .arg("add")
        .arg(path.as_os_str())
        .output()
        .map_err(|error| format!("zoxide add failed: {error}"))?;
    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        Err(format!(
            "zoxide add exited {}: {}",
            output.status,
            stderr.trim()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_query_with_scores() {
        let sample = "9999.0 /home/cit/Notizen/org-roam\n 895.9 /home/cit/Downloads\n";
        let entries = parse_query_output(sample);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].score, Some(9999.0));
        assert_eq!(entries[0].path, "/home/cit/Notizen/org-roam");
        assert_eq!(entries[1].score, Some(895.9));
        assert_eq!(entries[1].path, "/home/cit/Downloads");
    }

    #[test]
    fn parse_query_without_scores() {
        let sample = "/home/cit/Notizen/org-roam\n/home/cit/Downloads\n";
        let entries = parse_query_output(sample);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].score, None);
        assert_eq!(entries[0].path, "/home/cit/Notizen/org-roam");
    }

    #[test]
    fn parse_query_tolerates_paths_with_spaces() {
        let sample = "12.3 /home/user/My Documents\n";
        let entries = parse_query_output(sample);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].score, Some(12.3));
        assert_eq!(entries[0].path, "/home/user/My Documents");
    }

    #[test]
    fn parse_query_skips_empty_lines() {
        let sample = "\n12.3 /tmp\n\n";
        let entries = parse_query_output(sample);
        assert_eq!(entries.len(), 1);
    }

    #[test]
    fn display_label_formats_score_compactly() {
        let e = ZoxideEntry {
            score: Some(895.87),
            path: "/home/x".into(),
        };
        assert_eq!(e.display_label(), "895.9  /home/x");
        let e2 = ZoxideEntry {
            score: None,
            path: "/home/x".into(),
        };
        assert_eq!(e2.display_label(), "/home/x");
    }

    #[test]
    fn query_list_cancel_before_spawn_errors() {
        let cancel = Arc::new(AtomicBool::new(true));
        let err = query_list(&[], &cancel).unwrap_err();
        assert!(err.contains("cancelled"), "got: {err}");
    }

    /// The three fake-zoxide scripts shared by the fixture tests.
    ///
    /// Written ONCE per test process, before any fixture test spawns:
    /// a `fs::write` (open O_TRUNC) of one tmpfs file concurrent with
    /// the execve of ANOTHER tmpfs script intermittently fails the
    /// execve with ETXTBSY ("Text file busy") — reproduced at ~2 %
    /// with three concurrent write+exec workers on kernel
    /// 7.3.6-arch1 / tmpfs /tmp (2026-11-28, the race spans the
    /// whole mount, not just one directory). The old pattern
    /// (each test writing its script right before its spawn) is
    /// exactly that overlap, and it flaked the suite.
    static FIXTURES: std::sync::OnceLock<[std::path::PathBuf; 3]> = std::sync::OnceLock::new();

    fn fixture_zoxides() -> &'static [std::path::PathBuf; 3] {
        FIXTURES.get_or_init(|| {
            let dir = std::env::temp_dir().join(format!("zuki-zoxide-test-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let write = |name: &str, body: &str| -> std::path::PathBuf {
                let path = dir.join(name);
                std::fs::write(&path, body).unwrap();
                use std::os::unix::fs::PermissionsExt;
                let mut perm = std::fs::metadata(&path).unwrap().permissions();
                perm.set_mode(0o755);
                std::fs::set_permissions(&path, perm).unwrap();
                path
            };
            [
                write(
                    "fake-zoxide-ok",
                    "#!/bin/sh\necho '12.5 /tmp/fake-a'\necho '3.2 /tmp/fake-b'\n",
                ),
                write(
                    "fake-zoxide-fail",
                    "#!/bin/sh\necho '12.5 /tmp/fake-a'\necho 'db corrupt' >&2\nexit 3\n",
                ),
                write("fake-zoxide-crash", "#!/bin/sh\nexit 139\n"),
            ]
        })
    }

    /// `query_list_program` with one retry for ETXTBSY: the fixture
    /// exec can still hit "Text file busy" when an UNRELATED process
    /// writes to the same tmpfs mount while the child is exec'ing
    /// (the in-process write phase is serialised by `FIXTURES`;
    /// external writers are not). One retry after a short pause.
    fn query_fixture(
        program: &Path,
        keywords: &[&str],
        cancel: &Arc<AtomicBool>,
    ) -> Result<Vec<ZoxideEntry>, String> {
        match query_list_program(program, keywords, cancel) {
            Err(err) if err.contains("Text file busy") => {
                std::thread::sleep(std::time::Duration::from_millis(50));
                query_list_program(program, keywords, cancel)
            }
            other => other,
        }
    }

    #[test]
    fn query_list_fixture_success_parses_entries() {
        let program = &fixture_zoxides()[0];
        let cancel = Arc::new(AtomicBool::new(false));
        let entries = query_fixture(program, &["kw"], &cancel).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].score, Some(12.5));
        assert_eq!(entries[0].path, "/tmp/fake-a");
        assert_eq!(entries[1].score, Some(3.2));
        assert_eq!(entries[1].path, "/tmp/fake-b");
    }

    #[test]
    fn query_list_fixture_nonzero_exit_is_error() {
        // zoxide exits 0 on no match and on an empty database (checked
        // on 0.10.0) — a non-zero exit is a real failure and must not
        // surface as a silent "no matches".
        let program = &fixture_zoxides()[1];
        let cancel = Arc::new(AtomicBool::new(false));
        let err = query_fixture(program, &[], &cancel).unwrap_err();
        assert!(err.contains("exited"), "got: {err}");
        assert!(err.contains("db corrupt"), "got: {err}");
    }

    #[test]
    fn query_list_fixture_nonzero_exit_without_stderr_is_error() {
        // The old tolerance (non-zero + empty stderr = Ok) would have
        // hidden crashes; it is now an error like in the fd/rg wrappers.
        let program = &fixture_zoxides()[2];
        let cancel = Arc::new(AtomicBool::new(false));
        let err = query_fixture(program, &[], &cancel).unwrap_err();
        assert!(err.contains("exited"), "got: {err}");
    }
}
