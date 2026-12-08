//! Reads over a network mount: each under a limit, several out at once.
//!
//! A pass reads a file in a few round trips (a stat, the hash's head,
//! the probe's ends, and the sidecar), and over a share each is the
//! network's latency and the server's disk, not this machine's. Read
//! one after another, the pass waits on every one in turn; with a few
//! out at once it waits on about one in a few. A NAS whose disks have
//! gone to sleep, or a hard mount whose server has gone, does not
//! answer at all, and a read of it cannot be called off: the thread
//! that made it is stuck until the kernel gives up, which on a hard
//! mount is never. So each read is made on a thread of its own (a
//! file's reads together, or a folder's listing) and waited for up to
//! a limit. One that has not answered by then is an
//! error the pass records, the file's row is left as it was, and the
//! next pass asks again. The thread is left to it.
//!
//! Once one read has gone unanswered, the root is asked nothing new,
//! by this pass or any after it, until that read comes back
//! ([`reads_out`]): the reads already out are waited for, each to its
//! own limit, and the pass stops where it was, to be taken up there
//! once the read is back (`Report::unanswered`). A sleeping NAS costs one
//! limit and the threads that were out, rather than a limit a file,
//! and a share that answers the roots' look but hangs on its files
//! strands no more threads pass after pass. The count of reads given
//! up on is kept for the process, by the root a pass was over, since
//! the threads outlive the pass and its connection: a pass set aside
//! leaves its lane, and the next one opens a library of its own.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

/// How long a read over a network mount may go unanswered before the
/// pass takes it for not answering. A NAS's disks spinning up take ten
/// seconds or more; a read that waits through that is better than one
/// recorded as an error and asked again ten minutes later.
pub const READ_LIMIT: Duration = Duration::from_secs(20);

/// How many of a folder's files are read at once over a network mount.
/// Measured on an SMB share of a NAS on the local network, raws of
/// 20 to 30 MB (`network_reads_measured`): a pass over rows already
/// current, a stat and a sidecar look a file and so round trips alone,
/// went from 2 to 3 ms a file one at a time to 1 ms at two or more. A
/// first pass, which reads about 2 MB a raw and waits on the server's
/// disks seeking, was 45 to 55 ms a file at one, two, and four, within
/// the noise of each other, and slower at eight and sixteen, the disks
/// seeking between files. Four, for a share further away than that,
/// where the round trip is the larger part.
///
/// A pass's Lightroom takes, made beside its reads ahead, count against
/// the same number: a take out is one read out ([`Far::later`]). On a
/// share that answers each read in 200 ms, eight frames took 2.4 s so,
/// and 1.6 s with the takes on top of four reads ahead, against 21.8 s
/// with the takes one after another; the shared number was kept, since
/// a real share's disks got slower past four.
pub const READS_AT_ONCE: usize = 4;

/// How a pass reads a folder on a network mount.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NetworkReads {
    /// How long one read may go unanswered.
    pub limit: Duration,
    /// How many files are read at once.
    pub at_once: usize,
}

impl Default for NetworkReads {
    fn default() -> Self {
        NetworkReads {
            limit: READ_LIMIT,
            at_once: READS_AT_ONCE,
        }
    }
}

/// Which folders are on a network mount, as the caller tells them
/// (the crate has no mount table of its own), and how those are read.
pub(crate) struct Network {
    pub(crate) is: Box<dyn Fn(&Path) -> bool + Send>,
    pub(crate) reads: NetworkReads,
}

/// The reads given up on that have not come back yet, by the folder
/// the pass was over: a root, or a folder under one.
static STUCK: Mutex<Vec<(PathBuf, Arc<AtomicUsize>)>> = Mutex::new(Vec::new());

/// Whether a read given up on over a network mount, by a pass over
/// `folder`, a folder above it, or one below it, is still out: what
/// holds a pass there from asking anything ([`Far::stalled`]). A pass
/// stopped for it ([`crate::Report::unanswered`]) is taken up again
/// once this is false.
pub fn reads_out(folder: &Path) -> bool {
    STUCK
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .any(|(f, n)| {
            (folder.starts_with(f) || f.starts_with(folder)) && n.load(Ordering::SeqCst) > 0
        })
}

