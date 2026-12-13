//! Compress/Extract for archives (zip, tar, 7z, RAR, pure
//! file compression). Only runs in the FileOps lane.
//!
//! Semantics mirror Yazi's built-in `extract` plugin: extraction first
//! goes into a temp folder in the target directory, then "tidys" the
//! result (single entry → renamed there, multiple → folder
//! after the archive name without extension). Doubly wrapped tar
//! compressions (`a.tar.gz` → `a.tar`) are resolved recursively.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use zuki_core::{ArchiveKind, trim_archive_ext};

use crate::OpError;

/// Compresses `sources` (all children of `dst`) into ONE archive
/// `archive` (also in `dst`). The format comes from the
/// extension of the archive name (`ArchiveKind::detect`).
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

    // All sources are in dst (selection/cursor) → base names as
    // relative paths, so the archive entries stay clean.
    let basenames: Vec<String> = sources
        .iter()
        .map(|p| {
            p.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| p.display().to_string())
        })
        .collect();

    // A source whose name starts with "-" would be parsed as an
    // option by zip/7z (tar is guarded with "--"); reject with a
    // clear error instead of misbehaving.
    if let Some(bad) = basenames.iter().find(|b| b.starts_with('-')) {
        return Err(OpError::SourceNameStartsWithDash(bad.clone()));
    }

    // The archive must not be one of its own sources: the existing
    // target is deleted below, so a self-referencing archive would
    // delete its input and then read its own growing output (an
    // unbounded loop for gzip-style single-file formats).
    if let Ok(archive_real) = archive.canonicalize()
        && sources
            .iter()
            .any(|s| s.canonicalize().ok().as_ref() == Some(&archive_real))
    {
        return Err(OpError::ArchiveIsSource(
            archive.to_string_lossy().into_owned(),
        ));
    }

    // Never touch an existing file: an occupied name gets a numbered
    // one (`a-1.tar.gz`). Before, the old file was deleted first — even
    // when the request then failed its own checks.
    let target = free_archive_path(archive, &name);
    let target_arg = target.to_string_lossy().into_owned();

    match kind {
        // Pure file compression: only for ONE file.
        ArchiveKind::Gz | ArchiveKind::Xz | ArchiveKind::Zst | ArchiveKind::Bz2 => {
            if sources.len() != 1 {
                return Err(OpError::Io(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    format!("{name}: only a single file can be {name}"),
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
            run_with_stdout(&program, &args, Some(dst), &target)?;
        }
        // Collection formats: zip / tar / 7z. The output is the full
        // target path (the sources are relative to `dst`), so an archive
        // name with a folder part lands where the message says.
        _ => {
            let (program, args) = compress_many_command(&basenames, &target_arg, kind)?;
            run_tool(&program, &args, dst)?;
        }
    }
    Ok(target)
}

/// `archive` if nothing is there, else the first free `base-N.ext`
/// where `.ext` is the WHOLE archive extension (`a.tar.gz` →
/// `a-1.tar.gz`, not `a.tar-1.gz`, which would be a different format).
fn free_archive_path(archive: &Path, name: &str) -> PathBuf {
    let occupied = |p: &Path| fs::symlink_metadata(p).is_ok();
    if !occupied(archive) {
        return archive.to_path_buf();
    }
    let base = trim_archive_ext(name);
    let ext = &name[base.len()..];
    let parent = archive.parent().unwrap_or_else(|| Path::new("."));
    (1u32..)
        .map(|i| parent.join(format!("{base}-{i}{ext}")))
        .find(|candidate| !occupied(candidate))
        .expect("an unbounded counter always finds a free name")
}

/// Extracts `src` (an archive in `dst`) into `dst` according to yazi-`tidy` rules.
/// Returns the target path (file or directory).
pub fn extract(src: &Path, dst: &Path) -> Result<PathBuf, OpError> {
    let name = src
        .file_name()
        .ok_or_else(|| OpError::MissingName(src.to_path_buf()))?
        .to_string_lossy()
        .into_owned();
    let kind = ArchiveKind::detect(&name);
    if !kind.is_extractable() {
        return Err(OpError::NotArchive(name));
    }

    let tmp = create_extract_tmp(dst)?;
    let mut created = vec![tmp.clone()];
    // First really extract into tmp, then tidy (single entry /
    // multiple / doubly wrapped tar compression).
    let archive_name = name.clone();
    let result = (|| -> Result<PathBuf, OpError> {
        extract_into(src, &tmp)?;
        tidy(&tmp, dst, &archive_name, &mut created)
    })();
    // On success the temp dirs were renamed away (no-op); on error
    // this removes everything still around (including the inner
    // temps of the doubly wrapped tar loop).
    for dir in &created {
        let _ = fs::remove_dir_all(dir);
    }
    result
}

/// Creates a private extraction temp dir in `dst`
/// (`.zuki-extract-<pid>`, `-1`, `-2`, … on collision). The `create_dir`
/// call is the atomic collision check (so concurrent FileOps tasks
/// never share a dir) and the mode is 0700, so an extraction is not
/// observable by other local users while in flight.
fn create_extract_tmp(dst: &Path) -> Result<PathBuf, OpError> {
    use std::os::unix::fs::PermissionsExt;
    let base = format!(".zuki-extract-{}", std::process::id());
    for i in 0..1000u32 {
        let candidate = if i == 0 {
            dst.join(&base)
        } else {
            dst.join(format!("{base}-{i}"))
        };
        match fs::create_dir(&candidate) {
            Ok(()) => {
                fs::set_permissions(&candidate, fs::Permissions::from_mode(0o700))?;
                return Ok(candidate);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.into()),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "too many concurrent extractions",
    )
    .into())
}

/// "Tidy" after extraction from `cur` → `dst` (yazi `tidy`). Every
/// extra temp dir created along the way is recorded in `created` so
/// the caller can clean it up on failure.
fn tidy(
    cur: &Path,
    dst: &Path,
    archive_name: &str,
    created: &mut Vec<PathBuf>,
) -> Result<PathBuf, OpError> {
    // Doubly wrapped tar compression: `a.tar.gz` → in tmp `a.tar` →
    // that is further extracted into `cur2`, until no plain tar is
    // left (yazi recursion).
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
            let next = unique_path(&dst.join(format!(".zuki-extract-{}", std::process::id())));
            fs::create_dir(&next)?;
            created.push(next.clone());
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
        // Single entry (file or directory): rename directly to dst.
        let only = &entries[0];
        let is_dir = only.is_dir();
        let target = unique_path_with_kind(
            &dst.join(
                only.file_name()
                    .ok_or_else(|| OpError::MissingName(only.clone()))?,
            ),
            is_dir,
        );
        fs::rename(only, &target)?;
        let _ = fs::remove_dir(&cur);
        Ok(target)
    } else {
        // Multiple entries: the temp folder becomes the target folder after the
        // archive name without extension (yazi `trim_ext`).
        let target = unique_path(&dst.join(trim_archive_ext(archive_name)));
        fs::rename(&cur, &target)?;
        Ok(target)
    }
}

fn is_plain_tar(name: &str) -> bool {
    matches!(ArchiveKind::detect(name), ArchiveKind::Tar)
}

/// Extracts `src` into `into` (without tidy) with tool fallback.
fn extract_into(src: &Path, into: &Path) -> Result<(), OpError> {
    let name = src
        .file_name()
        .ok_or_else(|| OpError::MissingName(src.to_path_buf()))?
        .to_string_lossy();
    let kind = ArchiveKind::detect(&name);

    // Pure file compression: decompressor with stdout → file into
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

    // Primary tool; on "tool missing" falls back to 7z (almost all formats).
    // Entry validation first: the tools' own protections against
    // traversal depend on their versions — reject `..`-entries before
    // anything is written (see `validate_entries`).
    validate_entries(src, kind)?;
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

// ---------- Entry validation (path traversal) ----------

/// Checks one archive entry name. An entry containing a `..`
/// component could write outside the extraction directory (path
/// traversal) — legitimate archives never store such entries.
/// Leading slashes are tolerated (the tools strip them on extraction;
/// e.g. zips created from absolute paths).
fn check_entry_name(name: &str) -> Result<(), String> {
    let stripped = name.strip_prefix('/').unwrap_or(name);
    if stripped.is_empty() {
        return Ok(());
    }
    if Path::new(stripped)
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(format!("entry contains a '..' component: {name}"));
    }
    Ok(())
}

/// Parses `7z l -slt` output: the `Path = <name>` lines. The archive
/// itself is listed before the first all-dash separator line and is
/// no entry.
fn parse_7z_listing(stdout: &str) -> Vec<String> {
    let is_separator = |line: &str| {
        let t = line.trim_end();
        t.len() >= 7 && t.chars().all(|c| c == '-')
    };
    let mut names = Vec::new();
    let mut past_header = false;
    for line in stdout.lines() {
        if is_separator(line) {
            past_header = true;
            continue;
        }
        if past_header && let Some(name) = line.strip_prefix("Path = ") {
            names.push(name.to_string());
        }
    }
    names
}

/// Lists the entry names of `src` (header-only, no extraction) with
/// the tool that would extract it.
fn list_entry_names(src: &Path, kind: ArchiveKind) -> Result<Vec<String>, OpError> {
    let s = src.to_string_lossy().into_owned();
    let (program, args) = match kind {
        ArchiveKind::Zip => ("unzip", vec!["-Z1".to_string(), s]),
        ArchiveKind::SevenZip | ArchiveKind::Rar => {
            ("7z", vec!["l".to_string(), "-slt".to_string(), s])
        }
        // tar auto-detects the gzip/xz/bz2/zstd wrapper
        _ => ("tar", vec!["-tf".to_string(), s]),
    };
    // stdin closed: an encrypted archive must fail, not wait for a
    // password on the terminal zuki was started from.
    let output = Command::new(program)
        .args(&args)
        .stdin(std::process::Stdio::null())
        .output()?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(OpError::ToolFailed {
            program: program.to_string(),
            detail: stderr,
        });
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let names = if program == "7z" {
        parse_7z_listing(&stdout)
    } else {
        stdout.lines().map(|l| l.to_string()).collect()
    };
    Ok(names)
}

/// Rejects the archive before any extraction when an entry is unsafe
/// (a `..` component): the entry could write outside the extraction
/// directory. Symlink entries are covered by the tools' own
/// protections (GNU tar refuses to extract through a symlink member;
/// UnZip strips parent components) — a symlink target that merely
/// points outside is legitimate (e.g. venv archives) and kept.
fn validate_entries(src: &Path, kind: ArchiveKind) -> Result<(), OpError> {
    for name in list_entry_names(src, kind)? {
        if let Err(_detail) = check_entry_name(&name) {
            return Err(OpError::UnsafeArchiveEntry(name));
        }
    }
    Ok(())
}

// ---------- Command builder (pure & testable) ----------

/// Command for compressing multiple sources (zip/tar/7z).
pub(crate) fn compress_many_command(
    basenames: &[String],
    archive_name: &str,
    kind: ArchiveKind,
) -> Result<(String, Vec<String>), OpError> {
    let invalid = || OpError::EmptySources;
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
        // "--" ends option parsing, so a source named e.g.
        // "--remove-files" is treated as a file, not an option.
        ArchiveKind::Tar => vec!["-c".into(), "-f".into(), base, "--".into()],
        ArchiveKind::TarGz => vec!["-c".into(), "-z".into(), "-f".into(), base, "--".into()],
        ArchiveKind::TarXz => vec!["-c".into(), "-J".into(), "-f".into(), base, "--".into()],
        ArchiveKind::TarBz2 => vec!["-c".into(), "-j".into(), "-f".into(), base, "--".into()],
        ArchiveKind::TarZst => vec!["-c".into(), "--zstd".into(), "-f".into(), base, "--".into()],
        _ => return Err(OpError::CannotCompressAs(archive_name.to_string())),
    };
    let args = if kind == ArchiveKind::Zip || kind == ArchiveKind::SevenZip {
        args
    } else {
        // tar: append the sources.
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

/// Command for pure file compression (single source → file).
pub(crate) fn compress_single_file_command(
    kind: ArchiveKind,
    source_name: &str,
    archive_name: &str,
) -> Result<(String, Vec<String>), OpError> {
    // stdout is routed into the archive by the caller.
    let program = match kind {
        ArchiveKind::Gz => "gzip",
        ArchiveKind::Xz => "xz",
        ArchiveKind::Zst => "zstd",
        ArchiveKind::Bz2 => "bzip2",
        _ => return Err(OpError::NotSingleFileFormat(archive_name.to_string())),
    };
    let _ = archive_name;
    Ok((
        program.to_string(),
        vec!["-c".to_string(), source_name.to_string()],
    ))
}

/// Primary tool for extract.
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
        ArchiveKind::SevenZip | ArchiveKind::Rar => (
            "7z".into(),
            vec!["x".into(), "-y".into(), format!("-o{i}"), "--".into(), s],
        ),
        _ => (
            "tar".into(),
            vec!["-x".into(), "-f".into(), s, "-C".into(), i],
        ),
    }
}

