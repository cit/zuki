//! Shell search via `fd` (file names) and `rg`/`ripgrep` (file contents) —
//! subprocess-based, callable synchronously; the caller decides about
//! async/backgrounding (in `yzg-ui` via the scheduler in the process lane).
//!
//! Both search paths stream back a string buffer; the UI filters
//! client-side further (substring) — a search that has already been
//! narrowed down by `fd`/`rg`.

use std::path::{Path, PathBuf};
use std::process::Command;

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
}

/// Search for files by name via `fd`.
///
/// - `cwd` is the root directory.
/// - `query` is the fd pattern (substring-regexp; we do not escape —
///   yazi leaves the pattern to the user).
/// - `hidden`: include hidden files (`--hidden` in fd).
/// - `max`: hard upper limit on hits (we stop after `max` lines).
///
/// Hides the whole subprocess aspect; a synchronous call that
/// reports stderr as text on error.
pub fn search_files_by_name(
    cwd: &Path,
    query: &str,
    hidden: bool,
    max: usize,
) -> Result<Vec<SearchHit>, SearchError> {
    let query = query.trim();
    if query.is_empty() {
        return Err(SearchError::EmptyQuery);
    }
    let mut cmd = Command::new("fd");
    cmd.current_dir(cwd);
    // --color=never keeps the parsing simple. --follow: symlink expedition.
    // --max-results instead of computing the limit ourselves.
    cmd.arg("--color=never")
        .arg("--max-results")
        .arg(max.to_string())
        .arg("--absolute-path")
        .arg("--type")
        .arg("f")
        .arg("--type")
        .arg("d");
    if hidden {
        cmd.arg("--hidden");
    }
    cmd.arg(query);

    let output = cmd
        .output()
        .map_err(|source| SearchError::Spawn { tool: "fd", source })?;

    if !output.status.success() {
        return Err(SearchError::Failed {
            tool: "fd",
            status: output.status,
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        });
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut hits = Vec::new();
    for line in stdout.lines() {
        let path = PathBuf::from(line.trim());
        if path.as_os_str().is_empty() {
            continue;
        }
        hits.push(SearchHit {
            path,
            line: 0,
            text: String::new(),
        });
    }
    Ok(hits)
}

/// Searches file contents via `rg`. Delivers line hits — `path` is
/// the file, `line` the line number (1-based), `text` the line itself.
///
/// `cwd` is taken as the search space (not the sources!).
/// `max` caps the number of result lines.
pub fn search_files_by_content(
    cwd: &Path,
    query: &str,
    max: usize,
) -> Result<Vec<SearchHit>, SearchError> {
    let query = query.trim();
    if query.is_empty() {
        return Err(SearchError::EmptyQuery);
    }
    let mut cmd = Command::new("rg");
    cmd.current_dir(cwd);
    // --color=never + --no-heading: simple line format "path:line:text".
    // --with-filename forces the file prefix even for a single file.
    // --max-count limits hits per file — we want a global limit,
    // so we do that ourselves (max lines when parsing).
    cmd.arg("--color=never")
        .arg("--no-heading")
        .arg("--with-filename")
        .arg("--line-number")
        .arg("--")
        .arg(query);
    // Explicitly search the cwd (".") — otherwise rg expects stdin when no
    // path is given.
    cmd.arg(".");

    let output = cmd
        .output()
        .map_err(|source| SearchError::Spawn { tool: "rg", source })?;

    // rg: exit code 1 = "no hits", not an error.
    if !output.status.success() && output.status.code() != Some(1) {
        return Err(SearchError::Failed {
            tool: "rg",
            status: output.status,
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        });
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut hits = Vec::new();
    for line in stdout.lines() {
        if hits.len() >= max {
            break;
        }
        // Format: <path>:<line>:<text>
        // the path itself can contain ':' → only take the first two splits;
        // the rest belongs to `text`.
        let mut parts = line.splitn(3, ':');
        let (Some(path), Some(line_no), Some(text)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let Ok(line_no) = line_no.parse::<u32>() else {
            continue;
        };
        // make cwd-relative → absolute, so the UI can open() later.
        let path_abs = cwd.join(path.trim_start_matches("./"));
        hits.push(SearchHit {
            path: path_abs,
            line: line_no,
            text: text.trim_end().to_string(),
        });
    }
    Ok(hits)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::sync::OnceLock;

    fn test_env() -> &'static PathBuf {
        static ENV: OnceLock<PathBuf> = OnceLock::new();
        ENV.get_or_init(|| {
            let dir = std::env::temp_dir().join(format!("yzg-search-test-{}", std::process::id()));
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
        let hits = search_files_by_name(dir, "alpha", false, 100).unwrap();
        assert_eq!(hits.len(), 1);
        assert!(hits[0].path.ends_with("alpha.txt"));
    }

    #[test]
    fn fd_finds_files_and_dirs() {
        let dir = test_env();
        // "sub" hits the directory itself and not gamma.py (via fd).
        let hits = search_files_by_name(dir, "sub", false, 100).unwrap();
        assert!(hits.iter().any(|h| h.path.ends_with("sub")));
    }

    #[test]
    fn fd_hidden_flag_controls_dotfile_visibility() {
        let dir = test_env();
        let without = search_files_by_name(dir, "hidden", false, 100).unwrap();
        assert!(without.is_empty());
        let with = search_files_by_name(dir, "hidden", true, 100).unwrap();
        assert_eq!(with.len(), 1);
        assert!(with[0].path.ends_with(".hidden"));
    }

    #[test]
    fn fd_empty_query_errors() {
        let dir = test_env();
        let err = search_files_by_name(dir, "", false, 100).unwrap_err();
        assert!(matches!(err, SearchError::EmptyQuery));
    }

    #[test]
    fn rg_finds_text_with_line_and_snippet() {
        let dir = test_env();
        let hits = search_files_by_content(dir, "hello", 100).unwrap();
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
    fn rg_no_match_returns_empty() {
        let dir = test_env();
        let hits = search_files_by_content(dir, "nomatchxyz", 100).unwrap();
        assert!(hits.is_empty());
    }

    #[test]
    fn rg_max_results_cap() {
        let dir = test_env();
        let all = search_files_by_content(dir, "hello", 100).unwrap();
        assert_eq!(all.len(), 3);
        let capped = search_files_by_content(dir, "hello", 2).unwrap();
        assert_eq!(capped.len(), 2);
    }

    #[test]
    fn rg_paths_are_absolute() {
        let dir = test_env();
        let hits = search_files_by_content(dir, "hello", 10).unwrap();
        for hit in hits {
            assert!(hit.path.is_absolute(), "path should be abs: {:?}", hit.path);
        }
    }

    #[test]
    fn rg_empty_query_errors() {
        let dir = test_env();
        let err = search_files_by_content(dir, "   ", 100).unwrap_err();
        assert!(matches!(err, SearchError::EmptyQuery));
    }
}
