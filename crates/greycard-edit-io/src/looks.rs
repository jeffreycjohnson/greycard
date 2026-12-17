//! The look directory: where it is, what it holds, and the tables
//! read from it and kept. What a look is, how the list groups, and
//! what the panel says are `greycard_edit::look`'s.
//!
//! The directory is read with its subfolders, as the profile directory
//! is (`greycard_core::profile_folder`, within the same bounds), and a
//! look is named by its path under it: a file at the top by its bare
//! file name, as before there were subfolders.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, SystemTime};

use greycard_core::lut::{self, Info, Lut3d};
use greycard_core::profile_folder::{self, BOUNDS, Bounds};
use greycard_edit::DisplayCurve;
use greycard_edit::look::{Entry, LookLut, LutChoice, MadeFor, entry_of, gate, is_a_name};

/// Where the look tables live: `$XDG_DATA_HOME/greycard/looks` when
/// that is set, else `greycard/looks` under the platform's data
/// directory — `~/.local/share` on Linux, `~/Library/Application
/// Support` on macOS, `%APPDATA%` on Windows (notes §106). The same
/// logic the profile directory uses, one name along.
pub fn store_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(dirs::data_dir)?;
    Some(base.join("greycard").join("looks"))
}

/// Where a table of this name is kept. A name that is a path, or tries
/// to climb out of the directory, is refused.
///
/// Two extensions are read, so the one that is there wins; with
/// neither there the `.cube` path comes back, to be named in the
/// warning that follows.
pub fn path_for(name: &str) -> Option<PathBuf> {
    if !is_a_name(name) {
        log::warn!("look {name:?} is not a name in the look directory");
        return None;
    }
    Some(path_in(&store_dir()?, name))
}

/// The folder the look `name` is kept in, the look folder's own: `dir`,
/// or the folder under it its name says. None when that folder is not
/// there, or a link is on the way, so what is there is another place's:
/// Rename, Remove, and Refit write nothing through it, and nothing
/// makes a new folder of a name. `dir` itself may be a link.
pub fn folder_of(name: &str, dir: &Path) -> Option<PathBuf> {
    let Some(folder) = greycard_edit::look::folder_part(name) else {
        return Some(dir.to_path_buf());
    };
    let inside = profile_folder::join(dir, folder)?;
    let real = std::fs::canonicalize(&inside).ok()?;
    let plain = profile_folder::join(&std::fs::canonicalize(dir).ok()?, folder)?;
    (real == plain).then_some(inside)
}

/// Where a look's variant for `curve` would be in `dir`:
/// `<name>.<curve>.cube`, whichever curve, so a per-channel variant
/// written by hand is read too.
fn variant_in(dir: &Path, name: &str, curve: DisplayCurve) -> PathBuf {
    file_in(dir, name, &format!(".{}.cube", curve.key()))
}

/// The file `<name><ending>` under `dir`, the name's folders joined as
/// the system joins them. The name is the caller's to have checked
/// ([`is_a_name`]): this only builds the path.
fn file_in(dir: &Path, name: &str, ending: &str) -> PathBuf {
    let mut path = dir.to_path_buf();
    let mut parts = name.split('/').peekable();
    while let Some(part) = parts.next() {
        if parts.peek().is_some() {
            path.push(part);
        } else {
            path.push(format!("{part}{ending}"));
        }
    }
    path
}

/// Every table of the look `name` in `dir` that a picture under
/// `curve` may be finished through: the look's own file, whichever
/// extension is there, and its variant for that curve. For the develop
/// key, which takes their contents.
pub(crate) fn tables_in(dir: &Path, name: &str, curve: DisplayCurve) -> Vec<PathBuf> {
    if !is_a_name(name) {
        return Vec::new();
    }
    vec![path_in(dir, name), variant_in(dir, name, curve)]
}

