//! A rename into place that waits out a moment's hold: on Windows a
//! scanner, a sync client, or an indexer that has the old file open
//! refuses the rename over it for as long as it holds it, often a few
//! milliseconds. Elsewhere a rename over an open file succeeds, so
//! there it is a plain rename.
//!
//! And a flush that a volume cannot do in full falls back to the one
//! it can ([`sync_file`]): on Apple's systems std's sync is
//! `F_FULLFSYNC`, which a network share often refuses.

use std::io;
use std::path::Path;
use std::time::Duration;

/// `ERROR_ACCESS_DENIED`: what Windows returns for a rename over a
/// file someone holds open without delete sharing, and for a folder
/// renamed while a file under it is open.
pub(crate) const ERROR_ACCESS_DENIED: i32 = 5;
/// `ERROR_SHARING_VIOLATION`: the file is open in a way that does not
/// share what the rename needs.
pub(crate) const ERROR_SHARING_VIOLATION: i32 = 32;
/// `ERROR_LOCK_VIOLATION`: a part of the file is locked.
pub(crate) const ERROR_LOCK_VIOLATION: i32 = 33;

/// The waits between tries: ten tries, the waits growing by 40 ms, so
/// 1.8 s in all before the last error is given up.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub(crate) const WAITS: [Duration; 9] = {
    let mut w = [Duration::ZERO; 9];
    let mut i = 0;
    while i < 9 {
        w[i] = Duration::from_millis(40 * (i as u64 + 1));
        i += 1;
    }
    w
};

/// Rename `from` over `to`. On Windows a refusal because another
/// process holds `to` (or `from`) open is tried again, ten tries over
/// 1.8 s in all; any other error, or the hold lasting past the last
/// try, is returned as the rename gave it.
pub fn rename_into_place(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(windows)]
    let renamed = retry_held(|| std::fs::rename(from, to), &WAITS, to);
    #[cfg(not(windows))]
    let renamed = std::fs::rename(from, to);
    // What a look kept of either file, or of their folders' names, is
    // read again after it ([`crate::kept`]).
    crate::kept::forget(from);
    crate::kept::forget(to);
    renamed
}

/// Whether `e` is Windows saying another process holds the file: one
/// of the three codes above. The codes are Windows' own, so this is
/// only asked there (and in the tests).
pub(crate) fn is_held(e: &io::Error) -> bool {
    matches!(
        e.raw_os_error(),
        Some(ERROR_ACCESS_DENIED | ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION)
    )
}

/// `op` tried, then tried again after each of `waits` while it fails
/// with [`is_held`]. Logs once, at the end, how long it waited when it
/// waited at all. `what` names the file for the log.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub(crate) fn retry_held(
    op: impl FnMut() -> io::Result<()>,
    waits: &[Duration],
    what: &Path,
) -> io::Result<()> {
    retry(op, waits, is_held, what)
}

/// `op` tried, then tried again after each of `waits` while it fails
/// with an error `again` admits; the last error when none is left.
#[cfg_attr(not(any(windows, test, feature = "testing")), allow(dead_code))]
pub(crate) fn retry(
    mut op: impl FnMut() -> io::Result<()>,
    waits: &[Duration],
    again: impl Fn(&io::Error) -> bool,
    what: &Path,
) -> io::Result<()> {
    let mut waited = Duration::ZERO;
    let mut last = None;
    let mut waits = waits.iter();
    let result = loop {
        match op() {
            Err(e) if again(&e) => match waits.next() {
                Some(&w) => {
                    std::thread::sleep(w);
                    waited += w;
                    last = Some(e);
                }
                None => break Err(e),
            },
            other => break other,
        }
    };
    if !waited.is_zero() {
        match &result {
            Ok(()) => log::info!(
                "{}: renamed after {} ms of refusals, the last: {}",
                what.display(),
                waited.as_millis(),
                last.map(|e| e.to_string()).unwrap_or_default()
            ),
            Err(e) => log::warn!(
                "{}: still refused after {} ms: {e}",
                what.display(),
                waited.as_millis()
            ),
        }
    }
    result
}

