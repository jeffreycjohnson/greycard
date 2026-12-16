//! A set of files fetched whole into one directory, or not at all: for
//! data that is of no use in part, as the film's pack (`greycard-film`).
//! Each file comes through the models' download ([`crate::store`]): its
//! size capped, resumed after a dropped connection, and its SHA-256
//! checked before it is kept. The files land in a staging directory
//! beside the one asked for, `<dir>.part`, and only once every one has
//! passed its hash is that renamed to `dir`, so a fetch cut short never
//! leaves a directory that reads as the set.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use sha2::{Digest, Sha256};

use crate::registry::File;
use crate::store::{Error, Progress, Result};

/// Whether every file of the set is in `dir` at its size: a cheap look.
/// [`whole`] reads them.
pub fn have(dir: &Path, files: &[File]) -> bool {
    files.iter().all(|f| {
        std::fs::metadata(dir.join(f.name)).is_ok_and(|m| m.is_file() && m.len() == f.bytes)
    })
}

/// Whether every file of the set is in `dir` at its size and its hash,
/// each read: the set is there, whatever else is beside it. A file that
/// will not read is a no.
pub fn whole(dir: &Path, files: &[File]) -> bool {
    have(dir, files)
        && files.iter().all(|f| {
            let mut hasher = Sha256::new();
            std::fs::File::open(dir.join(f.name))
                .and_then(|mut r| std::io::copy(&mut r, &mut hasher))
                .is_ok_and(|n| n == f.bytes)
                && crate::store::hex(&hasher.finalize()) == f.sha256
        })
}

/// Fetch `files` into `dir`, each `name` a relative path in it, and
/// write `note` (a file name and its text) beside them; nothing is
/// fetched when the set is there already, every file at its hash
/// ([`whole`]), and such a `dir` is never removed or written. `progress` hears of the
/// whole set: `done` and `total` are its bytes, the files before the
/// one coming counted as had. Setting `stop` stops the fetch within a
/// read, with [`Error::Stopped`].
///
/// All or nothing: `dir` appears only with every file whole, replacing
/// one that was not. A stop, a file that does not match its hash, or a
/// host whose file is another size removes what this set's fetches
/// have staged; a dropped connection or a disk error keeps it, for the
/// next fetch to go on from. Two fetches of one set, in this process or
/// two, take turns under an OS lock; where the lock cannot be had, the
/// fetch is refused rather than run unheld.
pub fn fetch(
    dir: &Path,
    files: &[File],
    note: Option<(&str, &str)>,
    stop: &Arc<AtomicBool>,
    mut progress: impl FnMut(Progress),
) -> Result<()> {
    if let Err(why) = names_fit(files, note.map(|(n, _)| n)) {
        return Err(Error::Io(std::io::Error::other(why)));
    }
    if whole(dir, files) {
        log::info!("{}: here already", dir.display());
        return Ok(());
    }
    let (Some(parent), Some(name)) = (dir.parent(), dir.file_name()) else {
        return Err(Error::Io(std::io::Error::other(format!(
            "{}: no directory to stage in",
            dir.display()
        ))));
    };
    std::fs::create_dir_all(parent)?;
    let name = name.to_string_lossy().into_owned();
    let lock = hold(parent, &name, stop)?;
    // Another fetch may have brought it while this one waited.
    if whole(dir, files) {
        return Ok(());
    }
    let staging = parent.join(format!("{name}.part"));
    let result =
        stage(&staging, files, note, stop, &mut progress).and_then(|()| land(&staging, dir, files));
    match &result {
        Ok(()) => log::info!("{}: fetched whole", dir.display()),
        Err(e @ (Error::Http { .. } | Error::Io(_))) => log::warn!(
            "{}: {e}; what came is kept in {} for the next fetch",
            dir.display(),
            staging.display()
        ),
        Err(e) => {
            log::warn!("{}: {e}; nothing kept", dir.display());
            if let Err(gone) = std::fs::remove_dir_all(&staging)
                && gone.kind() != std::io::ErrorKind::NotFound
            {
                log::warn!("{}: {gone}", staging.display());
            }
        }
    }
    drop(lock);
    result
}