/// One pass's reads over a share. Cloned, it is the same pass: a read
/// unanswered under one clone holds the others' new reads too.
#[derive(Debug, Clone)]
pub(crate) struct Far {
    reads: NetworkReads,
    /// The folder the pass is over, as its count is kept ([`STUCK`]).
    folder: PathBuf,
    /// Reads given up on under the pass's own folder, not back yet.
    stuck: Arc<AtomicUsize>,
    /// The same for the folders above it and below it: a pass over a
    /// folder of a root whose last pass stranded a read asks nothing
    /// either, and the root's pass nothing while a folder's read is out.
    kin: Vec<Arc<AtomicUsize>>,
    /// Reads started [`Far::later`] and not yet answered or given up
    /// on: what a pass's reads ahead leave room for ([`Far::many`]).
    later: Arc<AtomicUsize>,
}

const RUNNING: u8 = 0;
const DONE: u8 = 1;
const GIVEN_UP: u8 = 2;

/// A read out on its thread, or the error that kept it from being
/// asked: [`Far::later`].
pub(crate) struct Later<T>(std::io::Result<Job<T>>);

/// A read out on its thread.
struct Job<T> {
    answer: mpsc::Receiver<T>,
    state: Arc<AtomicU8>,
    started: Instant,
}

/// A read's mark on its thread: set to done when the guard drops, and
/// the stuck count let go when the read had been given up on — on a
/// panic too, so a read that dies never leaves its share stalled.
struct Marked {
    state: Arc<AtomicU8>,
    stuck: Arc<AtomicUsize>,
}

