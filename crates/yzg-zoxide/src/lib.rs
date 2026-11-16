//! Read and write access to the zoxide database via the
//! `zoxide` CLI subprocess. We encapsulate the calls here, so that
//! yzg-ui does not need to know pipes and parsers — and so the whole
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

use std::path::Path;
use std::process::Command;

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
/// Errors are delivered as `Err(String)` — e.g. when zoxide is not installed
/// or the call fails.
pub fn query_list(keywords: &[&str]) -> Result<Vec<ZoxideEntry>, String> {
    let mut cmd = Command::new("zoxide");
    cmd.arg("query").arg("--list").arg("--score");
    for kw in keywords {
        cmd.arg(kw);
    }
    let output = cmd
        .output()
        .map_err(|error| format!("zoxide not available: {error}"))?;
    let text = String::from_utf8_lossy(&output.stdout);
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
}