fn sevenzip_extract_command(src: &Path, into: &Path) -> (String, Vec<String>) {
    let s = src.to_string_lossy().into_owned();
    let i = into.to_string_lossy().into_owned();
    // `-o` takes the directory glued on (`-o<dir>`); as a separate
    // argument 7z fails with "Too short switch". `--` ends the
    // switches, so an archive path can never be read as one.
    (
        "7z".into(),
        vec!["x".into(), "-y".into(), format!("-o{i}"), "--".into(), s],
    )
}

fn decompress_command(kind: ArchiveKind, src: &Path) -> (String, Vec<String>) {
    let s = src.to_string_lossy().into_owned();
    match kind {
        ArchiveKind::Gz => ("gzip".into(), vec!["-dc".into(), s]),
        ArchiveKind::Xz => ("xz".into(), vec!["-dc".into(), s]),
        ArchiveKind::Zst => ("zstd".into(), vec!["-dc".into(), s]),
        ArchiveKind::Bz2 => ("bzip2".into(), vec!["-dc".into(), s]),
        _ => unreachable!("decompress_command is only for Gz/Xz/Zst/Bz2"),
    }
}
// ---------- Tool execution ----------

fn run_tool(program: &str, args: &[String], cwd: &Path) -> Result<(), OpError> {
    run_tool_prog(program, args, Some(cwd))
}