/// Wait until `file`'s contents (with `all`, its metadata too) are on
/// the disk, as `sync_all` or `sync_data` do, with the fullest flush
/// the volume has. A volume that refuses that flush as unsupported
/// ([`sync_is_unsupported`]) gets the plain one: on Apple's systems
/// std's flush is `F_FULLFSYNC`, which SMB shares refuse, and the
/// plain `fsync` is what they have. Elsewhere std's flush is already
/// the plain one, so a refusal there falls back to no flush at all.
/// Any other error, from either, is returned. `path` is the file's,
/// for the log.
pub fn sync_file(file: &std::fs::File, path: &Path, all: bool) -> io::Result<()> {
    let full = if all {
        file.sync_all()
    } else {
        file.sync_data()
    };
    sync_or_plain(full, path, || plain_sync(file))
}

/// What a full flush gave, with `plain` tried in its place when the
/// flush was refused as unsupported; the decision [`sync_file`] makes,
/// apart so a test can hand it any result. The first fallback in a
/// process is logged with `path`, so the volume can be found.
pub fn sync_or_plain(
    full: io::Result<()>,
    path: &Path,
    plain: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    match full {
        Err(e) if sync_is_unsupported(&e) => {
            static SAID: std::sync::Once = std::sync::Once::new();
            SAID.call_once(|| {
                log::debug!(
                    "{}: no full flush on this volume ({e}); a plain one instead",
                    path.display()
                )
            });
            plain()
        }
        other => other,
    }
}

/// The plain flush, for after the full one was refused. On Apple's
/// systems `fsync`, which on a volume that has no flush at all is
/// refused in turn and then skipped, as before; elsewhere std's flush
/// was already the plain one, and a volume that refused it has none.
pub fn plain_sync(file: &std::fs::File) -> io::Result<()> {
    #[cfg(target_vendor = "apple")]
    {
        use std::os::fd::AsRawFd;
        loop {
            // SAFETY: the descriptor is `file`'s, open for the call.
            if unsafe { libc::fsync(file.as_raw_fd()) } == 0 {
                return Ok(());
            }
            let e = io::Error::last_os_error();
            // Interrupted by a signal: tried again, as std's flush is.
            if e.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return if sync_is_unsupported(&e) {
                Ok(())
            } else {
                Err(e)
            };
        }
    }
    #[cfg(not(target_vendor = "apple"))]
    {
        let _ = file;
        Ok(())
    }
}

