//! Reine Archiv-Erkennung nach Dateinamen/Extension.
//!
//! Dieses Crate kennt kein GTK und keine Subprozesse. Die UI/FS-Schicht
//! verwendet [`ArchiveKind::detect`], um zu entscheiden, ob ein Eintrag ein
//! Archiv ist (für Enter→Extract) und welches Kommando Compress/Extract
//! nutzen soll.

/// Erkennbare Archiv- und Kompressionsformate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArchiveKind {
    /// `.zip` — `zip`/`unzip` (Frist-Fall `7z`).
    Zip,
    /// `.tar` (unkomprimiert).
    Tar,
    /// `.tar.gz` / `.tgz`.
    TarGz,
    /// `.tar.xz` / `.txz`.
    TarXz,
    /// `.tar.zst` / `.tar.zstd`.
    TarZst,
    /// `.tar.bz2` / `.tbz` / `.tbz2`.
    TarBz2,
    /// `.7z` — nur `7z` kann es packen/entpacken.
    SevenZip,
    /// `.rar` — nur entpackbar (7z), nicht packbar (proprietary).
    Rar,
    /// `.gz` — reine Dateikompression (keine Sammlung).
    Gz,
    /// `.xz` — reine Dateikompression.
    Xz,
    /// `.zst` / `.zstd` — reine Dateikompression.
    Zst,
    /// `.bz2` / `.bzip2` — reine Dateikompression.
    Bz2,
    /// Kein bekanntes Archiv.
    Unknown,
}

impl ArchiveKind {
    /// Erkennt das Format anhand des (Basis-)Dateinamens.
    ///
    /// Doppelte Extensionen (`tar.xz`, `tar.gz`) werden vor der einzelnen
    /// Extension geprüft, damit `foo.tar.gz` nicht als `.gz` erkannt wird.
    pub fn detect(name: &str) -> Self {
        let lower = name.to_ascii_lowercase();
        let base = lower.rsplit('/').next().unwrap_or(&lower);
        // Doppelte Extensionen zuerst.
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
        // Einzelne Extensionen.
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

    /// Kann in dieses Format gepackt werden (Compress)?
    pub fn is_compressible(self) -> bool {
        !matches!(self, Self::Unknown | Self::Rar)
    }

    /// Kann daraus entpackt werden (Extract, via 7z/Fallback)?
    pub fn is_extractable(self) -> bool {
        !matches!(self, Self::Unknown)
    }

    /// Extension für Compress, wenn der Nutzer keinen angeben hat.
    /// Reine Kompressionsformate (`gz`/`xz`/…) sind nur für genau eine
    /// Quelle sinnvoll; der Default-Case ist immer `.zip`.
    pub fn default_compression_extension() -> &'static str {
        "zip"
    }
}

/// Streicht Archiv-Extensionen wiederholt von einem Namen (yazi `trim_ext`).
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

/// Default-Name für Compress: Basisname ohne Extension
/// (`a.txt` → `a`); Archiv-Extensionen werden komplett entfernt
/// (`photos.tar.gz` → `photos`). Hidden-Dateien (`.hidden`) bleiben
/// unverändert (Punkt = kein Trenner).
pub fn default_compress_name(name: &str) -> String {
    let base = name.rsplit('/').next().unwrap_or(name);
    let trimmed = trim_archive_ext(base);
    match trimmed.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem.to_string(),
        _ => trimmed,
    }
}

/// Sichert eine Archiv-Extension: gibt den Namen unverändert zurück, wenn er
/// eine erkennbare Archiv-Extension trägt, sonst hängt `.{default}` an.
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
        // Nicht-Archiv bleibt unverändert.
        assert_eq!(trim_archive_ext("a.txt"), "a.txt");
        // Datei, die wörtlich ".zip" heißt: nichts streichen (würde zu
        // einem unbrauchbaren Ziel-Namen "." führen).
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
        // Keine Extension → unverändert.
        assert_eq!(default_compress_name("Makefile"), "Makefile");
        // Hidden-Datei: Punkt ist kein Trenner → unverändert.
        assert_eq!(default_compress_name(".hidden"), ".hidden");
        // Archiv-Namen ohne Basis → unverändert (sicherer Default).
        assert_eq!(default_compress_name(".zip"), ".zip");
    }
}
