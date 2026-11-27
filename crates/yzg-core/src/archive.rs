//! Pure archive detection by file name/extension.
//!
//! This crate knows no GTK and no subprocesses. The UI/FS layer
//! uses [`ArchiveKind::detect`] to decide whether an entry is an
//! archive (for Enter→Extract) and which command Compress/Extract
//! should use.

/// Recognizable archive and compression formats.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArchiveKind {
    /// `.zip` — `zip`/`unzip` (fallback `7z`).
    Zip,
    /// `.tar` (uncompressed).
    Tar,
    /// `.tar.gz` / `.tgz`.
    TarGz,
    /// `.tar.xz` / `.txz`.
    TarXz,
    /// `.tar.zst` / `.tar.zstd`.
    TarZst,
    /// `.tar.bz2` / `.tbz` / `.tbz2`.
    TarBz2,
    /// `.7z` — only `7z` can pack/extract it.
    SevenZip,
    /// `.rar` — extractable only (7z), not packable (proprietary).
    Rar,
    /// `.gz` — pure file compression (no collection).
    Gz,
    /// `.xz` — pure file compression.
    Xz,
    /// `.zst` / `.zstd` — pure file compression.
    Zst,
    /// `.bz2` / `.bzip2` — pure file compression.
    Bz2,
    /// No known archive.
    Unknown,
}

impl ArchiveKind {
    /// Detects the format based on the (base) file name.
    ///
    /// Double extensions (`tar.xz`, `tar.gz`) are checked before the single
    /// extension, so `foo.tar.gz` is not recognized as `.gz`. A leading dot
    /// is not an extension separator: a dotfile named exactly after a
    /// known suffix (`.zip`, `.tgz`, …) has no extension and is
    /// `Unknown`.
    pub fn detect(name: &str) -> Self {
        let lower = name.to_ascii_lowercase();
        let base = lower.rsplit('/').next().unwrap_or(&lower);
        // Double extensions first.
        if Self::has_suffix(base, ".tar.gz") || Self::has_suffix(base, ".tgz") {
            return Self::TarGz;
        }
        if Self::has_suffix(base, ".tar.xz") || Self::has_suffix(base, ".txz") {
            return Self::TarXz;
        }
        if Self::has_suffix(base, ".tar.zst") || Self::has_suffix(base, ".tar.zstd") {
            return Self::TarZst;
        }
        if Self::has_suffix(base, ".tar.bz2")
            || Self::has_suffix(base, ".tbz")
            || Self::has_suffix(base, ".tbz2")
        {
            return Self::TarBz2;
        }
        // Single extension: the part after the last dot, but only if that
        // dot has a non-empty stem before it (`.zip` → no extension).
        let Some((stem, ext)) = base.rsplit_once('.') else {
            return Self::Unknown;
        };
        if stem.is_empty() {
            return Self::Unknown;
        }
        match ext {
            "tar" => Self::Tar,
            "zip" => Self::Zip,
            "7z" => Self::SevenZip,
            "rar" => Self::Rar,
            "gz" => Self::Gz,
            "xz" => Self::Xz,
            "zst" | "zstd" => Self::Zst,
            "bz2" | "bzip2" => Self::Bz2,
            _ => Self::Unknown,
        }
    }

    /// `ends_with` with the dotfile guard: a name that *is* the suffix
    /// (e.g. the dotfile `.tar.gz`) has no stem and therefore no
    /// extension.
    fn has_suffix(base: &str, suffix: &str) -> bool {
        base.len() > suffix.len() && base.ends_with(suffix)
    }

    /// Can be packed into this format (Compress)?
    pub fn is_compressible(self) -> bool {
        !matches!(self, Self::Unknown | Self::Rar)
    }

    /// Can be extracted from this (Extract, via 7z/fallback)?
    pub fn is_extractable(self) -> bool {
        !matches!(self, Self::Unknown)
    }