/// Whether `name` is a relative path that stays inside the directory:
/// no root, no drive, no backslash, and no empty, `.`, or `..` part.
fn inside(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('/')
        && !name.contains(['\\', ':'])
        && name
            .split('/')
            .all(|p| !p.is_empty() && p != "." && p != "..")
}

/// Whether the names of `files` and the `note` can all stand in one
/// directory on every OS, and why not: each a path that stays inside it
/// ([`inside`]), none twice, none another's but for case, and none a
/// file where another needs a folder (`a` beside `a/b`). Windows and
/// macOS do not tell case apart in a name by default, so there a note
/// `LICENSE.txt` is written over a file `license.txt` and the set never
/// reads as whole; a file in a folder's place fails on every OS, and on
/// every retry. Refused before anything is asked, everywhere, so a set
/// that would fail on one OS fails on all.
pub fn names_fit(files: &[File], note: Option<&str>) -> std::result::Result<(), String> {
    let names: Vec<&str> = files.iter().map(|f| f.name).chain(note).collect();
    if let Some(bad) = names.iter().find(|n| !inside(n)) {
        return Err(format!("{bad}: not a path inside the set's directory"));
    }
    let mut seen = std::collections::HashMap::new();
    for name in &names {
        let lower = name.to_lowercase();
        if let Some(was) = seen.get(&lower) {
            return Err(if was == name {
                format!("{name}: named twice in the set")
            } else {
                format!("{name}: the set's {was} but for case")
            });
        }
        seen.insert(lower, *name);
    }
    for name in &names {
        let lower = name.to_lowercase();
        for (at, _) in lower.match_indices('/') {
            if let Some(file) = seen.get(&lower[..at]) {
                return Err(format!("{file}: a file of the set, and a folder of {name}"));
            }
        }
    }
    Ok(())
}

/// How often a fetch waiting on another's hold looks again, and at its
/// stop.
const POLL: std::time::Duration = std::time::Duration::from_millis(250);

/// An OS lock on `<parent>/.locks/<name>.lock`, held until dropped,
/// waited on while another holds it. Where files cannot be locked the
/// fetch is refused: unheld, two fetches could stage over each other,
/// and one land over the other's set.
fn hold(parent: &Path, name: &str, stop: &AtomicBool) -> Result<std::fs::File> {
    let locks = parent.join(crate::store::LOCKS);
    std::fs::create_dir_all(&locks)?;
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(locks.join(format!("{name}.lock")))?;
    let mut said = false;
    loop {
        match lock.try_lock() {
            Ok(()) => return Ok(lock),
            Err(std::fs::TryLockError::WouldBlock) => {}
            Err(std::fs::TryLockError::Error(e)) => {
                return Err(Error::Io(std::io::Error::other(format!(
                    "{name}: cannot lock the fetch, so not fetching: {e}"
                ))));
            }
        }
        if stop.load(Ordering::Relaxed) {
            return Err(Error::Stopped);
        }
        if !said {
            log::info!("{name}: waiting for another fetch of it");
            said = true;
        }
        std::thread::sleep(POLL);
    }
}

