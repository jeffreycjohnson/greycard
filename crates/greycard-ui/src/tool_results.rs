//! The files a raw tool writes for the raws Edit in handed it (issue
//! 208): PureRAW writes `IMG_0001-DxO_DeepPRIME XD3.dng` beside the raw,
//! or in a folder of its own beside it (`DxO/`), under a name greycard
//! does not choose. Nothing here needs a window; the window's side is
//! `panel::edit_in`, which looks once in a while on its watch thread.
//!
//! **What is taken.** A file in the raw's folder or one of its folders
//! directly under it, neither hidden nor a link, whose name is the
//! raw's stem and then a character that is neither a letter nor a
//! digit (`IMG_0001-…`, never `IMG_00012.CR3`), that stem the longest a
//! raw there has (`IMG_1-2-x.dng` is `IMG_1-2`'s, never `IMG_1`'s), a
//! DNG or a TIFF, with
//! no `.greycard` in its name, not written by this session (an export,
//! a merge), not the raw, and new since the hand-over: absent from what
//! was listed before the tool was started ([`Snapshot`]), or rewritten
//! since. No clock says so, neither this machine's nor a share's: only
//! what was there, and its stamps. It is taken once its size and time
//! have held across two looks, a regular file still, its head a TIFF, a
//! DNG's head a DNG, and not one greycard wrote (its `Software`); one
//! that fails that is asked again at each look, as a tool may stop a
//! while before its file is whole. A DNG is the tool's; a TIFF, which
//! any editor saves beside the raw, only when its `Software` names the
//! app the raw went to (`edit_in::software_names`), or, `Software` saying
//! nothing, as Evoto's does, when its own name does past the raw's stem
//! (`edit_in::rest_names`). Each is taken once, and again only
//! when it is rewritten while its raw is awaited.
//!
//! **What it costs.** Raws are watched by folder, so a folder of three
//! hundred raws handed over at once costs what one does. A look reads
//! the time of each raw's folder, which a file made, renamed, or deleted
//! there moves, and only then is that folder listed, once for every raw
//! awaited in it, each name looked up in a table of their stems; then
//! once more at the next look, as a file made in the same tick of the
//! file system's clock would not move it. What else may change (the
//! folders under a raw's, and the files taken or already there, which a
//! rewrite in place moves no folder for) is read [`POLL`] at a look, in
//! turn, but for a folder the tool has written in, read at each. A file
//! found is looked at alone until it is taken. No listing reads more
//! than [`ENTRIES`] names, nor keeps more than [`SUBFOLDERS`] folders
//! under one raw's.
//!
//! **A raw handed over twice** is awaited for the last hand-over, whose
//! app is the one named; a file does not say which tool made it. If
//! either app corrects the lens, the result is taken for corrected, so
//! nothing is placed on a geometry that may have moved.
//!
//! **How long.** A hand-over is watched for an hour after it was made,
//! and an hour after each file taken for it, so a tool's long queue is
//! followed while files keep coming and let go an hour after they stop.
//! A raw gone from a folder that answers is let go after [`GONE_LOOKS`]
//! looks; a folder that does not answer (a share dropped) keeps its
//! raws.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::io::Seek;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use greycard_edit::Edit;

use crate::edit_in::{Settle, Stamp};

/// The most names one listing reads.
pub const ENTRIES: usize = 20_000;
/// The most folders under a raw's own that are watched: past them, those
/// written to last.
pub const SUBFOLDERS: usize = 512;
/// How many of what is read in turn a look reads.
pub const POLL: usize = 32;
/// The most raws awaited at once, and the most folders watched.
pub const RAWS: usize = 2_000;
pub const FOLDERS: usize = 256;
/// How long a hand-over is watched after it was made or its last file.
pub const KEEP: Duration = Duration::from_secs(60 * 60);
/// How many looks a raw may be gone from a folder that answers.
pub const GONE_LOOKS: u32 = 30;
/// What a name in a folder is, as the listing says without following a
/// link.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    File,
    Folder,
    Other,
}

/// What a file's head says of itself (`decode::style::TiffIdentity`).
pub use greycard_core::decode::style::TiffIdentity;

/// The disk as the watch asks it: behind a trait so a test can count
/// what a look costs, and hand it files that misbehave.
pub trait Disk {
    /// A folder's time, none for one that is not there; an error for
    /// one that does not answer.
    fn folder_time(&self, dir: &Path) -> std::io::Result<Option<SystemTime>>;
    /// [`Self::folder_time`] of a folder under a raw's, none as well for
    /// a link, which is never followed there.
    fn sub_time(&self, dir: &Path) -> std::io::Result<Option<SystemTime>>;
    /// Up to `max` names in a folder, each with its kind.
    fn list(&self, dir: &Path, max: usize) -> std::io::Result<Vec<(OsString, Kind)>>;
    /// A file's stamp and kind, none when it is not there.
    fn stamp(&self, path: &Path) -> std::io::Result<Option<(Stamp, Kind)>>;
    /// What a regular file of `size` bytes says of itself, and its
    /// content hash, read from the file once opened; none when it is not
    /// a TIFF, or no longer that size, or not a regular file.
    fn identity(&self, path: &Path, size: u64) -> Option<(TiffIdentity, Option<String>)>;
    /// A raw's content hash (`greycard_library::hash_file`).
    fn hash(&self, path: &Path) -> Option<String>;
}

