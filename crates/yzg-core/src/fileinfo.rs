//! Reine Formatierung für den Datei-Infos-Dialog.
//!
//! Dieses Crate kennt kein I/O und keine Uhr — [`format_mode`] und
//! [`format_unix_time_at`] sind deterministisch und damit unit-testbar.
//! [`format_unix_time`] ist der Wrapper für die lokale Zeitzone.

use crate::entry::EntryKind;
use time::macros::format_description;
use time::{OffsetDateTime, UtcOffset};

/// Formatier-Template für absolute Zeitstempel (deterministisch, 'static).
/// `format_description!` kennt Komponenten-Namen, keine %-Strftime-Codes.
const TIME_FORMAT: &[time::format_description::FormatItem<'_>] =
    format_description!("[year]-[month]-[day] [hour]:[minute]:[second]");

/// Formatieret den Permissions-Bits von `mode` (aus `st_mode`) als
/// klassische 10-Char-Zeichenkette (`-rw-r--r--`, `drwxr-xr-x`, …).
/// Symlinks zeigen immer `l` + `rwxrwxrwx` (das Ziel trägt die echten
/// Rechte). Suid/Sgid/Sticky werden wie `ls -l` als `s`/`S`, `t`/`T`
/// an der jeweiligen X-Position angezeigt.
pub fn format_mode(mode: u32, kind: EntryKind) -> String {
    let first = match kind {
        EntryKind::Directory => 'd',
        EntryKind::File => '-',
        EntryKind::Symlink => 'l',
        EntryKind::Other => '?',
    };
    // Symlink-Metadaten tragen die Rechte des Links (0o777), nicht des Ziels.
    let perm = if kind == EntryKind::Symlink { 0o777 } else { mode & 0o7777 };

    let mut out = String::with_capacity(10);
    out.push(first);
    // owner / group / other — Suid(0o4000)/Sgid(0o2000)/Sticky(0o1000)
    // werden wie `ls -l` an der X-Position angezeigt: klein, wenn x
    // gesetzt ist, sonst groß.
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
                    6 => 'S', // suid ohne x
                    3 => 'S', // sgid ohne x
                    _ => 'T', // sticky ohne x
                };
                out.push(ch);
            }
            (false, false) => out.push('-'),
        }
    }
    out
}

/// Formatiert einen Unix-Timestamp (Sekunden) in der lokalen Zeitzone.
/// Ungültige Timestamps liefern `-`.
pub fn format_unix_time(secs: i64) -> String {
    let offset = UtcOffset::current_local_offset().unwrap_or(UtcOffset::UTC);
    format_unix_time_at(secs, offset)
}

/// Formatiert einen Unix-Timestamp (Sekunden) im festen `offset`.
/// Deterministisch → unit-testbar.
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
        // Symlink: Rechte des Ziels sind egal, es stehen 0o777.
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
            "suid auf Datei"
        );
        assert_eq!(
            format_mode(0o2755, EntryKind::Directory),
            "drwxr-sr-x",
            "sgid auf Verzeichnis (x gesetzt → kleines s in der Group-Spalte)"
        );
        assert_eq!(
            format_mode(0o1777, EntryKind::Directory),
            "drwxrwxrwt",
            "sticky (z. B. /tmp)"
        );
        // Suid ohne x → groß `S`.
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
        // Schalttag.
        assert_eq!(
            format_unix_time_at(951_782_400, utc),
            "2000-02-29 00:00:00"
        );
        // Vor der Epoch.
        assert_eq!(format_unix_time_at(-1, utc), "1969-12-31 23:59:59");
        // Zeitzonen-Offset +2h.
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