/// Every file into `staging`, at its path, each whole and checked
/// before it takes its name; a file already there at its size (it was
/// checked as it came) is not fetched again. Then the note, and
/// anything else there (a part of another revision) cleared away.
fn stage(
    staging: &Path,
    files: &[File],
    note: Option<(&str, &str)>,
    stop: &Arc<AtomicBool>,
    progress: &mut impl FnMut(Progress),
) -> Result<()> {
    let whole: u64 = files.iter().map(|f| f.bytes).sum();
    let mut before = 0u64;
    for file in files {
        if stop.load(Ordering::Relaxed) {
            return Err(Error::Stopped);
        }
        let target = staging.join(file.name);
        if !std::fs::metadata(&target).is_ok_and(|m| m.is_file() && m.len() == file.bytes) {
            if let Some(dir) = target.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let part = part_of(&target, file);
            crate::store::fetch_stoppable(
                file,
                &part,
                &mut |p: Progress| {
                    progress(Progress {
                        file: p.file,
                        done: before + p.done.min(file.bytes),
                        total: whole,
                    })
                },
                stop,
            )?;
            std::fs::rename(&part, &target)?;
        }
        before += file.bytes;
        progress(Progress {
            file: file.name,
            done: before,
            total: whole,
        });
    }
    if let Some((name, text)) = note {
        std::fs::write(staging.join(name), text)?;
    }
    let mut keep: Vec<PathBuf> = files.iter().map(|f| staging.join(f.name)).collect();
    keep.extend(note.map(|(n, _)| staging.join(n)));
    prune(staging, &keep)?;
    Ok(())
}

/// Where `target` is written until it arrives whole:
/// `<name>.<first twelve of its hash>.part` beside it, as the models'
/// parts are named.
fn part_of(target: &Path, file: &File) -> PathBuf {
    let tag = file.sha256.get(..12).unwrap_or(file.sha256);
    let mut name = target.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{tag}.part"));
    target.with_file_name(name)
}

/// Remove every file under `dir` not in `keep`, and the directories
/// left empty.
fn prune(dir: &Path, keep: &[PathBuf]) -> Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            prune(&path, keep)?;
            if std::fs::read_dir(&path)?.next().is_none() {
                std::fs::remove_dir(&path)?;
            }
        } else if !keep.contains(&path) {
            log::info!("{}: not of the set, removed", path.display());
            std::fs::remove_file(&path)?;
        }
    }
    Ok(())
}

/// The staged set takes `dir`'s name, a `dir` there from before
/// removed first: one not [`whole`], or [`fetch`] would not be here.
/// Looked at again here, so a whole set is never removed: the staged
/// one is let go instead.
fn land(staging: &Path, dir: &Path, files: &[File]) -> Result<()> {
    if whole(dir, files) {
        log::info!("{}: whole already; the staged copy let go", dir.display());
        std::fs::remove_dir_all(staging)?;
        return Ok(());
    }
    match std::fs::remove_dir_all(dir) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
        _ => {}
    }
    std::fs::rename(staging, dir)?;
    Ok(())
}

/// A server on the loopback for the tests of this crate and of those
/// that fetch through it: no network.
#[cfg(any(test, feature = "testing"))]
pub mod testing {
    use std::io::{BufRead, Write};
    use std::sync::{Arc, Mutex};