/// Runs an archive tool with stdin closed (a password prompt must fail,
/// not hang), stdout discarded, stderr collected on a side thread (no
/// pipe stall) and the same 10-minute backstop as `run_with_stdout`.
fn run_tool_prog(program: &str, args: &[String], cwd: Option<&Path>) -> Result<(), OpError> {
    use std::io::Read;
    use std::process::Stdio;
    let mut child = Command::new(program)
        .args(args)
        .current_dir(cwd.unwrap_or_else(|| Path::new(".")))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut stderr_pipe = child.stderr.take();
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        if let Some(pipe) = stderr_pipe.as_mut() {
            let _ = pipe.read_to_string(&mut text);
        }
        text
    });
    let status = wait_with_timeout(&mut child, std::time::Duration::from_secs(600))?;
    let stderr = reader.join().unwrap_or_default();
    let stderr = stderr.trim();
    match status {
        Some(status) if status.success() => Ok(()),
        Some(status) => Err(OpError::ToolFailed {
            program: program.to_string(),
            detail: if stderr.is_empty() {
                status.to_string()
            } else {
                stderr.to_string()
            },
        }),
        None => Err(OpError::ToolFailed {
            program: program.to_string(),
            detail: "timed out".to_string(),
        }),
    }
}

/// Runs `program args` and writes the stdout to `out`. A backstop
/// timeout kills pathological runs (e.g. a growing input); on any
/// failure the partially written `out` is removed.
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
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::from(file))
        .spawn()?;
    let success = wait_with_timeout(&mut child, std::time::Duration::from_secs(600))?
        .map(|status| status.success())
        .unwrap_or(false);
    if !success {
        let _ = fs::remove_file(out);
        return Err(OpError::Io(std::io::Error::other(format!(
            "{program} failed or timed out"
        ))));
    }
    Ok(())
}