/// [`path_for`] in the directory `dir`, the name already checked.
fn path_in(dir: &Path, name: &str) -> PathBuf {
    let mut first = None;
    for extension in lut::EXTENSIONS {
        let path = file_in(dir, name, &format!(".{extension}"));
        if path.is_file() {
            return path;
        }
        first.get_or_insert(path);
    }
    first.expect("at least one extension")
}

/// The look `look` names as a picture under `curve` finishes through
/// it, from the look directory `dir`: [`LookLut::look_under`] with the
/// look directory there.
pub fn look_under_in(dir: &Path, look: &LookLut, curve: DisplayCurve) -> Option<lut::Look> {
    let name = look.acting()?;
    under_in(dir, name, look.strength, curve)
}

/// The look `name` at `strength` under `curve` in `dir`: its variant
/// for the curve when one there declares it, else its own file through
/// [`gate`].
pub(crate) fn under_in(
    dir: &Path,
    name: &str,
    strength: f32,
    curve: DisplayCurve,
) -> Option<lut::Look> {
    if !is_a_name(name) {
        return None;
    }
    let with = |path: &Path, table: Arc<Lut3d>| match lut::Look::new(table, strength) {
        Ok(look) => Some(look),
        Err(e) => {
            log::warn!("look {}: {e}", path.display());
            None
        }
    };
    let variant = variant_in(dir, name, curve);
    if variant.is_file()
        && let Some(table) = load(&variant)
        && MadeFor::read(&table.comments) == MadeFor::Curve(curve)
    {
        return with(&variant, table);
    }
    let own = path_in(dir, name);
    gate(load(&own).and_then(|t| with(&own, t)), curve)
}

/// Whether the look directory has any table of this look's name,
/// its own file or a variant for a curve: what tells a look that
/// is missing from one that is off for a picture's curve.
///
/// A variant counts only when its header declares its curve, the
/// test the listing ([`entry_of`]) and [`LookLut::look_under`]
/// apply: `Ghost.agx.cube` declaring per channel is not a table of
/// "Ghost", so a picture naming "Ghost" with no `Ghost.cube` is a
/// look that is not there.
pub fn is_there(look: &LookLut) -> bool {
    store_dir().is_some_and(|dir| is_there_in(&dir, look))
}

/// [`is_there`] in the look directory `dir`.
pub fn is_there_in(dir: &Path, look: &LookLut) -> bool {
    let LutChoice::Named(name) = &look.lut else {
        return false;
    };
    if !is_a_name(name) {
        return false;
    }
    path_in(dir, name).is_file()
        || DisplayCurve::ALL.into_iter().any(|c| {
            let path = variant_in(dir, name, c);
            path.is_file()
                && Lut3d::info(&path).is_ok_and(|i| MadeFor::read(&i.comments) == MadeFor::Curve(c))
        })
}

/// Every look table in the directory and its subfolders, by name, in
/// the order of their names, case aside.
///
/// Only each file's header is read — its size and what it says it is —
/// not its table: a directory of film stocks at 64 nodes an axis is
/// megabytes of floats nobody has asked for yet, and this runs on the
/// thread that draws the panel. A header is read once and kept while
/// the file's length and clock stand, so a listing after the first is
/// the walk and a look at each file's clock. The table that is chosen
/// is read in full by [`load`], once. A file that will not read is
/// passed over with a word in the log, said once until it changes.
pub fn list() -> Vec<Entry> {
    // Nothing is forgotten here. [`load`] reads a file again when its
    // size or its clock moved, so a table replaced in place is picked
    // up anyway, and dropping the cache on every listing would re-read
    // the open picture's table and re-upload it to the GPU each time
    // the section is opened.
    let Some(dir) = store_dir() else {
        return Vec::new();
    };
    list_in(&dir)
}