/// Whether a flush failed because the volume or the file cannot be
/// flushed that way, rather than because the data did not land:
/// `Unsupported`, or on unix `ENOTSUP`, `ENOTTY`, or `EINVAL`.
pub fn sync_is_unsupported(e: &io::Error) -> bool {
    let unsupported = e.kind() == io::ErrorKind::Unsupported;
    #[cfg(unix)]
    let unsupported = unsupported
        || matches!(
            e.raw_os_error(),
            Some(code) if code == libc::ENOTSUP || code == libc::ENOTTY || code == libc::EINVAL
        );
    unsupported
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A full flush refused as unsupported is replaced by the plain
    /// one; a real error from the full flush, or from the plain one,
    /// fails.
    #[test]
    fn a_refused_full_flush_falls_back_and_a_real_error_fails() {
        let refused = || Err(io::Error::from(io::ErrorKind::Unsupported));
        let mut plain = 0;
        assert!(
            sync_or_plain(refused(), Path::new("x"), || {
                plain += 1;
                Ok(())
            })
            .is_ok()
        );
        assert_eq!(plain, 1);
        #[cfg(unix)]
        for code in [libc::ENOTSUP, libc::ENOTTY, libc::EINVAL] {
            let mut plain = 0;
            let full = Err(io::Error::from_raw_os_error(code));
            assert!(
                sync_or_plain(full, Path::new("x"), || {
                    plain += 1;
                    Ok(())
                })
                .is_ok(),
                "{code}"
            );
            assert_eq!(plain, 1, "{code}");
        }
        // A real error is the flush's, and the plain one is not tried.
        #[cfg(unix)]
        let real = [libc::EIO, libc::ENOSPC, libc::EDQUOT, libc::EROFS]
            .map(io::Error::from_raw_os_error)
            .into_iter()
            .chain([
                io::Error::other("lost"),
                io::Error::from(io::ErrorKind::PermissionDenied),
            ]);
        #[cfg(not(unix))]
        let real = [
            io::Error::other("lost"),
            io::Error::from(io::ErrorKind::PermissionDenied),
        ]
        .into_iter();
        for e in real {
            let what = e.to_string();
            let mut plain = 0;
            assert!(
                sync_or_plain(Err(e), Path::new("x"), || {
                    plain += 1;
                    Ok(())
                })
                .is_err(),
                "{what}"
            );
            assert_eq!(plain, 0, "{what}");
        }
        // A plain flush that fails fails.
        let r = sync_or_plain(refused(), Path::new("x"), || Err(io::Error::other("lost")));
        assert_eq!(r.unwrap_err().to_string(), "lost");
        // And one that worked is left alone.
        let mut plain = 0;
        assert!(
            sync_or_plain(Ok(()), Path::new("x"), || {
                plain += 1;
                Ok(())
            })
            .is_ok()
        );
        assert_eq!(plain, 0);
    }

    #[test]
    fn a_real_file_is_flushed() {
        let dir = std::env::temp_dir().join(format!("greycard-fs-sync-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a");
        std::fs::write(&path, b"a").unwrap();
        let f = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        sync_file(&f, &path, true).unwrap();
        sync_file(&f, &path, false).unwrap();
        drop(f);
        crate::testing::remove_dir_retry(&dir);
    }

    fn held() -> io::Error {
        io::Error::from_raw_os_error(ERROR_SHARING_VIOLATION)
    }

    const QUICK: [Duration; 9] = [Duration::from_millis(1); 9];

    #[test]
    fn the_schedule_is_ten_tries_over_under_two_seconds() {
        assert_eq!(WAITS.len() + 1, 10);
        assert_eq!(WAITS.iter().sum::<Duration>(), Duration::from_millis(1800));
        assert!(WAITS.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn a_hold_let_go_is_renamed() {
        let mut tries = 0;
        let r = retry_held(
            || {
                tries += 1;
                if tries <= 2 { Err(held()) } else { Ok(()) }
            },
            &QUICK,
            Path::new("x"),
        );
        assert!(r.is_ok());
        assert_eq!(tries, 3);
    }

    #[test]
    fn a_hold_kept_gives_the_last_error_after_the_bound() {
        let mut tries = 0;
        let r = retry_held(
            || {
                tries += 1;
                Err(io::Error::from_raw_os_error(if tries == 10 {
                    ERROR_LOCK_VIOLATION
                } else {
                    ERROR_SHARING_VIOLATION
                }))
            },
            &QUICK,
            Path::new("x"),
        );
        assert_eq!(tries, 10);
        assert_eq!(r.unwrap_err().raw_os_error(), Some(ERROR_LOCK_VIOLATION));
    }

    #[test]
    fn another_error_is_not_tried_again() {
        let mut tries = 0;
        let r = retry_held(
            || {
                tries += 1;
                Err(io::Error::from(io::ErrorKind::NotFound))
            },
            &QUICK,
            Path::new("x"),
        );
        assert_eq!(tries, 1);
        assert_eq!(r.unwrap_err().kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn the_three_codes_are_held_and_no_other() {
        for code in [
            ERROR_ACCESS_DENIED,
            ERROR_SHARING_VIOLATION,
            ERROR_LOCK_VIOLATION,
        ] {
            assert!(is_held(&io::Error::from_raw_os_error(code)));
        }
        assert!(!is_held(&io::Error::from_raw_os_error(2)));
        assert!(!is_held(&io::Error::other("no code")));
    }

    #[test]
    fn a_real_rename_replaces_the_file() {
        let dir = std::env::temp_dir().join(format!("greycard-fs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (from, to) = (dir.join("new"), dir.join("old"));
        std::fs::write(&from, b"new").unwrap();
        std::fs::write(&to, b"old").unwrap();
        rename_into_place(&from, &to).unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), b"new");
        assert!(!from.exists());
        crate::testing::remove_dir_retry(&dir);
    }
}