/// `child.wait()` with a backstop timeout (kills the child first).
/// `None` on timeout or wait error.
fn wait_with_timeout(
    child: &mut std::process::Child,
    timeout: std::time::Duration,
) -> Result<Option<std::process::ExitStatus>, OpError> {
    let start = std::time::Instant::now();
    loop {
        match child.try_wait()? {
            Some(status) => return Ok(Some(status)),
            None => {
                if start.elapsed() > timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Ok(None);
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
    }
}

// ---------- Helpers ----------

/// All direct child paths (including hidden), sorted.
fn list_children(dir: &Path) -> Result<Vec<PathBuf>, OpError> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir)? {
        out.push(entry?.path());
    }
    out.sort();
    Ok(out)
}

/// `path`, if it does not exist → `name`, `name-1`, `name-2`, …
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

/// Like [`unique_path`], but the existence check is type-dependent
/// (a directory is recognized as a directory, a file as a file) — prevents
/// `a` (file) from shifting to `a-1` when `a` would be a directory, etc.
pub(crate) fn unique_path_with_kind(path: &Path, is_dir: bool) -> PathBuf {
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
        assert_eq!(a, ["-c", "-z", "-f", "out.tar.gz", "--", "a"]);
        let (_, a) = compress_many_command(&["a".into()], "out.txz", ArchiveKind::TarXz).unwrap();
        assert_eq!(a, ["-c", "-J", "-f", "out.txz", "--", "a"]);
        let (_, a) = compress_many_command(&["a".into()], "out.tar", ArchiveKind::Tar).unwrap();
        assert_eq!(a, ["-c", "-f", "out.tar", "--", "a"]);
        let (_, a) =
            compress_many_command(&["a".into()], "out.tar.zst", ArchiveKind::TarZst).unwrap();
        assert_eq!(a, ["-c", "--zstd", "-f", "out.tar.zst", "--", "a"]);
        // A source named like a tar option stays a file.
        let (_, a) =
            compress_many_command(&["--remove-files".into()], "out.tar", ArchiveKind::Tar).unwrap();
        assert_eq!(a, ["-c", "-f", "out.tar", "--", "--remove-files"]);
    }

    #[test]
    fn compress_many_command_7z() {
        let (p, a) = compress_many_command(&["a".into()], "out.7z", ArchiveKind::SevenZip).unwrap();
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
        // 7z wants the output dir glued to the switch (`-o<dir>`); a
        // separate `-o` failed every 7z/RAR extraction ("Too short
        // switch"). `--` ends the switches before the archive path.
        assert_eq!(a, ["x", "-y", "-o/tmp/x", "--", "/d/a.rar"]);
        let (_, a) = sevenzip_extract_command(Path::new("/d/a.zip"), tmp);
        assert_eq!(a, ["x", "-y", "-o/tmp/x", "--", "/d/a.zip"]);
    }

    #[test]
    fn unique_path_appends_counter() {
        let dir = std::env::temp_dir().join("zuki-fs-unique-test");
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
    fn check_entry_name_rejects_parent_dir() {
        assert!(check_entry_name("a/b.txt").is_ok());
        assert!(check_entry_name("./a.txt").is_ok());
        // Leading slashes are stripped by the tools on extraction.
        assert!(check_entry_name("/abs/a.txt").is_ok());
        assert!(check_entry_name("/").is_ok());
        assert!(check_entry_name("..").is_err());
        assert!(check_entry_name("../a.txt").is_err());
        assert!(check_entry_name("a/../b.txt").is_err());
        assert!(check_entry_name("/../a.txt").is_err());
    }

    #[test]
    fn parse_7z_listing_skips_container_and_reads_entries() {
        let out = "\
7-Zip 26.06 (x64) : Copyright (c) 1999-2026 Igor Pavlov : 2026-11-06

Scanning the drive for archives:
1 file, 183 bytes (1 KiB)

Listing archive: a.7z

--
Path = a.7z
Type = 7z
Size = 123
Physical Size = 100

----------
Path = sub
Size = 0
Attributes = sD
Date/Time = 2026.01.01 00:00:00
----------
Path = sub/x.txt
Size = 1
Attributes = ...
Date/Time = 2026.01.01 00:00:00
----------
";
        assert_eq!(parse_7z_listing(out), vec!["sub", "sub/x.txt"]);
    }

    /// Minimal ustar member (single file) with the given name —
    /// enough for `tar -tf` to list it.
    fn ustar_member(name: &str, data: &[u8]) -> Vec<u8> {
        let mut header = [0u8; 512];
        let n = name.len().min(100);
        header[..n].copy_from_slice(&name.as_bytes()[..n]);
        header[100..107].copy_from_slice(b"0000644");
        let size_str = format!("{:011o}\0", data.len());
        header[124..136].copy_from_slice(size_str.as_bytes());
        header[136..147].copy_from_slice(b"0000000000\0");
        header[148..156].copy_from_slice(b"        "); // checksum placeholder
        header[156] = b'0'; // regular file
        header[257..263].copy_from_slice(b"ustar\0");
        header[263..265].copy_from_slice(b"00");
        let sum: u32 = header.iter().map(|&b| b as u32).sum();
        let sum_str = format!("{sum:06o} \0");
        header[148..156].copy_from_slice(sum_str.as_bytes());
        let mut out = Vec::with_capacity(512 + data.len() + 512);
        out.extend_from_slice(&header);
        out.extend_from_slice(data);
        let pad = (512 - (data.len() % 512)) % 512;
        out.extend(std::iter::repeat_n(0u8, pad));
        out.extend(std::iter::repeat_n(0u8, 1024)); // end-of-archive marker
        out
    }

    #[test]
    fn extract_rejects_parent_dir_entry() {
        let dir = std::env::temp_dir().join(format!("zuki-fs-evil-tar-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("evil.tar"), ustar_member("../evil.txt", b"pwned")).unwrap();
        let err = extract(&dir.join("evil.tar"), &dir).unwrap_err();
        assert!(
            matches!(&err, OpError::UnsafeArchiveEntry(e) if e == "../evil.txt"),
            "got {err:?}"
        );
        // Nothing escaped (or landed) in dst, no temp dir left behind.
        assert!(!dir.join("evil.txt").exists());
        let leftovers: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with(".zuki-extract"))
            .collect();
        assert!(leftovers.is_empty(), "leftover temp dirs: {leftovers:?}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn compress_refuses_self_referencing_archive() {
        let dir = std::env::temp_dir().join(format!("zuki-fs-selfgz-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("data.txt.gz"), "payload").unwrap();
        let err = compress(&[dir.join("data.txt.gz")], &dir, &dir.join("data.txt.gz")).unwrap_err();
        assert!(matches!(err, OpError::ArchiveIsSource(_)), "got {err:?}");
        // The (former) source must still exist untouched.
        assert_eq!(
            fs::read_to_string(dir.join("data.txt.gz")).unwrap(),
            "payload"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn compress_refuses_dash_basenames() {
        let dir = std::env::temp_dir().join(format!("zuki-fs-dash-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("-weird"), "x").unwrap();
        let err = compress(&[dir.join("-weird")], &dir, &dir.join("out.tar")).unwrap_err();
        assert!(
            matches!(&err, OpError::SourceNameStartsWithDash(n) if n == "-weird"),
            "got {err:?}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_stdout_compression_removes_partial_output() {
        let dir = std::env::temp_dir().join(format!("zuki-fs-failout-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let out = dir.join("missing.txt.gz");
        let err = run_with_stdout(
            "gzip",
            &["-c".to_string(), "missing.txt".to_string()],
            Some(&dir),
            &out,
        );
        assert!(err.is_err());
        assert!(!out.exists(), "partial output must be removed");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn unique_path_with_kind_preserves_extension() {
        let dir = std::env::temp_dir().join(format!("zuki-fs-uniquekind-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        // Existing file `a.txt` → `a-1.txt` (extension is kept).
        fs::write(dir.join("a.txt"), "").unwrap();
        assert_eq!(
            unique_path_with_kind(&dir.join("a.txt"), false),
            dir.join("a-1.txt")
        );
        // Directory collision: file `a` (file) does NOT collide with `a` (directory).
        let _ = fs::remove_file(dir.join("a"));
        fs::write(dir.join("a"), "").unwrap();
        assert_eq!(unique_path_with_kind(&dir.join("a"), true), dir.join("a"));
        let _ = fs::remove_file(dir.join("a"));
        fs::create_dir(dir.join("a")).unwrap();
        assert_eq!(unique_path_with_kind(&dir.join("a"), true), dir.join("a-1"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn end_to_end_zip_and_extract() {
        let dir = std::env::temp_dir().join(format!("zuki-fs-zip-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("a.txt"), "alpha").unwrap();
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::write(dir.join("sub").join("b.txt"), "beta").unwrap();

        // Compress: a.txt + sub/ → out.zip
        let sources = vec![dir.join("a.txt"), dir.join("sub")];
        compress(&sources, &dir, &dir.join("out.zip")).unwrap();
        assert!(dir.join("out.zip").exists());

        // Extract: out.zip → 2 entries (a.txt, sub/) → directory "out".
        let target = extract(&dir.join("out.zip"), &dir).unwrap();
        assert!(target.is_dir(), "expected dir, got {target:?}");
        assert!(target.join("a.txt").exists());
        assert!(target.join("sub").join("b.txt").exists());

        // Extract single-file archive → file, not directory. Collision
        // with the source file `one.txt` → counter target `one-1.txt`
        // (extension is preserved).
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

        // Second extraction → next counter `one-2.txt`.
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
        let dir = std::env::temp_dir().join(format!("zuki-fs-targz-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("x.txt"), "x").unwrap();
        fs::write(dir.join("y.txt"), "y").unwrap();

        let sources = vec![dir.join("x.txt"), dir.join("y.txt")];
        compress(&sources, &dir, &dir.join("stuff.tar.gz")).unwrap();

        let target = extract(&dir.join("stuff.tar.gz"), &dir).unwrap();
        // 2 files → directory "stuff".
        assert!(target.is_dir());
        assert!(target.join("x.txt").exists());
        assert!(target.join("y.txt").exists());

        let _ = fs::remove_dir_all(&dir);
    }

    fn tool(name: &str) -> bool {
        Command::new(name)
            .arg("--help")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok()
    }

    #[test]
    fn end_to_end_7z_extract() {
        // Every 7z/RAR extraction used to fail (`-o` as its own arg).
        if !tool("7z") {
            eprintln!("7z missing — skipping 7z extraction test");
            return;
        }
        let dir = std::env::temp_dir().join(format!("zuki-fs-7z-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::write(dir.join("src/a.txt"), "alpha").unwrap();
        fs::write(dir.join("src/b.txt"), "beta").unwrap();
        let sources = vec![dir.join("src/a.txt"), dir.join("src/b.txt")];
        compress(&sources, &dir.join("src"), &dir.join("pack.7z")).unwrap();
        assert!(dir.join("pack.7z").exists());
        let target = extract(&dir.join("pack.7z"), &dir).unwrap();
        assert!(target.is_dir(), "expected dir, got {target:?}");
        assert_eq!(fs::read_to_string(target.join("a.txt")).unwrap(), "alpha");
        assert_eq!(fs::read_to_string(target.join("b.txt")).unwrap(), "beta");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn compress_never_deletes_an_existing_file() {
        // The old code removed an existing file with the archive name
        // first — also when the request then failed its own checks.
        if !tool("zip") || !tool("gzip") {
            eprintln!("zip/gzip missing — skipping");
            return;
        }
        let dir = std::env::temp_dir().join(format!("zuki-fs-keep-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("a.txt"), "alpha").unwrap();
        fs::write(dir.join("b.txt"), "beta").unwrap();
        fs::write(dir.join("out.zip"), "precious").unwrap();
        let made = compress(&[dir.join("a.txt")], &dir, &dir.join("out.zip")).unwrap();
        assert_eq!(made, dir.join("out-1.zip"));
        assert_eq!(fs::read_to_string(dir.join("out.zip")).unwrap(), "precious");
        // A request that fails its checks (two files into .gz) leaves
        // the existing file alone.
        fs::write(dir.join("x.gz"), "precious too").unwrap();
        let sources = vec![dir.join("a.txt"), dir.join("b.txt")];
        assert!(compress(&sources, &dir, &dir.join("x.gz")).is_err());
        assert_eq!(
            fs::read_to_string(dir.join("x.gz")).unwrap(),
            "precious too"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn free_archive_name_keeps_the_whole_extension() {
        let dir = std::env::temp_dir().join(format!("zuki-fs-free-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let wanted = dir.join("a.tar.gz");
        assert_eq!(free_archive_path(&wanted, "a.tar.gz"), wanted);
        fs::write(&wanted, "").unwrap();
        assert_eq!(
            free_archive_path(&wanted, "a.tar.gz"),
            dir.join("a-1.tar.gz")
        );
        fs::write(dir.join("a-1.tar.gz"), "").unwrap();
        assert_eq!(
            free_archive_path(&wanted, "a.tar.gz"),
            dir.join("a-2.tar.gz")
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
