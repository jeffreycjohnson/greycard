//! What one look at a file read of the disk, kept for the reads of the
//! same file after it. A caller that reads a raw, a small file beside
//! it, and its folder's names, then hands the file to code that reads
//! the same again through readers knowing nothing of the first look,
//! pays every read twice or more; over a network mount each read is
//! round trips. With a [`Kept`] in place on the thread, those readers
//! ask the disk once and answer from what they kept after that: a
//! folder's names ([`names_in`]), a small file's bytes ([`bytes_kept`]),
//! and the pieces of a raw its metadata reader brought in, which a
//! probe or a stance of the raw after it reads from (`decode`). With
//! none in place nothing is kept and every read goes to the disk.
//!
//! A file written into place ([`crate::fs::rename_into_place`]) is
//! forgotten ([`forget`]), its bytes and its folder's names, so a read
//! after a write sees the write.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The reads kept for one file's look, moved from the thread that read
/// them to the thread that reads again.
#[derive(Debug, Default)]
pub struct Kept {
    names: HashMap<PathBuf, Vec<OsString>>,
    bytes: HashMap<PathBuf, Vec<u8>>,
    /// A raw's pieces as its metadata reader brought them in, the gaps
    /// zeroed, and its path.
    raw: Option<(PathBuf, Arc<crate::decode::Filled>)>,
    /// The camera's rating asked of the raw after its probe and stance
    /// ([`Kept::for_rating`]).
    rating: bool,
}

thread_local! {
    static KEPT: RefCell<Option<Kept>> = const { RefCell::new(None) };
}

/// The thread's reads given back to their [`Kept`] when `f` is done,
/// panic or not.
struct Restore<'a> {
    kept: &'a mut Kept,
    was: Option<Kept>,
}

impl Drop for Restore<'_> {
    fn drop(&mut self) {
        let was = self.was.take();
        *self.kept = KEPT.with(|k| k.replace(was)).unwrap_or_default();
    }
}

impl Kept {
    /// Reads kept for a caller that asks the camera's rating of a raw
    /// after its probe and stance: that read brings in the rating's
    /// packet too and keeps the raw's pieces, so the rating is answered
    /// from them and the file not opened again. Only for such a caller:
    /// any other pays a read and holds a buffer for nothing.
    pub fn for_rating() -> Self {
        Kept {
            rating: true,
            ..Kept::default()
        }
    }

    /// The raw's pieces kept here no longer counted at the gate on the
    /// buffers a file's length (`decode::buffers`): these reads are
    /// held for a later look while the reader that took them goes on,
    /// and one waiting at the gate must not wait behind them.
    pub fn set_aside(&self) {
        if let Some((_, pieces)) = &self.raw {
            pieces.set_aside();
        }
    }

    /// `f` with these reads in place on this thread: what it reads
    /// that was read already is answered from them, and what it reads
    /// first is added to them.
    pub fn keep<T>(&mut self, f: impl FnOnce() -> T) -> T {
        let mine = std::mem::take(self);
        let was = KEPT.with(|k| k.replace(Some(mine)));
        let _restore = Restore { kept: self, was };
        f()
    }
}

fn with_kept<T>(f: impl FnOnce(&mut Kept) -> T) -> Option<T> {
    KEPT.with(|k| k.borrow_mut().as_mut().map(f))
}

/// The names in `dir`, as `read_dir` lists them, an entry that will not
/// read left out; listed once while a [`Kept`] is in place, and again
/// after a file in it is written into place ([`forget`]). A write that
/// goes around [`crate::fs::rename_into_place`] is not seen.
pub fn names_in(dir: &Path) -> std::io::Result<Vec<OsString>> {
    if let Some(Some(names)) = with_kept(|k| k.names.get(dir).cloned()) {
        return Ok(names);
    }
    note_read(dir);
    let names: Vec<OsString> = std::fs::read_dir(dir)?
        .flatten()
        .map(|e| e.file_name())
        .collect();
    with_kept(|k| k.names.insert(dir.to_path_buf(), names.clone()));
    Ok(names)
}

/// The bytes of the file at `path` by `read`, called once while a
/// [`Kept`] is in place, and again after the file is written into place
/// ([`forget`]); an error is not kept, and is asked again. A write that
/// goes around [`crate::fs::rename_into_place`] is not seen.
pub fn bytes_kept(
    path: &Path,
    read: impl FnOnce(&Path) -> std::io::Result<Vec<u8>>,
) -> std::io::Result<Vec<u8>> {
    if let Some(Some(bytes)) = with_kept(|k| k.bytes.get(path).cloned()) {
        return Ok(bytes);
    }
    note_read(path);
    let bytes = read(path)?;
    with_kept(|k| k.bytes.insert(path.to_path_buf(), bytes.clone()));
    Ok(bytes)
}

/// What is kept of `path` dropped: its bytes, its pieces, and its
/// folder's names, so the reads after a write to it go to the disk.
pub fn forget(path: &Path) {
    with_kept(|k| {
        k.bytes.remove(path);
        if let Some(dir) = path.parent() {
            k.names.remove(dir);
        }
        if k.raw.as_ref().is_some_and(|(p, _)| p == path) {
            k.raw = None;
        }
    });
}

/// Whether the reads kept on this thread are for a caller that asks
/// the camera's rating next ([`Kept::for_rating`]).
pub(crate) fn wants_rating() -> bool {
    KEPT.with(|k| k.borrow().as_ref().is_some_and(|k| k.rating))
}

