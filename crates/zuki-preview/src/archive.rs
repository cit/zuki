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
    fn archive_read_support_format_raw(a: *mut c_void) -> c_int;
    fn archive_read_support_filter_all(a: *mut c_void) -> c_int;
    fn archive_read_open_fd(a: *mut c_void, fd: c_int, block_size: usize) -> c_int;
    fn archive_read_next_header(a: *mut c_void, entry: *mut *mut c_void) -> c_int;
    fn archive_entry_pathname(e: *const c_void) -> *const c_char;
    fn archive_entry_size(e: *const c_void) -> i64;
    fn archive_entry_filetype(e: *const c_void) -> c_int;
    fn archive_read_data(a: *mut c_void, buf: *mut c_void, len: usize, offset: i64) -> isize;
}

// Public libarchive return values (see archive.h): OK = 0,
// EOF = 1 ("found end of archive"), anything negative is a failure.
const ARCHIVE_OK: c_int = 0;
const ARCHIVE_EOF: c_int = 1;
/// "Partial success: the operation succeeded, but a non-critical error
/// was encountered" (archive.h) — e.g. a name that cannot be converted
/// to the locale. NOT a failure; it used to be treated as one.
const ARCHIVE_WARN: c_int = -20;
/// "Retry might succeed" (archive.h).
const ARCHIVE_RETRY: c_int = -10;

/// libarchive status: success, possibly with a warning.
fn succeeded(status: c_int) -> bool {
    status == ARCHIVE_OK || status == ARCHIVE_WARN
}
// A sane read block size; 0 disables libarchive's size detection and
// breaks format probing (observed: the 7z reader runs first and swallows
// the stream).
const READ_BLOCK_SIZE: usize = 10240;
const AE_IFMT: c_int = 0o170000;
const AE_IFDIR: c_int = 0o040000;

/// An open libarchive read handle over a file. The `File` stays alive
/// for the lifetime of the reader so the fd passed to libarchive
/// remains valid. Use `open` for container listings and
/// `open_raw_stream` for single compressed streams.
struct ArchiveReader {
    handle: *mut c_void,
    _file: File,
}

impl ArchiveReader {
    /// Opens `path` for a header-only container listing (tar, zip, 7z,
    /// …). The `File` stays alive for the lifetime of the reader so the
    /// fd passed to libarchive remains valid.
    fn open(path: &Path) -> io::Result<Self> {
        Self::open_with(path, true)
    }

    /// Opens `path` for reading a **single compressed stream**
    /// (`.log.gz`, `README.md.zst`, …). Registers only the RAW format
    /// reader — `archive_read_support_format_all` deliberately excludes
    /// it — so libarchive acts as a pure decompression pipeline
    /// (`filter_all` does the actual work). This matters because the
    /// container readers would hijack plain streams: with
    /// `format_all`, the mtree reader's bid heuristic accepts any
    /// short, mostly-printable line-oriented text as mtree and then
    /// FATALs on the parse ("Missing type keyword") — observed on
    /// libarchive 3.7 with one-line gzip payloads.
    fn open_raw_stream(path: &Path) -> io::Result<Self> {
        Self::open_with(path, false)
    }