impl Drop for Marked {
    fn drop(&mut self) {
        if self
            .state
            .compare_exchange(RUNNING, DONE, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            // Given up on, and back after all: the share answers
            // again, and the pass may ask it more.
            self.stuck.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

impl Far {
    /// The reads of a pass over `folder`.
    pub(crate) fn new(reads: NetworkReads, folder: &Path) -> Far {
        let mut all = STUCK.lock().unwrap_or_else(|e| e.into_inner());
        // A count at nothing, held by no pass and no read, is forgotten.
        all.retain(|(_, n)| n.load(Ordering::SeqCst) > 0 || Arc::strong_count(n) > 1);
        let stuck = match all.iter().find(|(f, _)| f == folder) {
            Some((_, n)) => n.clone(),
            None => {
                let n = Arc::new(AtomicUsize::new(0));
                all.push((folder.to_path_buf(), n.clone()));
                n
            }
        };
        let kin = all
            .iter()
            .filter(|(f, _)| f != folder && (folder.starts_with(f) || f.starts_with(folder)))
            .map(|(_, n)| n.clone())
            .collect();
        Far {
            reads: NetworkReads {
                limit: reads.limit,
                at_once: reads.at_once.max(1),
            },
            folder: folder.to_path_buf(),
            stuck,
            kin,
            later: Arc::new(AtomicUsize::new(0)),
        }
    }

    /// Reads under the same limit that are not the pass's: a stat of a
    /// file already given up on. Kept by the pass's folder under a name a
    /// NUL leads, so no real root is above or below it and its count is
    /// never one a pass waits on, while one stuck holds the stats of its
    /// own share, above and below, and no other's: one thread stranded a
    /// share at most.
    pub(crate) fn detached(&self) -> Far {
        let mut name = std::ffi::OsString::from("\u{0}given-up-stat/");
        name.push(self.folder.as_os_str());
        Far::new(self.reads, Path::new(&name))
    }

    /// Whether a read given up on is still out, so nothing new is asked.
    pub(crate) fn stalled(&self) -> bool {
        std::iter::once(&self.stuck)
            .chain(&self.kin)
            .any(|n| n.load(Ordering::SeqCst) > 0)
    }

    /// One read, waited for up to the limit.
    pub(crate) fn one<T: Send + 'static>(
        &self,
        read: impl FnOnce() -> T + Send + 'static,
    ) -> std::io::Result<T> {
        if self.stalled() {
            return Err(self.not_asked());
        }
        let job = self.start(read)?;
        self.finish(job)
    }

    /// One read started now and waited for later ([`Far::answer`]), up
    /// to the limit from now: for a pass that has more to do meanwhile.
    pub(crate) fn later<T: Send + 'static>(
        &self,
        read: impl FnOnce() -> T + Send + 'static,
    ) -> Later<T> {
        if self.stalled() {
            return Later(Err(self.not_asked()));
        }
        let job = self.start(read);
        if job.is_ok() {
            self.later.fetch_add(1, Ordering::SeqCst);
        }
        Later(job)
    }

    /// The answer to a read started [`Far::later`].
    pub(crate) fn answer<T>(&self, later: Later<T>) -> std::io::Result<T> {
        let job = later.0?;
        self.later.fetch_sub(1, Ordering::SeqCst);
        self.finish(job)
    }

    /// A read started [`Far::later`] let go unanswered, as one past the
    /// limit is: counted as given up on until it comes back, so nothing
    /// new is asked of the share while it is out.
    pub(crate) fn abandon<T>(&self, later: Later<T>) {
        let Ok(job) = later.0 else {
            return;
        };
        self.later.fetch_sub(1, Ordering::SeqCst);
        self.give_up(&job);
    }

    /// `job` marked given up on and counted, unless it has answered
    /// already; whether it was.
    fn give_up<T>(&self, job: &Job<T>) -> bool {
        // Counted before it is marked, so the thread's count down, which
        // comes only after the mark, never runs ahead of it.
        self.stuck.fetch_add(1, Ordering::SeqCst);
        if job
            .state
            .compare_exchange(RUNNING, GIVEN_UP, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
        {
            return true;
        }
        self.stuck.fetch_sub(1, Ordering::SeqCst);
        false
    }

    /// How many files are read at once.
    pub(crate) fn at_once(&self) -> usize {
        self.reads.at_once
    }

    /// `read` over each of `items`, at most `at_once` out at a time,
    /// the answers handed back in the order of `items`.
    pub(crate) fn many<I, T>(
        &self,
        items: Vec<I>,
        read: Arc<dyn Fn(I) -> T + Send + Sync>,
    ) -> Many<I, T>
    where
        I: Send + 'static,
        T: Send + 'static,
    {
        Many {
            far: self.clone(),
            read,
            todo: items.into(),
            out: VecDeque::new(),
        }
    }

    fn start<T: Send + 'static>(
        &self,
        read: impl FnOnce() -> T + Send + 'static,
    ) -> std::io::Result<Job<T>> {
        let (tell, answer) = mpsc::sync_channel(1);
        let state = Arc::new(AtomicU8::new(RUNNING));
        let (mine, stuck) = (state.clone(), self.stuck.clone());
        std::thread::Builder::new()
            .name("greycard index read".into())
            .spawn(move || {
                // Never waiting at the gate on the buffers a raw's length:
                // these reads are few at once already, and a wait there
                // would be taken for the share not answering. Counted
                // apart in the log line.
                // The mark is a guard, so a read that panics still sets
                // it: the share is not left stalled until the restart.
                let mark = Marked { state: mine, stuck };
                let _ = tell.send(greycard_core::decode::aside(read));
                drop(mark);
            })?;
        Ok(Job {
            answer,
            state,
            started: Instant::now(),
        })
    }

    fn finish<T>(&self, job: Job<T>) -> std::io::Result<T> {
        let left = self.reads.limit.saturating_sub(job.started.elapsed());
        match job.answer.recv_timeout(left) {
            Ok(t) => Ok(t),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if self.give_up(&job) {
                    return Err(unanswered(format!(
                        "no answer from the network mount in {} s",
                        self.reads.limit.as_secs_f64()
                    )));
                }
                // It answered as the limit passed.
                job.answer.recv().map_err(|_| ended())
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(ended()),
        }
    }

    fn not_asked(&self) -> std::io::Error {
        unanswered(format!(
            "not read: an earlier read on the network mount has had no answer in {} s",
            self.reads.limit.as_secs_f64()
        ))
    }
}

/// The error of a read given up on, or not asked for one given up on:
/// told from any other by its payload, so a pass decides it was stalled
/// by the error it got, not by asking afterwards, when the read may have
/// come back between the two. A share's own `ETIMEDOUT` is not one.
#[derive(Debug)]
struct Unanswered(String);

impl std::fmt::Display for Unanswered {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Unanswered {}

fn unanswered(said: String) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::TimedOut, Unanswered(said))
}

