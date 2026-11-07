//! fzf-artige Datei-/Ordner-Suche im aktuellen Verzeichnis-Baum.
//!
//! Yazi-Parität für die `z`-Taste („jump to file/directory via fzf"): wir
//! traversieren die cwd (und Unter-Ordner) via `ignore::Walk` — das
//! respektiert `.gitignore`, `.ignore`, `.git/info/exclude` und versteckte
//! Dateien (letztere schalten wir manuell). Das UI filtert dann weiter
//! clientseitig — mit Scores und Prefetch.
//!
//! Entscheidungen:
//!
//! - **klein halten**: keine Score-Berechnung hier, nur Listen-Lieferung.
//!   Scoring/Fuzzy passiert im UI, wo wir instant-feedback filtern können,
//!   ohne bei jeder Taste den Baum neu zu walken.
//! - **keine Pipes zu externem fzf**: wir bauen den Dialog nativ in yzg, da
//!   das einheitlicher aussieht und Feature-Parität mit zoxide erlaubt
//!   (Live-Query, Tastatur, Scrollen).
//! - **ABBRECHBAR**: bei sehr grossen Bäumen (z. B. /usr/share) canceln wir
//!   Walker per channel-aborted, sobald der User weiter tippt oder den
//!   Dialog schließt. Der Job lebt auf der Scheduler-Process-Lane, nicht
//!   im Main-Thread.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ignore::WalkBuilder;

/// Ein Treffer aus dem Subtree-Walk.
#[derive(Debug, Clone, PartialEq)]
pub struct JumpEntry {
    /// Absoluter Pfad.
    pub path: PathBuf,
    /// Ob Verzeichnis — relevant für die Icon-Auswahl.

    pub is_dir: bool,
}

impl JumpEntry {
    /// Präsentationszeile für die UI. Wir zeigen den *relativen* Pfad ab
    /// der Such-wurzel, damit die Zeile kompakt bleibt.
    pub fn display_label(&self, root: &Path) -> String {
        let rel = self
            .path
            .strip_prefix(root)
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| self.path.display().to_string());
        if self.is_dir {
            format!("{rel}/")
        } else {
            rel
        }
    }
}

/// Startet einen asynchronen Subtree-Walk. Wird vom UI-Thread per `Walker`
/// zurückgegeben; der UI sendet regelmäßig `poll` (oder wrappt das in eine
/// glib-Idle-Loop), um Treffer abzuholen, ohne zu blockieren.
///
/// Das laufende Walk ist via `cancel()` sofort abbrechbar. Ein neuer Query
/// startet einfach einen neuen Walker-Durchlauf, das alte cancelt.
pub struct JumpWalker {
    /// Empfänger der Treffer aus dem Hintergrund-Thread.
    rx: std::sync::mpsc::Receiver<JumpEntry>,
    /// Cancel-Flag für den Walker-Thread.
    cancel: Arc<AtomicBool>,
    /// Root für relative Pfad-Anzeige.
    root: PathBuf,
    /// `true`, wenn der Thread fertig ist (oder abgebrochen).
    finished: Arc<AtomicBool>,
}

impl JumpWalker {
    /// Start walking `root`. Hidden-Dateien werden mitgenommen (yazi-Parität:
    /// das fzf-Plugin in yazi ignoriert .gitignore nicht strikt), aber
    /// `.git`-Ordner überspringen wir — sie sind nie das Sprungziel.
    pub fn start(root: PathBuf) -> Self {
        let (tx, rx) = std::sync::mpsc::channel::<JumpEntry>();
        let cancel = Arc::new(AtomicBool::new(false));
        let finished = Arc::new(AtomicBool::new(false));
        let cancel_thread = cancel.clone();
        let finished_thread = finished.clone();
        let root_thread = root.clone();

        std::thread::spawn(move || {
            let walker = WalkBuilder::new(&root_thread)
                // .gitignore u. a. respektieren — das will man fast immer.
                .git_ignore(true)
                .git_global(true)
                .git_exclude(true)
                .ignore(true)
                .parents(true)
                // Versteckte Dateien mitnehmen. Default: ignore-crate
                // überspringt Punkt-Dateien — das will yazi-Nutzer nicht
                // (man kann immer noch C-n/C-p auf Sichtbare einschränken).
                .hidden(false)
                // .git selbstüberspringen: nie Sprungziel, spart massiv IO
                // bei Repositories.
                .filter_entry(|entry| {
                    !entry
                        .file_name()
                        .to_str()
                        .map(|name| name == ".git")
                        .unwrap_or(false)
                })
                // Symbolische Links nicht folgen — sonst gibt es Cycles
                // (z. B. node_modules -> ../shared).
                .follow_links(false)
                .build();

            for item in walker {
                if cancel_thread.load(Ordering::Relaxed) {
                    break;
                }
                let Ok(entry) = item else {
                    continue;
                };
                let path = entry.path().to_path_buf();
                // Root selbst nicht listen — wir springen immer zu
                // Unterverzeichnissen.
                if path == root_thread {
                    continue;
                }
                let is_dir = entry.file_type().map(|ft| ft.is_dir()).unwrap_or(false);
                if tx.send(JumpEntry { path, is_dir }).is_err() {
                    break;
                }
            }
            finished_thread.store(true, Ordering::Relaxed);
        });

        Self {
            rx,
            cancel,
            root,
            finished,
        }
    }