/// [`list`] in the look directory `dir`.
pub fn list_in(dir: &Path) -> Vec<Entry> {
    let found = files_in(dir);
    let mut out: Vec<Entry> = found
        .iter()
        .filter_map(|(name, path)| Some(entry_of(name, path.clone(), info(path)?)))
        .collect();
    // The headers of files that have gone are let go, so what is kept
    // is never more than one listing's worth.
    if let Ok(mut headers) = HEADERS.lock() {
        let listed: HashSet<&Path> = found.iter().map(|(_, path)| path.as_path()).collect();
        headers.retain(|path, _| !path.starts_with(dir) || listed.contains(path.as_path()));
    }
    out.sort_by_cached_key(|e| e.name.to_lowercase());
    out
}

/// Every look file under `dir`, those that will not read included, by
/// its path under it without the extension (so a variant's with its
/// curve): `profile_folder::walk`, within its bounds. A file whose path
/// no edit may name ([`is_a_name`]) is passed over with a word in the
/// log.
pub fn files_in(dir: &Path) -> Vec<(String, PathBuf)> {
    files_within(dir, BOUNDS)
}

fn files_within(dir: &Path, bounds: Bounds) -> Vec<(String, PathBuf)> {
    let kind = profile_folder::Kind {
        extensions: &lut::EXTENSIONS,
        what: "looks",
        named_with_extension: false,
    };
    let mut found = profile_folder::walk(dir, kind, bounds, &mut |_| {});
    found.retain(|(name, path)| {
        let fine = is_a_name(name);
        if !fine {
            log::warn!("look {}: an edit cannot name it", path.display());
        }
        fine
    });
    found
}

/// Read every look's header ahead of the panel's first listing, for a
/// thread at the start.
pub fn warm() {
    let t = std::time::Instant::now();
    let n = list().len();
    log::info!("looks: {n} read in {:.0?}", t.elapsed());
}

/// A look file's header as last read, with the length and the clock it
/// was read at.
struct Header {
    len: u64,
    stamp: Option<SystemTime>,
    /// `None` for a file that would not read, said once in the log.
    info: Option<Info>,
}

static HEADERS: LazyLock<Mutex<HashMap<PathBuf, Header>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// How old a file's clock must be for its header to be taken as kept: a
/// refit of the same length landing within one tick of the file
/// system's time would otherwise keep the old one, as the develop key's
/// hash has it.
const SETTLED: Duration = Duration::from_secs(2);

/// What the look file at `path` says it is: the header kept while the
/// file's length and clock are those it was read at, else read again.
/// `None` for a file that will not read, and for what is no file.
pub fn info(path: &Path) -> Option<Info> {
    let meta = std::fs::metadata(path).ok().filter(|m| m.is_file())?;
    let (len, stamp) = (meta.len(), meta.modified().ok());
    let settled = stamp
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .is_some_and(|age| age >= SETTLED);
    if settled
        && let Ok(headers) = HEADERS.lock()
        && let Some(h) = headers.get(path)
        && (h.len, h.stamp) == (len, stamp)
    {
        return h.info.clone();
    }
    let info = match Lut3d::info(path) {
        Ok(info) => Some(info),
        Err(e) => {
            log::warn!("look {}: {e}", path.display());
            None
        }
    };
    if let Ok(mut headers) = HEADERS.lock() {
        headers.insert(
            path.to_path_buf(),
            Header {
                len,
                stamp,
                info: info.clone(),
            },
        );
    }
    info
}

/// What a path read to last time.
enum Cached {
    /// There was no file to read, and it has been said once.
    Missing,
    /// A file of this age and size read to this, or to nothing.
    Read {
        stamp: Option<std::time::SystemTime>,
        len: u64,
        table: Option<Arc<Lut3d>>,
    },
}

/// How many tables are kept at once. One edit names one, and a
/// filmstrip of files naming different ones is the only way to reach
/// even a handful; past this the lot is dropped rather than grown.
const KEEP: usize = 4;