/// Whether `e` is a read over a network mount given up on at its limit,
/// or one not asked because such a read is still out.
pub(crate) fn is_unanswered(e: &std::io::Error) -> bool {
    e.get_ref().is_some_and(|inner| inner.is::<Unanswered>())
}

/// The error of a pass under a share's mount point with nothing mounted
/// on it ([`bare`]): the share is away, as one that does not answer is,
/// and nothing under it was looked at or marked.
#[derive(Debug)]
struct NothingMounted(String);

impl std::fmt::Display for NothingMounted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NothingMounted {}

/// A pass over `dir` refused: nothing is mounted on `point`.
pub(crate) fn nothing_mounted_at(point: &Path, dir: &Path) -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::NotConnected,
        NothingMounted(format!(
            "{}: nothing is mounted on {}, where its share was; left as it was",
            dir.display(),
            point.display()
        )),
    )
}

/// Whether `e` is a pass refused under a share's mount point with
/// nothing mounted on it: to be taken as a share away, not as an error
/// in the folder.
pub fn nothing_mounted(e: &std::io::Error) -> bool {
    e.get_ref()
        .is_some_and(|inner| inner.is::<NothingMounted>())
}

/// A read whose thread ended without an answer: it panicked.
fn ended() -> std::io::Error {
    std::io::Error::other("the read ended without an answer")
}

/// The device a path is on, by the filesystem's own id for it (`st_dev`);
/// none where the platform gives none (Windows, whose shares go with
/// their drive letter or server and fail to open, so their folders
/// cannot be taken for gone). The one seam a test fakes devices at
/// ([`crate::fixture::fake_devices`]).
fn device(path: &Path) -> std::io::Result<Option<u64>> {
    #[cfg(any(test, feature = "fixtures"))]
    if let Some(faked) = crate::fixture::faked_device(path) {
        return faked;
    }
    device_on_disk(path)
}

#[cfg(unix)]
fn device_on_disk(path: &Path) -> std::io::Result<Option<u64>> {
    use std::os::unix::fs::MetadataExt;
    Ok(Some(std::fs::metadata(path)?.dev()))
}

#[cfg(not(unix))]
fn device_on_disk(_path: &Path) -> std::io::Result<Option<u64>> {
    Ok(None)
}

/// The mount point `dir` is on: the highest folder above it, or itself,
/// still on its device. A folder not there is asked of the nearest one
/// above it that is. None where devices cannot be told. Asked of a
/// folder the caller says is on a network mount, while it is, so the
/// index knows where that share is mounted once it is not.
pub(crate) fn mount_point(dir: &Path) -> std::io::Result<Option<PathBuf>> {
    let mut at = dir;
    let dev = loop {
        match device(at) {
            Ok(d) => break d,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => match at.parent() {
                Some(p) => at = p,
                None => return Err(e),
            },
            Err(e) => return Err(e),
        }
    };
    if dev.is_none() {
        return Ok(None);
    }
    // Canonical, as the index keys its folders: a root reached through a
    // link has its share's own mount point, the one the checks meet.
    let mut point = crate::canonical(at)?;
    let Some(dev) = device(&point)? else {
        return Ok(None);
    };
    while let Some(parent) = point.parent() {
        if device(parent)? != Some(dev) {
            break;
        }
        point = parent.to_path_buf();
    }
    Ok(Some(point))
}

