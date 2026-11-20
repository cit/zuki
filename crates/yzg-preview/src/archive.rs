//! Streaming archive listing via the system libarchive (ADR-0002 §5).
//!
//! The listing reads **headers only**: `archive_read_next_header` advances
//! through the entries without extracting any data, so the preview never
//! writes into the filesystem. libarchive is a hard runtime dependency
//! (like zoxide, fd, rg and pdftoppm) and is present on all target
//! distributions; it knows zip, tar (incl. all compression layers), 7z,
//! rar, cpio, ar, xar, iso9660 and friends.
//!
//! The `libarchive2` crate was rejected in ADR-0002 (CMake bundling, no
//! system-library choice), so this is a thin own FFI layer over the
//! stable `archive_read_*` API.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;
use std::path::Path;

/// One archive entry as far as the preview needs it.
pub(crate) struct ArchiveEntry {
    pub name: String,
    pub size: u64,
    pub is_dir: bool,
}

// Opaque libarchive handles, held as raw pointers.
#[link(name = "archive")]
unsafe extern "C" {
    fn archive_read_new() -> *mut c_void;
    fn archive_read_free(a: *mut c_void);
    fn archive_read_support_format_all(a: *mut c_void) -> c_int;
    fn archive_read_support_filter_all(a: *mut c_void) -> c_int;
    fn archive_read_open_fd(a: *mut c_void, fd: c_int, block_size: usize) -> c_int;
    fn archive_read_next_header(a: *mut c_void, entry: *mut *mut c_void) -> c_int;
    fn archive_entry_pathname(e: *const c_void) -> *const c_char;
    fn archive_entry_size(e: *const c_void) -> i64;
    fn archive_entry_filetype(e: *const c_void) -> c_int;
}

// Public libarchive return values (see archive.h): OK = 0,
// EOF = 1 ("found end of archive"), anything negative is a failure.
const ARCHIVE_OK: c_int = 0;
const ARCHIVE_EOF: c_int = 1;
// A sane read block size; 0 disables libarchive's size detection and
// breaks format probing (observed: the 7z reader runs first and swallows
// the stream).
const READ_BLOCK_SIZE: usize = 10240;
const AE_IFMT: c_int = 0o170000;
const AE_IFDIR: c_int = 0o040000;

/// Opens `path` for a header-only listing. The `File` stays alive for the
/// lifetime of the reader so the fd passed to libarchive remains valid.
struct ArchiveReader {
    handle: *mut c_void,
    _file: File,
}

impl ArchiveReader {
    fn open(path: &Path) -> io::Result<Self> {
        let file = File::open(path)?;
        let handle = unsafe { archive_read_new() };
        if handle.is_null() {
            return Err(io::Error::other("libarchive: no memory"));
        }
        // SAFETY: `handle` is a live archive handle; both support_* calls
        // only register readers/filters and take no ownership.
        let ok = unsafe {
            archive_read_support_format_all(handle) == ARCHIVE_OK
                && archive_read_support_filter_all(handle) == ARCHIVE_OK
                && archive_read_open_fd(handle, file.as_raw_fd(), READ_BLOCK_SIZE) == ARCHIVE_OK
        };
        if !ok {
            unsafe { archive_read_free(handle) };
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "not a readable archive",
            ));
        }
        Ok(Self {
            handle,
            _file: file,
        })
    }

    /// The next entry, or `None` at the end of the archive.
    fn next_entry(&mut self) -> io::Result<Option<ArchiveEntry>> {
        let mut raw: *mut c_void = std::ptr::null_mut();
        // SAFETY: `handle` is a live archive; `raw` is a writable slot that
        // libarchive fills with an entry valid until the next call.
        let status = unsafe { archive_read_next_header(self.handle, &mut raw) };
        match status {
            ARCHIVE_OK => {
                if raw.is_null() {
                    return Err(io::Error::new(io::ErrorKind::InvalidData, "null entry"));
                }
                // SAFETY: `raw` is a live entry owned by the archive.
                let entry = unsafe {
                    let name = archive_entry_pathname(raw);
                    let name = if name.is_null() {
                        String::from("<unnamed>")
                    } else {
                        CStr::from_ptr(name).to_string_lossy().into_owned()
                    };
                    let size = archive_entry_size(raw).max(0) as u64;
                    let is_dir = archive_entry_filetype(raw) & AE_IFMT == AE_IFDIR;
                    ArchiveEntry { name, size, is_dir }
                };
                Ok(Some(entry))
            }
            ARCHIVE_EOF => Ok(None),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "corrupt or unsupported archive",
            )),
        }
    }
}

