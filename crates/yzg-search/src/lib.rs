//! Shell-Suche via `fd` (Dateinamen) und `rg`/`ripgrep` (Datei-Inhalte) —
//! subprocess-basiert, synchron aufrufbar; der Aufrufer entscheidet ueber
//! Async/Backgrounding (in `yzg-ui` via Scheduler im Process-Lane).
//!
//! Beide Suchpfade streamen einen String-Puffer zurück; das UI filtert
//! clientseitig weiter (Substring) — eine Suche, die durch `fd`/`rg`
//! bereits eingeschraenkt ist.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Ein Treffer. Bei `fd` ist `line` immer 0 — nur `path` relevant.
/// Bei `rg` zeigt `line` die Zeilennummer (1-basiert) und `text` enthält
/// einen Snippet des Matching-Kontexts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchHit {
    pub path: PathBuf,
    pub line: u32,
    pub text: String,
}

#[derive(Debug, thiserror::Error)]
pub enum SearchError {
    /// fd oder rg ist nicht installiert / nicht im PATH.
    #[error("search tool not available: {tool}: {source}")]
    Spawn {
        tool: &'static str,
        source: std::io::Error,
    },
    /// fd/rg ist mit Fehlercode beendet.
    #[error("{tool} exited with {status}: {stderr}")]
    Failed {
        tool: &'static str,
        status: std::process::ExitStatus,
        stderr: String,
    },
    /// Leerer Suchbegriff — vom Aufrufer eigentlich abgefangen.
    #[error("empty query")]
    EmptyQuery,
}

/// Suche Dateien nach Namen via `fd`.
///
/// - `cwd` ist das Wurzelverzeichnis.
/// - `query` ist das fd-Pattern (substring-regexp; wir escapen nicht —
///   yazi ueberlaesst das Pattern dem User).
/// - `hidden`: versteckte Dateien einschließen (`--hidden` in fd).
/// - `max`: harte Obergrenze an Treffern (wir stoppen nach `max` Zeilen).
///
/// Versteckt den kompletten Subprocess-Aspect; synchroner Call, der die
/// stderr beim Fehler als Text hochreicht.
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
    // --color=never hält das Parsing simpel. --follow: Symlink-Expedition.
    // --max-results statt selbst Limit reinzurechnen.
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

/// Durchsucht Datei-Inhalte via `rg`. Liefert Zeilen-Treffer — `path` ist
/// die Datei, `line` die Zeilennummer (1-basiert), `text` die Zeile selbst.
///
/// `cwd` wird als Suchraum genommen (nicht die sources!).
/// `max` deckelt die Zahl der Ergebniszeilen.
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
    // --color=never + --no-heading: einfaches Zeilen-Format "path:line:text".
    // --with-filename erzwingt Dateiprefix selbst bei einzelner Datei.
    // --max-count begrenzt hits pro Datei — wir wollen Gesamtbegrenzung,
    // das machen wir selbst (max-Zeilen beim Parsen).
    cmd.arg("--color=never")
        .arg("--no-heading")
        .arg("--with-filename")
        .arg("--line-number")
        .arg("--")
        .arg(query);
    // Explizit cwd durchsuchen (".") — sonst erwartet rg stdin wenn kein
    // Pfad angegeben ist.
    cmd.arg(".");

    let output = cmd
        .output()
        .map_err(|source| SearchError::Spawn { tool: "rg", source })?;

    // rg: ExitCode 1 = "keine Treffer", kein Fehler.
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
        // path kann selbst ':' enthalten → nur die ersten beiden Splits
        // ziehen; der Rest gehoert zu `text`.
        let mut parts = line.splitn(3, ':');
        let (Some(path), Some(line_no), Some(text)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let Ok(line_no) = line_no.parse::<u32>() else {
            continue;
        };
        // cwd-relativ → absolut machen, damit das UI spaeter open() kann.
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
            // Clean Slate, sonst bleibt der Inhalt vom vorigen Lauf.
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("test dir");
            // Struktur:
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
            // Hidden-Datei
            let mut f = std::fs::File::create(sub.join(".hidden")).unwrap();
            write!(f, "i am hidden\n").unwrap();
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
        // "sub" trifft das Verzeichnis selbst und gamma.py nicht (via fd).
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
        // gamma.py Zeile 1+2
        assert_eq!(hits.len(), 3);
        let paths: Vec<_> = hits
            .iter()
            .map(|h| h.path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert!(paths.contains(&"alpha.txt".into()));
        assert_eq!(
            paths.iter().filter(|p| p.as_str() == "gamma.py").count(),
            2,
            "gamma.py belegt zwei Treffer (Zeile 1 und 2)"
        );
        // Zeilennummern stimmen.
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