/// Whether nothing is mounted on `point`, a share's mount point: it is
/// gone (macOS takes `/Volumes/NAS` away), or it is on its parent's
/// device, a bare local folder (Linux leaves `/mnt/nas`). A mount point
/// on a device of its own has something mounted, the share or whatever
/// took its place. Never where devices cannot be told.
///
/// One on its parent's device is opened before it is called bare, and
/// asked again: an automount's key folder (an indirect map browsed) is
/// on the automounter's device, as its parent is, until a listing of it
/// mounts the share there; a `stat` mounts nothing.
pub(crate) fn bare(point: &Path) -> std::io::Result<bool> {
    let Some(parent) = point.parent() else {
        return Ok(false);
    };
    let on_parent = |point: &Path| match device(point) {
        Ok(Some(here)) => Ok(device(parent)? == Some(here)),
        Ok(None) => Ok(false),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(true),
        Err(e) => Err(e),
    };
    if !on_parent(point)? {
        return Ok(false);
    }
    #[cfg(any(test, feature = "fixtures"))]
    crate::fixture::held_read(point);
    if let Ok(mut listing) = std::fs::read_dir(point) {
        let _ = listing.next();
    }
    on_parent(point)
}

impl<I, T> Many<I, T> {
    /// The reads the pass waits on next: those out, or the one it will
    /// ask for while any are left.
    pub(crate) fn waited_on(&self) -> usize {
        self.out.len().max(usize::from(!self.todo.is_empty()))
    }
}

/// The reads of [`Far::many`], answered in order.
pub(crate) struct Many<I, T> {
    far: Far,
    read: Arc<dyn Fn(I) -> T + Send + Sync>,
    todo: VecDeque<I>,
    out: VecDeque<std::io::Result<Job<T>>>,
}

impl<I: Send + 'static, T: Send + 'static> Iterator for Many<I, T> {
    type Item = std::io::Result<T>;