/// The disk itself. Nothing is followed through a link: a folder is
/// told by its listing's own type, a file by `symlink_metadata`.
pub struct RealDisk;

impl Disk for RealDisk {
    fn folder_time(&self, dir: &Path) -> std::io::Result<Option<SystemTime>> {
        time_of(std::fs::metadata(dir))
    }

    fn sub_time(&self, dir: &Path) -> std::io::Result<Option<SystemTime>> {
        time_of(std::fs::symlink_metadata(dir))
    }

    fn list(&self, dir: &Path, max: usize) -> std::io::Result<Vec<(OsString, Kind)>> {
        let mut out = Vec::new();
        for entry in std::fs::read_dir(dir)?.take(max) {
            let Ok(entry) = entry else { continue };
            let kind = match entry.file_type() {
                Ok(t) if t.is_file() => Kind::File,
                Ok(t) if t.is_dir() => Kind::Folder,
                _ => Kind::Other,
            };
            out.push((entry.file_name(), kind));
        }
        Ok(out)
    }

    fn stamp(&self, path: &Path) -> std::io::Result<Option<(Stamp, Kind)>> {
        match std::fs::symlink_metadata(path) {
            Ok(m) => {
                let kind = if m.file_type().is_file() {
                    Kind::File
                } else if m.file_type().is_dir() {
                    Kind::Folder
                } else {
                    Kind::Other
                };
                Ok(Some((
                    Stamp {
                        modified: m.modified().ok(),
                        size: m.len(),
                    },
                    kind,
                )))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn identity(&self, path: &Path, size: u64) -> Option<(TiffIdentity, Option<String>)> {
        // Not a link, nor a FIFO a read would wait on forever, before it
        // is opened, nor one put in its place since: the open follows no
        // link and waits on nothing. And the file opened the one of that
        // size.
        if !std::fs::symlink_metadata(path).ok()?.file_type().is_file() {
            return None;
        }
        let mut file = open_no_follow(path).ok()?;
        let meta = file.metadata().ok()?;
        if !meta.is_file() || meta.len() != size {
            return None;
        }
        let reader = std::io::BufReader::new(&file);
        let id = greycard_core::decode::style::tiff_identity_stream(reader).ok()?;
        // The same file's, whatever its path names by now.
        file.seek(std::io::SeekFrom::Start(0)).ok()?;
        let hash = greycard_library::hash_open(&mut file)
            .map_err(|e| tracing::warn!("edit in: {}: {e}", path.display()))
            .ok();
        Some((id, hash))
    }

    fn hash(&self, path: &Path) -> Option<String> {
        greycard_library::hash_file(path)
            .map_err(|e| tracing::warn!("edit in: {}: {e}", path.display()))
            .ok()
    }
}

/// A folder's time by what the file system says of it.
fn time_of(m: std::io::Result<std::fs::Metadata>) -> std::io::Result<Option<SystemTime>> {
    match m {
        Ok(m) if m.is_dir() => Ok(m.modified().ok()),
        Ok(_) => Ok(None),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// The file at `path` open to read, never through a link at its end, and
/// never waiting on a FIFO's writer.
fn open_no_follow(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_FLAG_OPEN_REPARSE_POINT: a link itself, which the check
        // after the open then refuses.
        options.custom_flags(0x0020_0000);
    }
    options.open(path)
}

/// A raw handed to a tool, as the window gives it to the watch: the raw,
/// its version, its edit at the hand-over, and the turn the frame stood
/// under, which the edit is placed under.
#[derive(Debug, Clone)]
pub struct Sent {
    pub raw: PathBuf,
    pub version: Option<String>,
    pub edit: Edit,
    pub turn: u8,
}

/// A file a tool wrote for a raw, taken: the file and its hash, the raw
/// and its hash, and what the result starts from; and for a file taken
/// before and rewritten since, the hash it had.
#[derive(Debug, Clone)]
pub struct Found {
    pub file: PathBuf,
    pub file_hash: Option<String>,
    pub raw: PathBuf,
    pub raw_hash: Option<String>,
    pub version: Option<String>,
    pub sent: Edit,
    pub turn: u8,
    pub app: String,
    pub corrects_lens: bool,
    pub again: Option<Option<String>>,
}

/// A file found and not yet taken.
struct Pending {
    path: PathBuf,
    settle: Settle,
    /// The stamp it settled at, when its head was not a result's then:
    /// asked again while it holds.
    asked: Option<Stamp>,
    /// Taken before, with the hash it had.
    again: Option<Option<String>>,
}

impl Pending {
    fn new(path: PathBuf) -> Pending {
        Pending {
            path,
            settle: Settle::from(None),
            asked: None,
            again: None,
        }
    }
}

/// A file taken, with its hash, or left: its stamp, none for one no
/// rewrite is waited for.
#[derive(Clone)]
struct Taken {
    stamp: Option<Stamp>,
    hash: Option<Option<String>>,
}

impl Taken {
    fn left(stamp: Option<Stamp>) -> Taken {
        Taken { stamp, hash: None }
    }
}

/// A raw awaited.
struct Awaited {
    handover: u64,
    sent: Sent,
    folder: PathBuf,
    /// The files for it that were there before the tool was started, and
    /// their stamps; none until its folder has answered.
    before: Option<HashMap<PathBuf, Stamp>>,
    /// The folders under its own that were there then and not listed:
    /// what each holds at its first listing was there.
    unseen: HashSet<PathBuf>,
    pending: Vec<Pending>,
    taken: HashMap<PathBuf, Taken>,
    /// The names of the app, and of any other the raw was handed to and
    /// is still awaited from.
    names: Vec<String>,
    /// Whether one of them corrects the lens.
    corrects_lens: bool,
    /// Not in its folder at the folder's last listing, and for how many
    /// looks since.
    missing: bool,
    gone: u32,
}

/// What a file found comes to.
#[derive(PartialEq, Eq)]
enum Sighted {
    /// To be looked at until it settles.
    New,
    /// The raw, known already, or there before.
    Known,
    /// There before, and it would not say how it stands.
    Unread,
}

impl Awaited {
    /// A file for it found, from the folder `sub` under its own when it
    /// was there.
    fn sight(&mut self, disk: &dyn Disk, sub: Option<&Path>, path: PathBuf) -> Sighted {
        if path == self.sent.raw
            || self.taken.contains_key(&path)
            || self.pending.iter().any(|p| p.path == path)
        {
            return Sighted::Known;
        }
        let late = sub.is_some_and(|s| self.unseen.contains(s));
        match &mut self.before {
            // Its folder has yet to say what was there.
            None => Sighted::Known,
            Some(before) if before.contains_key(&path) => Sighted::Known,
            Some(before) if late => match file_stamp(disk, &path) {
                Ok(Some(s)) => {
                    before.insert(path, s);
                    Sighted::Known
                }
                Ok(None) => Sighted::Known,
                Err(_) => Sighted::Unread,
            },
            Some(_) => {
                self.pending.push(Pending::new(path));
                Sighted::New
            }
        }
    }
}

impl Awaited {
    /// Whether the TIFF at `path`, whose `Software` is `by`, is by its own
    /// word or else by its name an app's the raw went to.
    fn wrote(&self, path: &Path, by: Option<&str>) -> bool {
        use crate::edit_in::{rest_names, software_is_silent, software_names};
        if !software_is_silent(by) {
            return software_names(by.unwrap_or_default(), &self.names);
        }
        let stem = |p: &Path| p.file_stem().and_then(|s| s.to_str()).map(str::to_string);
        let (Some(name), Some(raw)) = (stem(path), stem(&self.sent.raw)) else {
            return false;
        };
        let rest: String = name.chars().skip(raw.chars().count()).collect();
        rest_names(&rest, &self.names)
    }
}

/// A regular file's stamp, none for what is not one; an error for one
/// that does not answer.
fn file_stamp(disk: &dyn Disk, path: &Path) -> std::io::Result<Option<Stamp>> {
    Ok(match disk.stamp(path)? {
        Some((s, Kind::File)) => Some(s),
        _ => None,
    })
}

/// A hand-over: the app, and until when it is watched.
struct Handover {
    app: String,
    until: Instant,
}

/// A folder under a raw's own: its time at its last listing, whether it
/// has been listed, whether to list it again whatever its time, and
/// whether the tool has written in it.
#[derive(Clone)]
struct Sub {
    path: PathBuf,
    time: Option<SystemTime>,
    listed: bool,
    again: bool,
    hot: bool,
}

/// A folder watched: its time at its last listing, whether to list it
/// again whatever its time, and the folders directly under it.
#[derive(Default)]
struct Folder {
    time: Option<SystemTime>,
    listed: bool,
    again: bool,
    subs: Vec<Sub>,
    /// The stems of the raws there (but DNGs, which a tool writes too).
    raws: HashSet<String>,
}

/// A folder's names as one listing has them: the files that may be
/// results, the folders that may hold some, the raws' stems (but DNGs,
/// which a tool writes too), and whether that is all of them.
struct Listing {
    files: Vec<PathBuf>,
    subs: Vec<PathBuf>,
    raws: HashSet<String>,
    whole: bool,
}

impl Listing {
    fn of(disk: &dyn Disk, dir: &Path) -> std::io::Result<Listing> {
        let names = disk.list(dir, ENTRIES)?;
        let mut out = Listing {
            files: Vec::new(),
            subs: Vec::new(),
            raws: HashSet::new(),
            whole: names.len() < ENTRIES,
        };
        for (name, kind) in names {
            let Some(text) = name.to_str() else { continue };
            match kind {
                Kind::Folder if !greycard_core::decode::is_passed_over(Path::new(text)) => {
                    out.subs.push(dir.join(&name))
                }
                Kind::File if result_name(text) => out.files.push(dir.join(&name)),
                Kind::File => {
                    let path = Path::new(text);
                    if greycard_core::decode::is_raw_path(path)
                        && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
                    {
                        out.raws.insert(fold(stem));
                    }
                }
                Kind::Folder | Kind::Other => {}
            }
        }
        Ok(out)
    }

    /// [`Self::of`] a raw's own folder, the folders under it past the
    /// limit last: those written to longest ago.
    fn of_raws(disk: &dyn Disk, dir: &Path) -> std::io::Result<Listing> {
        let mut out = Listing::of(disk, dir)?;
        if out.subs.len() > SUBFOLDERS {
            tracing::info!(
                "edit in: {}: {} folders, the {SUBFOLDERS} written to last watched",
                dir.display(),
                out.subs.len()
            );
            out.subs
                .sort_by_cached_key(|sub| std::cmp::Reverse(disk.sub_time(sub).ok().flatten()));
        }
        Ok(out)
    }

    /// The folders watched, of those found.
    fn watched(&self) -> &[PathBuf] {
        &self.subs[..self.subs.len().min(SUBFOLDERS)]
    }
}

/// The stem, folded, of the raw `path` may be a result of: the longest a
/// raw there has, awaited or not.
fn owner_of(path: &Path, is_raw: impl Fn(&str) -> bool) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    let stems: Vec<String> = stems_of(name).collect();
    stems.into_iter().rev().find(|stem| is_raw(stem))
}

/// `raw`'s stem, folded.
fn stem_of(raw: &Path) -> Option<String> {
    raw.file_stem().and_then(|s| s.to_str()).map(fold)
}

/// What was in the raws' folders before the tool was started: each raw's
/// result files and their stamps, and the folders under a raw's own that
/// were not listed. A folder that did not answer says nothing, and what
/// it holds when it first does is taken for what was there.
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    folders: HashMap<PathBuf, Was>,
}

/// One folder of a [`Snapshot`]: the files by their raw's stem.
#[derive(Debug, Clone, Default)]
struct Was {
    files: HashMap<String, HashMap<PathBuf, Stamp>>,
    unseen: HashSet<PathBuf>,
}

impl Snapshot {
    /// What is in the folders of `raws` now. Reads the disk: off the
    /// window's thread, before the tool is started.
    pub fn of<'a>(disk: &dyn Disk, raws: impl IntoIterator<Item = &'a Path>) -> Snapshot {
        let mut by_folder: HashMap<PathBuf, HashSet<String>> = HashMap::new();
        for raw in raws {
            if let (Some(dir), Some(stem)) = (raw.parent(), stem_of(raw)) {
                by_folder.entry(dir.to_path_buf()).or_default().insert(stem);
            }
        }
        let mut folders = HashMap::new();
        // Past the limit the hand-over is refused.
        for (dir, stems) in by_folder.into_iter().take(FOLDERS) {
            if let Ok(was) = Was::of(disk, &dir, &stems) {
                folders.insert(dir, was);
            }
        }
        Snapshot { folders }
    }
}

impl Was {
    /// What the folder `dir` holds for the raws of `stems`; an error when
    /// any of it does not answer, so nothing there is taken for new for
    /// want of an answer. A folder under it that does not is unseen.
    fn of(disk: &dyn Disk, dir: &Path, stems: &HashSet<String>) -> std::io::Result<Was> {
        let listing = Listing::of_raws(disk, dir)?;
        let mut was = Was {
            unseen: listing.subs.iter().skip(SUBFOLDERS).cloned().collect(),
            ..Was::default()
        };
        let mut files = listing.files.clone();
        for sub in listing.watched() {
            match Listing::of(disk, sub) {
                Ok(l) if l.whole => files.extend(l.files),
                _ => {
                    was.unseen.insert(sub.clone());
                }
            }
        }
        for path in files {
            let owner = owner_of(&path, |s| stems.contains(s) || listing.raws.contains(s));
            if let Some(stem) = owner.filter(|s| stems.contains(s))
                && let Some(stamp) = file_stamp(disk, &path)?
            {
                was.files.entry(stem).or_default().insert(path, stamp);
            }
        }
        Ok(was)
    }
}

/// Every raw awaited, by folder.
#[derive(Default)]
pub struct Awaits {
    raws: Vec<Awaited>,
    handovers: HashMap<u64, Handover>,
    folders: HashMap<PathBuf, Folder>,
    next: u64,
    /// Where among what is read in turn the next look starts.
    turn: usize,
}

/// Why a hand-over was not watched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    TooManyRaws,
    TooManyFolders,
}