    fn open_with(path: &Path, all_formats: bool) -> io::Result<Self> {
        let file = File::open(path)?;
        let handle = unsafe { archive_read_new() };
        if handle.is_null() {
            return Err(io::Error::other("libarchive: no memory"));
        }
        // SAFETY: `handle` is a live archive handle; the support_*
        // calls only register readers/filters and take no ownership.
        let ok = unsafe {
            (if all_formats {
                succeeded(archive_read_support_format_all(handle))
            } else {
                succeeded(archive_read_support_format_raw(handle))
            }) && succeeded(archive_read_support_filter_all(handle))
                && succeeded(archive_read_open_fd(
                    handle,
                    file.as_raw_fd(),
                    READ_BLOCK_SIZE,
                ))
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
        let mut status = unsafe { archive_read_next_header(self.handle, &mut raw) };
        for _ in 0..3 {
            if status != ARCHIVE_RETRY {
                break;
            }
            // SAFETY: as above.
            status = unsafe { archive_read_next_header(self.handle, &mut raw) };
        }
        match status {
            ARCHIVE_OK | ARCHIVE_WARN => {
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

/// Decompressed content of a single compressed stream
/// (`.log.gz`, `README.md.zst`, …).
pub(crate) struct CompressedEntry {
    /// Decompressed bytes (capped at the caller's `limit`).
    pub data: Vec<u8>,
    /// True when the entry continues past `limit`.
    pub truncated: bool,
}

/// Reads up to `limit` decompressed bytes of `path` via the RAW
/// reader + all filters (see `open_raw_stream`): libarchive acts as a
/// decompression pipeline, so the result is the payload as a single
/// entry. Returns `None` for unreadable input, corrupt compressed
/// data, and empty payloads. Note that *any* container compressed
/// into one of these streams (a tar.gz named `foo.gz`) comes back as
/// its raw bytes here — callers must decide what to do with them
/// (the text preview rejects NUL-containing payloads, which is how
/// containers are filtered).
pub(crate) fn read_single_compressed(path: &Path, limit: usize) -> Option<CompressedEntry> {
    let mut reader = ArchiveReader::open_raw_stream(path).ok()?;
    // No entry at all (not a readable stream) or a hard error.
    reader.next_entry().ok()?.as_ref()?;
    let mut data: Vec<u8> = Vec::new();
    let mut truncated = false;
    let mut block = [0u8; 65536];
    let mut warnings = 0u32;
    loop {
        // SAFETY: `handle` is live, `block` is a writable buffer of
        // exactly `block.len()` bytes, offset 0.
        let read =
            unsafe { archive_read_data(reader.handle, block.as_mut_ptr().cast(), block.len(), 0) };
        if read == ARCHIVE_WARN as isize || read == ARCHIVE_RETRY as isize {
            // Not fatal (see the constants); try the next block, but
            // never loop forever on a stream that keeps warning.
            warnings += 1;
            if warnings > 8 {
                return None;
            }
            continue;
        }
        if read < 0 {
            return None;
        }
        if read == 0 {
            break; // end of the entry's data
        }
        let take = (read as usize).min(limit - data.len());
        data.extend_from_slice(&block[..take]);
        if data.len() >= limit {
            // The chunk filled the cap: the entry continues either
            // within this chunk or further ahead — the probe byte
            // only decides the second case.
            truncated = take < read as usize
                || unsafe { archive_read_data(reader.handle, block.as_mut_ptr().cast(), 1, 0) } > 0;
            break;
        }
    }
    if data.is_empty() {
        // Nothing to preview; the hex dump of the compressed bytes
        // is the more honest fallback.
        return None;
    }
    Some(CompressedEntry { data, truncated })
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
            "zuki-archive-{label}-{}-{stamp}",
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

    /// Hermetic gzip stream: header + stored (uncompressed) deflate
    /// block + CRC32/isize trailer. Payloads stay below the 64 KiB
    /// stored-block limit; verified against `gzip -t`/`gzip -dc`.
    fn gzip_store(data: &[u8]) -> Vec<u8> {
        fn crc32(data: &[u8]) -> u32 {
            let mut table = [0u32; 256];
            for (i, slot) in table.iter_mut().enumerate() {
                let mut c = i as u32;
                for _ in 0..8 {
                    c = if c & 1 != 0 {
                        0xEDB8_8320 ^ (c >> 1)
                    } else {
                        c >> 1
                    };
                }
                *slot = c;
            }
            let mut c = u32::MAX;
            for &byte in data {
                c = table[((c ^ byte as u32) & 0xFF) as usize] ^ (c >> 8);
            }
            c ^ u32::MAX
        }
        let mut out = vec![0x1f, 0x8b, 0x08, 0, 0, 0, 0, 0, 0, 0x03];
        out.push(1); // BFINAL=1, BTYPE=00 (stored)
        out.extend_from_slice(&(data.len() as u16).to_le_bytes());
        out.extend_from_slice(&(!(data.len() as u16)).to_le_bytes());
        out.extend_from_slice(data);
        out.extend_from_slice(&crc32(data).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out
    }

    #[test]
    fn reads_single_gzip_member() {
        let path = temp_path("gz-single");
        std::fs::write(&path, gzip_store(b"hello gzip world\n")).unwrap();
        let entry = read_single_compressed(&path, 1024).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(entry.data, b"hello gzip world\n");
        assert!(!entry.truncated);
    }

    #[test]
    fn truncates_gzip_at_limit() {
        let path = temp_path("gz-trunc");
        std::fs::write(&path, gzip_store(&[b'x'; 4096])).unwrap();
        let entry = read_single_compressed(&path, 100).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(entry.data.len(), 100);
        assert!(entry.truncated);
    }

    #[test]
    fn reads_concatenated_gzip_members_as_one_stream() {
        // The gzip filter concatenates members transparently — the
        // stream is one continuous payload, not a collection.
        let mut stream = gzip_store(b"one\n");
        stream.extend_from_slice(&gzip_store(b"two\n"));
        let path = temp_path("gz-multi");
        std::fs::write(&path, stream).unwrap();
        let entry = read_single_compressed(&path, 1024).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(entry.data, b"one\ntwo\n");
    }

    #[test]
    fn passes_through_decompressed_container_bytes() {
        // A tar inside a gzip named `foo.gz` is not recognized as a
        // container here — the RAW reader hands back the decompressed
        // tar bytes. The text preview rejects them via its NUL check
        // (the dispatch-level protection for real `*.tar.gz` files is
        // the archive listing, which runs first).
        let tar = make_tar(&[("dir", b"", true), ("dir/a.txt", b"hello", false)]);
        let path = temp_path("gz-tar");
        std::fs::write(&path, gzip_store(&tar)).unwrap();
        let entry = read_single_compressed(&path, 1024 * 1024).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(entry.data, tar);
    }

    #[test]
    fn rejects_corrupt_gzip_payload() {
        let mut stream = gzip_store(b"some text\n");
        stream[12] ^= 0xFF; // corrupt the stored-block length
        let path = temp_path("gz-corrupt");
        std::fs::write(&path, stream).unwrap();
        assert!(read_single_compressed(&path, 1024).is_none());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn rejects_empty_gzip_member() {
        let path = temp_path("gz-empty");
        std::fs::write(&path, gzip_store(b"")).unwrap();
        assert!(read_single_compressed(&path, 1024).is_none());
        let _ = std::fs::remove_file(&path);
    }
}
