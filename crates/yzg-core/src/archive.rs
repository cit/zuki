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
    /// extension, so `foo.tar.gz` is not recognized as `.gz`.
    pub fn detect(name: &str) -> Self {
        let lower = name.to_ascii_lowercase();
        let base = lower.rsplit('/').next().unwrap_or(&lower);
        // Double extensions first.
        if base.ends_with(".tar.gz") || base.ends_with(".tgz") {
            return Self::TarGz;
        }
        if base.ends_with(".tar.xz") || base.ends_with(".txz") {
            return Self::TarXz;
        }
        if base.ends_with(".tar.zst") || base.ends_with(".tar.zstd") {
            return Self::TarZst;
        }
        if base.ends_with(".tar.bz2") || base.ends_with(".tbz") || base.ends_with(".tbz2") {
            return Self::TarBz2;
        }
        // Single extensions.
        if base.ends_with(".tar") {
            return Self::Tar;
        }
        if base.ends_with(".zip") {
            return Self::Zip;
        }
        if base.ends_with(".7z") {
            return Self::SevenZip;
        }
        if base.ends_with(".rar") {
            return Self::Rar;
        }
        if base.ends_with(".gz") {
            return Self::Gz;
        }
        if base.ends_with(".xz") {
            return Self::Xz;
        }
        if base.ends_with(".zst") || base.ends_with(".zstd") {
            return Self::Zst;
        }
        if base.ends_with(".bz2") || base.ends_with(".bzip2") {
            return Self::Bz2;
        }
        Self::Unknown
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