/// `s` as names are compared where the file system compares them:
/// without case on a Mac and Windows.
fn fold(s: &str) -> String {
    if cfg!(any(target_os = "macos", windows)) {
        s.to_lowercase()
    } else {
        s.to_string()
    }
}

/// The stems a name may be a result of: each part of it that ends just
/// before a character that is neither a letter nor a digit, folded.
/// `IMG_0001-DxO_DeepPRIME XD3.dng` may be IMG's, IMG_0001's,
/// IMG_0001-DxO's, and so on.
pub fn stems_of(name: &str) -> impl Iterator<Item = String> + '_ {
    name.char_indices()
        .filter(|&(i, c)| i > 0 && !c.is_alphanumeric())
        .map(move |(i, _)| fold(&name[..i]))
}

/// Whether a name may be a tool's result at all: a DNG or a TIFF, and
/// not a name greycard writes (`.greycard` in it).
pub fn result_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    let ext = lower.rsplit_once('.').map(|(_, e)| e);
    matches!(ext, Some("dng" | "tif" | "tiff")) && !lower.contains(".greycard")
}

impl Awaits {
    /// Whether anything is awaited.
    pub fn is_empty(&self) -> bool {
        self.raws.is_empty()
    }

    /// How many raws are awaited.
    pub fn len(&self) -> usize {
        self.raws.len()
    }