    /// How a request is answered.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Answer {
        /// The file, whole or from a `Range: bytes=N-`'s N with a 206.
        Whole,
        /// This status and no body.
        Status(u16),
        /// The file's first N bytes, as if the host's file were that
        /// long: a truncated file.
        Short(usize),
        /// The whole file's length said, and the connection dropped
        /// after N bytes of the body.
        Drop(usize),
        /// The file, whole, in 64 KB pieces this many milliseconds
        /// apart: a slow host.
        Trickle(u64),
    }

    /// The server's address, and the paths it was asked for in order.
    pub struct Served {
        pub base: String,
        pub asked: Arc<Mutex<Vec<String>>>,
    }

    impl Served {
        /// How many times `path` was asked for.
        pub fn asked_for(&self, path: &str) -> usize {
            self.asked
                .lock()
                .unwrap()
                .iter()
                .filter(|p| p.as_str() == path)
                .count()
        }
    }

    /// Serve `files` (path under the root, bytes), each request
    /// answered as `answer(path, n)` says, `n` counting that path's
    /// requests from zero; a path not served is a 404.
    pub fn serve(
        files: Vec<(String, Vec<u8>)>,
        answer: impl Fn(&str, usize) -> Answer + Send + 'static,
    ) -> Served {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let asked = Arc::new(Mutex::new(Vec::<String>::new()));
        let log = asked.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
                let mut path = String::new();
                let mut range = None;
                let mut first = true;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    if first {
                        path = line
                            .split_whitespace()
                            .nth(1)
                            .unwrap_or("")
                            .trim_start_matches('/')
                            .to_string();
                        first = false;
                    }
                    let lower = line.to_ascii_lowercase();
                    if let Some(v) = lower.strip_prefix("range:") {
                        range = v
                            .trim()
                            .strip_prefix("bytes=")
                            .and_then(|r| r.strip_suffix('-'))
                            .and_then(|r| r.parse::<usize>().ok());
                    }
                }
                let n = {
                    let mut log = log.lock().unwrap();
                    log.push(path.clone());
                    log.iter().filter(|p| **p == path).count() - 1
                };
                let body = files.iter().find(|(p, _)| *p == path).map(|(_, b)| b);
                let answer = match body {
                    Some(_) => answer(&path, n),
                    None => Answer::Status(404),
                };
                let close = |mut s: std::net::TcpStream, head: String, body: &[u8]| {
                    let _ = s.write_all(head.as_bytes());
                    let _ = s.write_all(body);
                    let _ = s.flush();
                    let _ = s.shutdown(std::net::Shutdown::Both);
                };
                let body = match (body, answer) {
                    (
                        Some(b),
                        Answer::Whole | Answer::Short(_) | Answer::Drop(_) | Answer::Trickle(_),
                    ) => b.as_slice(),
                    (_, answer) => {
                        let code = match answer {
                            Answer::Status(c) => c,
                            _ => 404,
                        };
                        close(
                            stream,
                            format!(
                                "HTTP/1.1 {code} No\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            ),
                            b"",
                        );
                        continue;
                    }
                };
                let body = match answer {
                    Answer::Short(n) => &body[..n.min(body.len())],
                    _ => body,
                };
                let len = body.len();
                let from = range.filter(|f| *f < len);
                let head = match from {
                    Some(f) => format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {f}-{}/{len}\r\nConnection: close\r\n\r\n",
                        len - f,
                        len - 1
                    ),
                    None => format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n"
                    ),
                };
                let rest = &body[from.unwrap_or(0)..];
                let sent = match answer {
                    Answer::Drop(n) => &rest[..n.min(rest.len())],
                    _ => rest,
                };
                let _ = stream.write_all(head.as_bytes());
                if let Answer::Trickle(ms) = answer {
                    for piece in sent.chunks(64 << 10) {
                        if stream
                            .write_all(piece)
                            .and_then(|()| stream.flush())
                            .is_err()
                        {
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(ms));
                    }
                    let _ = stream.shutdown(std::net::Shutdown::Both);
                    continue;
                }
                close(stream, String::new(), sent);
            }
        });
        Served { base, asked }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{Answer, Served, serve};
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "greycard-whole-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        greycard_core::testing::remove_dir_retry(&dir);
        dir
    }

    fn bytes(seed: u32, n: usize) -> Vec<u8> {
        (0..n as u32)
            .map(|i| (i.wrapping_add(seed).wrapping_mul(2_654_435_761) >> 13) as u8)
            .collect()
    }

    /// Three files, one in a folder and one over a read's MiB, served
    /// as `answer` says; and the set's entries for them.
    fn set(answer: impl Fn(&str, usize) -> Answer + Send + 'static) -> (Served, Vec<File>) {
        let files = vec![
            ("readme.txt".to_string(), b"made up\n".to_vec()),
            ("profiles/a.json".to_string(), bytes(1, 300_000)),
            ("luts/table.npy".to_string(), bytes(2, 1_500_000)),
        ];
        let entries = files
            .iter()
            .map(|(path, body)| File {
                name: Box::leak(path.clone().into_boxed_str()),
                url: "",
                bytes: body.len() as u64,
                sha256: Box::leak(crate::store::hex(&Sha256::digest(body)).into_boxed_str()),
            })
            .collect::<Vec<_>>();
        let served = serve(files, answer);
        let entries = entries
            .into_iter()
            .map(|f| File {
                url: Box::leak(format!("{}/{}", served.base, f.name).into_boxed_str()),
                ..f
            })
            .collect();
        (served, entries)
    }

    const NOTE: Option<(&str, &str)> = Some(("LICENSE.txt", "the note\n"));

    fn go() -> Arc<AtomicBool> {
        Arc::new(AtomicBool::new(false))
    }

    /// The names under `root`, relative, sorted: what a fetch left.
    fn left(root: &Path) -> Vec<String> {
        fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
            let Ok(entries) = std::fs::read_dir(dir) else {
                return;
            };
            for e in entries.flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(root, &p, out);
                } else {
                    // Joined with `/` on every OS, Windows included.
                    let parts: Vec<_> = p
                        .strip_prefix(root)
                        .unwrap()
                        .components()
                        .map(|c| c.as_os_str().to_string_lossy().into_owned())
                        .collect();
                    out.push(parts.join("/"));
                }
            }
        }
        let mut out = Vec::new();
        walk(root, root, &mut out);
        out.retain(|p| !p.starts_with(crate::store::LOCKS));
        out.sort();
        out
    }

    #[test]
    fn a_set_comes_whole_with_its_note() {
        let root = scratch("good");
        let dir = root.join("pack-1");
        let (served, files) = set(|_, _| Answer::Whole);
        let mut last = None;
        fetch(&dir, &files, NOTE, &go(), |p| last = Some(p)).unwrap();
        assert!(have(&dir, &files));
        assert_eq!(
            left(&root),
            [
                "pack-1/LICENSE.txt",
                "pack-1/luts/table.npy",
                "pack-1/profiles/a.json",
                "pack-1/readme.txt"
            ]
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("LICENSE.txt")).unwrap(),
            "the note\n"
        );
        let whole: u64 = files.iter().map(|f| f.bytes).sum();
        let last = last.unwrap();
        assert_eq!((last.done, last.total), (whole, whole));
        for f in &files {
            assert_eq!(served.asked_for(f.name), 1);
        }
        greycard_core::testing::remove_dir_retry(&root);
    }

    /// A set there already is not asked for again: no request, no
    /// progress, the files left as they are.
    #[test]
    fn a_set_there_already_is_not_fetched_again() {
        let root = scratch("again");
        let dir = root.join("pack-1");
        let (served, files) = set(|_, _| Answer::Whole);
        fetch(&dir, &files, NOTE, &go(), |_| {}).unwrap();
        let asked = served.asked.lock().unwrap().len();
        fetch(&dir, &files, NOTE, &go(), |_| panic!("nothing to download")).unwrap();
        assert_eq!(served.asked.lock().unwrap().len(), asked);
        greycard_core::testing::remove_dir_retry(&root);
    }

    /// A file that does not match its hash is refused, and nothing of
    /// the set is left: no directory, no staging, no part.
    #[test]
    fn a_wrong_hash_is_refused_and_nothing_is_left() {
        let root = scratch("hash");
        let dir = root.join("pack-1");
        let (_served, mut files) = set(|_, _| Answer::Whole);
        files[1].sha256 = "0000000000000000000000000000000000000000000000000000000000000000";
        let err = fetch(&dir, &files, NOTE, &go(), |_| {}).unwrap_err();
        assert!(
            matches!(err, Error::Hash { ref file, .. } if file == "profiles/a.json"),
            "{err}"
        );
        assert!(!dir.exists());
        assert_eq!(left(&root), Vec::<String>::new());
        greycard_core::testing::remove_dir_retry(&root);
    }

    /// A host whose file is shorter than the set's entry (a truncated
    /// file) is refused before its body is kept, and nothing is left.
    #[test]
    fn a_truncated_file_is_refused_and_nothing_is_left() {
        let root = scratch("short");
        let dir = root.join("pack-1");
        let (_served, files) = set(|path, _| {
            if path == "luts/table.npy" {
                Answer::Short(1000)
            } else {
                Answer::Whole
            }
        });
        let err = fetch(&dir, &files, NOTE, &go(), |_| {}).unwrap_err();
        assert!(matches!(err, Error::Size { .. }), "{err}");
        assert!(!dir.exists());
        assert_eq!(left(&root), Vec::<String>::new());
        greycard_core::testing::remove_dir_retry(&root);
    }

    /// A stop during the second file ends the fetch with
    /// `Error::Stopped`, and nothing is left.
    #[test]
    fn a_stop_ends_the_fetch_and_nothing_is_left() {
        let root = scratch("stop");
        let dir = root.join("pack-1");
        let (served, files) = set(|_, _| Answer::Whole);
        let stop = go();
        let first = files[0].bytes;
        let err = fetch(&dir, &files, NOTE, &stop.clone(), |p| {
            if p.done > first {
                stop.store(true, Ordering::Relaxed);
            }
        })
        .unwrap_err();
        assert!(matches!(err, Error::Stopped), "{err}");
        assert!(!dir.exists());
        assert_eq!(left(&root), Vec::<String>::new());
        assert_eq!(served.asked_for("luts/table.npy"), 0, "stopped before it");
        // A stop set before a fetch asks for nothing.
        let stopped = Arc::new(AtomicBool::new(true));
        let before = served.asked.lock().unwrap().len();
        assert!(matches!(
            fetch(&dir, &files, NOTE, &stopped, |_| {}),
            Err(Error::Stopped)
        ));
        assert_eq!(served.asked.lock().unwrap().len(), before);
        greycard_core::testing::remove_dir_retry(&root);
    }

    /// A file whose host keeps failing ends the fetch with the files
    /// before it staged and no set; the next fetch asks only for what
    /// is missing, resumes the part, and lands the set.
    #[test]
    fn a_fetch_after_a_failure_goes_on_from_what_came() {
        let root = scratch("retry");
        let dir = root.join("pack-1");
        let failing = Arc::new(AtomicBool::new(true));
        let fails = failing.clone();
        let (served, files) = set(move |path, _| match path {
            "luts/table.npy" if fails.load(Ordering::Relaxed) => Answer::Drop(200_000),
            "profiles/a.json" if fails.load(Ordering::Relaxed) => Answer::Status(503),
            _ => Answer::Whole,
        });
        // The order: the readme comes, then a.json fails for good.
        let err = fetch(&dir, &files, NOTE, &go(), |_| {}).unwrap_err();
        assert!(matches!(err, Error::Http { .. }), "{err}");
        assert!(!dir.exists(), "no set from part of it");
        assert_eq!(left(&root), ["pack-1.part/readme.txt"]);
        failing.store(false, Ordering::Relaxed);
        fetch(&dir, &files, NOTE, &go(), |_| {}).unwrap();
        assert!(have(&dir, &files));
        assert_eq!(served.asked_for("readme.txt"), 1, "not asked again");
        assert!(!root.join("pack-1.part").exists());
        greycard_core::testing::remove_dir_retry(&root);
    }

    /// A dropped connection partway through a file keeps its part, and
    /// the next fetch resumes it with a range rather than from nothing.
    #[test]
    fn a_dropped_file_is_resumed_by_the_next_fetch() {
        let root = scratch("resume");
        let dir = root.join("pack-1");
        let failing = Arc::new(AtomicBool::new(true));
        let fails = failing.clone();
        let (served, files) = set(move |path, n| match path {
            // Its first answer brings 400 KB and drops; every later one
            // while failing is refused, so the fetch gives up.
            "luts/table.npy" if fails.load(Ordering::Relaxed) => {
                if n == 0 {
                    Answer::Drop(400_000)
                } else {
                    Answer::Status(503)
                }
            }
            _ => Answer::Whole,
        });
        assert!(matches!(
            fetch(&dir, &files, NOTE, &go(), |_| {}),
            Err(Error::Http { .. })
        ));
        let kept = left(&root);
        assert!(
            kept.iter()
                .any(|p| p.starts_with("pack-1.part/luts/table.npy.") && p.ends_with(".part")),
            "{kept:?}"
        );
        failing.store(false, Ordering::Relaxed);
        let mut first = None;
        fetch(&dir, &files, NOTE, &go(), |p| {
            if p.file == "luts/table.npy" {
                first.get_or_insert(p.done);
            }
        })
        .unwrap();
        assert!(have(&dir, &files));
        let had = files[0].bytes + files[1].bytes;
        assert!(first.unwrap() >= had + 400_000, "resumed, not begun again");
        assert!(!left(&root).iter().any(|p| p.ends_with(".part")));
        let _ = served;
        greycard_core::testing::remove_dir_retry(&root);
    }

    /// A set there in part (a file missing or another size) is fetched
    /// and replaces it whole; a name that would leave the directory is
    /// refused before anything is asked.
    #[test]
    fn a_set_there_in_part_is_replaced_and_paths_stay_inside() {
        let root = scratch("partial");
        let dir = root.join("pack-1");
        let (_served, files) = set(|_, _| Answer::Whole);
        std::fs::create_dir_all(dir.join("profiles")).unwrap();
        std::fs::write(dir.join("profiles/a.json"), b"short").unwrap();
        std::fs::write(dir.join("stray.txt"), b"x").unwrap();
        fetch(&dir, &files, NOTE, &go(), |_| {}).unwrap();
        assert!(have(&dir, &files));
        assert!(!dir.join("stray.txt").exists());
        for bad in ["../x", "/x", "a/../b", "a\\b", "c:x", "", "a//b"] {
            let f = File {
                name: bad,
                ..files[0]
            };
            assert!(
                matches!(
                    fetch(&root.join("other"), &[f], None, &go(), |_| {}),
                    Err(Error::Io(_))
                ),
                "{bad}"
            );
        }
        assert!(!root.join("other").exists());
        greycard_core::testing::remove_dir_retry(&root);
    }

    /// Two names of a set that differ only in case are refused before
    /// anything is asked: where case is not told apart (Windows, macOS)
    /// one would be written over the other, a note over a file of the
    /// set as easily as two files. So are a name twice and a file where
    /// another needs a folder.
    #[test]
    fn names_that_cannot_stand_together_are_refused() {
        let root = scratch("case");
        let (served, files) = set(|_, _| Answer::Whole);
        let readme = File {
            name: "README.txt",
            ..files[0]
        };
        let profile = File {
            name: "Profiles/A.json",
            ..files[1]
        };
        let folder = File {
            name: "PROFILES",
            ..files[0]
        };
        for (entries, note) in [
            (vec![files[0], files[1]], Some(("Readme.TXT", "the note\n"))),
            (vec![files[0], readme], None),
            (vec![files[1], profile], None),
            (vec![files[1], folder], None),
        ] {
            let err = fetch(&root.join("pack-1"), &entries, note, &go(), |_| {}).unwrap_err();
            assert!(matches!(err, Error::Io(_)), "{err}");
        }
        assert!(served.asked.lock().unwrap().is_empty());
        assert_eq!(left(&root), Vec::<String>::new());
        let named = |names: &[&'static str], note| {
            let set: Vec<File> = names
                .iter()
                .map(|n| File {
                    name: n,
                    ..files[0]
                })
                .collect();
            names_fit(&set, note)
        };
        assert_eq!(
            named(&["a/b.txt", "a/B.txt"], None),
            Err("a/B.txt: the set's a/b.txt but for case".into())
        );
        assert_eq!(
            named(&["a.txt", "a.txt"], None),
            Err("a.txt: named twice in the set".into())
        );
        assert_eq!(
            named(&["a/b.txt"], Some("a/b.txt")),
            Err("a/b.txt: named twice in the set".into())
        );
        // A file where another needs a folder, in any case.
        assert_eq!(
            named(&["luts/x.npy", "luts"], None),
            Err("luts: a file of the set, and a folder of luts/x.npy".into())
        );
        assert_eq!(
            named(&["A/b/c.json", "a/B"], None),
            Err("a/B: a file of the set, and a folder of A/b/c.json".into())
        );
        // A folder's name as a prefix of a file's is no clash.
        assert_eq!(
            named(&["a.txt", "a/b.txt", "ab/c.txt"], Some("LICENSE.txt")),
            Ok(())
        );
        greycard_core::testing::remove_dir_retry(&root);
    }

    /// A stop while a file's body comes ends its download within a
    /// read, not at the file's end: one large file, served slowly, the
    /// stop set a quarter of the way in. Stopped, nothing is left, and
    /// the body was not read to its end.
    #[test]
    fn a_stop_partway_through_a_file_ends_it_there() {
        let root = scratch("stop-in-file");
        let dir = root.join("pack-1");
        let body = bytes(3, 4 << 20);
        let served = serve(vec![("big.bin".into(), body.clone())], |_, _| {
            Answer::Trickle(10)
        });
        let file = File {
            name: "big.bin",
            url: Box::leak(format!("{}/big.bin", served.base).into_boxed_str()),
            bytes: body.len() as u64,
            sha256: Box::leak(crate::store::hex(&Sha256::digest(&body)).into_boxed_str()),
        };
        let stop = go();
        let mut last = 0;
        let err = fetch(&dir, &[file], NOTE, &stop.clone(), |p| {
            last = p.done;
            if p.done > file.bytes / 4 {
                stop.store(true, Ordering::Relaxed);
            }
        })
        .unwrap_err();
        assert!(matches!(err, Error::Stopped), "{err}");
        assert!(last < file.bytes / 2, "stopped at {last} of {}", file.bytes);
        assert!(!dir.exists());
        assert_eq!(left(&root), Vec::<String>::new());
        greycard_core::testing::remove_dir_retry(&root);
    }

    /// A set there whole is never fetched again nor touched, a file
    /// added beside it by hand included; one whose file has the right
    /// size and the wrong bytes is fetched again and replaced.
    #[test]
    fn only_a_set_that_fails_its_hashes_is_replaced() {
        let root = scratch("hashes");
        let dir = root.join("pack-1");
        let (served, files) = set(|_, _| Answer::Whole);
        fetch(&dir, &files, NOTE, &go(), |_| {}).unwrap();
        std::fs::write(dir.join("profiles/extra.json"), b"{}").unwrap();
        let asked = served.asked.lock().unwrap().len();
        fetch(&dir, &files, NOTE, &go(), |_| panic!("nothing to download")).unwrap();
        assert_eq!(served.asked.lock().unwrap().len(), asked);
        assert!(dir.join("profiles/extra.json").exists(), "left alone");
        // The same size, one byte changed: not the set.
        let path = dir.join(files[1].name);
        let mut bad = std::fs::read(&path).unwrap();
        bad[10] ^= 1;
        std::fs::write(&path, &bad).unwrap();
        assert!(have(&dir, &files) && !whole(&dir, &files));
        fetch(&dir, &files, NOTE, &go(), |_| {}).unwrap();
        assert!(whole(&dir, &files));
        assert!(!dir.join("profiles/extra.json").exists(), "replaced whole");
        greycard_core::testing::remove_dir_retry(&root);
    }

    /// Landing never removes a set that is whole: the staged copy goes
    /// instead.
    #[test]
    fn landing_keeps_a_whole_set_there() {
        let root = scratch("land");
        let dir = root.join("pack-1");
        let (_served, files) = set(|_, _| Answer::Whole);
        fetch(&dir, &files, NOTE, &go(), |_| {}).unwrap();
        let staging = root.join("pack-1.part");
        std::fs::create_dir_all(&staging).unwrap();
        std::fs::write(staging.join("other"), b"x").unwrap();
        land(&staging, &dir, &files).unwrap();
        assert!(whole(&dir, &files));
        assert!(!staging.exists());
        greycard_core::testing::remove_dir_retry(&root);
    }
}
