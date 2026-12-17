//! The thumbnail cache: the browser's small pictures, kept on disk
//! and named by the file's content hash rather than its path (notes
//! §72), so a shoot moved or renamed does not render again.
//!
//! An entry is the picture the browser holds in memory for a frame:
//! the camera's preview, sized to a long edge and turned by the
//! camera's own orientation tag, and nothing of the frame's edit. A
//! turn or a mirror from the sidecar is applied as the picture is
//! drawn, so it is not in the entry and cannot make one stale; the
//! orientation tag is in the file's head, which the hash covers.
//!
//! The key is [`hash_file`](crate::hash::hash_file) — the index's
//! `hash` column for the same file — the long edge asked for, and the
//! caller's recipe and stamp, one file an entry at
//! `<root>/<first two hex>/<hash>-<size>-r<recipe>-<stamp>.thumb`. The
//! recipe and the stamp are in the name so that what differs only in
//! them keeps an entry of its own rather than each removing the other's
//! as a miss: two builds making pictures two ways, or two copies of one
//! frame with the same head and length and different times (a card and
//! its import by a plain `cp`). An entry left behind by a stamp that
//! has moved on is never asked for again and goes by the eviction.
//! The file is a small header and a JPEG:
//!
//! ```text
//! "GCTH"  format u16  recipe u16  width u32  height u32
//! stamp u64  length u32  checksum [u8; 16]  JPEG (length bytes)
//! ```
//!
//! all little-endian. `recipe` is the caller's version of how it
//! makes a picture, so a change there turns every entry into a miss;
//! `stamp` is the caller's too: the editor's is the file's
//! modification time, since the hash reads only the head and the
//! size, and a file can change past its head without changing either
//! — a picture re-exported, a DNG's previews updated in place, a raw
//! still being copied by a copier that set its length first. The
//! checksum is BLAKE3
//! of the JPEG, cut to 16 bytes. An entry that fails any of it — cut
//! short, another format, a checksum that does not match, a JPEG that
//! will not decode or decodes to another size — is a miss, and is
//! removed.
//!
//! Entries are written to a temporary name and renamed into place,
//! so a reader never sees half of one. A hit sets the entry's
//! modification time to now, and that is its recency: when the
//! entries pass the cap, the least recently used are removed until
//! they are under nine tenths of it. A temporary file left by a
//! process that died mid-write is counted, evicted and cleared like
//! an entry.
//!
//! What the cache holds is counted once, by walking it — which for a
//! few hundred thousand entries takes a second, and is for a thread
//! that is not drawing a window — and kept up to date after that by
//! each write, eviction and clear; [`Thumbs::known_usage`] answers
//! from that count without touching the disk.
//!
//! The larger pictures a caller keeps beside the thumbnails (the
//! editor's local previews, at a long edge of 2048) can be given a cap
//! of their own ([`Thumbs::with_previews`]): an entry whose size is at
//! or past the previews' size is a preview, counted, capped and evicted
//! apart from the thumbnails, which keep theirs. They stay one store:
//! one directory, one key, one lock, one count, and a removal or a
//! clear takes both.
//!
//! A caller may keep other pictures of a file under the same hash with
//! a recipe of its own and a stamp that is not a time: the editor keeps
//! the pictures made from a frame's edit beside the camera's, the edit's
//! develop key in the stamp's place. They are entries like any other,
//! named, counted, capped and evicted by the same rules, so a cache
//! written before them reads as it did and a build that does not know
//! them never asks for them. [`Thumbs::remove_tag`] takes one tag's
//! entries out when a frame's key moves on, and [`Thumbs::newest`]
//! finds the last one kept when the stamp wanted cannot be said.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::Error;

/// The layout of an entry this build reads and writes.
pub const FORMAT: u16 = 1;

/// The cap when the settings name none: 300 MB, about thirty thousand
/// frames at one strip-sized picture each; the grid's larger sizes are
/// entries of their own and take more.
pub const DEFAULT_CAP: u64 = 300 * 1024 * 1024;

/// The previews' cap when the settings name none: 8 GB, some 17,000
/// frames at the editor's measured 472 KB a preview, which covers a NAS
/// archive of 12,000.
pub const DEFAULT_PREVIEW_CAP: u64 = 8192 * 1024 * 1024;

/// What the entries are cut down to when they pass the cap, as a
/// fraction of it, so a cache at its cap does not evict on every
/// write.
const LOW_WATER: f64 = 0.9;

const MAGIC: &[u8; 4] = b"GCTH";
const HEADER: usize = 4 + 2 + 2 + 4 + 4 + 8 + 4 + 16;
/// The JPEG's quality: the preview it came from was a JPEG already,
/// and at a few hundred pixels 90 is indistinguishable from the
/// picture in memory.
pub const QUALITY: u8 = 90;
/// Beyond any thumbnail's side, so a header that claims more is
/// refused before anything is allocated for it.
const MAX_SIDE: u32 = 8192;

/// A picture as the browser holds it: 8-bit RGB, row by row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Thumb {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

/// What an entry is for beyond its key: see the module's words on
/// `recipe` and `stamp`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Tag {
    pub recipe: u16,
    pub stamp: u64,
}

/// How much the cache holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Usage {
    pub bytes: u64,
    pub entries: usize,
}

impl Usage {
    fn add(&mut self, len: u64) {
        self.bytes += len;
        self.entries += 1;
    }

    fn take(&mut self, len: u64) {
        self.bytes = self.bytes.saturating_sub(len);
        self.entries = self.entries.saturating_sub(1);
    }
}

/// How much the cache holds, the thumbnails and the previews apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Split {
    pub thumbs: Usage,
    pub previews: Usage,
}

impl Split {
    /// Both together: what the cache holds on disk.
    pub fn total(&self) -> Usage {
        Usage {
            bytes: self.thumbs.bytes + self.previews.bytes,
            entries: self.thumbs.entries + self.previews.entries,
        }
    }

    fn of(&mut self, class: Class) -> &mut Usage {
        match class {
            Class::Thumb => &mut self.thumbs,
            Class::Preview => &mut self.previews,
        }
    }

    fn get(&self, class: Class) -> Usage {
        match class {
            Class::Thumb => self.thumbs,
            Class::Preview => self.previews,
        }
    }
}

/// Which cap an entry counts against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    Thumb,
    Preview,
}

/// The cache under one directory, with a cap on its size, and one of
/// their own on the previews when it has them.
#[derive(Debug)]
pub struct Thumbs {
    root: PathBuf,
    cap: u64,
    /// The long edge from which an entry is a preview, counted against
    /// `preview_cap` rather than `cap`; none counts so until
    /// [`Thumbs::with_previews`] says.
    previews_from: u32,
    preview_cap: u64,
    /// What the entries hold, counted on disk once and kept up after
    /// that; `None` until it has been counted.
    used: Option<Split>,
}