    /// `raws`, handed to the app named `app` (going by `names`, for what a
    /// file says wrote it) at `now`, with what was in
    /// their folders before it was started, awaited: the hand-over's id.
    /// A raw already awaited is awaited for this hand-over from now on.
    /// Refused, whole, past [`RAWS`] raws or [`FOLDERS`] folders.
    pub fn add(
        &mut self,
        raws: Vec<Sent>,
        app: &str,
        names: &[String],
        corrects_lens: bool,
        now: Instant,
        snapshot: &Snapshot,
    ) -> Result<u64, Refused> {
        let new_folders: HashSet<PathBuf> = raws
            .iter()
            .filter_map(|s| s.raw.parent().map(Path::to_path_buf))
            .filter(|f| !self.folders.contains_key(f))
            .collect();
        if self.folders.len() + new_folders.len() > FOLDERS {
            return Err(Refused::TooManyFolders);
        }
        let again: HashSet<&Path> = raws.iter().map(|s| s.raw.as_path()).collect();
        let kept = self
            .raws
            .iter()
            .filter(|a| !again.contains(a.sent.raw.as_path()))
            .count();
        if kept + raws.len() > RAWS {
            return Err(Refused::TooManyRaws);
        }
        let id = self.next;
        self.next += 1;
        self.handovers.insert(
            id,
            Handover {
                app: app.to_string(),
                until: now + KEEP,
            },
        );
        let mut was: HashMap<PathBuf, Awaited> = HashMap::new();
        let (gone, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.raws)
            .into_iter()
            .partition(|a| again.contains(a.sent.raw.as_path()));
        self.raws = kept;
        for a in gone {
            was.insert(a.sent.raw.clone(), a);
        }
        for sent in raws {
            let Some(folder) = sent.raw.parent().map(Path::to_path_buf) else {
                continue;
            };
            self.folders.entry(folder.clone()).or_default();
            let there = snapshot.folders.get(&folder);
            let before = there.map(|w| {
                stem_of(&sent.raw)
                    .and_then(|stem| w.files.get(&stem))
                    .cloned()
                    .unwrap_or_default()
            });
            let mut a = Awaited {
                handover: id,
                sent,
                folder,
                before,
                unseen: there.map(|w| w.unseen.clone()).unwrap_or_default(),
                pending: Vec::new(),
                taken: HashMap::new(),
                names: names.to_vec(),
                corrects_lens,
                missing: false,
                gone: 0,
            };
            // Awaited already: what was seen stays seen, so a file the
            // first app is still writing is not taken for an old one, and
            // one taken is taken again only once written again.
            if let Some(mut old) = was.remove(&a.sent.raw) {
                a.corrects_lens |= old.corrects_lens;
                a.names.extend(old.names);
                a.names.sort();
                a.names.dedup();
                a.pending = old.pending;
                a.taken = old.taken;
                if old.before.is_some() {
                    a.before = old.before.take();
                    a.unseen = old.unseen;
                }
            }
            self.raws.push(a);
        }
        self.forget_idle();
        Ok(id)
    }