    fn next(&mut self) -> Option<Self::Item> {
        // Room left by the reads out [`Far::later`], and the one read
        // asked for now at the least.
        while (self.out.is_empty()
            || self.out.len() + self.far.later.load(Ordering::SeqCst) < self.far.reads.at_once)
            && !self.far.stalled()
        {
            let Some(item) = self.todo.pop_front() else {
                break;
            };
            let read = self.read.clone();
            self.out.push_back(self.far.start(move || read(item)));
        }
        match self.out.pop_front() {
            Some(Ok(job)) => Some(self.far.finish(job)),
            Some(Err(e)) => Some(Err(e)),
            // Stalled: the rest are not asked.
            None => self.todo.pop_front().map(|_| Err(self.far.not_asked())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn far(limit_ms: u64, at_once: usize, folder: &str) -> Far {
        Far::new(
            NetworkReads {
                limit: Duration::from_millis(limit_ms),
                at_once,
            },
            Path::new(folder),
        )
    }

    /// A read over the share is set aside from the gate on the buffers
    /// a raw's length: it never waits there, so a wait is never taken
    /// for the share not answering.
    #[test]
    fn a_read_over_a_share_is_set_aside_from_the_gate() {
        let f = far(10_000, 1, "/far-tests/aside");
        assert!(f.one(greycard_core::decode::reads_aside).unwrap());
        assert!(!greycard_core::decode::reads_aside());
    }

    /// A read past the limit is an error, the reads after it are not
    /// asked while it is out, and the share is asked again once it is
    /// back.
    #[test]
    fn a_read_past_the_limit_is_an_error_and_holds_new_reads() {
        let f = far(100, 1, "/far-tests/stall");
        let (let_go, held) = mpsc::channel::<()>();
        let started = Instant::now();
        let err = f
            .one(move || {
                let _ = held.recv();
            })
            .unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
        assert!(started.elapsed() < Duration::from_secs(2));
        assert!(f.stalled());
        // The next pass over the folder, and one over a folder under
        // it, ask nothing either, so no more threads are stranded;
        // another root is asked.
        assert!(far(100, 1, "/far-tests/stall").stalled());
        assert!(far(100, 1, "/far-tests/stall/day").stalled());
        assert!(!far(100, 1, "/far-tests/other").stalled());
        let asked = Arc::new(AtomicUsize::new(0));
        let a = asked.clone();
        let err = f
            .one(move || {
                a.fetch_add(1, Ordering::SeqCst);
            })
            .unwrap_err();
        assert!(err.to_string().starts_with("not read"), "{err}");
        assert_eq!(
            asked.load(Ordering::SeqCst),
            0,
            "not asked while one is out"
        );
        let_go.send(()).unwrap();
        let until = Instant::now() + Duration::from_secs(5);
        while f.stalled() {
            assert!(Instant::now() < until, "the stuck read came back");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(f.one(|| 7).unwrap(), 7);
        assert!(!far(100, 1, "/far-tests/stall/day").stalled());
    }

    /// A share's mount point is the highest folder still on its device,
    /// asked of a folder below it, there or gone; something mounted on
    /// it, it is not bare; unmounted, on its parent's device, or gone, it
    /// is. The filesystem's own root never is.
    #[test]
    fn a_mount_point_is_where_the_device_changes() {
        use std::sync::atomic::AtomicBool;
        let dir = crate::index::tests::scratch("far-mount-point");
        let point = dir.join("nas");
        std::fs::create_dir_all(point.join("a").join("b")).unwrap();
        let mounted = Arc::new(AtomicBool::new(true));
        let (m, on) = (mounted.clone(), point.clone());
        let _devices = crate::fixture::fake_devices(
            &dir,
            Arc::new(move |p: &Path| u64::from(m.load(Ordering::SeqCst) && p.starts_with(&on))),
        );
        for asked in [point.join("a").join("b"), point.join("a").join("gone")] {
            assert_eq!(mount_point(&asked).unwrap(), Some(point.clone()));
        }
        assert!(!bare(&point).unwrap());
        mounted.store(false, Ordering::SeqCst);
        assert!(bare(&point).unwrap());
        assert!(bare(&dir.join("taken away")).unwrap());
        assert!(!bare(Path::new("/")).unwrap());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// This machine's own devices: a temporary folder is on a mount
    /// point with something mounted on it.
    #[cfg(unix)]
    #[test]
    fn this_machine_s_mount_points_are_not_bare() {
        let point = mount_point(&std::env::temp_dir()).unwrap().unwrap();
        assert!(!bare(&point).unwrap(), "{}", point.display());
    }

    /// No more than `at_once` reads are out at a time, and the answers
    /// come back in order.
    #[test]
    fn reads_are_bounded_and_in_order() {
        let f = far(5_000, 3, "/far-tests/bounded");
        let out = Arc::new(AtomicUsize::new(0));
        let most = Arc::new(AtomicUsize::new(0));
        let (o, m) = (out.clone(), most.clone());
        let read: Arc<dyn Fn(usize) -> usize + Send + Sync> = Arc::new(move |i| {
            let now = o.fetch_add(1, Ordering::SeqCst) + 1;
            m.fetch_max(now, Ordering::SeqCst);
            // Later items answer sooner, so order is the iterator's.
            std::thread::sleep(Duration::from_millis(30 - (i as u64 % 3) * 10));
            o.fetch_sub(1, Ordering::SeqCst);
            i * 2
        });
        let got: Vec<usize> = f
            .many((0..20).collect(), read)
            .map(|r| r.unwrap())
            .collect();
        assert_eq!(got, (0..20).map(|i| i * 2).collect::<Vec<_>>());
        assert_eq!(most.load(Ordering::SeqCst), 3, "three out at most");
    }

    /// A read that panics after it was given up on leaves the share
    /// asked again, not stalled for the rest of the run.
    #[test]
    fn a_read_that_panics_after_it_was_given_up_on_leaves_the_share_free() {
        let f = far(10_000, 1, "/far-tests/panic");
        let (let_go, held) = mpsc::channel::<()>();
        let later = f.later(move || {
            let _ = held.recv();
            panic!("a read that died");
        });
        f.abandon(later);
        assert!(f.stalled());
        let_go.send(()).unwrap();
        let until = Instant::now() + Duration::from_secs(5);
        while f.stalled() {
            assert!(Instant::now() < until, "the dead read let go its count");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}