impl Drop for ArchiveReader {
    fn drop(&mut self) {
        // SAFETY: `handle` was created by archive_read_new and is still
        // owned by this struct.
        unsafe { archive_read_free(self.handle) };
    }
}

/// Lists the first `max_entries` entries of the archive at `path`.
///
/// Reads one entry beyond the maximum so the caller can tell that the
/// listing is truncated, then stops — a large archive is never scanned
/// through completely for the preview.
pub(crate) fn list_archive(path: &Path, max_entries: usize) -> io::Result<Vec<ArchiveEntry>> {
    let mut reader = ArchiveReader::open(path)?;
    let mut entries = Vec::new();
    while entries.len() < max_entries + 1 {
        match reader.next_entry()? {
            Some(entry) => entries.push(entry),
            None => break,
        }
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A minimal ustar byte stream (hermetic, no external tools).
    fn make_tar(entries: &[(&str, &[u8], bool)]) -> Vec<u8> {
        fn octal(dst: &mut [u8], value: u64) {
            let digits = format!("{:07o}", value);
            for (i, ch) in digits.bytes().enumerate() {
                dst[i] = ch;
            }
            dst[7] = 0;
        }
        let mut out = Vec::new();
        for (name, content, is_dir) in entries {
            let mut header = [0u8; 512];
            header[..name.len()].copy_from_slice(name.as_bytes());
            octal(&mut header[100..108], if *is_dir { 0o755 } else { 0o644 });
            octal(
                &mut header[124..136],
                if *is_dir { 0 } else { content.len() as u64 },
            );
            header[156] = if *is_dir { b'5' } else { b'0' };
            header[257..263].copy_from_slice(b"ustar\0");
            header[263..265].copy_from_slice(b"00");
            header[148..156].fill(b' ');
            let sum = header.iter().fold(0u32, |acc, b| acc + *b as u32);
            header[148..156].copy_from_slice(format!("{:06o}\0 ", sum).as_bytes());
            out.extend_from_slice(&header);
            if !is_dir {
                out.extend_from_slice(content);
                let pad = (512 - (content.len() % 512)) % 512;
                out.extend(std::iter::repeat_n(0u8, pad));
            }
        }
        out.extend_from_slice(&[0u8; 1024]);
        out
    }

    fn temp_path(label: &str) -> std::path::PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "yzg-archive-{label}-{}-{stamp}",
            std::process::id()
        ))
    }

    #[test]
    fn lists_tar_headers_without_extracting() {
        let path = temp_path("tar");
        std::fs::write(
            &path,
            make_tar(&[("dir", b"", true), ("dir/a.txt", b"hello", false)]),
        )
        .unwrap();
        let entries = list_archive(&path, 100).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].name, "dir");
        assert!(entries[0].is_dir);
        assert_eq!(entries[1].name, "dir/a.txt");
        assert_eq!(entries[1].size, 5);
        assert!(!entries[1].is_dir);
    }

    #[test]
    fn stops_at_the_entry_limit() {
        let names: Vec<String> = (0..10).map(|i| format!("file{i}")).collect();
        let content: &[u8] = b"x";
        let items: Vec<(&str, &[u8], bool)> =
            names.iter().map(|n| (n.as_str(), content, false)).collect();
        let path = temp_path("limit");
        std::fs::write(&path, make_tar(&items)).unwrap();
        let entries = list_archive(&path, 3).unwrap();
        let _ = std::fs::remove_file(&path);
        // One beyond the limit, so the caller can detect truncation.
        assert_eq!(entries.len(), 4);
        assert_eq!(entries[3].name, "file3");
    }

    #[test]
    fn unreadable_data_is_an_error_not_a_panic() {
        let path = temp_path("bad");
        std::fs::write(&path, b"this is not an archive at all").unwrap();
        let result = list_archive(&path, 10);
        let _ = std::fs::remove_file(&path);
        assert!(result.is_err());
    }
}