    /// Extension for Compress if the user did not specify one.
    /// Pure compression formats (`gz`/`xz`/…) only make sense for exactly one
    /// source; the default case is always `.zip`.
    pub fn default_compression_extension() -> &'static str {
        "zip"
    }
}

/// Strips archive extensions repeatedly from a name (yazi `trim_ext`).
/// `photos.tar.gz` → `photos`, `a.zip` → `a`.
pub fn trim_archive_ext(name: &str) -> String {
    const SINGLE: &[&str] = &[
        "7z", "apk", "bz2", "bzip2", "cbr", "cbz", "gz", "gzip", "iso", "jar", "lzma", "lz4",
        "rar", "tar", "tgz", "txz", "xz", "zip", "zst", "zstd",
    ];
    let mut cur = name.to_string();
    loop {
        let next = strip_one(&cur, SINGLE);
        if next == cur || next.is_empty() {
            break;
        }
        cur = next;
    }
    cur
}

fn strip_one(name: &str, exts: &[&str]) -> String {
    for ext in exts {
        let suffix = format!(".{ext}");
        if name.len() > suffix.len() && name.to_ascii_lowercase().ends_with(suffix.as_str()) {
            return name[..name.len() - suffix.len()].to_string();
        }
    }
    name.to_string()
}

/// Default name for Compress: base name without extension
/// (`a.txt` → `a`); archive extensions are removed completely
/// (`photos.tar.gz` → `photos`). Hidden files (`.hidden`) stay
/// unchanged (dot = not a separator).
pub fn default_compress_name(name: &str) -> String {
    let base = name.rsplit('/').next().unwrap_or(name);
    let trimmed = trim_archive_ext(base);
    match trimmed.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem.to_string(),
        _ => trimmed,
    }
}

