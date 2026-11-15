//! Compress/Extract für Archive (zip, tar, 7z, RAR, reine
//! Dateikompression). Läuft nur in der FileOps-Lane.
//!
//! Semantik spiegelt Yazis eingebauten `extract`-Plugin: Extraktion geht
//! erst in einen Temp-Ordner im Zielverzeichnis, dann „tidyt" das
//! Ergebnis (einzelner Eintrag → dort hin umbenannt, mehrere → Ordner
//! nach dem Archiv-Namen ohne Extension). Verachtelte tar-Kompressionen
//! (`a.tar.gz` → `a.tar`) werden rekursiv aufgelöst.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use yzg_core::{ArchiveKind, trim_archive_ext};

use crate::OpError;

/// Komprimiert `sources` (alle Kinder von `dst`) in EIN Archiv
/// `archive` (ebenfalls in `dst`). Das Format kommt aus der
/// Extension des Archivnamens (`ArchiveKind::detect`).
pub fn compress(sources: &[PathBuf], dst: &Path, archive: &Path) -> Result<PathBuf, OpError> {
    if sources.is_empty() {
        return Err(OpError::Io(std::io::Error::new(
        std::io::ErrorKind::InvalidInput,
        "no sources to compress",
    )));
    }
    let name = archive
        .file_name()
        .ok_or_else(|| OpError::MissingName(archive.to_path_buf()))?
        .to_string_lossy()
        .into_owned();
    let kind = ArchiveKind::detect(&name);
    if !kind.is_compressible() {
        return Err(OpError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("format not compressible: {name}"),
        )));
    }

    // Alle sources liegen in dst (Selection/Cursor) → Basenamen als
    // Relative Pfade, damit die Archiv-Einträge sauber bleiben.
    let basenames: Vec<String> = sources
        .iter()
        .map(|p| {
            p.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| p.display().to_string())
        })
        .collect();

    // Vorhandenes Ziel-Archiv ersetzen (keine Mischarchive).
    if archive.exists() {
        fs::remove_file(archive)?;
    }

    match kind {
        // Reine Dateikompression: nur für EINE Datei.
        ArchiveKind::Gz | ArchiveKind::Xz | ArchiveKind::Zst | ArchiveKind::Bz2 => {
            if sources.len() != 1 {
                return Err(OpError::Io(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    format!(
                        "{name}: only a single file can be {name}"
                    ),
                )));
            }
            let src = &sources[0];
            if src.is_dir() {
                return Err(OpError::Io(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "cannot compress a directory into a single-file archive",
                )));
            }
            let (program, args) = compress_single_file_command(kind, &basenames[0], &name)?;
            run_with_stdout(&program, &args, Some(dst), archive)?;
        }
        // Sammel-Formate: zip / tar / 7z.
        _ => {
            let (program, args) = compress_many_command(&basenames, &name, kind)?;
            run_tool(&program, &args, dst)?;
        }
    }
    Ok(archive.to_path_buf())
}

/// Entpackt `src` (ein Archiv in `dst`) in `dst` nach yazi-`tidy`-Regeln.
/// Liefert den Ziel-Pfad (Datei oder Ordner).
pub fn extract(src: &Path, dst: &Path) -> Result<PathBuf, OpError> {
    let name = src
        .file_name()
        .ok_or_else(|| OpError::MissingName(src.to_path_buf()))?
        .to_string_lossy()
        .into_owned();
    let kind = ArchiveKind::detect(&name);
    if !kind.is_extractable() {
        return Err(OpError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("not an archive: {name}"),
        )));
    }

    let tmp = unique_path(&dst.join(format!(".yzg-extract-{}", std::process::id())));
    fs::create_dir(&tmp)?;
    // Zuerst wirklich nach tmp entpacken, dann Tidy (einzelner Eintrag /
    // mehrere / verachtelte tar-Kompression).
    let archive_name = name.clone();
    let result = (|| -> Result<PathBuf, OpError> {
        extract_into(src, &tmp)?;
        tidy(&tmp, dst, &archive_name)
    })();
    // tmp ist nach einem erfolgreichen rename nicht mehr da — cleanup
    // ist dann ein no-op.
    let _ = fs::remove_dir_all(&tmp);
    result
}