static CACHE: LazyLock<Mutex<HashMap<PathBuf, Cached>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// The table in a file, read once and kept until the file changes.
///
/// A file that is missing, or that will not read, is remembered as
/// such, so the warning is said once rather than on every develop.
pub fn load(path: &Path) -> Option<Arc<Lut3d>> {
    let stamped = match std::fs::metadata(path) {
        // A pipe or a device an edit names is no table, and is never
        // opened: reading one may never end.
        Ok(m) if m.is_file() => Some((m.modified().ok(), m.len())),
        _ => None,
    };
    let mut cache = CACHE.lock().ok()?;
    match (cache.get(path), &stamped) {
        (Some(Cached::Missing), None) => return None,
        (Some(Cached::Read { stamp, len, table }), Some((now, size)))
            if stamp == now && len == size =>
        {
            return table.clone();
        }
        _ => {}
    }
    if cache.len() >= KEEP {
        cache.clear();
    }
    let Some((stamp, len)) = stamped else {
        log::warn!("look {}: it is not there", path.display());
        cache.insert(path.to_path_buf(), Cached::Missing);
        return None;
    };
    let table = match Lut3d::load(path) {
        Ok(table) => Some(Arc::new(table)),
        Err(e) => {
            log::warn!("look {}: {e}", path.display());
            None
        }
    };
    cache.insert(
        path.to_path_buf(),
        Cached::Read {
            stamp,
            len,
            table: table.clone(),
        },
    );
    table
}

