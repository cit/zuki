//! Runs in its own test binary (= own process) because it changes
//! `PATH`, which is process-global.

use zuki_preview::{PreviewLimits, preview_path};

#[test]
fn missing_pdftoppm_leaves_no_temp_dir_behind() {
    let base = std::env::temp_dir().join(format!("zuki-pdf-missing-{}", std::process::id()));
    let empty_path = base.join("empty-path");
    std::fs::create_dir_all(&empty_path).unwrap();
    let pdf = base.join("doc.pdf");
    std::fs::write(&pdf, b"%PDF-1.4\n%%EOF\n").unwrap();
    // SAFETY: the only test in this binary; no other thread reads the
    // environment while it is changed.
    unsafe { std::env::set_var("PATH", &empty_path) };

    let _ = preview_path(&pdf, false, &PreviewLimits::default(), false);

    // pdftoppm failed to spawn: before the fix the early return left
    // `zuki-pdfpreview-<pid>-<n>` in the temp dir on every preview.
    let prefix = format!("zuki-pdfpreview-{}-", std::process::id());
    let leftovers: Vec<_> = std::fs::read_dir(std::env::temp_dir())
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(&prefix))
        .collect();
    let _ = std::fs::remove_dir_all(&base);
    assert!(leftovers.is_empty(), "left behind: {leftovers:?}");
}