    /// Hand-overs and folders no raw is awaited for any more, dropped.
    fn forget_idle(&mut self) {
        let used: HashSet<u64> = self.raws.iter().map(|a| a.handover).collect();
        self.handovers.retain(|id, _| used.contains(id));
        let folders: HashSet<&Path> = self.raws.iter().map(|a| a.folder.as_path()).collect();
        self.folders.retain(|f, _| folders.contains(f.as_path()));
    }

    /// One look: what has settled, taken; hand-overs past their hour and
    /// raws gone, let go. `written` is what this session wrote itself.
    pub fn look(
        &mut self,
        disk: &dyn Disk,
        now: Instant,
        written: &HashSet<PathBuf>,
    ) -> Vec<Found> {
        self.let_go(now);
        let listed = self.list_folders(disk);
        self.sight(disk, listed, written);
        self.poll_stamps(disk);
        let found = self.take(disk, now);
        let before = self.raws.len();
        self.raws.retain(|a| a.gone < GONE_LOOKS);
        if self.raws.len() != before {
            self.forget_idle();
        }
        found
    }

    /// Hand-overs past their hour, let go.
    fn let_go(&mut self, now: Instant) {
        let over: HashSet<u64> = self
            .handovers
            .iter()
            .filter(|(_, h)| now >= h.until)
            .map(|(id, _)| *id)
            .collect();
        if over.is_empty() {
            return;
        }
        self.raws.retain(|a| {
            let keep = !over.contains(&a.handover);
            if !keep {
                tracing::info!("edit in: {} no longer awaited", a.sent.raw.display());
            }
            keep
        });
        self.forget_idle();
    }