/// Forget what has been read, so the next develop reads it again.
pub fn forget() {
    if let Ok(mut cache) = CACHE.lock() {
        cache.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use greycard_edit::look::{FITTED, table_for};

    /// A `.cube`'s text: a table that takes everything to one color,
    /// so a strength is easy to read off.
    fn flat_cube(to: [f32; 3]) -> String {
        let mut text = String::from("TITLE \"Flat\"\nLUT_3D_SIZE 2\n");
        for _ in 0..8 {
            text.push_str(&format!("{} {} {}\n", to[0], to[1], to[2]));
        }
        text
    }

    #[test]
    fn a_name_that_climbs_out_is_refused() {
        for bad in [
            "../../etc/passwd",
            "/etc/passwd",
            "",
            "sub/../../x",
            "sub//x",
            "sub/./x",
            "sub\\x",
        ] {
            assert!(path_for(bad).is_none(), "{bad}");
            assert!(tables_in(Path::new("/looks"), bad, DisplayCurve::Agx).is_empty());
        }
        // A folder under the directory is part of a name.
        let dir = Path::new("/looks");
        assert_eq!(
            tables_in(dir, "Film/Kodak/Portra", DisplayCurve::Agx),
            [
                dir.join("Film").join("Kodak").join("Portra.cube"),
                dir.join("Film").join("Kodak").join("Portra.agx.cube"),
            ]
        );
    }

    /// The directory read with its subfolders: a look in a folder named
    /// by its path, its variant beside it, a hidden folder and a file
    /// that is no table passed over; the look resolves from its folder.
    #[test]
    fn the_directory_is_read_with_its_subfolders() {
        let _turn = ONE_AT_A_TIME.lock();
        let dir = scratch("tree");
        let put = |file: &str, text: String| {
            let path = dir.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        put("Top.cube", flat_cube([0.5; 3]));
        put("Film/Kodak/Portra.cube", flat_cube([1.0, 0.0, 0.0]));
        put(
            "Film/Kodak/Portra.agx.cube",
            flat_cube([0.0, 1.0, 0.0]).replacen(
                "LUT_3D_SIZE",
                "# display_curve: agx\nLUT_3D_SIZE",
                1,
            ),
        );
        put(".trash/Old.cube", flat_cube([0.0; 3]));
        put("Film/notes.txt", "not a look".into());
        let mut listed: Vec<(String, Option<DisplayCurve>)> = list_in(&dir)
            .into_iter()
            .map(|e| (e.name, e.variant))
            .collect();
        listed.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.is_some().cmp(&b.1.is_some())));
        assert_eq!(
            listed,
            [
                ("Film/Kodak/Portra".to_string(), None),
                ("Film/Kodak/Portra".to_string(), Some(DisplayCurve::Agx)),
                ("Top".to_string(), None),
            ]
        );
        let under = |curve| {
            let look = LookLut {
                enabled: true,
                lut: LutChoice::Named("Film/Kodak/Portra".into()),
                strength: 1.0,
            };
            look_under_in(&dir, &look, curve).map(|l| l.lut.data[0])
        };
        assert_eq!(under(DisplayCurve::Channels), Some([1.0, 0.0, 0.0]));
        assert_eq!(under(DisplayCurve::Agx), Some([0.0, 1.0, 0.0]));
        let look = LookLut {
            enabled: true,
            lut: LutChoice::Named("Film/Kodak/Portra".into()),
            strength: 1.0,
        };
        assert!(is_there_in(&dir, &look));
        // Switched off, there and not applied.
        let off = LookLut {
            enabled: false,
            ..look
        };
        assert!(is_there_in(&dir, &off));
        assert!(look_under_in(&dir, &off, DisplayCurve::Channels).is_none());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A header is read once and kept while the file stands; a file
    /// rewritten is read again, and one taken away is let go.
    #[test]
    fn a_listing_reads_a_header_again_only_when_its_file_moved() {
        let _turn = ONE_AT_A_TIME.lock();
        let dir = scratch("headers");
        let path = dir.join("Sub").join("Look.cube");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        // Written with a clock `ago` seconds back.
        let write = |text: &str, ago: u64| {
            std::fs::write(&path, text).unwrap();
            let file = std::fs::File::options().write(true).open(&path).unwrap();
            file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000 - ago))
                .unwrap();
        };
        let title = || list_in(&dir).first().and_then(|e| e.title.clone());
        write(&flat_cube([0.5; 3]), 10);
        assert_eq!(title().as_deref(), Some("Flat"));
        // The same length and clock: the kept header is taken, so the
        // other title is not seen.
        write(&flat_cube([0.5; 3]).replace("Flat", "Fort"), 10);
        assert_eq!(title().as_deref(), Some("Flat"));
        // Another clock, then another length.
        write(&flat_cube([0.5; 3]).replace("Flat", "Fort"), 9);
        assert_eq!(title().as_deref(), Some("Fort"));
        write(&flat_cube([0.5; 3]).replace("Flat", "Flatter"), 9);
        assert_eq!(title().as_deref(), Some("Flatter"));
        // A file written just now is read, under its own clock; the two
        // differ in length, so a stall between these lines cannot pass
        // for a kept header.
        std::fs::write(&path, flat_cube([0.5; 3])).unwrap();
        let now = std::fs::metadata(&path).unwrap().modified().unwrap();
        assert_eq!(title().as_deref(), Some("Flat"));
        std::fs::write(&path, flat_cube([0.5; 3]).replace("Flat", "Fortress")).unwrap();
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(now).unwrap();
        drop(file);
        assert_eq!(title().as_deref(), Some("Fortress"));
        // A clock not yet passed is not settled either: the same length
        // and clock as kept, and read again.
        let ahead = SystemTime::now() + Duration::from_secs(3600);
        for word in ["Dune", "Dust"] {
            std::fs::write(&path, flat_cube([0.5; 3]).replace("Flat", word)).unwrap();
            let file = std::fs::File::options().write(true).open(&path).unwrap();
            file.set_modified(ahead).unwrap();
            drop(file);
            assert_eq!(title().as_deref(), Some(word));
        }
        std::fs::remove_file(&path).unwrap();
        assert!(list_in(&dir).is_empty());
        assert!(!HEADERS.lock().unwrap().contains_key(&path));
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// The walk's bounds hold for looks: no deeper, and no more kept.
    #[test]
    fn the_listing_keeps_to_the_bounds() {
        let dir = scratch("bounds");
        for file in ["A.cube", "B.cube", "One/C.cube", "One/Two/D.cube"] {
            let path = dir.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, flat_cube([0.5; 3])).unwrap();
        }
        let names = |bounds| -> Vec<String> {
            let found = files_within(&dir, bounds);
            found.into_iter().map(|(name, _)| name).collect()
        };
        assert_eq!(names(BOUNDS), ["A", "B", "One/C", "One/Two/D"]);
        assert_eq!(names(Bounds { depth: 1, ..BOUNDS }), ["A", "B", "One/C"]);
        assert_eq!(names(Bounds { kept: 1, ..BOUNDS }), ["A"]);
        assert!(
            names(Bounds {
                examined: 2,
                ..BOUNDS
            })
            .is_empty()
        );
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A name no edit may hold is not listed, at the top or in a folder.
    #[test]
    fn a_file_no_edit_may_name_is_passed_over() {
        let dir = scratch("unnamable");
        for file in ["a..b.cube", "v1..2/C.cube", "v1.2/D.cube"] {
            let path = dir.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, flat_cube([0.5; 3])).unwrap();
        }
        let names: Vec<String> = list_in(&dir).into_iter().map(|e| e.name).collect();
        assert_eq!(names, ["v1.2/D"]);
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// A pipe named like a table is never opened: reading one would
    /// wait for a writer that never comes.
    #[cfg(unix)]
    #[test]
    fn a_pipe_named_like_a_table_is_passed_over() {
        let _turn = ONE_AT_A_TIME.lock();
        let dir = scratch("pipe");
        std::fs::write(dir.join("Real.cube"), flat_cube([0.5; 3])).unwrap();
        let made = std::process::Command::new("mkfifo")
            .arg(dir.join("Pipe.cube"))
            .status()
            .is_ok_and(|s| s.success());
        if made {
            let names: Vec<String> = list_in(&dir).into_iter().map(|e| e.name).collect();
            assert_eq!(names, ["Real"]);
            // Nor when an edit names it.
            assert!(load(&dir.join("Pipe.cube")).is_none());
            assert!(info(&dir.join("Pipe.cube")).is_none());
        }
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// The cache is one static for the whole process, and these tests
    /// say what is in it, so they take their turn rather than run
    /// alongside each other.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

    fn scratch(what: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("greycard-look-{what}-{}", std::process::id()));
        greycard_core::testing::remove_dir_retry(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_table_file_reads_once_and_is_kept() {
        let _turn = ONE_AT_A_TIME.lock();
        let dir = scratch("ok");
        let path = dir.join("Flat.cube");
        std::fs::write(&path, flat_cube([1.0, 0.0, 0.0])).unwrap();
        let table = load(&path).expect("it reads");
        assert_eq!(table.title.as_deref(), Some("Flat"));
        assert!(Arc::ptr_eq(&table, &load(&path).unwrap()));
        // Rewritten, it is read afresh: the length alone says so.
        std::fs::write(&path, flat_cube([0.125, 0.0, 0.0])).unwrap();
        let again = load(&path).expect("the new one reads");
        assert!(!Arc::ptr_eq(&table, &again));
        forget();
        assert!(!Arc::ptr_eq(&again, &load(&path).unwrap()));
        greycard_core::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn a_file_that_is_not_a_table_resolves_to_nothing() {
        let _turn = ONE_AT_A_TIME.lock();
        let dir = scratch("junk");
        let path = dir.join("not-a-lut.cube");
        std::fs::write(&path, b"this is not a lookup table").unwrap();
        assert!(load(&path).is_none());
        // Twice: the second answer comes from the cache.
        assert!(load(&path).is_none());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    #[test]
    fn a_missing_table_is_remembered_as_missing() {
        let _turn = ONE_AT_A_TIME.lock();
        let dir = scratch("missing");
        let path = dir.join("Not Here Yet.cube");
        assert!(load(&path).is_none());
        assert!(matches!(
            CACHE.lock().unwrap().get(&path),
            Some(Cached::Missing)
        ));
        assert!(load(&path).is_none());
        std::fs::write(&path, flat_cube([0.5, 0.5, 0.5])).unwrap();
        assert!(load(&path).is_some());
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// On disk: a look's own file and its AgX variant beside it, each
    /// taking everything to one color. A picture on each curve takes
    /// its own table; a look with only a per-channel table is no look
    /// under AgX; a film preset applies under both; a stray `.agx`
    /// file that does not declare AgX is not taken as the variant.
    #[test]
    fn a_look_resolves_to_its_table_for_the_pictures_curve() {
        let _turn = ONE_AT_A_TIME.lock();
        use DisplayCurve::*;
        let dir = scratch("curves");
        let table = |file: &str, header: &str, to: [f32; 3]| {
            let text = flat_cube(to).replacen("LUT_3D_SIZE", &format!("{header}LUT_3D_SIZE"), 1);
            std::fs::write(dir.join(file), text).unwrap();
        };
        let fit = format!("# {FITTED}\n");
        table("R6.cube", &fit, [1.0, 0.0, 0.0]);
        table(
            "R6.agx.cube",
            &format!("{fit}# display_curve: agx\n"),
            [0.0, 1.0, 0.0],
        );
        table("R5.cube", &fit, [0.0, 0.0, 1.0]);
        table("R5.agx.cube", "# made by hand\n", [0.5, 0.5, 0.5]);
        table("Film.cube", "", [0.25, 0.25, 0.25]);
        table(
            "Ghost.agx.cube",
            &format!("{fit}# display_curve: channels\n"),
            [0.1; 3],
        );
        let under = |name: &str, curve| {
            let look = LookLut {
                enabled: true,
                lut: LutChoice::Named(name.into()),
                strength: 1.0,
            };
            look_under_in(&dir, &look, curve).map(|l| l.lut.data[0])
        };
        assert_eq!(under("R6", Channels), Some([1.0, 0.0, 0.0]));
        assert_eq!(under("R6", Agx), Some([0.0, 1.0, 0.0]));
        assert_eq!(under("R5", Channels), Some([0.0, 0.0, 1.0]));
        assert_eq!(under("R5", Agx), None);
        assert_eq!(under("Film", Agx), Some([0.25; 3]));
        assert_eq!(under("Film", Channels), Some([0.25; 3]));
        assert_eq!(under("Gone", Agx), None);
        // Whether a look is there at all agrees with the listing: a
        // variant counts only when it declares its curve.
        let named = |name: &str| LookLut {
            enabled: true,
            lut: LutChoice::Named(name.into()),
            strength: 1.0,
        };
        assert!(is_there_in(&dir, &named("R6")));
        assert!(is_there_in(&dir, &named("Film")));
        assert!(!is_there_in(&dir, &named("Ghost")));
        assert!(!is_there_in(&dir, &named("Gone")));
        assert_eq!(under("Ghost", Agx), None);
        assert_eq!(under("Ghost", Channels), None);
        // And the listing reads the same directory the same way.
        let entries = list_in(&dir);
        assert_eq!(table_for(&entries, "R6", Agx).unwrap().variant, Some(Agx));
        assert!(table_for(&entries, "R5", Agx).is_none());
        assert!(entries.iter().any(|e| e.name == "R5.agx"));
        greycard_core::testing::remove_dir_retry(&dir);
    }

    /// The directory the panel lists, and what a header read gives it.
    #[test]
    fn the_directory_lists_what_it_holds() {
        let _turn = ONE_AT_A_TIME.lock();
        let dir = scratch("list");
        std::fs::write(dir.join("Flat.cube"), flat_cube([1.0, 0.0, 0.0])).unwrap();
        std::fs::write(dir.join("notes.txt"), "not a look").unwrap();
        let listed = list_in(&dir);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, "Flat");
        assert_eq!(listed[0].size, 2);
        // A header read keeps nothing: the table is only built for the
        // one that is chosen.
        assert!(!CACHE.lock().unwrap().contains_key(&listed[0].path));
        greycard_core::testing::remove_dir_retry(&dir);
    }
}