impl Thumbs {
    /// The user's cache: `$XDG_CACHE_HOME/greycard/thumbs` when that
    /// is set, else `greycard/thumbs` under the platform's cache
    /// directory: `~/.cache` on Linux, `~/Library/Caches` on macOS,
    /// `%LOCALAPPDATA%` on Windows. A cache cleaner may wipe it, which
    /// costs a render a frame and nothing else.
    pub fn user(cap: u64) -> crate::Result<Self> {
        let base = std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(dirs::cache_dir)
            .ok_or(Error::NoCacheDir)?;
        Ok(Self::at(base.join("greycard").join("thumbs"), cap))
    }

    /// The cache under `root`, which is made on the first write. Every
    /// entry is a thumbnail under `cap`, until previews are given a cap
    /// of their own.
    pub fn at(root: impl Into<PathBuf>, cap: u64) -> Self {
        Self {
            root: root.into(),
            cap,
            previews_from: u32::MAX,
            preview_cap: 0,
            used: None,
        }
    }

    /// The entries of a long edge of `from` or more taken for previews,
    /// under a cap of their own, `cap`; zero keeps none. Set before the
    /// count, which is made by the same rule.
    pub fn with_previews(mut self, from: u32, cap: u64) -> Self {
        self.previews_from = from;
        self.preview_cap = cap;
        self
    }

    /// The long edge from which an entry is a preview.
    pub fn previews_from(&self) -> u32 {
        self.previews_from
    }

    /// The previews' cap; zero when they have none (no previews kept).
    pub fn preview_cap(&self) -> u64 {
        self.preview_cap
    }

    /// A new cap for the previews, and the previews evicted to it at
    /// once when they are known to be past it. Zero empties them.
    pub fn set_preview_cap(&mut self, cap: u64) {
        self.preview_cap = cap;
        if self.used.is_some_and(|u| u.previews.bytes > cap) {
            self.evict(Class::Preview);
        }
    }

    fn class_of(&self, size: u32) -> Class {
        if size >= self.previews_from {
            Class::Preview
        } else {
            Class::Thumb
        }
    }