    /// The folders that changed listed: each file that may be a result,
    /// with its raws' folder and the folder under it that it is in.
    fn list_folders(&mut self, disk: &dyn Disk) -> Vec<(PathBuf, Option<PathBuf>, PathBuf)> {
        let mut listed = Vec::new();
        // The raws' folders whose first answer this is, for the raws
        // that had none: what they hold now was there.
        let mut first: HashSet<PathBuf> = HashSet::new();
        // Raws asked after: a folder's listing, or its going, is all that
        // can say one is gone.
        let mut ask: HashSet<PathBuf> = HashSet::new();
        let mut answered: HashSet<PathBuf> = HashSet::new();
        let late: HashSet<PathBuf> = self
            .raws
            .iter()
            .filter(|a| a.before.is_none())
            .map(|a| a.folder.clone())
            .collect();
        for (dir, folder) in &mut self.folders {
            let time = match disk.folder_time(dir) {
                Ok(Some(t)) => t,
                Ok(None) => {
                    answered.insert(dir.clone());
                    ask.insert(dir.clone());
                    continue;
                }
                Err(_) => continue,
            };
            answered.insert(dir.clone());
            let changed = !folder.listed || folder.time != Some(time) || late.contains(dir);
            if !changed && !folder.again {
                continue;
            }
            let Ok(listing) = Listing::of_raws(disk, dir) else {
                continue;
            };
            folder.time = Some(time);
            folder.listed = true;
            // Once more at the next look: a file made in the same tick of
            // the file system's clock does not move the time.
            folder.again = changed;
            if listing.whole {
                ask.insert(dir.clone());
            }
            if late.contains(dir) {
                first.insert(dir.clone());
            }
            let had = std::mem::take(&mut folder.subs);
            folder.subs = listing
                .watched()
                .iter()
                .map(|path| {
                    had.iter()
                        .find(|s| s.path == *path)
                        .cloned()
                        .unwrap_or_else(|| Sub {
                            path: path.clone(),
                            time: None,
                            listed: false,
                            again: false,
                            hot: false,
                        })
                })
                .collect();
            folder.raws = listing.raws;
            listed.extend(listing.files.into_iter().map(|f| (dir.clone(), None, f)));
            if first.contains(dir) {
                let stems: HashSet<String> = self
                    .raws
                    .iter()
                    .filter(|a| a.folder == *dir)
                    .filter_map(|a| stem_of(&a.sent.raw))
                    .collect();
                // Not known yet: the folder is listed again at the next
                // look, and nothing of it taken meanwhile.
                let Ok(was) = Was::of(disk, dir, &stems) else {
                    continue;
                };
                for a in self.raws.iter_mut() {
                    if a.folder == *dir && a.before.is_none() {
                        let stem = stem_of(&a.sent.raw).unwrap_or_default();
                        a.before = Some(was.files.get(&stem).cloned().unwrap_or_default());
                        a.unseen = was.unseen.clone();
                    }
                }
            }
        }
        for a in &mut self.raws {
            if ask.contains(&a.folder) {
                a.missing = matches!(disk.stamp(&a.sent.raw), Ok(None));
            }
            if answered.contains(&a.folder) {
                a.gone = if a.missing { a.gone + 1 } else { 0 };
            }
        }
        // The folders under them: those never listed, those listed at the
        // last look, those the tool writes in, and a few of the rest.
        let mut due: Vec<(PathBuf, usize)> = Vec::new();
        let mut rest: Vec<(PathBuf, usize)> = Vec::new();
        for (dir, folder) in &self.folders {
            for (i, sub) in folder.subs.iter().enumerate() {
                if !sub.listed || sub.again || sub.hot {
                    due.push((dir.clone(), i));
                } else {
                    rest.push((dir.clone(), i));
                }
            }
        }
        rest.sort();
        let n = rest.len();
        due.extend((0..n.min(POLL)).map(|k| rest[(self.turn.wrapping_mul(POLL) + k) % n].clone()));
        for (dir, i) in due {
            let Some(sub) = self.folders.get_mut(&dir).and_then(|f| f.subs.get_mut(i)) else {
                continue;
            };
            let Ok(Some(t)) = disk.sub_time(&sub.path) else {
                continue;
            };
            let changed = !sub.listed || sub.time != Some(t);
            if !changed && !sub.again {
                continue;
            }
            let Ok(listing) = Listing::of(disk, &sub.path) else {
                continue;
            };
            sub.time = Some(t);
            sub.listed = true;
            sub.again = changed;
            let sub = sub.path.clone();
            listed.extend(
                listing
                    .files
                    .into_iter()
                    .map(|f| (dir.clone(), Some(sub.clone()), f)),
            );
            // Listed, whatever it holds: noted once `sight` has gone over
            // the files.
            listed.push((dir.clone(), Some(sub), PathBuf::new()));
        }
        listed
    }