/// The pieces of the raw at `path` its metadata reader brought in,
/// kept when a [`Kept`] is in place.
pub(crate) fn keep_raw(path: &Path, pieces: &Arc<crate::decode::Filled>) {
    with_kept(|k| k.raw = Some((path.to_path_buf(), pieces.clone())));
}

/// The pieces kept of the raw at `path`, if any.
pub(crate) fn kept_raw(path: &Path) -> Option<Arc<crate::decode::Filled>> {
    with_kept(|k| {
        k.raw
            .as_ref()
            .filter(|(p, _)| p == path)
            .map(|(_, b)| b.clone())
    })
    .flatten()
}

/// The folders whose reads a test counts, with how long each read
/// waits first and the counts by path.
#[cfg(any(test, feature = "testing"))]
type Watched = Vec<(PathBuf, std::time::Duration, HashMap<PathBuf, u64>)>;
#[cfg(any(test, feature = "testing"))]
static WATCHED: std::sync::Mutex<Watched> = std::sync::Mutex::new(Vec::new());

/// A read of the disk for `path` by a reader that keeps ([`names_in`],
/// [`bytes_kept`], a raw's metadata reader): for a test, counted, and
/// slowed, under a folder it watches ([`watch_reads_under`]); nothing
/// in a build without the tests.
#[inline]
pub(crate) fn note_read(path: &Path) {
    #[cfg(any(test, feature = "testing"))]
    {
        let mut wait = std::time::Duration::ZERO;
        {
            let mut watched = WATCHED.lock().unwrap_or_else(|e| e.into_inner());
            for (dir, slow, counts) in watched.iter_mut() {
                if path.starts_with(dir) {
                    *counts.entry(path.to_path_buf()).or_default() += 1;
                    wait = wait.max(*slow);
                }
            }
        }
        if !wait.is_zero() {
            std::thread::sleep(wait);
        }
    }
    #[cfg(not(any(test, feature = "testing")))]
    let _ = path;
}

/// Count from now, on every thread, each read under `dir` that
/// [`note_read`] sees, and make each wait `wait` first: a share that
/// answers slowly.
#[cfg(any(test, feature = "testing"))]
pub fn watch_reads_under(dir: &Path, wait: std::time::Duration) {
    let mut watched = WATCHED.lock().unwrap_or_else(|e| e.into_inner());
    watched.retain(|(d, ..)| d != dir);
    watched.push((dir.to_path_buf(), wait, HashMap::new()));
}

/// The reads of `path` counted since [`watch_reads_under`] a folder
/// above it.
#[cfg(any(test, feature = "testing"))]
pub fn reads_of(path: &Path) -> u64 {
    let watched = WATCHED.lock().unwrap_or_else(|e| e.into_inner());
    watched
        .iter()
        .filter_map(|(_, _, counts)| counts.get(path))
        .sum()
}

/// No more counting under `dir`.
#[cfg(any(test, feature = "testing"))]
pub fn unwatch_reads_under(dir: &Path) {
    let mut watched = WATCHED.lock().unwrap_or_else(|e| e.into_inner());
    watched.retain(|(d, ..)| d != dir);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(what: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("greycard-kept-{what}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn read(p: &Path) -> std::io::Result<Vec<u8>> {
        std::fs::read(p)
    }

    /// Within a keep, each read goes to the disk once and the rest are
    /// answered from it; the reads move with the `Kept` to another
    /// thread; and with none in place every read goes to the disk.
    #[test]
    fn a_read_kept_is_asked_of_the_disk_once() {
        let dir = scratch("once");
        let file = dir.join("a.xmp");
        std::fs::write(&file, b"one").unwrap();
        watch_reads_under(&dir, std::time::Duration::ZERO);
        let mut kept = Kept::default();
        kept.keep(|| {
            for _ in 0..3 {
                assert_eq!(bytes_kept(&file, read).unwrap(), b"one");
                assert_eq!(names_in(&dir).unwrap(), [OsString::from("a.xmp")]);
            }
        });
        assert_eq!((reads_of(&file), reads_of(&dir)), (1, 1));
        std::thread::scope(|s| {
            s.spawn(|| {
                kept.keep(|| bytes_kept(&file, read).unwrap());
            });
        });
        assert_eq!(reads_of(&file), 1, "moved with the kept reads");
        bytes_kept(&file, read).unwrap();
        names_in(&dir).unwrap();
        assert_eq!((reads_of(&file), reads_of(&dir)), (2, 2), "none in place");
        unwatch_reads_under(&dir);
        crate::testing::remove_dir_retry(&dir);
    }

    /// A file written into place within a keep is read again, and so is
    /// its folder's listing, which holds it now.
    #[test]
    fn a_file_written_into_place_is_read_again() {
        let dir = scratch("written");
        let file = dir.join("a.xmp");
        std::fs::write(&file, b"one").unwrap();
        Kept::default().keep(|| {
            assert_eq!(bytes_kept(&file, read).unwrap(), b"one");
            assert_eq!(names_in(&dir).unwrap(), [OsString::from("a.xmp")]);
            let temp = dir.join("a.xmp.tmp");
            std::fs::write(&temp, b"two").unwrap();
            crate::fs::rename_into_place(&temp, &file).unwrap();
            let other = dir.join("b.txt");
            let temp = dir.join("b.txt.tmp");
            std::fs::write(&temp, b"new").unwrap();
            crate::fs::rename_into_place(&temp, &other).unwrap();
            assert_eq!(bytes_kept(&file, read).unwrap(), b"two");
            let mut names = names_in(&dir).unwrap();
            names.sort();
            assert_eq!(names, [OsString::from("a.xmp"), OsString::from("b.txt")]);
        });
        crate::testing::remove_dir_retry(&dir);
    }
}