/// „Tidy" nach der Extraktion nach `cur` → `dst` (yazi `tidy`).
fn tidy(cur: &Path, dst: &Path, archive_name: &str) -> Result<PathBuf, OpError> {
    // Verachtelte tar-Kompression: `a.tar.gz` → in tmp `a.tar` →
    // das wird weiter nach `cur2` entpackt, bis kein reines tar mehr
    // übrig ist (yazi-Rekursion).
    let mut cur = cur.to_path_buf();
    for _ in 0..8 {
        let entries = list_children(&cur)?;
        let Some(single) = entries.first() else {
            return Err(OpError::Io(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "no files extracted",
            )));
        };
        if entries.len() == 1
            && single.is_file()
            && is_plain_tar(single.file_name().and_then(|n| n.to_str()).unwrap_or(""))
        {
            let inner = single.clone();
            let next = unique_path(&dst.join(format!(".yzg-extract-{}", std::process::id())));
            fs::create_dir(&next)?;
            extract_into(&inner, &next)?;
            let _ = fs::remove_file(&inner);
            let _ = fs::remove_dir(&cur);
            cur = next;
            continue;
        }
        break;
    }

    let entries = list_children(&cur)?;
    if entries.is_empty() {
        return Err(OpError::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "no files extracted",
        )));
    }

    if entries.len() == 1 {
        // Einzelner Eintrag (Datei oder Ordner): direkt nach dst rename.
        let only = &entries[0];
        let is_dir = only.is_dir();
        let target = unique_path_with_kind(
            &dst.join(only.file_name().ok_or_else(|| OpError::MissingName(only.clone()))?),
            is_dir,
        );
        fs::rename(only, &target)?;
        let _ = fs::remove_dir(&cur);
        Ok(target)
    } else {
        // Mehrere Einträge: Temp-Ordner wird zum Ziel-Ordner nach dem
        // Archiv-Namen ohne Extension (yazi `trim_ext`).
        let target = unique_path(&dst.join(trim_archive_ext(archive_name)));
        fs::rename(&cur, &target)?;
        Ok(target)
    }
}

fn is_plain_tar(name: &str) -> bool {
    matches!(
        ArchiveKind::detect(name),
        ArchiveKind::Tar
    )
}

/// Entpackt `src` nach `into` (ohne Tidy) mit Tool-Fallback.
fn extract_into(src: &Path, into: &Path) -> Result<(), OpError> {
    let name = src
        .file_name()
        .ok_or_else(|| OpError::MissingName(src.to_path_buf()))?
        .to_string_lossy();
    let kind = ArchiveKind::detect(&name);

    // Reine Dateikompression: Dekompressor mit stdout → Datei nach
    // `into/<trim_ext(name)>`.
    let single_file = matches!(
        kind,
        ArchiveKind::Gz | ArchiveKind::Xz | ArchiveKind::Zst | ArchiveKind::Bz2
    );
    if single_file {
        let (program, args) = decompress_command(kind, src);
        let out = into.join(trim_archive_ext(&name));
        run_with_stdout(&program, &args, None, &out)?;
        return Ok(());
    }

    // Primär-Tool; bei „Tool fehlt" fällt auf 7z zurück (fast alle Formate).
    let (program, args) = primary_extract_command(src, into);
    match run_tool_prog(&program, &args, None) {
        Ok(()) => Ok(()),
        Err(OpError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => {
            let fallback = sevenzip_extract_command(src, into);
            run_tool_prog(&fallback.0, &fallback.1, None)
        }
        Err(error) => Err(error),
    }
}

// ---------- Command-Builder (rein & testbar) ----------

/// Kommando für Compress mehrerer Quellen (zip/tar/7z).
pub(crate) fn compress_many_command(
    basenames: &[String],
    archive_name: &str,
    kind: ArchiveKind,
) -> Result<(String, Vec<String>), OpError> {
    let invalid = || {
        OpError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "empty source list",
        ))
    };
    if basenames.is_empty() {
        return Err(invalid());
    }
    let base = archive_name.to_string();
    let args: Vec<String> = match kind {
        ArchiveKind::Zip => {
            let mut a = vec!["-q".to_string(), "-r".to_string(), base];
            a.extend(basenames.iter().cloned());
            a
        }
        ArchiveKind::SevenZip => {
            let mut a = vec!["a".to_string(), "-t7z".to_string(), base];
            a.extend(basenames.iter().cloned());
            a
        }
        ArchiveKind::Tar => vec!["-c".into(), "-f".into(), base],
        ArchiveKind::TarGz => vec!["-c".into(), "-z".into(), "-f".into(), base],
        ArchiveKind::TarXz => vec!["-c".into(), "-J".into(), "-f".into(), base],
        ArchiveKind::TarBz2 => vec!["-c".into(), "-j".into(), "-f".into(), base],
        ArchiveKind::TarZst => vec!["-c".into(), "--zstd".into(), "-f".into(), base],
        _ => {
            return Err(OpError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("cannot compress as {archive_name}"),
            )))
        }
    };
    let args = if kind == ArchiveKind::Zip || kind == ArchiveKind::SevenZip {
        args
    } else {
        // tar: Quellen anhängen.
        let mut a = args;
        a.extend(basenames.iter().cloned());
        a
    };
    let program = match kind {
        ArchiveKind::Zip => "zip",
        ArchiveKind::SevenZip => "7z",
        _ => "tar",
    };
    Ok((program.to_string(), args))
}