    /// Each file listed, given to the raw it may be a result of.
    fn sight(
        &mut self,
        disk: &dyn Disk,
        listed: Vec<(PathBuf, Option<PathBuf>, PathBuf)>,
        written: &HashSet<PathBuf>,
    ) {
        if listed.is_empty() {
            return;
        }
        let mut by_stem: HashMap<(PathBuf, String), usize> = HashMap::new();
        for (i, a) in self.raws.iter().enumerate() {
            if let Some(stem) = stem_of(&a.sent.raw) {
                // Of two raws of one stem, the last handed over.
                by_stem.insert((a.folder.clone(), stem), i);
            }
        }
        // The folders whose files there before would not all say how they
        // stand: unseen still, and listed again.
        let mut unread: HashSet<PathBuf> = HashSet::new();
        for (dir, sub, path) in listed {
            if path.as_os_str().is_empty() {
                // The end of a folder's files.
                if let Some(sub) = sub.as_ref().filter(|s| unread.contains(*s)) {
                    let folder = self.folders.get_mut(&dir);
                    if let Some(s) = folder.and_then(|f| f.subs.iter_mut().find(|s| s.path == *sub))
                    {
                        s.listed = false;
                    }
                    continue;
                }
                for a in self.raws.iter_mut().filter(|a| a.folder == dir) {
                    if let Some(sub) = &sub {
                        a.unseen.remove(sub);
                    }
                }
                continue;
            }
            if written.contains(&path) {
                continue;
            }
            let Some(folder) = self.folders.get_mut(&dir) else {
                continue;
            };
            let key = |stem: &str| (dir.clone(), stem.to_string());
            let owner = owner_of(&path, |stem| {
                by_stem.contains_key(&key(stem)) || folder.raws.contains(stem)
            });
            let Some(&i) = owner.and_then(|stem| by_stem.get(&key(&stem))) else {
                continue;
            };
            let sighted = self.raws[i].sight(disk, sub.as_deref(), path);
            let Some(sub) = sub else { continue };
            match sighted {
                Sighted::Known => {}
                Sighted::Unread => {
                    unread.insert(sub);
                }
                Sighted::New => {
                    if let Some(s) = folder.subs.iter_mut().find(|s| s.path == sub) {
                        s.hot = true;
                    }
                }
            }
        }
    }