    /// Holt alle bisher eingelaufenen Treffer (poll, ohne blockieren). Gibt
    /// `true` zurück, wenn der Thread fertig ist (kein weiteres poll nötig).
    pub fn drain_into(&self, sink: &mut Vec<JumpEntry>) -> bool {
        while let Ok(entry) = self.rx.try_recv() {
            sink.push(entry);
        }
        self.finished.load(Ordering::Relaxed)
    }

    /// Root für die relative Pfad-Anzeige.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Bricht den Walker ab (idempotent). Muss vom UI-Thread nicht awaited
    /// werden; der Thread räumt sich innerhalb eines Walk-Steps selbst ab.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl Drop for JumpWalker {
    fn drop(&mut self) {
        self.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{create_dir_all, write};
    use std::sync::mpsc::RecvTimeoutError;
    use std::time::{Duration, Instant};

    fn make_tree() -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "yzg-jump-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        create_dir_all(root.join("a/b/c")).unwrap();
        create_dir_all(root.join("docs")).unwrap();
        write(root.join("a/readme.md"), b"x").unwrap();
        write(root.join("docs/note.txt"), b"x").unwrap();
        root
    }

    #[test]
    fn walk_delivers_all_files_and_dirs() {
        let root = make_tree();
        let walker = JumpWalker::start(root.clone());
        let mut entries = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if walker.drain_into(&mut entries) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let paths: Vec<_> = entries.iter().filter_map(|e| e.path.strip_prefix(&root).ok().map(|p| p.to_path_buf())).collect();
        // Erwartet: a, a/b, a/b/c, a/readme.md, docs, docs/note.txt
        assert!(paths.iter().any(|p| p.ends_with("a/b/c")));
        assert!(paths.iter().any(|p| p.ends_with("a/readme.md")));
        assert!(paths.iter().any(|p| p.ends_with("docs/note.txt")));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn display_label_is_relative_to_root() {
        let root = Path::new("/tmp/x");
        let entry = JumpEntry {
            path: PathBuf::from("/tmp/x/foo/bar"),
            is_dir: true,
        };
        assert_eq!(entry.display_label(root), "foo/bar/");
        let f = JumpEntry {
            path: PathBuf::from("/tmp/x/foo.txt"),
            is_dir: false,
        };
        assert_eq!(f.display_label(root), "foo.txt");
    }

    #[test]
    fn cancel_stops_walker() {
        // Auf /usr/share (sehr groß) starten; brechen sofort ab.
        let walker = JumpWalker::start(PathBuf::from("/usr"));
        walker.cancel();
        // Walker sollte innerhalb kurzer Zeit aufhören, Treffer zu schicken.
        std::thread::sleep(Duration::from_millis(50));
        let mut received = Vec::new();
        let done = walker.drain_into(&mut received);
        // Wir tolerieren, dass done=false ist (Thread braucht ggf. noch
        // Zeit), muss aber garantiert nach spätestens 2s fertig sein.
        if !done {
            let deadline = Instant::now() + Duration::from_secs(2);
            let mut any = Vec::new();
            while Instant::now() < deadline {
                if walker.drain_into(&mut any) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            // Nach 2s muss es vorbei sein.
            assert!(walker.drain_into(&mut any), "walker did not stop in 2s");
        }
    }

    #[test]
    fn walker_does_not_block_when_receiver_dropped() {
        // Wenn der UI-Thread den Walker-Drop, sollen keine Panics auftreten.
        let walker = JumpWalker::start(PathBuf::from("/usr/share"));
        drop(walker);
        // Kurz warten; es sollte keine zombie Threads geben.
        std::thread::sleep(Duration::from_millis(50));
    }
}