    fn cap_of(&self, class: Class) -> u64 {
        match class {
            Class::Thumb => self.cap,
            Class::Preview => self.preview_cap,
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn cap(&self) -> u64 {
        self.cap
    }

    /// A new cap, and the entries evicted to it at once when they are
    /// known to be past it. A cache not counted yet is not walked
    /// here: the count, when it is seeded, evicts to the cap then.
    pub fn set_cap(&mut self, cap: u64) {
        self.cap = cap;
        if self.used.is_some_and(|u| u.thumbs.bytes > cap) {
            self.evict(Class::Thumb);
        }
    }

    /// What the cache holds as last counted and kept up since, the
    /// thumbnails and the previews together, or `None` when it has not
    /// been counted yet. Touches no disk.
    pub fn known_usage(&self) -> Option<Usage> {
        self.used.map(|u| u.total())
    }

    /// [`known_usage`](Self::known_usage), the thumbnails and the
    /// previews apart.
    pub fn known_split(&self) -> Option<Split> {
        self.used
    }

    /// Take a count made elsewhere — by [`usage_at`] on a thread that
    /// did not hold this cache's lock — unless one is known already,
    /// which is newer; and when that count is past the cap, evict to
    /// it now rather than at the next write, for a cap lowered while
    /// the editor was closed. A cap of nothing is the cache off, and a
    /// count does not empty it: what an earlier run left is the
    /// user's to clear.
    pub fn seed_usage(&mut self, usage: Usage) {
        self.seed_split(Split {
            thumbs: usage,
            previews: Usage::default(),
        });
    }

    /// [`seed_usage`](Self::seed_usage) with the thumbnails and the
    /// previews apart, as [`split_at`] counts them; each past its own
    /// cap is evicted to it.
    pub fn seed_split(&mut self, split: Split) {
        if self.used.is_none() {
            self.used = Some(split);
            for class in [Class::Thumb, Class::Preview] {
                let cap = self.cap_of(class);
                if cap > 0 && split.get(class).bytes > cap {
                    self.evict(class);
                }
            }
        }
    }

    /// Where the entry for `hash` at `size` under `tag` lives.
    pub fn entry_path(&self, hash: &str, size: u32, tag: Tag) -> PathBuf {
        let fan = hash.get(..2).unwrap_or("__");
        self.root
            .join(fan)
            .join(format!("{hash}-{size}-r{}-{}.thumb", tag.recipe, tag.stamp))
    }

    /// The picture kept for `hash` at `size` under `tag`, or `None`.
    /// A damaged entry is removed and answers `None`: the caller
    /// renders and puts, as for any miss.
    pub fn get(&mut self, hash: &str, size: u32, tag: Tag) -> Option<Thumb> {
        let bytes = self.read(hash, size, tag)?;
        let thumb = decode(&bytes, tag);
        self.settle(hash, size, tag, thumb.is_some(), bytes.len() as u64);
        thumb
    }

    /// The bytes of the entry for `hash` at `size` under `tag`, as
    /// they are on disk, or `None`: the first half of
    /// [`get`](Self::get), for a caller that decodes them with
    /// [`decode`] outside whatever lock it holds on the cache, and
    /// then says how that went with [`settle`](Self::settle).
    pub fn read(&self, hash: &str, size: u32, tag: Tag) -> Option<Vec<u8>> {
        std::fs::read(self.entry_path(hash, size, tag)).ok()
    }

    /// The entry read by [`read`](Self::read) decoded (`used`) or not:
    /// a good one's recency is set to now, for the eviction, and a
    /// damaged one of `len` bytes is removed and taken off the count.
    pub fn settle(&mut self, hash: &str, size: u32, tag: Tag, used: bool, len: u64) {
        let path = self.entry_path(hash, size, tag);
        if used {
            // A failure here costs an early eviction at worst.
            if let Ok(f) = std::fs::File::options().write(true).open(&path) {
                let _ = f.set_modified(SystemTime::now());
            }
            return;
        }
        // A good entry renamed into place since the damaged one was read
        // is not the one to remove: only a file of the length read is.
        if std::fs::metadata(&path).map(|m| m.len()).ok() != Some(len) {
            return;
        }
        match std::fs::remove_file(&path) {
            Ok(()) => {
                log::debug!("thumbnail cache: {} unusable, removed", path.display());
                self.forget(len, self.class_of(size));
            }
            Err(e) => log::debug!(
                "thumbnail cache: {} unusable, not removed: {e}",
                path.display()
            ),
        }
    }

    /// Whether an entry is kept for `hash` at `size` under `tag`: its
    /// file is there. Nothing is read or decoded, so a damaged entry
    /// answers yes until a [`get`](Self::get) finds it out and removes
    /// it.
    pub fn has(&self, hash: &str, size: u32, tag: Tag) -> bool {
        self.entry_path(hash, size, tag).is_file()
    }

    /// Keep `thumb` for `hash` at `size` under `tag`, replacing what
    /// was there, and evict if that takes the cache past its cap.
    pub fn put(&mut self, hash: &str, size: u32, tag: Tag, thumb: &Thumb) -> std::io::Result<()> {
        self.put_at(hash, size, tag, thumb, QUALITY)
    }

    /// [`put`](Self::put) with the JPEG at `quality` rather than the
    /// thumbnails' own: for a larger picture kept under the same key
    /// scheme, where the bytes matter more.
    pub fn put_at(
        &mut self,
        hash: &str,
        size: u32,
        tag: Tag,
        thumb: &Thumb,
        quality: u8,
    ) -> std::io::Result<()> {
        let bytes = encode(thumb, tag, quality)?;
        self.put_bytes(hash, size, tag, &bytes)
    }

    /// Keep an entry already made by [`encode`] for `hash` at `size`
    /// under `tag`: the write, the rename and the count, for a caller
    /// that encodes outside whatever lock it holds on the cache.
    pub fn put_bytes(
        &mut self,
        hash: &str,
        size: u32,
        tag: Tag,
        bytes: &[u8],
    ) -> std::io::Result<()> {
        let path = self.entry_path(hash, size, tag);
        let dir = path.parent().expect("an entry is under its fan-out folder");
        std::fs::create_dir_all(dir)?;
        let before = std::fs::metadata(&path).ok().map(|m| m.len());
        // A name of this process's and this moment's, so two editors
        // writing one entry do not write into each other's file.
        let tmp = dir.join(format!(
            ".{hash}-{size}.{}.{}.tmp",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let written = (|| {
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(bytes)?;
            drop(f);
            std::fs::rename(&tmp, &path)
        })();
        if let Err(e) = written {
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
        let class = self.class_of(size);
        let used = match self.used {
            Some(mut u) => {
                let c = u.of(class);
                c.bytes = c.bytes.saturating_sub(before.unwrap_or(0)) + bytes.len() as u64;
                c.entries += usize::from(before.is_none());
                u
            }
            // A write before any count is known counts the cache
            // here, on the caller's thread and under whatever lock the
            // caller holds on this cache: in the editor a thumbnail
            // thread's, under the cache's mutex, so the other threads'
            // lookups wait for the walk. The editor seeds the count
            // from a thread of its own at startup (`seed_split`), so
            // this is only a write that beats that count.
            None => self.split(),
        };
        self.used = Some(used);
        if used.get(class).bytes > self.cap_of(class) {
            self.evict(class);
        }
        Ok(())
    }

    /// What the cache holds now, counted on disk.
    pub fn usage(&self) -> Usage {
        usage_at(&self.root)
    }

    /// [`usage`](Self::usage), the thumbnails and the previews apart.
    pub fn split(&self) -> Split {
        split_at(&self.root, self.previews_from)
    }

    /// Remove every entry, and any temporary file a writer that died
    /// left behind. Answers what was removed.
    pub fn clear(&mut self) -> Usage {
        let mut gone = Usage::default();
        for (path, len, _, _) in entries_at(&self.root) {
            if std::fs::remove_file(&path).is_ok() {
                gone.add(len);
            }
        }
        self.remove_empty_folders();
        self.used = Some(self.split());
        gone
    }

    /// Remove the entries of a file deleted from disk: every size and
    /// recipe kept for `hash` under `stamp`. An entry of another stamp
    /// is left, since it is another copy's (the same head and length,
    /// another time), and the eviction takes it in its turn. Answers
    /// how many went.
    pub fn remove(&mut self, hash: &str, stamp: u64) -> usize {
        let fan = self.root.join(hash.get(..2).unwrap_or("__"));
        let (head, tail) = (format!("{hash}-"), format!("-{stamp}.thumb"));
        let Ok(entries) = std::fs::read_dir(&fan) else {
            return 0;
        };
        let mut removed = 0;
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if !name.starts_with(&head) || !name.ends_with(&tail) {
                continue;
            }
            let len = entry.metadata().map(|m| m.len()).unwrap_or(0);
            let class = self.class_of(size_in_name(name).unwrap_or(0));
            if std::fs::remove_file(entry.path()).is_ok() {
                self.forget(len, class);
                removed += 1;
            }
        }
        // Fails, as it is meant to, while anything is left in it.
        let _ = std::fs::remove_dir(&fan);
        removed
    }

    /// Remove the entries kept for `hash` under `tag`, every size: what a
    /// caller that keys a picture by something other than the file's
    /// time (the editor's pictures made from an edit, keyed by the edit)
    /// takes out when one frame's key moves on, so its old pictures go
    /// now rather than by the eviction. Only that tag's: another copy of
    /// the same content may be showing pictures under another, and those
    /// are left to the eviction. Answers how many went.
    pub fn remove_tag(&mut self, hash: &str, tag: Tag) -> usize {
        self.remove_where(hash, |found| found == tag)
    }

    /// Remove the entries kept for `hash` under any of `recipes`, every
    /// stamp and size: what a caller that keys pictures by something
    /// other than the file's time takes out when the content under the
    /// hash is written over in place (a change past the hashed head at
    /// the same length), since every one of them was made of the bytes
    /// that are gone. Answers how many went.
    pub fn remove_recipes(&mut self, hash: &str, recipes: &[u16]) -> usize {
        self.remove_where(hash, |found| recipes.contains(&found.recipe))
    }

    /// Remove the entries kept for `hash` whose tag `takes` says, every
    /// size; how many went.
    fn remove_where(&mut self, hash: &str, takes: impl Fn(Tag) -> bool) -> usize {
        let fan = self.root.join(hash.get(..2).unwrap_or("__"));
        let Ok(entries) = std::fs::read_dir(&fan) else {
            return 0;
        };
        let mut removed = 0;
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some((size, found)) = name.to_str().and_then(|n| parse_name(n, hash)) else {
                continue;
            };
            if !takes(found) {
                continue;
            }
            let len = entry.metadata().map(|m| m.len()).unwrap_or(0);
            if std::fs::remove_file(entry.path()).is_ok() {
                self.forget(len, self.class_of(size));
                removed += 1;
            }
        }
        // Fails, as it is meant to, while anything is left in it.
        let _ = std::fs::remove_dir(&fan);
        removed
    }

    /// The tag under any of `recipes` whose entries for `hash` were
    /// written last, whatever its stamp: for a caller that cannot say
    /// which stamp it
    /// wants (the editor's frame whose edit cannot be read, its root
    /// offline) and takes the last one kept. One tag for the hash, the
    /// same at every size, so a frame's sizes never mix two pictures. An
    /// entry's birth time says when it was written, since a hit moves
    /// only its modification time; on a filesystem that keeps no birth
    /// time the modification time stands in, which is the last used, and
    /// a tie goes to the larger stamp. One listing of the hash's fan-out
    /// folder; nothing is read or decoded.
    pub fn newest(&self, hash: &str, recipes: &[u16]) -> Option<Tag> {
        let fan = self.root.join(hash.get(..2).unwrap_or("__"));
        std::fs::read_dir(&fan)
            .ok()?
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name();
                let (_, tag) = parse_name(name.to_str()?, hash)?;
                recipes.contains(&tag.recipe).then_some(())?;
                let meta = entry.metadata().ok()?;
                let when = meta.created().or_else(|_| meta.modified()).ok()?;
                Some(((when, tag.stamp), tag))
            })
            .max_by_key(|(when, _)| *when)
            .map(|(_, tag)| tag)
    }

    /// One entry of `len` bytes, of `class`, gone from the count.
    fn forget(&mut self, len: u64, class: Class) {
        if let Some(u) = self.used.as_mut() {
            u.of(class).take(len);
        }
    }

    /// Remove the least recently used entries of `class` until they are
    /// under nine tenths of that class's cap. The other class's are
    /// counted again on the way, and left.
    fn evict(&mut self, class: Class) {
        let all = entries_at(&self.root);
        let mut used = Split::default();
        let mut entries = Vec::new();
        for (path, len, when, size) in all {
            let c = self.class_of(size.unwrap_or(0));
            used.of(c).add(len);
            if c == class {
                entries.push((path, len, when));
            }
        }
        let cap = self.cap_of(class);
        let target = (cap as f64 * LOW_WATER) as u64;
        entries.sort_by_key(|(_, _, when)| *when);
        let mut removed = 0usize;
        for (path, len, _) in &entries {
            if used.get(class).bytes <= target {
                break;
            }
            if std::fs::remove_file(path).is_ok() {
                used.of(class).take(*len);
                removed += 1;
            }
        }
        if removed > 0 {
            self.remove_empty_folders();
        }
        log::info!(
            "thumbnail cache: evicted {removed} {}, {} MB kept of a {} MB cap",
            match class {
                Class::Thumb => "thumbnails",
                Class::Preview => "previews",
            },
            used.get(class).bytes / (1024 * 1024),
            cap / (1024 * 1024)
        );
        self.used = Some(used);
    }

    fn remove_empty_folders(&self) {
        if let Ok(fans) = std::fs::read_dir(&self.root) {
            for fan in fans.flatten() {
                // Fails, and is meant to, on a folder with anything
                // left in it.
                let _ = std::fs::remove_dir(fan.path());
            }
        }
    }
}

/// What the cache under `root` holds, counted on disk: for a thread
/// that does not hold the cache's lock, whose answer goes to
/// [`Thumbs::seed_usage`].
pub fn usage_at(root: &Path) -> Usage {
    split_at(root, u32::MAX).total()
}

/// [`usage_at`], the entries of a long edge of `previews_from` or more
/// counted as previews: for [`Thumbs::seed_split`].
pub fn split_at(root: &Path, previews_from: u32) -> Split {
    let mut split = Split::default();
    for (_, len, _, size) in entries_at(root) {
        if size.unwrap_or(0) >= previews_from {
            split.previews.add(len);
        } else {
            split.thumbs.add(len);
        }
    }
    split
}

/// The long edge an entry's file name says, a temporary file's too:
/// `<hash>-<size>-r<recipe>-<stamp>.thumb`, `.<hash>-<size>.<pid>.<t>.tmp`.
fn size_in_name(name: &str) -> Option<u32> {
    let rest = name.strip_prefix('.').unwrap_or(name);
    let (_, after) = rest.split_once('-')?;
    let digits: String = after.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

/// The size and tag an entry's file name says, when it is an entry of
/// `hash`: `<hash>-<size>-r<recipe>-<stamp>.thumb`.
fn parse_name(name: &str, hash: &str) -> Option<(u32, Tag)> {
    let rest = name.strip_prefix(hash)?.strip_prefix('-')?;
    let rest = rest.strip_suffix(".thumb")?;
    let (size, rest) = rest.split_once("-r")?;
    let (recipe, stamp) = rest.split_once('-')?;
    Some((
        size.parse().ok()?,
        Tag {
            recipe: recipe.parse().ok()?,
            stamp: stamp.parse().ok()?,
        },
    ))
}

/// Every entry under `root`, and every temporary file: its path, its
/// length, when it was last used or written, and the long edge its name
/// says. A temporary file of a write in progress is the newest thing in
/// the cache and the last to be evicted; one left by a writer that died
/// is as old as the death.
#[allow(clippy::type_complexity)]
fn entries_at(root: &Path) -> Vec<(PathBuf, u64, SystemTime, Option<u32>)> {
    let mut out = Vec::new();
    let Ok(fans) = std::fs::read_dir(root) else {
        return out;
    };
    for fan in fans.flatten() {
        if !fan.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let Ok(files) = std::fs::read_dir(fan.path()) else {
            continue;
        };
        for file in files.flatten() {
            let path = file.path();
            if path.extension().is_none_or(|e| e != "thumb" && e != "tmp") {
                continue;
            }
            let Ok(meta) = file.metadata() else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let when = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            let size = file.file_name().to_str().and_then(size_in_name);
            out.push((path, meta.len(), when, size));
        }
    }
    out
}

/// An entry's bytes, the header and the JPEG at `quality`, for
/// [`Thumbs::put_bytes`].
pub fn encode(thumb: &Thumb, tag: Tag, quality: u8) -> std::io::Result<Vec<u8>> {
    let expected = thumb.width as usize * thumb.height as usize * 3;
    if thumb.width == 0 || thumb.height == 0 || thumb.rgb.len() != expected {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!(
                "a {}x{} picture of {} bytes",
                thumb.width,
                thumb.height,
                thumb.rgb.len()
            ),
        ));
    }
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, quality.clamp(1, 100))
        .encode(
            &thumb.rgb,
            thumb.width,
            thumb.height,
            image::ExtendedColorType::Rgb8,
        )
        .map_err(std::io::Error::other)?;
    let mut out = Vec::with_capacity(HEADER + jpeg.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&FORMAT.to_le_bytes());
    out.extend_from_slice(&tag.recipe.to_le_bytes());
    out.extend_from_slice(&thumb.width.to_le_bytes());
    out.extend_from_slice(&thumb.height.to_le_bytes());
    out.extend_from_slice(&tag.stamp.to_le_bytes());
    out.extend_from_slice(&(jpeg.len() as u32).to_le_bytes());
    out.extend_from_slice(&checksum(&jpeg));
    out.extend_from_slice(&jpeg);
    Ok(out)
}

