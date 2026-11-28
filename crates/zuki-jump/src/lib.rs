//! fzf-style file/folder search in the current directory tree.
//!
//! Yazi parity for the `z` key ("jump to file/directory via fzf"): we
//! traverse the cwd (and sub-folders) via `ignore::Walk` — this
//! respects `.gitignore`, `.ignore`, `.git/info/exclude` and hidden
//! files (the latter we enable manually). The UI then filters further
//! client-side — with scores and prefetch.
//!
//! Decisions:
//!
//! - **keep it small**: no score computation here, only list delivery.
//!   Scoring/fuzzy happens in the UI, where we can filter with instant
//!   feedback, without re-walking the tree on every key.
//! - **no pipes to external fzf**: we build the dialog natively in zuki,
//!   since that looks more consistent and allows feature parity with
//!   zoxide (live query, keyboard, scrolling).
//! - **CANCELLABLE**: for very large trees (e.g. /usr/share) we cancel the
//!   walker per channel abort as soon as the user keeps typing or closes
//!   the dialog. The job lives on the scheduler process lane, not on the
//!   main thread.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ignore::WalkBuilder;

/// A hit from the subtree walk.
#[derive(Debug, Clone, PartialEq)]
pub struct JumpEntry {
    /// Absolute path.
    pub path: PathBuf,
    /// Whether it is a directory — relevant for icon selection.
    pub is_dir: bool,
}

impl JumpEntry {
    /// Presentation line for the UI. We show the *relative* path from the
    /// search root, so the line stays compact.
    pub fn display_label(&self, root: &Path) -> String {
        let rel = self
            .path
            .strip_prefix(root)
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| self.path.display().to_string());
        if self.is_dir { format!("{rel}/") } else { rel }
    }
}

/// Starts an asynchronous subtree walk. Returned from the UI thread via `Walker`;
/// the UI sends `poll` regularly (or wraps that in a glib idle loop) to
/// collect hits without blocking.
///
/// The running walk is immediately cancellable via `cancel()`. A new query
/// simply starts a new walker run, the old one is cancelled.
pub struct JumpWalker {
    /// Receiver of the hits from the background thread.
    rx: std::sync::mpsc::Receiver<JumpEntry>,
    /// Cancel flag for the walker thread.
    cancel: Arc<AtomicBool>,
    /// Root for relative path display.
    root: PathBuf,
    /// `true` when the thread is done (or aborted).
    finished: Arc<AtomicBool>,
}

impl JumpWalker {
    /// Start walking `root`. Hidden files are included (yazi parity:
    /// the fzf plugin in yazi does not strictly ignore .gitignore), but
    /// `.git` directories we skip — they are never the jump target.
    pub fn start(root: PathBuf) -> Self {
        let (tx, rx) = std::sync::mpsc::channel::<JumpEntry>();
        let cancel = Arc::new(AtomicBool::new(false));
        let finished = Arc::new(AtomicBool::new(false));
        let cancel_thread = cancel.clone();
        let finished_thread = finished.clone();
        let root_thread = root.clone();

        std::thread::spawn(move || {
            // catch_unwind: a panic in the ignore walker (hostile tree
            // entry) must not abort the process — the walk simply
            // stops, and `finished` is set so the UI stops polling.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let walker = WalkBuilder::new(&root_thread)
                    // respect .gitignore etc. — that is what you almost always want.
                    .git_ignore(true)
                    .git_global(true)
                    .git_exclude(true)
                    .ignore(true)
                    .parents(true)
                    // Include hidden files. Default: ignore crate
                    // skips dotfiles — yazi users do not want that
                    // (you can still restrict C-n/C-p to visible ones).
                    .hidden(false)
                    // Skip .git itself: never a jump target, saves a lot of IO
                    // in repositories.
                    .filter_entry(|entry| {
                        !entry
                            .file_name()
                            .to_str()
                            .map(|name| name == ".git")
                            .unwrap_or(false)
                    })
                    // Do not follow symlinks — otherwise there are cycles
                    // (e.g. node_modules -> ../shared).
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
                    // Do not list the root itself — we always jump to
                    // subdirectories.
                    if path == root_thread {
                        continue;
                    }
                    let is_dir = entry.file_type().map(|ft| ft.is_dir()).unwrap_or(false);
                    if tx.send(JumpEntry { path, is_dir }).is_err() {
                        break;
                    }
                }
            }));
            finished_thread.store(true, Ordering::Relaxed);
        });

        Self {
            rx,
            cancel,
            root,
            finished,
        }
    }

    /// Collects all hits that have arrived so far (poll, without blocking). Returns
    /// Returns `true` when the thread is done (no further polling needed).
    pub fn drain_into(&self, sink: &mut Vec<JumpEntry>) -> bool {
        while let Ok(entry) = self.rx.try_recv() {
            sink.push(entry);
        }
        self.finished.load(Ordering::Relaxed)
    }

    /// Root for the relative path display.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Aborts the walker (idempotent). Does not need to be awaited from the
    /// UI thread; the thread cleans itself up within one walk step.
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
    use std::time::{Duration, Instant};

    fn make_tree() -> PathBuf {
        let root = std::env::temp_dir().join(format!("zuki-jump-test-{}", std::process::id()));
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
        let paths: Vec<_> = entries
            .iter()
            .filter_map(|e| e.path.strip_prefix(&root).ok().map(|p| p.to_path_buf()))
            .collect();
        // Expected: a, a/b, a/b/c, a/readme.md, docs, docs/note.txt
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
        // Start on /usr/share (very large); abort immediately.
        let walker = JumpWalker::start(PathBuf::from("/usr"));
        walker.cancel();
        // The walker should stop sending hits within a short time.
        std::thread::sleep(Duration::from_millis(50));
        let mut received = Vec::new();
        let done = walker.drain_into(&mut received);
        // We tolerate that done=false is (the thread may still
        // need time), but it must be done after at most 2s.
        if !done {
            let deadline = Instant::now() + Duration::from_secs(2);
            let mut any = Vec::new();
            while Instant::now() < deadline {
                if walker.drain_into(&mut any) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            // After 2s it must be over.
            assert!(walker.drain_into(&mut any), "walker did not stop in 2s");
        }
    }

    #[test]
    fn walker_does_not_block_when_receiver_dropped() {
        // When the UI thread drops the walker, no panics should occur.
        let walker = JumpWalker::start(PathBuf::from("/usr/share"));
        drop(walker);
        // Wait briefly; there should be no zombie threads.
        std::thread::sleep(Duration::from_millis(50));
    }
}