/// Kommando für reine Dateikompression (einzige Quelle → Datei).
pub(crate) fn compress_single_file_command(
    kind: ArchiveKind,
    source_name: &str,
    archive_name: &str,
) -> Result<(String, Vec<String>), OpError> {
    // stdout wird vom Aufrufer in das Archiv geroutet.
    let program = match kind {
        ArchiveKind::Gz => "gzip",
        ArchiveKind::Xz => "xz",
        ArchiveKind::Zst => "zstd",
        ArchiveKind::Bz2 => "bzip2",
        _ => {
            return Err(OpError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("not a single-file format: {archive_name}"),
            )))
        }
    };
    let _ = archive_name;
    Ok((program.to_string(), vec!["-c".to_string(), source_name.to_string()]))
}

/// Primär-Tool für Extract.
pub(crate) fn primary_extract_command(src: &Path, into: &Path) -> (String, Vec<String>) {
    let name = src
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let kind = ArchiveKind::detect(&name);
    let s = src.to_string_lossy().into_owned();
    let i = into.to_string_lossy().into_owned();
    match kind {
        ArchiveKind::Zip => ("unzip".into(), vec!["-q".into(), s, "-d".into(), i]),
        ArchiveKind::SevenZip | ArchiveKind::Rar => {
            ("7z".into(), vec!["x".into(), "-y".into(), "-o".into(), i, s])
        }
        _ => ("tar".into(), vec!["-x".into(), "-f".into(), s, "-C".into(), i]),
    }
}

fn sevenzip_extract_command(src: &Path, into: &Path) -> (String, Vec<String>) {
    let s = src.to_string_lossy().into_owned();
    let i = into.to_string_lossy().into_owned();
    ("7z".into(), vec!["x".into(), "-y".into(), "-o".into(), i, s])
}

fn decompress_command(kind: ArchiveKind, src: &Path) -> (String, Vec<String>) {
    let s = src.to_string_lossy().into_owned();
    match kind {
        ArchiveKind::Gz => ("gzip".into(), vec!["-dc".into(), s]),
        ArchiveKind::Xz => ("xz".into(), vec!["-dc".into(), s]),
        ArchiveKind::Zst => ("zstd".into(), vec!["-dc".into(), s]),
        ArchiveKind::Bz2 => ("bzip2".into(), vec!["-dc".into(), s]),
        _ => unreachable!("decompress_command nur für Gz/Xz/Zst/Bz2"),
    }
}
// ---------- Tool-Ausführung ----------

fn run_tool(program: &str, args: &[String], cwd: &Path) -> Result<(), OpError> {
    run_tool_prog(program, args, Some(cwd))
}

fn run_tool_prog(program: &str, args: &[String], cwd: Option<&Path>) -> Result<(), OpError> {
    let output = Command::new(program)
        .args(args)
        .current_dir(cwd.unwrap_or_else(|| Path::new(".")))
        .output()?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stderr = stderr.trim();
        return Err(OpError::Io(std::io::Error::other(
            format!("{program} failed ({})", if stderr.is_empty() {
                output.status.to_string()
            } else {
                stderr.to_string()
            }),
        )));
    }
    Ok(())
}

/// Führt `program args` aus und schreibt den stdout nach `out`.
fn run_with_stdout(
    program: &str,
    args: &[String],
    cwd: Option<&Path>,
    out: &Path,
) -> Result<(), OpError> {
    let file = fs::File::create(out)?;
    let mut child = Command::new(program)
        .args(args)
        .current_dir(cwd.unwrap_or_else(|| Path::new(".")))
        .stdout(std::process::Stdio::from(file))
        .spawn()?;
    let status = child.wait()?;
    if !status.success() {
        return Err(OpError::Io(std::io::Error::other(format!(
            "{program} failed ({status})"
        ))));
    }
    Ok(())
}