/// The picture in an entry's bytes as [`Thumbs::read`] gave them, or
/// `None` for anything amiss.
pub fn decode(bytes: &[u8], tag: Tag) -> Option<Thumb> {
    let head = bytes.get(..HEADER)?;
    let u16_at = |at: usize| u16::from_le_bytes(head[at..at + 2].try_into().unwrap());
    let u32_at = |at: usize| u32::from_le_bytes(head[at..at + 4].try_into().unwrap());
    if &head[..4] != MAGIC || u16_at(4) != FORMAT || u16_at(6) != tag.recipe {
        return None;
    }
    let (width, height) = (u32_at(8), u32_at(12));
    let stamp = u64::from_le_bytes(head[16..24].try_into().unwrap());
    let length = u32_at(24) as usize;
    if stamp != tag.stamp
        || width == 0
        || height == 0
        || width > MAX_SIDE
        || height > MAX_SIDE
        || bytes.len() != HEADER + length
    {
        return None;
    }
    let jpeg = &bytes[HEADER..];
    if checksum(jpeg) != head[28..44] {
        return None;
    }
    let decoded = image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg).ok()?;
    let rgb = decoded.to_rgb8();
    if rgb.width() != width || rgb.height() != height {
        return None;
    }
    Some(Thumb {
        width,
        height,
        rgb: rgb.into_raw(),
    })
}

