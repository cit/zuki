//! Pure formatting for the file info dialog.
//!
//! This crate knows no I/O and no clock — [`format_mode`] and
//! [`format_unix_time_at`] are deterministic and thus unit-testable.
//! [`format_unix_time`] is the wrapper for the local timezone.

use crate::entry::EntryKind;
use time::macros::format_description;
use time::{OffsetDateTime, UtcOffset};

/// Formatting template for absolute timestamps (deterministic, 'static).
/// `format_description!` knows component names, not %-strftime codes.
const TIME_FORMAT: &[time::format_description::FormatItem<'_>] =
    format_description!("[year]-[month]-[day] [hour]:[minute]:[second]");

/// Formats the permission bits of `mode` (from `st_mode`) as a
/// classic 10-character string (`-rw-r--r--`, `drwxr-xr-x`, …).
/// Symlinks always show `l` + `rwxrwxrwx` (the target carries the real
/// permissions). Suid/Sgid/Sticky are shown like `ls -l` as `s`/`S`, `t`/`T`
/// at the respective X position.
pub fn format_mode(mode: u32, kind: EntryKind) -> String {
    let first = match kind {
        EntryKind::Directory => 'd',
        EntryKind::File => '-',
        EntryKind::Symlink => 'l',
        EntryKind::Other => '?',
    };
    // Symlink metadata carries the permissions of the link (0o777), not of the target.
    let perm = if kind == EntryKind::Symlink { 0o777 } else { mode & 0o7777 };

    let mut out = String::with_capacity(10);
    out.push(first);
    // owner / group / other — Suid(0o4000)/Sgid(0o2000)/Sticky(0o1000)
    // are shown like `ls -l` at the X position: lowercase if x
    // is set, otherwise uppercase.
    let special_bits = [mode & 0o4000 != 0, mode & 0o2000 != 0, mode & 0o1000 != 0];
    for (shift, special_set) in [(6, special_bits[0]), (3, special_bits[1]), (0, special_bits[2])] {
        let p = (perm >> shift) & 0o7;
        out.push(if p & 0o4 != 0 { 'r' } else { '-' });
        out.push(if p & 0o2 != 0 { 'w' } else { '-' });
        match (p & 0o1 != 0, special_set) {
            (true, true) => out.push(match shift {
                0 => 't', // sticky + x
                _ => 's', // suid/sgid + x
            }),
            (true, false) => out.push('x'),
            (false, true) => {
                let ch = match shift {
                    6 => 'S', // suid without x
                    3 => 'S', // sgid without x
                    _ => 'T', // sticky without x
                };
                out.push(ch);
            }
            (false, false) => out.push('-'),
        }
    }
    out
}

/// Formats a Unix timestamp (seconds) in the local timezone.
/// Invalid timestamps yield `-`.
pub fn format_unix_time(secs: i64) -> String {
    let offset = UtcOffset::current_local_offset().unwrap_or(UtcOffset::UTC);
    format_unix_time_at(secs, offset)
}

/// Formats a Unix timestamp (seconds) with a fixed `offset`.
/// Deterministic → unit-testable.
pub fn format_unix_time_at(secs: i64, offset: UtcOffset) -> String {
    match OffsetDateTime::from_unix_timestamp(secs).map(|dt| dt.to_offset(offset)) {
        Ok(local) => local.format(TIME_FORMAT).unwrap_or_else(|_| "-".into()),
        Err(_) => "-".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_regular_file_mode() {
        assert_eq!(format_mode(0o644, EntryKind::File), "-rw-r--r--");
        assert_eq!(format_mode(0o755, EntryKind::File), "-rwxr-xr-x");
        assert_eq!(format_mode(0o600, EntryKind::File), "-rw-------");
    }

    #[test]
    fn formats_directory_and_symlink_mode() {
        assert_eq!(format_mode(0o755, EntryKind::Directory), "drwxr-xr-x");
        // Symlink: the target's permissions are irrelevant, 0o777 is shown.
        assert_eq!(
            format_mode(0o644, EntryKind::Symlink),
            "lrwxrwxrwx"
        );
        assert_eq!(format_mode(0o600, EntryKind::Other), "?rw-------");
    }

    #[test]
    fn formats_setuid_setgid_sticky() {
        assert_eq!(
            format_mode(0o4755, EntryKind::File),
            "-rwsr-xr-x",
            "suid on file"
        );
        assert_eq!(
            format_mode(0o2755, EntryKind::Directory),
            "drwxr-sr-x",
            "sgid on directory (x set → lowercase s in the group column)"
        );
        assert_eq!(
            format_mode(0o1777, EntryKind::Directory),
            "drwxrwxrwt",
            "sticky (e.g. /tmp)"
        );
        // Suid without x → uppercase `S`.
        assert_eq!(
            format_mode(0o4644, EntryKind::File),
            "-rwSr--r--"
        );
    }

    #[test]
    fn formats_unix_time_utc() {
        let utc = UtcOffset::UTC;
        assert_eq!(
            format_unix_time_at(1_577_836_800, utc),
            "2020-01-01 00:00:00"
        );
        // Leap day.
        assert_eq!(
            format_unix_time_at(951_782_400, utc),
            "2000-02-29 00:00:00"
        );
        // Before the epoch.
        assert_eq!(format_unix_time_at(-1, utc), "1969-12-31 23:59:59");
        // Timezone offset +2h.
        assert_eq!(
            format_unix_time_at(
                1_577_836_800,
                UtcOffset::from_hms(2, 0, 0).unwrap()
            ),
            "2020-01-01 02:00:00"
        );
    }

    #[test]
    fn rejects_invalid_timestamps() {
        assert_eq!(format_unix_time_at(i64::MAX, UtcOffset::UTC), "-");
        assert_eq!(format_unix_time_at(i64::MIN, UtcOffset::UTC), "-");
    }
}