/// Ensures an archive extension: returns the name unchanged if it
/// carries a recognizable archive extension, otherwise appends `.{default}`.
pub fn ensure_archive_ext(name: &str) -> String {
    if ArchiveKind::detect(name).is_compressible() {
        name.to_string()
    } else {
        format!("{name}.{}", ArchiveKind::default_compression_extension())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_single_extensions() {
        assert_eq!(ArchiveKind::detect("a.zip"), ArchiveKind::Zip);
        assert_eq!(ArchiveKind::detect("a.TAR"), ArchiveKind::Tar);
        assert_eq!(ArchiveKind::detect("a.7z"), ArchiveKind::SevenZip);
        assert_eq!(ArchiveKind::detect("a.rar"), ArchiveKind::Rar);
        assert_eq!(ArchiveKind::detect("a.gz"), ArchiveKind::Gz);
        assert_eq!(ArchiveKind::detect("a.xz"), ArchiveKind::Xz);
        assert_eq!(ArchiveKind::detect("a.zst"), ArchiveKind::Zst);
        assert_eq!(ArchiveKind::detect("a.zstd"), ArchiveKind::Zst);
        assert_eq!(ArchiveKind::detect("a.bz2"), ArchiveKind::Bz2);
        assert_eq!(ArchiveKind::detect("a.bzip2"), ArchiveKind::Bz2);
        assert_eq!(ArchiveKind::detect("a.txt"), ArchiveKind::Unknown);
        assert_eq!(ArchiveKind::detect("a"), ArchiveKind::Unknown);
    }

    #[test]
    fn detects_double_tar_extensions() {
        assert_eq!(ArchiveKind::detect("a.tar.gz"), ArchiveKind::TarGz);
        assert_eq!(ArchiveKind::detect("a.tgz"), ArchiveKind::TarGz);
        assert_eq!(ArchiveKind::detect("a.tar.xz"), ArchiveKind::TarXz);
        assert_eq!(ArchiveKind::detect("a.txz"), ArchiveKind::TarXz);
        assert_eq!(ArchiveKind::detect("a.tar.zst"), ArchiveKind::TarZst);
        assert_eq!(ArchiveKind::detect("a.tar.bz2"), ArchiveKind::TarBz2);
        assert_eq!(ArchiveKind::detect("a.tbz"), ArchiveKind::TarBz2);
    }

    #[test]
    fn dotfile_names_are_not_archives() {
        // A leading dot is not an extension separator: a dotfile named
        // exactly after a known suffix has no extension at all.
        for name in [
            ".zip", ".tar", ".7z", ".rar", ".gz", ".xz", ".zst", ".bz2", ".tgz", ".txz", ".tbz",
            ".tbz2",
        ] {
            assert_eq!(ArchiveKind::detect(name), ArchiveKind::Unknown, "{name}");
        }
        // The last-dot rule still applies below the first dot: the stem
        // `.tar` is non-empty, so the extension is `gz`.
        assert_eq!(ArchiveKind::detect(".tar.gz"), ArchiveKind::Gz);
        // With a real stem it is an archive again.
        assert_eq!(ArchiveKind::detect(".hidden.zip"), ArchiveKind::Zip);
        assert_eq!(ArchiveKind::detect(".hidden.tar.gz"), ArchiveKind::TarGz);
        // The dotfile must not be treated as an existing archive when
        // compressing: the default extension is appended.
        assert_eq!(ensure_archive_ext(".zip"), ".zip.zip");
    }

    #[test]
    fn path_and_case_are_ignored_for_ext() {
        assert_eq!(ArchiveKind::detect("/x/y/Photo.ZIP"), ArchiveKind::Zip);
        assert_eq!(ArchiveKind::detect("/x/y/photo.tar.gz"), ArchiveKind::TarGz);
    }

    #[test]
    fn compressible_vs_extractable() {
        assert!(ArchiveKind::Zip.is_compressible());
        assert!(ArchiveKind::SevenZip.is_compressible());
        assert!(ArchiveKind::TarGz.is_compressible());
        assert!(!ArchiveKind::Rar.is_compressible());
        assert!(!ArchiveKind::Unknown.is_compressible());

        assert!(ArchiveKind::Rar.is_extractable());
        assert!(ArchiveKind::Zip.is_extractable());
        assert!(!ArchiveKind::Unknown.is_extractable());
    }

    #[test]
    fn trims_archive_exts_iteratively() {
        assert_eq!(trim_archive_ext("photos.tar.gz"), "photos");
        assert_eq!(trim_archive_ext("a.zip"), "a");
        assert_eq!(trim_archive_ext("a.7z"), "a");
        assert_eq!(trim_archive_ext("a.tar.xz"), "a");
        // Non-archive stays unchanged.
        assert_eq!(trim_archive_ext("a.txt"), "a.txt");
        // File literally named ".zip": strip nothing (would lead
        // to an unusable target name ".").
        assert_eq!(trim_archive_ext(".zip"), ".zip");
    }

    #[test]
    fn ensures_archive_ext() {
        assert_eq!(ensure_archive_ext("photos"), "photos.zip");
        assert_eq!(ensure_archive_ext("photos.zip"), "photos.zip");
        assert_eq!(ensure_archive_ext("log"), "log.zip");
        assert_eq!(ensure_archive_ext("log.tar.xz"), "log.tar.xz");
    }

    #[test]
    fn default_compress_name_strips_extension() {
        assert_eq!(default_compress_name("a.txt"), "a");
        assert_eq!(default_compress_name("/x/y/photos.tar.gz"), "photos");
        assert_eq!(default_compress_name("archive.zip"), "archive");
        // No extension → unchanged.
        assert_eq!(default_compress_name("Makefile"), "Makefile");
        // Hidden file: dot is not a separator → unchanged.
        assert_eq!(default_compress_name(".hidden"), ".hidden");
        // Archive name without a base → unchanged (safer default).
        assert_eq!(default_compress_name(".zip"), ".zip");
    }
}
