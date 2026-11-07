//! Lesender und schreibender Zugriff auf die zoxide-Datenbank über den
//! `zoxide`-CLI-Subprozess. Wir kapseln die Aufrufe hier, damit
//! yzg-ui keine Pipes und Parser kennen muss — und damit das Ganze
//! isoliert mit Test-Fixtures statt echtem zoxide getestet werden kann.
//!
//! Design-Entscheidungen:
//!
//! - **`zoxide query --list --score [keywords]`** liefert pro Zeile
//!   `<float> <absoluter Pfad>`. Wir parsen tolerant (Score optional) —
//!   das macht uns robust gegen Versionsunterschiede.
//! - **`zoxide add <path>`** wird nach jeder Verzeichnis-Navigation
//!   asynchron abgesetzt; Fehler schlucken wir (zoxide deinstalliert,
//!   Exclude-Liste greift, BFD) und melden sie nur dem User bei explizitem
//!   Aufruf.
//! - Kein Caching: zoxide ist schnell (Subprozess-Start ~10–20 ms), ein
//!   Zwischen-Cache würde die Auto-Add-Semantik hintergehen.

use std::path::Path;
use std::process::Command;

/// Ein Treffer aus `zoxide query --list --score`.
#[derive(Debug, Clone, PartialEq)]
pub struct ZoxideEntry {
    /// zoxide „frecency“-Score (höher = relevanter). Kann `None` sein,
    /// wenn der Aufruf ohne `--score` lief (Kompatibilitätspfad).
    pub score: Option<f64>,
    /// Absoluter Pfad aus der Datenbank.
    pub path: String,
}

impl ZoxideEntry {
    /// Kompakte Anzeige für die UI: Score gerundet, Pfad als Rest.
    pub fn display_label(&self) -> String {
        match self.score {
            Some(score) if score > 0.0 => format!("{:.1}  {}", score, self.path),
            _ => self.path.clone(),
        }
    }
}

/// Parst die Ausgabe von `zoxide query --list --score`. Das Format seit
/// zoxide 0.9 ist `<score> <path>`, wir tolerieren aber auch Zeilen ohne
/// Score (reine Pfade, von `--list` ohne `--score`).
pub fn parse_query_output(text: &str) -> Vec<ZoxideEntry> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| {
            // Format: "<score> <path>" — Score endet am ersten Space,
            // Rest ist der Pfad. Wir trimmen die Zeile erst beidseitig,
            // dann splitten am ersten Whitespace.
            if let Some(space_idx) = line.find(' ') {
                let (left, right) = line.split_at(space_idx);
                if let Ok(score) = left.trim().parse::<f64>() {
                    return ZoxideEntry {
                        score: Some(score),
                        path: right.trim_start().to_string(),
                    };
                }
            }
            // Kein parsebarer Score: gesamte Zeile als Pfad.
            ZoxideEntry {
                score: None,
                path: line.to_string(),
            }
        })
        .collect()
}

/// Listet alle bekannten Verzeichnisse aus der zoxide-Datenbank, die auf
/// die gegebenen `keywords` matchen. Bei leeren Keywords kommt die volle
/// Liste (absteigend nach Score sortiert).
///
/// Fehler liefert `Err(String)` — etwa wenn zoxide nicht installiert ist
/// oder der Aufruf fehlschlägt.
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

/// Trägt `path` in die zoxide-Datenbank ein („add“). Fehler werden
/// bewusst geschluckt und nur als String gemeldet — der Aufrufer
/// entscheidet, ob er Toast/Status zeigen will.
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