fn checksum(bytes: &[u8]) -> [u8; 16] {
    let hash = blake3::hash(bytes);
    hash.as_bytes()[..16].try_into().unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hash::hash_file;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "greycard-thumbs-{name}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A smooth picture, so the JPEG is near it and small.
    fn picture(width: u32, height: u32, seed: u8) -> Thumb {
        let mut rgb = Vec::with_capacity((width * height * 3) as usize);
        for y in 0..height {
            for x in 0..width {
                rgb.push((x * 255 / width) as u8);
                rgb.push((y * 255 / height) as u8);
                rgb.push(seed);
            }
        }
        Thumb { width, height, rgb }
    }

    /// Within what a JPEG at quality 90 does to a smooth picture.
    fn near(a: &Thumb, b: &Thumb) -> bool {
        a.width == b.width
            && a.height == b.height
            && a.rgb
                .iter()
                .zip(&b.rgb)
                .all(|(x, y)| (*x as i32 - *y as i32).abs() <= 8)
    }

    fn raw_file(dir: &Path, name: &str, seed: u8) -> PathBuf {
        let path = dir.join(name);
        let body: Vec<u8> = (0..100_000u32).map(|i| (i % 253) as u8 ^ seed).collect();
        std::fs::write(&path, body).unwrap();
        path
    }

    #[test]
    fn the_key_is_the_index_hash() {
        let dir = scratch("key");
        let raw = raw_file(&dir, "IMG_0001.CR3", 1);
        let mut lib = crate::Library::open_in_memory().unwrap();
        lib.index_file(&raw).unwrap();
        let row = lib.by_path(&raw).unwrap().expect("indexed");
        let key = hash_file(&raw).unwrap();
        assert_eq!(key, row.hash);
        let cache = Thumbs::at(dir.join("thumbs"), DEFAULT_CAP);
        let entry = cache.entry_path(&key, 170, Tag::default());
        assert!(entry.to_string_lossy().contains(&row.hash));
        greycard_core::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn a_hit_needs_nothing_of_the_raw_and_a_moved_file_hits() {
        let dir = scratch("hit");
        let raw = raw_file(&dir, "IMG_0002.CR3", 2);
        let mut cache = Thumbs::at(dir.join("thumbs"), DEFAULT_CAP);
        let key = hash_file(&raw).unwrap();
        let thumb = picture(170, 113, 40);
        let tag = Tag::default();
        cache.put(&key, 170, tag, &thumb).unwrap();

        // Moved to another folder under another name: the same key.
        let elsewhere = dir.join("renamed shoot");
        std::fs::create_dir_all(&elsewhere).unwrap();
        let moved = elsewhere.join("wedding-0002.CR3");
        std::fs::rename(&raw, &moved).unwrap();
        let moved_key = hash_file(&moved).unwrap();
        assert_eq!(moved_key, key);
        // And gone altogether: the entry is all a hit reads.
        std::fs::remove_file(&moved).unwrap();
        let got = cache.get(&moved_key, 170, tag).expect("a hit");
        assert!(near(&got, &thumb));
        // Another size is another entry.
        assert!(cache.get(&key, 256, tag).is_none());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn what_changes_the_picture_changes_the_key_or_misses() {
        let dir = scratch("stale");
        let raw = raw_file(&dir, "IMG_0003.CR3", 3);
        let mut cache = Thumbs::at(dir.join("thumbs"), DEFAULT_CAP);
        let key = hash_file(&raw).unwrap();
        let tag = Tag {
            recipe: 1,
            stamp: 0,
        };
        cache.put(&key, 170, tag, &picture(170, 113, 0)).unwrap();
        // The orientation tag rewritten in place, a byte in the head:
        // another key, so a miss.
        let mut body = std::fs::read(&raw).unwrap();
        body[40] ^= 0x08;
        std::fs::write(&raw, &body).unwrap();
        let turned = hash_file(&raw).unwrap();
        assert_ne!(turned, key);
        assert!(cache.get(&turned, 170, tag).is_none());
        // The caller's recipe changed: a miss, and the older build's
        // entry left alone, so two builds do not remove each other's.
        let newer = Tag {
            recipe: 2,
            stamp: 0,
        };
        assert!(cache.get(&key, 170, newer).is_none());
        assert!(cache.entry_path(&key, 170, tag).exists());
        cache.put(&key, 170, newer, &picture(170, 113, 5)).unwrap();
        assert!(cache.get(&key, 170, tag).is_some());
        assert!(cache.get(&key, 170, newer).is_some());
        // A picture file re-exported over itself with its head the
        // same: the stamp tells them apart.
        let stamped = Tag {
            recipe: 1,
            stamp: 1_700_000_000,
        };
        cache
            .put(&key, 170, stamped, &picture(170, 113, 0))
            .unwrap();
        let later = Tag {
            recipe: 1,
            stamp: 1_700_000_500,
        };
        assert!(cache.get(&key, 170, later).is_none());
        // Two copies of one frame, a card's and its `cp` import, share
        // the head and the length and differ in time: each made once,
        // both hit, by turns, without removing the other's.
        cache.put(&key, 170, later, &picture(170, 113, 50)).unwrap();
        for _ in 0..3 {
            let card = cache.get(&key, 170, stamped).expect("the card's");
            let import = cache.get(&key, 170, later).expect("the import's");
            assert_ne!(card.rgb, import.rgb);
        }
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A deleted file's entries go, every size and recipe of its
    /// stamp; another stamp's (another copy's) and another hash's stay,
    /// and the count follows.
    #[test]
    fn a_deleted_file_takes_its_entries_and_no_one_elses() {
        let dir = scratch("remove");
        let mut cache = Thumbs::at(dir.join("thumbs"), DEFAULT_CAP);
        let (key, other) = ("ab".repeat(32), "ac".repeat(32));
        let at = |recipe, stamp| Tag { recipe, stamp };
        let thumb = picture(96, 64, 5);
        cache.put(&key, 96, at(1, 7), &thumb).unwrap();
        cache.put(&key, 170, at(1, 7), &thumb).unwrap();
        cache.put(&key, 96, at(2, 7), &thumb).unwrap();
        cache.put(&key, 96, at(1, 8), &thumb).unwrap();
        cache.put(&other, 96, at(1, 7), &thumb).unwrap();
        assert_eq!(cache.known_usage().unwrap().entries, 5);
        assert_eq!(cache.remove(&key, 7), 3);
        assert_eq!(cache.known_usage().unwrap().entries, 2);
        assert_eq!(cache.usage(), cache.known_usage().unwrap());
        assert!(cache.get(&key, 96, at(1, 7)).is_none());
        assert!(cache.get(&key, 96, at(1, 8)).is_some());
        assert!(cache.get(&other, 96, at(1, 7)).is_some());
        assert_eq!(cache.remove(&key, 7), 0);
        assert_eq!(cache.remove(&"ff".repeat(32), 7), 0);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// Pictures kept under a recipe of their own and a stamp that is a
    /// key of the caller's (the editor's made from an edit) sit beside
    /// the camera's under one hash; one key's are taken out, every size,
    /// and another key's of the same content, the camera's and another
    /// hash's stay, the count following; and the key written last is
    /// found without its stamp, one key for every size, a hit on an
    /// older one not moving it.
    #[test]
    fn one_key_s_pictures_go_and_no_others() {
        let dir = scratch("stale");
        let mut cache =
            Thumbs::at(dir.join("thumbs"), DEFAULT_CAP).with_previews(2048, DEFAULT_PREVIEW_CAP);
        cache.seed_split(Split::default());
        let (key, other) = ("ab".repeat(32), "ac".repeat(32));
        let at = |recipe, stamp| Tag { recipe, stamp };
        let (camera, edited) = (2, 0x8001);
        let thumb = picture(96, 64, 5);
        let big = picture(300, 200, 6);
        cache.put(&key, 128, at(camera, 7), &thumb).unwrap();
        cache.put(&key, 2048, at(camera, 7), &big).unwrap();
        cache.put(&key, 128, at(edited, 41), &thumb).unwrap();
        cache.put(&key, 256, at(edited, 41), &thumb).unwrap();
        cache.put(&key, 2048, at(edited, 41), &big).unwrap();
        cache.put(&other, 128, at(edited, 41), &thumb).unwrap();
        assert_eq!(cache.newest(&key, &[edited]), Some(at(edited, 41)));
        // Another copy's key beside it, written later.
        std::thread::sleep(std::time::Duration::from_millis(20));
        cache.put(&key, 128, at(edited, 42), &thumb).unwrap();
        cache.put(&key, 2048, at(edited, 42), &big).unwrap();
        assert_eq!(cache.newest(&key, &[edited]), Some(at(edited, 42)));
        assert_eq!(cache.newest(&key, &[camera]), Some(at(camera, 7)));
        // A hit on the older key moves its recency, not which was made last.
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert!(cache.get(&key, 256, at(edited, 41)).is_some());
        assert_eq!(cache.newest(&key, &[edited]), Some(at(edited, 42)));
        // Under either of two recipes, the one written last of both.
        let reduced = 0x8002;
        std::thread::sleep(std::time::Duration::from_millis(20));
        cache.put(&other, 128, at(reduced, 43), &thumb).unwrap();
        assert_eq!(cache.newest(&other, &[edited]), Some(at(edited, 41)));
        assert_eq!(
            cache.newest(&other, &[edited, reduced]),
            Some(at(reduced, 43))
        );
        assert_eq!(cache.remove_tag(&other, at(reduced, 43)), 1);
        // One frame's key moved on: its pictures go, the other copy's stay.
        assert_eq!(cache.remove_tag(&key, at(edited, 41)), 3);
        assert!(cache.has(&key, 128, at(edited, 42)) && cache.has(&key, 2048, at(edited, 42)));
        assert!(!cache.has(&key, 256, at(edited, 41)));
        assert!(cache.has(&key, 128, at(camera, 7)) && cache.has(&key, 2048, at(camera, 7)));
        assert!(cache.has(&other, 128, at(edited, 41)));
        assert_eq!(cache.known_split(), Some(cache.split()));
        assert_eq!(cache.remove_tag(&key, at(edited, 42)), 2);
        assert_eq!(cache.newest(&key, &[edited]), None);
        assert!(cache.get(&key, 128, at(camera, 7)).is_some());
        assert_eq!(cache.known_split(), Some(cache.split()));
        assert_eq!(cache.remove_tag(&"ff".repeat(32), at(edited, 1)), 0);
        // The content written over: every key of the edit's recipes
        // goes, the camera's and another hash's stay.
        cache.put(&key, 128, at(edited, 44), &thumb).unwrap();
        cache.put(&key, 256, at(edited, 45), &thumb).unwrap();
        cache.put(&key, 2048, at(reduced, 46), &big).unwrap();
        assert_eq!(cache.remove_recipes(&key, &[edited, reduced]), 3);
        assert_eq!(cache.newest(&key, &[edited, reduced]), None);
        assert!(cache.has(&key, 128, at(camera, 7)) && cache.has(&key, 2048, at(camera, 7)));
        assert!(cache.has(&other, 128, at(edited, 41)));
        assert_eq!(cache.known_split(), Some(cache.split()));
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A larger picture kept at a quality of its own is an entry like
    /// any other: named by its size, found by `has` without a read,
    /// read back whole, and smaller for the lower quality.
    #[test]
    fn a_picture_kept_at_its_own_quality_is_an_entry_like_any_other() {
        let dir = scratch("quality");
        let mut cache = Thumbs::at(dir.join("thumbs"), DEFAULT_CAP);
        let key = "9a".repeat(32);
        let tag = Tag {
            recipe: 1,
            stamp: 42,
        };
        let big = picture(2048, 1365, 7);
        assert!(!cache.has(&key, 2048, tag));
        cache.put_at(&key, 2048, tag, &big, 60).unwrap();
        let path = cache.entry_path(&key, 2048, tag);
        assert!(path.ends_with(format!("{key}-2048-r1-42.thumb")));
        assert!(cache.has(&key, 2048, tag));
        assert!(!cache.has(&key, 170, tag), "another size is another entry");
        let low = std::fs::metadata(&path).unwrap().len();
        let got = cache.get(&key, 2048, tag).expect("a hit");
        assert_eq!((got.width, got.height), (2048, 1365));
        cache.put(&key, 2048, tag, &big).unwrap();
        let high = std::fs::metadata(&path).unwrap().len();
        assert!(low < high, "{low} at 60 against {high} at 90");
        assert_eq!(cache.known_usage(), Some(cache.usage()));
        greycard_core::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn a_damaged_entry_is_a_miss() {
        let dir = scratch("damaged");
        let mut cache = Thumbs::at(dir.join("thumbs"), DEFAULT_CAP);
        let key = "ab".repeat(32);
        let tag = Tag::default();
        let thumb = picture(96, 64, 9);
        let path = cache.entry_path(&key, 96, tag);
        cache.put(&key, 96, tag, &thumb).unwrap();
        let whole = std::fs::read(&path).unwrap();
        // Cut short at every length that matters: inside the header,
        // at its end, inside the JPEG, one byte short.
        for cut in [0, 3, HEADER - 1, HEADER, HEADER + 10, whole.len() - 1] {
            std::fs::write(&path, &whole[..cut]).unwrap();
            assert!(cache.get(&key, 96, tag).is_none(), "cut at {cut}");
            assert!(!path.exists(), "the damaged entry is removed");
        }
        // A byte of the JPEG flipped: the checksum catches it.
        let mut flipped = whole.clone();
        let at = HEADER + (whole.len() - HEADER) / 2;
        flipped[at] ^= 0xff;
        std::fs::write(&path, &flipped).unwrap();
        assert!(cache.get(&key, 96, tag).is_none());
        // A header claiming a size the JPEG is not.
        let mut lying = whole.clone();
        lying[8] = lying[8].wrapping_add(1);
        std::fs::write(&path, &lying).unwrap();
        assert!(cache.get(&key, 96, tag).is_none());
        // Garbage of the right length.
        std::fs::write(&path, vec![0x5au8; whole.len()]).unwrap();
        assert!(cache.get(&key, 96, tag).is_none());
        // And a good one is still a hit.
        cache.put(&key, 96, tag, &thumb).unwrap();
        assert!(cache.get(&key, 96, tag).is_some());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn eviction_keeps_the_cap_and_the_recent() {
        let dir = scratch("evict");
        // One entry to find its size, then a cap of ten of them.
        let mut probe = Thumbs::at(dir.join("probe"), DEFAULT_CAP);
        let thumb = |seed: u8| picture(128, 96, seed);
        probe
            .put(&"00".repeat(32), 128, Tag::default(), &thumb(0))
            .unwrap();
        let one = probe.usage().bytes;
        let cap = one * 10;
        let mut cache = Thumbs::at(dir.join("thumbs"), cap);
        let keys: Vec<String> = (0..30u8).map(|i| format!("{i:02x}").repeat(32)).collect();
        let t0 = SystemTime::now() - std::time::Duration::from_secs(3600);
        for (i, key) in keys.iter().enumerate() {
            cache
                .put(key, 128, Tag::default(), &thumb(i as u8))
                .unwrap();
            // Recency by the clock, one second apart, so the order
            // does not rest on the filesystem's timestamp grain.
            let f = std::fs::File::options()
                .write(true)
                .open(cache.entry_path(key, 128, Tag::default()))
                .unwrap();
            f.set_modified(t0 + std::time::Duration::from_secs(i as u64))
                .unwrap();
            // The first one used again each time, which makes it the
            // most recent: it stays.
            if i > 0 {
                assert!(cache.get(&keys[0], 128, Tag::default()).is_some(), "at {i}");
            }
            assert!(cache.usage().bytes <= cap, "over the cap at {i}");
        }
        let usage = cache.usage();
        assert!(usage.bytes <= cap);
        assert!(
            usage.entries >= 8,
            "evicted down to nine tenths, not to nothing"
        );
        assert!(cache.get(&keys[0], 128, Tag::default()).is_some());
        // The newest are kept, the oldest gone.
        assert!(cache.get(&keys[29], 128, Tag::default()).is_some());
        assert!(cache.get(&keys[1], 128, Tag::default()).is_none());
        // And clear empties it.
        let gone = cache.clear();
        assert_eq!(gone.entries, usage.entries);
        assert_eq!(cache.usage(), Usage::default());
        assert!(cache.get(&keys[0], 128, Tag::default()).is_none());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// With a cap of their own, the previews (entries of the previews'
    /// size or more) are evicted against it and the thumbnails against
    /// theirs: filling either never takes the other's. A removal takes
    /// both sizes of a hash, the count follows each, and a clear and the
    /// count on disk cover both.
    #[test]
    fn previews_and_thumbnails_are_each_capped_by_their_own() {
        let dir = scratch("split");
        // Previews from 200 px here, so the test's pictures stay small.
        const FROM: u32 = 200;
        let mut probe = Thumbs::at(dir.join("probe"), DEFAULT_CAP).with_previews(FROM, DEFAULT_CAP);
        probe
            .put(&"00".repeat(32), 128, Tag::default(), &picture(128, 96, 0))
            .unwrap();
        probe
            .put(
                &"00".repeat(32),
                FROM,
                Tag::default(),
                &picture(200, 150, 0),
            )
            .unwrap();
        let split = probe.split();
        assert_eq!(split.thumbs.entries, 1);
        assert_eq!(split.previews.entries, 1);
        assert_eq!(probe.known_split(), Some(split));
        let (thumb, preview) = (split.thumbs.bytes, split.previews.bytes);
        let mut cache = Thumbs::at(dir.join("thumbs"), thumb * 10).with_previews(FROM, preview * 5);
        cache.seed_split(Split::default());
        let keys: Vec<String> = (0..30u8).map(|i| format!("{i:02x}").repeat(32)).collect();
        // Previews past their cap: evicted down to it, and no thumbnail
        // touched.
        for (i, key) in keys.iter().take(5).enumerate() {
            cache
                .put(key, 128, Tag::default(), &picture(128, 96, i as u8))
                .unwrap();
        }
        for (i, key) in keys.iter().enumerate() {
            cache
                .put_at(key, FROM, Tag::default(), &picture(200, 150, i as u8), 90)
                .unwrap();
            let known = cache.known_split().unwrap();
            assert!(known.previews.bytes <= preview * 5, "previews over at {i}");
            assert_eq!(known.thumbs.entries, 5, "no thumbnail evicted at {i}");
        }
        assert_eq!(
            cache.split(),
            cache.known_split().unwrap(),
            "the count follows the disk"
        );
        let previews_kept = cache.split().previews.entries;
        assert!((3..=5).contains(&previews_kept), "{previews_kept}");
        // Thumbnails past theirs: evicted down to it, the previews kept.
        for (i, key) in keys.iter().enumerate() {
            cache
                .put(key, 128, Tag::default(), &picture(128, 96, i as u8))
                .unwrap();
            let known = cache.known_split().unwrap();
            assert!(known.thumbs.bytes <= thumb * 10, "thumbnails over at {i}");
            assert_eq!(
                known.previews.entries, previews_kept,
                "no preview evicted at {i}"
            );
        }
        // The newest of each kept.
        assert!(cache.has(&keys[29], 128, Tag::default()));
        assert!(cache.has(&keys[29], FROM, Tag::default()));
        // A removal takes both sizes, and the count follows each.
        let before = cache.known_split().unwrap();
        assert_eq!(cache.remove(&keys[29], 0), 2);
        let after = cache.known_split().unwrap();
        assert_eq!(after.thumbs.entries, before.thumbs.entries - 1);
        assert_eq!(after.previews.entries, before.previews.entries - 1);
        assert_eq!(cache.split(), after);
        // The total is both; a clear empties both.
        assert_eq!(cache.known_usage(), Some(after.total()));
        let gone = cache.clear();
        assert_eq!(gone, after.total());
        assert_eq!(cache.known_split(), Some(Split::default()));
        // The previews' cap lowered to nothing empties them, and them
        // alone.
        cache
            .put(&keys[0], 128, Tag::default(), &picture(128, 96, 0))
            .unwrap();
        cache
            .put(&keys[0], FROM, Tag::default(), &picture(200, 150, 0))
            .unwrap();
        cache.set_preview_cap(0);
        assert_eq!(cache.split().previews, Usage::default());
        assert_eq!(cache.split().thumbs.entries, 1);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A count made on disk puts each entry in its class by its name, a
    /// temporary file's too, and a seed past either cap evicts that
    /// class alone.
    #[test]
    fn the_count_splits_by_size_and_evicts_each_past_its_cap() {
        assert_eq!(size_in_name("abcd-2048-r3-17.thumb"), Some(2048));
        assert_eq!(size_in_name(".abcd-176.4242.99.tmp"), Some(176));
        assert_eq!(size_in_name("nonsense.thumb"), None);
        let dir = scratch("split-count");
        let root = dir.join("thumbs");
        let mut writer = Thumbs::at(&root, DEFAULT_CAP);
        for i in 0..4u8 {
            let key = format!("{i:02x}").repeat(32);
            writer
                .put(&key, 128, Tag::default(), &picture(128, 96, i))
                .unwrap();
            writer
                .put(&key, 300, Tag::default(), &picture(200, 150, i))
                .unwrap();
        }
        let split = split_at(&root, 300);
        assert_eq!((split.thumbs.entries, split.previews.entries), (4, 4));
        assert_eq!(split.total(), usage_at(&root));
        // Seeded past the previews' cap alone: the previews evicted, the
        // thumbnails left.
        let mut cache = Thumbs::at(&root, DEFAULT_CAP).with_previews(300, split.previews.bytes / 2);
        cache.seed_split(split);
        let now = cache.split();
        assert_eq!(now.thumbs, split.thumbs);
        assert!(now.previews.entries < 4);
        assert!(now.previews.bytes <= split.previews.bytes / 2);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn a_bad_picture_is_refused_not_written() {
        let dir = scratch("refused");
        let mut cache = Thumbs::at(dir.join("thumbs"), DEFAULT_CAP);
        let bad = Thumb {
            width: 10,
            height: 10,
            rgb: vec![0; 5],
        };
        assert!(
            cache
                .put(&"cd".repeat(32), 10, Tag::default(), &bad)
                .is_err()
        );
        assert_eq!(cache.usage(), Usage::default());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// The count kept by writes, removals, evictions and clears is
    /// the count on disk, without walking the disk to answer.
    #[test]
    fn the_kept_count_follows_the_disk() {
        let dir = scratch("count");
        let root = dir.join("thumbs");
        let mut first = Thumbs::at(&root, DEFAULT_CAP);
        for i in 0..5u8 {
            first
                .put(
                    &format!("{i:02x}").repeat(32),
                    128,
                    Tag::default(),
                    &picture(128, 96, i),
                )
                .unwrap();
        }
        // Another session: nothing known until it is counted, and a
        // count made off the lock is taken.
        let mut cache = Thumbs::at(&root, DEFAULT_CAP);
        assert_eq!(cache.known_usage(), None);
        cache.seed_usage(usage_at(&root));
        assert_eq!(cache.known_usage(), Some(cache.usage()));
        assert_eq!(cache.known_usage().unwrap().entries, 5);
        // A later count does not replace the kept one.
        cache.seed_usage(Usage::default());
        assert_eq!(cache.known_usage().unwrap().entries, 5);
        // A new entry, an entry replaced, a damaged one removed.
        cache
            .put(&"aa".repeat(32), 128, Tag::default(), &picture(128, 96, 9))
            .unwrap();
        cache
            .put(&"00".repeat(32), 128, Tag::default(), &picture(128, 96, 77))
            .unwrap();
        assert_eq!(cache.known_usage(), Some(cache.usage()));
        // Damaged behind the cache's back, its bytes change without
        // the count knowing; the removal takes the entry off the
        // count, and the bytes are off by what the damage changed
        // until the next eviction or clear counts again.
        let damaged = cache.entry_path(&"01".repeat(32), 128, Tag::default());
        std::fs::write(&damaged, b"no").unwrap();
        assert!(cache.get(&"01".repeat(32), 128, Tag::default()).is_none());
        assert_eq!(cache.known_usage().unwrap().entries, 5);
        assert_eq!(cache.usage().entries, 5);
        // A lowered cap evicts at once, to nine tenths of it.
        let each = cache.usage().bytes / 5;
        cache.set_cap(each * 3);
        let now = cache.usage();
        assert!(now.bytes <= each * 3 && now.entries >= 1, "{now:?}");
        assert_eq!(cache.known_usage(), Some(now));
        // A cap of nothing empties it.
        cache.set_cap(0);
        assert_eq!(cache.usage(), Usage::default());
        assert_eq!(cache.known_usage(), Some(Usage::default()));
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A cache already past its cap when it is counted — the cap
    /// lowered while the editor was closed — is evicted by the count,
    /// not left until the next write; a cap lowered before the count
    /// waits for it rather than walking the cache itself; a cap of
    /// nothing leaves what is there for the user to clear.
    #[test]
    fn the_count_evicts_a_cache_past_its_cap() {
        let dir = scratch("seedevict");
        let root = dir.join("thumbs");
        let mut first = Thumbs::at(&root, DEFAULT_CAP);
        for i in 0..10u8 {
            first
                .put(
                    &format!("{i:02x}").repeat(32),
                    128,
                    Tag::default(),
                    &picture(128, 96, i),
                )
                .unwrap();
        }
        let whole = first.usage();
        let cap = whole.bytes / 2;
        let mut lowered = Thumbs::at(&root, DEFAULT_CAP);
        lowered.set_cap(cap);
        assert_eq!(lowered.known_usage(), None, "not walked by the cap");
        assert_eq!(lowered.usage(), whole);
        lowered.seed_usage(usage_at(&root));
        let now = lowered.usage();
        assert!(now.bytes <= cap && now.entries > 0, "{now:?}");
        assert_eq!(lowered.known_usage(), Some(now));
        let mut off = Thumbs::at(&root, 0);
        off.seed_usage(usage_at(&root));
        assert_eq!(off.usage(), now, "a cache off is not emptied by a count");
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A temporary file left by a writer that died is counted, and
    /// clear takes it and its folder.
    #[test]
    fn a_leftover_temporary_file_is_swept() {
        let dir = scratch("tmp");
        let root = dir.join("thumbs");
        let mut cache = Thumbs::at(&root, DEFAULT_CAP);
        let key = "ef".repeat(32);
        cache
            .put(&key, 128, Tag::default(), &picture(128, 96, 1))
            .unwrap();
        let fan = root.join("ef");
        let stray = fan.join(format!(".{key}-128.999.1.tmp"));
        std::fs::write(&stray, vec![0u8; 5000]).unwrap();
        let orphan_fan = root.join("12");
        std::fs::create_dir_all(&orphan_fan).unwrap();
        std::fs::write(orphan_fan.join(".12-128.1.1.tmp"), b"half").unwrap();
        let usage = cache.usage();
        assert_eq!(usage.entries, 3);
        let gone = cache.clear();
        assert_eq!(gone.entries, 3);
        assert!(!stray.exists());
        assert!(!fan.exists() && !orphan_fan.exists(), "the folders go too");
        assert_eq!(cache.known_usage(), Some(Usage::default()));
        greycard_core::testing::remove_dir_retry(&dir);
    }
}