    /// The files there before and those taken, a few in turn: one whose
    /// stamp moved has been rewritten, which moves no folder's time.
    fn poll_stamps(&mut self, disk: &dyn Disk) {
        let all = || {
            self.raws.iter().enumerate().flat_map(|(i, a)| {
                let before = a.before.iter().flat_map(|b| b.keys());
                let taken = a.taken.iter().filter(|(_, t)| t.stamp.is_some());
                before
                    .chain(taken.map(|(p, _)| p))
                    .map(move |p| (i, p.as_path()))
            })
        };
        let n = all().count();
        if n == 0 {
            self.turn = self.turn.wrapping_add(1);
            return;
        }
        let from = self.turn.wrapping_mul(POLL) % n;
        // In one order, which a map has not.
        let mut each: Vec<(usize, &Path)> = all().collect();
        each.sort_unstable();
        let asked: Vec<(usize, PathBuf)> = (0..n.min(POLL))
            .map(|k| each[(from + k) % n])
            .map(|(i, p)| (i, p.to_path_buf()))
            .collect();
        self.turn = self.turn.wrapping_add(1);
        for (i, path) in asked {
            let Ok(now) = disk.stamp(&path) else { continue };
            let a = &mut self.raws[i];
            let was = match &a.before {
                Some(b) if b.contains_key(&path) => b.get(&path).copied(),
                _ => a.taken.get(&path).and_then(|t| t.stamp),
            };
            let now = match now {
                Some((s, Kind::File)) => Some(s),
                _ => None,
            };
            if now == was {
                continue;
            }
            if let Some(before) = &mut a.before {
                before.remove(&path);
            }
            let again = a.taken.remove(&path).and_then(|t| t.hash);
            // Gone: new when it comes back.
            if now.is_some() && !a.pending.iter().any(|p| p.path == path) {
                a.pending.push(Pending {
                    again,
                    ..Pending::new(path)
                });
            }
        }
    }

    /// The files found, looked at alone until they settle, and taken.
    fn take(&mut self, disk: &dyn Disk, now: Instant) -> Vec<Found> {
        let mut found = Vec::new();
        let mut extend: HashSet<u64> = HashSet::new();
        for a in &mut self.raws {
            let mut keep = Vec::new();
            for mut p in std::mem::take(&mut a.pending) {
                let stamp = match disk.stamp(&p.path) {
                    Ok(Some((s, Kind::File))) => s,
                    Ok(Some(_)) => {
                        tracing::info!("edit in: {} is not a regular file; left", p.path.display());
                        a.taken.insert(p.path, Taken::left(None));
                        continue;
                    }
                    // Gone before it settled: a tool's temporary.
                    Ok(None) => continue,
                    Err(_) => {
                        keep.push(p);
                        continue;
                    }
                };
                if p.asked != Some(stamp) && !p.settle.look(Some(stamp)) {
                    keep.push(p);
                    continue;
                }
                let dng = p
                    .path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("dng"));
                let hash = match disk.identity(&p.path, stamp.size) {
                    Some((id, _))
                        if id
                            .software
                            .as_deref()
                            .is_some_and(greycard_core::raw::is_ours) =>
                    {
                        tracing::info!("edit in: {} is greycard's own; left", p.path.display());
                        a.taken.insert(p.path, Taken::left(None));
                        continue;
                    }
                    Some((id, hash)) if dng && id.dng => hash,
                    Some((id, hash)) if !dng => {
                        let by = id.software.as_deref();
                        if !a.wrote(&p.path, by) {
                            tracing::info!(
                                "edit in: {} says {by:?} wrote it, and nothing that the app its \
                                 raw went to did; left",
                                p.path.display()
                            );
                            // The app may write it yet.
                            a.taken.insert(p.path, Taken::left(Some(stamp)));
                            continue;
                        }
                        hash
                    }
                    // Not one as it stands: a tool may stop a while
                    // before the head is whole, and its time may not say
                    // when it goes on, so it is asked again at each look.
                    _ => {
                        if p.asked.is_none() {
                            tracing::info!(
                                "edit in: {} is not a DNG or a TIFF as it stands",
                                p.path.display()
                            );
                        }
                        p.asked = Some(stamp);
                        keep.push(p);
                        continue;
                    }
                };
                let taken = Taken {
                    stamp: Some(stamp),
                    hash: Some(hash.clone()),
                };
                a.taken.insert(p.path.clone(), taken);
                let Some(h) = self.handovers.get(&a.handover) else {
                    continue;
                };
                extend.insert(a.handover);
                found.push(Found {
                    file_hash: hash,
                    file: p.path,
                    raw: a.sent.raw.clone(),
                    raw_hash: disk.hash(&a.sent.raw),
                    version: a.sent.version.clone(),
                    sent: a.sent.edit.clone(),
                    turn: a.sent.turn,
                    app: h.app.clone(),
                    corrects_lens: a.corrects_lens,
                    again: p.again,
                });
            }
            a.pending = keep;
        }
        for id in extend {
            if let Some(h) = self.handovers.get_mut(&id) {
                h.until = now + KEEP;
            }
        }
        found
    }
}

#[cfg(test)]
mod tests;