// ---------- Helfer ----------

/// Alle direkten Kind-Pfade (inkl. Hidden), sortiert.
fn list_children(dir: &Path) -> Result<Vec<PathBuf>, OpError> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir)? {
        out.push(entry?.path());
    }
    out.sort();
    Ok(out)
}

/// `path`, wenn vorhanden → `name`, `name-1`, `name-2`, …
fn unique_path(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_path_buf();
    }
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().into_owned())
        .unwrap_or_default();
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    for i in 1u32..10_000 {
        let candidate = if ext.is_empty() {
            parent.join(format!("{stem}-{i}"))
        } else {
            parent.join(format!("{stem}-{i}.{ext}"))
        };
        if !candidate.exists() {
            return candidate;
        }
    }
    path.to_path_buf()
}

/// Wie [`unique_path`], aber die Existenzprüfung ist artabhängig
/// (Ordner wird als Ordner erkannt, Datei als Datei) — verhindert, dass
/// `a` (Datei) auf `a-1` schiebt, obwohl `a` ein Ordner wäre, usw.
fn unique_path_with_kind(path: &Path, is_dir: bool) -> PathBuf {
    let collides = |p: &Path| p.exists() && (is_dir == p.is_dir());
    if !collides(path) {
        return path.to_path_buf();
    }
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().into_owned())
        .unwrap_or_default();
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    for i in 1u32..10_000 {
        let candidate = if ext.is_empty() {
            parent.join(format!("{stem}-{i}"))
        } else {
            parent.join(format!("{stem}-{i}.{ext}"))
        };
        if !collides(&candidate) {
            return candidate;
        }
    }
    path.to_path_buf()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compress_many_command_zip() {
        let (p, a) =
            compress_many_command(&["a.txt".into(), "b".into()], "out.zip", ArchiveKind::Zip)
                .unwrap();
        assert_eq!(p, "zip");
        assert_eq!(a, ["-q", "-r", "out.zip", "a.txt", "b"]);
    }

    #[test]
    fn compress_many_command_tar_variants() {
        let (p, a) =
            compress_many_command(&["a".into()], "out.tar.gz", ArchiveKind::TarGz).unwrap();
        assert_eq!(p, "tar");
        assert_eq!(a, ["-c", "-z", "-f", "out.tar.gz", "a"]);
        let (_, a) =
            compress_many_command(&["a".into()], "out.txz", ArchiveKind::TarXz).unwrap();
        assert_eq!(a, ["-c", "-J", "-f", "out.txz", "a"]);
        let (_, a) =
            compress_many_command(&["a".into()], "out.tar", ArchiveKind::Tar).unwrap();
        assert_eq!(a, ["-c", "-f", "out.tar", "a"]);
        let (_, a) =
            compress_many_command(&["a".into()], "out.tar.zst", ArchiveKind::TarZst).unwrap();
        assert_eq!(a, ["-c", "--zstd", "-f", "out.tar.zst", "a"]);
    }

    #[test]
    fn compress_many_command_7z() {
        let (p, a) =
            compress_many_command(&["a".into()], "out.7z", ArchiveKind::SevenZip).unwrap();
        assert_eq!(p, "7z");
        assert_eq!(a, ["a", "-t7z", "out.7z", "a"]);
    }

    #[test]
    fn test_compress_single_file_command() {
        let (p, a) = compress_single_file_command(ArchiveKind::Gz, "a.txt", "a.gz").unwrap();
        assert_eq!(p, "gzip");
        assert_eq!(a, ["-c", "a.txt"]);
        let (p, _) = compress_single_file_command(ArchiveKind::Zst, "a", "a.zst").unwrap();
        assert_eq!(p, "zstd");
        assert!(compress_single_file_command(ArchiveKind::Zip, "a", "a.zip").is_err());
    }

    #[test]
    fn primary_extract_commands() {
        let tmp = Path::new("/tmp/x");
        let (p, a) = primary_extract_command(Path::new("/d/a.zip"), tmp);
        assert_eq!(p, "unzip");
        assert!(a.contains(&"-d".to_string()));
        let (p, a) = primary_extract_command(Path::new("/d/a.tar.xz"), tmp);
        assert_eq!(p, "tar");
        assert!(a.contains(&"-x".to_string()));
        let (p, a) = primary_extract_command(Path::new("/d/a.rar"), tmp);
        assert_eq!(p, "7z");
        assert!(a.contains(&"-y".to_string()));
    }

    #[test]
    fn unique_path_appends_counter() {
        let dir = std::env::temp_dir().join("yzg-fs-unique-test");
        let _ = fs::create_dir_all(&dir);
        let a = dir.join("a");
        fs::write(&a, "").unwrap();
        let u = unique_path(&a);
        assert_eq!(u, dir.join("a-1"));
        let b = dir.join("b.txt");
        assert_eq!(unique_path(&b), b);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn unique_path_with_kind_preserves_extension() {
        let dir = std::env::temp_dir().join(format!("yzg-fs-uniquekind-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        // Vorhandene Datei `a.txt` → `a-1.txt` (Extension bleibt).
        fs::write(dir.join("a.txt"), "").unwrap();
        assert_eq!(
            unique_path_with_kind(&dir.join("a.txt"), false),
            dir.join("a-1.txt")
        );
        // Ordner-Kollision: Datei `a` (Datei) kollidiert NICHT mit `a` (Ordner).
        let _ = fs::remove_file(dir.join("a"));
        fs::write(dir.join("a"), "").unwrap();
        assert_eq!(unique_path_with_kind(&dir.join("a"), true), dir.join("a"));
        let _ = fs::remove_file(dir.join("a"));
        fs::create_dir(dir.join("a")).unwrap();
        assert_eq!(
            unique_path_with_kind(&dir.join("a"), true),
            dir.join("a-1")
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn end_to_end_zip_and_extract() {
        let dir = std::env::temp_dir().join(format!("yzg-fs-zip-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("a.txt"), "alpha").unwrap();
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::write(dir.join("sub").join("b.txt"), "beta").unwrap();

        // Compress: a.txt + sub/ → out.zip
        let sources = vec![dir.join("a.txt"), dir.join("sub")];
        compress(&sources, &dir, &dir.join("out.zip")).unwrap();
        assert!(dir.join("out.zip").exists());

        // Extract: out.zip → 2 Einträge (a.txt, sub/) → Ordner "out".
        let target = extract(&dir.join("out.zip"), &dir).unwrap();
        assert!(target.is_dir(), "expected dir, got {target:?}");
        assert!(target.join("a.txt").exists());
        assert!(target.join("sub").join("b.txt").exists());

        // Extract Einzel-Datei-Archiv → Datei, nicht Ordner. Kollision
        // mit der Quelldatei `one.txt` → Counter-Ziel `one-1.txt`
        // (Extension bleibt erhalten).
        fs::write(dir.join("one.txt"), "one").unwrap();
        let one_src = vec![dir.join("one.txt")];
        compress(&one_src, &dir, &dir.join("one.zip")).unwrap();
        let target = extract(&dir.join("one.zip"), &dir).unwrap();
        assert!(target.is_file());
        assert_eq!(
            target.file_name().and_then(|n| n.to_str()),
            Some("one-1.txt"),
            "collision target must keep the extension"
        );
        assert_eq!(fs::read_to_string(&target).unwrap(), "one");

        // Zweite Extraktion → nächster Counter `one-2.txt`.
        let target2 = extract(&dir.join("one.zip"), &dir).unwrap();
        assert!(target2.is_file(), "expected file, got {target2:?}");
        assert_eq!(
            target2.file_name().and_then(|n| n.to_str()),
            Some("one-2.txt"),
            "second collision target must keep the extension"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn end_to_end_tar_gz_nested_resolve() {
        let dir = std::env::temp_dir().join(format!("yzg-fs-targz-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("x.txt"), "x").unwrap();
        fs::write(dir.join("y.txt"), "y").unwrap();

        let sources = vec![dir.join("x.txt"), dir.join("y.txt")];
        compress(&sources, &dir, &dir.join("stuff.tar.gz")).unwrap();

        let target = extract(&dir.join("stuff.tar.gz"), &dir).unwrap();
        // 2 Dateien → Ordner "stuff".
        assert!(target.is_dir());
        assert!(target.join("x.txt").exists());
        assert!(target.join("y.txt").exists());

        let _ = fs::remove_dir_all(&dir);
    }
}
