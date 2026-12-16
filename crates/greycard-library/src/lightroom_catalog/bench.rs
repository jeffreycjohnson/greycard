//! A catalog the size of an archive, what an import of one costs, and
//! that the import's cheaper reads write what its dearer ones did.
//!
//! The measurement is run by hand, `cargo test --release -p
//! greycard-library lrcat_bench -- --ignored --nocapture`, with
//! `LRCAT_BENCH_RAWS` a folder of raws to link the catalog's files to
//! (hard links, so each frame is a file of its own on the scratch
//! folder's volume), `LRCAT_BENCH_N` the frames (2,000 by default), and
//! `LRCAT_BENCH_DIR` where to build it. Under a preloaded counter of
//! the file calls (`COUNT_OUT` its file) it asserts their bounds a frame.

use super::tests::empty_catalog;
use super::*;
use crate::index::tests::scratch;
use std::sync::Mutex;
use std::time::Instant;

/// The folders whose imports read as the import did before it read a
/// raw's pieces, listed folders, and kept its reads' hashes: a raw's
/// ends or the whole of it, a look at each file and at each sidecar's
/// places, and a hash read of each member after the write.
static OLD_WAY: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// Whether `path` is read the old way.
pub(super) fn the_old_way(path: &Path) -> bool {
    OLD_WAY
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .any(|d| path.starts_with(d))
}

/// Read every file under `dir` the old way from now.
fn read_the_old_way(dir: &Path) {
    OLD_WAY
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(dir.to_path_buf());
}

/// Every file under `dir` but the catalog, by its path under `dir`, its
/// text with what differs between two writes of the same import taken
/// out: the save's time, the session's id, and the ids made at random
/// for a version and a line, each replaced by its place in the order
/// met (in sorted paths, a JSON object's keys sorted), so a collection
/// naming a version names the same one in both trees. A file named at
/// random (a collection's, a stack's) is keyed by its folder and its
/// text instead, read after the rest so the ids it names are known.
fn written_under(dir: &Path) -> BTreeMap<String, String> {
    fn files(dir: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                files(&p, out);
            } else {
                out.push(p);
            }
        }
    }
    let at_random = |p: &Path| {
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        let stem = name.split('.').next().unwrap_or_default().to_string();
        stem.len() == 32 && stem.chars().all(|c| c.is_ascii_hexdigit())
    };
    let mut paths = Vec::new();
    files(dir, &mut paths);
    paths.retain(|p| !p.to_string_lossy().contains(".lrcat"));
    paths.sort_by_key(|p| (at_random(p), p.clone()));
    let mut ids: HashMap<String, usize> = HashMap::new();
    let here = dir.to_string_lossy().into_owned();
    let mut out = BTreeMap::new();
    for p in paths {
        // The folder as JSON holds it too: on Windows its separators
        // are escaped there.
        let text = String::from_utf8_lossy(&std::fs::read(&p).unwrap())
            .replace(&here.replace('\\', "\\\\"), "<dir>")
            .replace(&here, "<dir>");
        let random = at_random(&p);
        let text = match serde_json::from_str::<serde_json::Value>(&text) {
            Ok(mut v) => {
                same_ids(&mut v, &mut ids, !random);
                v.to_string()
            }
            Err(_) => text,
        };
        let under = p.strip_prefix(dir).unwrap();
        let key = if random {
            format!("{} {text}", under.parent().unwrap().display())
        } else {
            under.display().to_string()
        };
        out.insert(key, text);
    }
    out
}

/// `v` with its times and random ids made the same: see
/// [`written_under`]. An id not met before is numbered when `new`, and
/// said to be new otherwise.
fn same_ids(v: &mut serde_json::Value, ids: &mut HashMap<String, usize>, new: bool) {
    use serde_json::Value;
    match v {
        Value::Object(map) => {
            for (key, value) in map.iter_mut() {
                match key.as_str() {
                    "at" | "made" | "revisions" => *value = Value::Null,
                    _ => same_ids(value, ids, new),
                }
            }
        }
        Value::Array(list) => list.iter_mut().for_each(|x| same_ids(x, ids, new)),
        Value::String(s) => {
            let words: Vec<String> = s
                .split(' ')
                .map(|w| {
                    let hex = w.chars().all(|c| c.is_ascii_hexdigit());
                    if w.len() == 10 && w.chars().all(|c| c.is_ascii_digit()) {
                        "T".to_string()
                    } else if hex && (w.len() == 16 || w.len() == 32) {
                        let n = ids.len();
                        match ids.get(w) {
                            Some(i) => format!("id{i}"),
                            None if new => {
                                format!("id{}", ids.entry(w.to_string()).or_insert(n))
                            }
                            None => "a new id".to_string(),
                        }
                    } else {
                        w.to_string()
                    }
                })
                .collect();
            *s = words.join(" ");
        }
        _ => {}
    }
}

/// A folder of small mosaic DNGs, of two bodies and two sizes, each
/// larger than the head a read starts with, so their pieces are read
/// rather than all of them.
fn dngs(dir: &Path) -> PathBuf {
    let raws = dir.join("raws");
    std::fs::create_dir_all(&raws).unwrap();
    for (i, (make, model, size)) in [
        ("Canon", "Canon EOS R5", (420, 300)),
        ("SONY", "ILCE-7M4", (300, 420)),
        ("Canon", "Canon EOS R5", (360, 360)),
    ]
    .into_iter()
    .enumerate()
    {
        crate::fixture::write_mosaic_dng_of(
            &raws.join(format!("s{i}.dng")),
            "RGGB",
            make,
            model,
            size,
        );
    }
    raws
}

/// The archive built twice, alike, and imported once each way; what
/// each wrote, and what each import read and hashed.
struct BothWays {
    dirs: [PathBuf; 2],
    written: [BTreeMap<String, String>; 2],
    reports: [Report; 2],
    hashed: [usize; 2],
}

fn both_ways(what: &str, n: usize, raws: Option<&Path>) -> BothWays {
    // Real raws are linked to, so on their own volume: under
    // `LRCAT_BENCH_DIR`.
    let place = |way: &str| match (raws, std::env::var_os("LRCAT_BENCH_DIR")) {
        (Some(_), Some(base)) => {
            let dir = PathBuf::from(base).join(format!("{what}-{way}"));
            if dir.exists() {
                greycard_core::testing::remove_dir_retry(&dir);
            }
            std::fs::create_dir_all(&dir).unwrap();
            dir
        }
        _ => scratch(&format!("lrcat-{what}-{way}")),
    };
    let dirs = [place("old"), place("new")];
    read_the_old_way(&dirs[0]);
    let reports = dirs.clone().map(|dir| {
        let raws = raws.map_or_else(|| dngs(&dir), Path::to_path_buf);
        let (catalog, here) = (dir.join("Archive.lrcat"), dir.join("photos"));
        archive(&catalog, &here, &raws, n);
        // A frame with a sidecar of its own beside it, and a folder whose
        // sidecars live under its `.greycard`, one of them there.
        let shoot = std::fs::read_dir(here.join("2015"))
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .min()
            .unwrap();
        let mut frames: Vec<PathBuf> = std::fs::read_dir(&shoot)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .collect();
        frames.sort();
        let mut own = Sidecar::starting_at(&Edit::default());
        own.meta.rating = 5;
        own.save_unchecked(&frames[0], Placement::Beside).unwrap();
        std::fs::create_dir_all(shoot.join(greycard_edit::SIDECAR_FOLDER)).unwrap();
        let mut under = Sidecar::starting_at(&Edit::default());
        under.meta.rating = 2;
        under.save_unchecked(&frames[1], Placement::Folder).unwrap();
        crate::hash::tests::watch_hashes_under(&dir);
        let options = Options {
            roots: vec![("D:/Archive".into(), here.clone())],
            library: dir.join("library").join("library.sqlite"),
            write: true,
            ..Options::default()
        };
        import(&catalog, &options).unwrap()
    });
    let written = dirs.clone().map(|d| written_under(&d));
    let hashed = dirs.clone().map(|d| crate::hash::tests::hashes_under(&d));
    BothWays {
        dirs,
        written,
        reports,
        hashed,
    }
}

/// The pieces of a raw, a folder's listing, and the hash from the read
/// write what the ends or the whole raw, a look at each file, and a
/// hash read after did: every sidecar, collection, stack, and the roots
/// file the same but for the save's time and the ids made at random;
/// from fewer bytes, and with no file opened again for its hash.
#[test]
fn an_import_writes_what_it_wrote_before_from_fewer_reads() {
    let both = both_ways("same", 240, None);
    let [old, new] = &both.written;
    assert_eq!(
        old.keys().collect::<Vec<_>>(),
        new.keys().collect::<Vec<_>>()
    );
    let sidecars = old.keys().filter(|p| p.ends_with(".gcd"));
    assert!(sidecars.count() > 150, "{}", both.reports[1]);
    for (path, text) in old {
        assert_eq!(Some(text), new.get(path), "{path}");
    }
    let (o, w) = (
        both.reports[0].written.as_ref().unwrap(),
        both.reports[1].written.as_ref().unwrap(),
    );
    assert_eq!(
        (w.sidecars, w.left_alone, w.collections, w.stacks, w.crops),
        (o.sidecars, o.left_alone, o.collections, o.stacks, o.crops)
    );
    assert!(w.left_alone >= 2 && w.stacks > 0 && w.crops > 0, "{w:?}");
    // The pieces: under half of each raw read where the old read took
    // it whole.
    assert!(w.read * 2 < o.read, "{} against {}", w.read, o.read);
    // Every frame written had its hash from its read; only those left
    // alone are hashed after.
    assert!(both.hashed[0] > 50, "{}", both.hashed[0]);
    assert!(both.hashed[1] <= w.left_alone, "{}", both.hashed[1]);
    for dir in &both.dirs {
        greycard_core::testing::remove_dir_retry(dir);
    }
}

/// The hash a frame's read gives is the library's own of the file, for
/// a raw shorter than the head the hash reads, one just at it, one just
/// past it, and one well past it.
#[test]
fn a_reads_hash_is_the_librarys_hash_of_the_file() {
    let dir = scratch("lrcat-read-hash");
    let mut sizes = Vec::new();
    for (i, (shape, to)) in [
        ((16, 16), None),
        ((16, 16), Some(crate::hash::HEAD - 1)),
        ((16, 16), Some(crate::hash::HEAD)),
        ((16, 16), Some(crate::hash::HEAD + 1)),
        ((420, 300), None),
    ]
    .into_iter()
    .enumerate()
    {
        let raw = dir.join(format!("r{i}.dng"));
        crate::fixture::write_mosaic_dng_of(&raw, "RGGB", "Canon", "Canon EOS R5", shape);
        if let Some(to) = to {
            // Past the TIFF's end: bytes no reader looks at.
            let mut bytes = std::fs::read(&raw).unwrap();
            assert!(bytes.len() < to, "{}", bytes.len());
            bytes.resize(to, 0x5a);
            std::fs::write(&raw, bytes).unwrap();
        }
        let read = FrameRead::of(&raw);
        assert!(read.stance.and_then(|s| s.size).is_some(), "r{i}");
        assert_eq!(read.hash, Some(crate::hash_file(&raw).unwrap()), "r{i}");
        sizes.push(std::fs::metadata(&raw).unwrap().len());
    }
    assert!(sizes[0] < crate::hash::HEAD as u64 && sizes[4] > crate::hash::HEAD as u64);
    greycard_core::testing::remove_dir_retry(&dir);
}

/// [`a_reads_hash_is_the_librarys_hash_of_the_file`] on real raws:
/// `LRCAT_BENCH_RAWS` a folder of them.
#[test]
#[ignore = "wants a folder of raws"]
fn a_reads_hash_is_the_librarys_hash_of_real_raws() {
    let raws = PathBuf::from(std::env::var("LRCAT_BENCH_RAWS").expect("LRCAT_BENCH_RAWS"));
    let mut hashed = 0;
    for (raw, _) in sources(&raws) {
        let read = FrameRead::of(&raw);
        eprintln!(
            "{}: {} bytes read, hash {}",
            raw.display(),
            read.bytes,
            if read.hash.is_some() {
                "from the read"
            } else {
                "none"
            }
        );
        if let Some(hash) = read.hash {
            assert_eq!(hash, crate::hash_file(&raw).unwrap(), "{}", raw.display());
            hashed += 1;
        }
    }
    assert!(hashed > 0);
}

/// [`an_import_writes_what_it_wrote_before_from_fewer_reads`] on real
/// raws: `LRCAT_BENCH_RAWS` a folder of them.
#[test]
#[ignore = "wants a folder of raws"]
fn an_import_of_real_raws_writes_what_it_wrote_before() {
    let raws = PathBuf::from(std::env::var("LRCAT_BENCH_RAWS").expect("LRCAT_BENCH_RAWS"));
    let both = both_ways("real", 300, Some(&raws));
    let [old, new] = &both.written;
    assert_eq!(old.len(), new.len());
    for (path, text) in old {
        assert_eq!(Some(text), new.get(path), "{path}");
    }
    let (o, w) = (
        both.reports[0].written.as_ref().unwrap(),
        both.reports[1].written.as_ref().unwrap(),
    );
    eprintln!(
        "{} frames written: {:.1} MB of raws read before, {:.1} MB now",
        w.sidecars,
        o.read as f64 / 1e6,
        w.read as f64 / 1e6
    );
    // Under a MB a frame, where every raw but a CR3 was read whole.
    assert!(w.read < w.sidecars as u64 * 1_000_000, "{}", w.read);
    for dir in &both.dirs {
        greycard_core::testing::remove_dir_retry(dir);
    }
}

/// A small deterministic generator, so two runs build one catalog.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
    fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }
}

/// A folder of raws: each one's name and the catalog's shape for it.
fn sources(dir: &Path) -> Vec<(PathBuf, Option<(u32, u32)>)> {
    let mut out: Vec<(PathBuf, Option<(u32, u32)>)> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| greycard_core::decode::is_raw_path(p))
        .map(|p| {
            let size = greycard_core::decode::stance_path_unmapped(&p)
                .ok()
                .and_then(|s| s.size);
            (p, size)
        })
        .collect();
    out.sort();
    out
}

/// Develop settings as Lightroom writes them, varied by `r`.
fn develop(r: &mut Rng) -> String {
    let mut s = format!(
        "s = {{ AutoLateralCA = 1,\nCameraProfile = \"Adobe Standard\",\n\
         Exposure2012 = {:.2},\nContrast2012 = {},\nHighlights2012 = {},\n\
         Shadows2012 = {},\nWhites2012 = {},\nBlacks2012 = {},\nClarity2012 = {},\n\
         Vibrance = {},\nSaturation = {},\nSharpness = {},\nLuminanceSmoothing = {},\n\
         ProcessVersion = \"15.4\",\nToneCurvePV2012 = {{ 0,\n0,\n128,\n140,\n255,\n255 }},\n\
         Version = \"18.3\",\nWhiteBalance = \"As Shot\",\n",
        (r.below(400) as f32 - 200.0) / 100.0,
        r.below(60) as i64 - 30,
        -(r.below(80) as i64),
        r.below(80),
        r.below(40) as i64 - 20,
        -(r.below(30) as i64),
        r.below(30),
        r.below(30),
        r.below(20) as i64 - 10,
        r.below(60),
        r.below(30),
    );
    if r.chance(33) {
        let l = r.below(20) as f32 / 100.0;
        let t = r.below(20) as f32 / 100.0;
        s += &format!(
            "CropLeft = {l},\nCropTop = {t},\nCropRight = {},\nCropBottom = {},\n\
             CropAngle = {},\nCropConstrainAspectRatio = true,\n",
            1.0 - r.below(20) as f32 / 100.0,
            1.0 - r.below(20) as f32 / 100.0,
            (r.below(60) as f32 - 30.0) / 10.0,
        );
    }
    if r.chance(15) {
        s += "MaskGroupBasedCorrections = { { CorrectionActive = true,\n\
              CorrectionName = \"Sky\",\nLocalExposure2012 = -0.5,\n\
              What = \"Correction\" } },\n";
    }
    s += "}\n";
    s
}

/// The catalog of `n` frames under `here`, its files linked to
/// `raws`, at `catalog`. Its root on the machine it came from is
/// `D:/Archive/`.
pub(crate) fn archive(catalog: &Path, here: &Path, raws: &Path, n: usize) {
    let sources = sources(raws);
    assert!(!sources.is_empty(), "no raws in {}", raws.display());
    let mut r = Rng(0x9e37_79b9_7f4a_7c15);
    let db = empty_catalog(catalog, "1504001");
    db.execute_batch(
        "ALTER TABLE Adobe_images ADD COLUMN fileWidth;
         ALTER TABLE Adobe_images ADD COLUMN fileHeight;
         ALTER TABLE Adobe_images ADD COLUMN orientation;
         ALTER TABLE Adobe_images ADD COLUMN captureTime;
         ALTER TABLE AgLibraryFile ADD COLUMN importHash;
         ALTER TABLE AgLibraryFolderStack ADD COLUMN collapsed;
         CREATE TABLE AgLibraryFolderStackImage (id_local INTEGER PRIMARY KEY,
             collapsed, image, position, stack);
         INSERT INTO AgLibraryRootFolder VALUES (1, 'r', 'D:/Archive/', 'Archive', NULL);",
    )
    .unwrap();
    let keywords = 400;
    for k in 0..keywords {
        // A tree: ten tops, the rest under them.
        let parent = if k < 10 { None } else { Some(1000 + k % 10) };
        db.execute(
            "INSERT INTO AgLibraryKeyword VALUES (?1, 'k', ?2, ?3)",
            rusqlite::params![1000 + k, format!("word {k}"), parent],
        )
        .unwrap();
    }
    let mut image_id = 100_000i64;
    let mut file_id = 10_000i64;
    let mut folder_id = 10i64;
    let mut frames: Vec<i64> = Vec::new();
    let mut in_folder: Vec<i64> = Vec::new();
    let mut stack_id = 1i64;
    let mut done = 0;
    let mut shoot = 0;
    while done < n {
        let year = 2015 + (shoot * 10 / (n / 40 + 1)).min(9);
        let size = (20 + r.below(80) as usize).min(n - done);
        let relative = format!(
            "{year}/{year}-{:02}-{:02} shoot {shoot}/",
            shoot % 12 + 1,
            shoot % 28 + 1
        );
        folder_id += 1;
        db.execute(
            "INSERT INTO AgLibraryFolder VALUES (?1, 'f', NULL, ?2, 1)",
            rusqlite::params![folder_id, relative],
        )
        .unwrap();
        let dir = here.join(&relative);
        std::fs::create_dir_all(&dir).unwrap();
        in_folder.clear();
        for _ in 0..size {
            done += 1;
            let (src, shape) = &sources[r.below(sources.len() as u64) as usize];
            let ext = src.extension().unwrap().to_string_lossy().into_owned();
            let base = format!("IMG_{done:05}");
            file_id += 1;
            image_id += 1;
            // A few files gone from the disk.
            if !r.chance(2) {
                std::fs::hard_link(src, dir.join(format!("{base}.{ext}"))).unwrap();
            }
            let bytes = std::fs::metadata(src).unwrap().len();
            db.execute(
                "INSERT INTO AgLibraryFile VALUES (?1, 'g', ?2, ?3, ?4, ?5)",
                rusqlite::params![
                    file_id,
                    base,
                    ext,
                    folder_id,
                    format!("2020-01-01T00:00:00:{base}.{ext}:{bytes}")
                ],
            )
            .unwrap();
            let (w, h) = shape.unwrap_or((6000, 4000));
            let master = image_id;
            let copies = if r.chance(5) { 1 + r.below(2) } else { 0 };
            for c in 0..=copies {
                if c > 0 {
                    image_id += 1;
                }
                let id = image_id;
                let label = ["", "Red", "Green", "Blue", "Yellow"][r.below(5) as usize];
                db.execute(
                    "INSERT INTO Adobe_images (id_local, id_global, rootFile, masterImage, \
                     copyName, rating, pick, colorLabels, fileWidth, fileHeight, orientation, \
                     captureTime) VALUES (?1, 'i', ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'AB', ?10)",
                    rusqlite::params![
                        id,
                        file_id,
                        (c > 0).then_some(master),
                        (c > 0).then(|| format!("Copy {c}")),
                        r.below(6) as f64,
                        r.below(3) as f64 - 1.0,
                        label,
                        f64::from(w),
                        f64::from(h),
                        format!("2020-01-01T00:00:{:02}", r.below(60)),
                    ],
                )
                .unwrap();
                if r.chance(85) {
                    db.execute(
                        "INSERT INTO Adobe_imageDevelopSettings (image, text, processVersion, \
                         hasDevelopAdjustmentsEx) VALUES (?1, ?2, '15.4', 1.0)",
                        rusqlite::params![id, develop(&mut r)],
                    )
                    .unwrap();
                }
                if c == 0 && r.chance(80) {
                    for _ in 0..1 + r.below(5) {
                        db.execute(
                            "INSERT INTO AgLibraryKeywordImage (image, tag) VALUES (?1, ?2)",
                            rusqlite::params![id, 1000 + r.below(keywords as u64) as i64],
                        )
                        .unwrap();
                    }
                }
                if c == 0 && r.chance(10) {
                    db.execute(
                        "INSERT INTO AgLibraryIPTC (image, caption) VALUES (?1, ?2)",
                        rusqlite::params![id, format!("caption {id}")],
                    )
                    .unwrap();
                }
                frames.push(id);
            }
            in_folder.push(master);
        }
        // Stacks of two or three within the shoot.
        let mut i = 0;
        while i + 3 <= in_folder.len() {
            if r.chance(4) {
                let members = 2 + r.below(2) as usize;
                db.execute(
                    "INSERT INTO AgLibraryFolderStack VALUES (?1, 's', 1)",
                    [stack_id],
                )
                .unwrap();
                for (p, image) in in_folder[i..i + members].iter().enumerate() {
                    db.execute(
                        "INSERT INTO AgLibraryFolderStackImage (collapsed, image, position, \
                         stack) VALUES (1, ?1, ?2, ?3)",
                        rusqlite::params![image, format!("{}.0", p + 1), stack_id],
                    )
                    .unwrap();
                }
                stack_id += 1;
                i += members;
            } else {
                i += 1;
            }
        }
        shoot += 1;
    }
    // A collection for every fifty frames (a few hundred at 20,000),
    // under a set for every ten, and a few smart ones.
    let collections = (n / 50).max(4);
    let mut cid = 1i64;
    for s in 0..collections / 10 + 1 {
        db.execute(
            "INSERT INTO AgLibraryCollection VALUES (?1, 'com.adobe.ag.library.group', ?2, \
             NULL, 0.0)",
            rusqlite::params![cid, format!("Set {s}")],
        )
        .unwrap();
        cid += 1;
    }
    let sets = cid - 1;
    let mut position = 0i64;
    for c in 0..collections {
        let id = cid;
        cid += 1;
        db.execute(
            "INSERT INTO AgLibraryCollection VALUES (?1, 'com.adobe.ag.library.collection', \
             ?2, ?3, 0.0)",
            rusqlite::params![id, format!("Collection {c}"), 1 + (c as i64) % sets],
        )
        .unwrap();
        for _ in 0..10 + r.below(40) {
            position += 1;
            db.execute(
                "INSERT INTO AgLibraryCollectionImage (collection, image, \
                 positionInCollection) VALUES (?1, ?2, ?3)",
                rusqlite::params![
                    id,
                    frames[r.below(frames.len() as u64) as usize],
                    format!("{position}")
                ],
            )
            .unwrap();
        }
    }
    for k in 0..10 {
        let id = cid;
        cid += 1;
        db.execute(
            "INSERT INTO AgLibraryCollection VALUES (?1, \
             'com.adobe.ag.library.smart_collection', ?2, NULL, 0.0)",
            rusqlite::params![id, format!("Smart {k}")],
        )
        .unwrap();
        db.execute(
            "INSERT INTO AgLibraryCollectionContent (collection, content, owningModule) \
             VALUES (?1, ?2, 'ag.library.smart_collection')",
            rusqlite::params![
                id,
                format!(
                    "s = {{\n{{ criteria = \"rating\", operation = \">=\", value = {}, }},\n\
                     combine = \"intersect\",\n}}\n",
                    k % 5 + 1
                )
            ],
        )
        .unwrap();
    }
}

/// The shim's counts so far, when the bench runs under it
/// (`LD_PRELOAD` of a counter that answers a look at this path).
fn snapshot(label: &str) {
    let _ = Path::new(&format!("/count-snapshot/{label}")).exists();
}

/// Under the counter (`COUNT_OUT` its file), the file calls between the
/// snapshots `from` and `to`, each a frame of `frames` written, held to
/// their bounds: what a share pays a round trip each for.
fn bounded(from: &str, to: &str, frames: usize) {
    let Ok(out) = std::env::var("COUNT_OUT") else {
        eprintln!("no COUNT_OUT: the file calls not counted");
        return;
    };
    let text = std::fs::read_to_string(out).unwrap();
    let counts = |label: &str| -> HashMap<String, f64> {
        let line = text
            .lines()
            .rev()
            .find(|l| l.split(' ').next() == Some(label))
            .unwrap_or_else(|| panic!("no snapshot {label}"));
        line.split(' ')
            .skip(1)
            .filter_map(|kv| kv.split_once('='))
            .map(|(k, v)| (k.to_string(), v.parse().unwrap()))
            .collect()
    };
    let (a, b) = (counts(from), counts(to));
    let per = |k: &str| (b[k] - a[k]) / frames as f64;
    eprintln!(
        "a frame, {from} to {to}: {:.2} opens, {:.2} stats, {:.2} syncs, {:.2} renames, \
         {:.2} reads, {:.2} writes, {:.3} folders listed",
        per("open"),
        per("stat"),
        per("fsync"),
        per("rename"),
        per("read"),
        per("write"),
        per("opendir")
    );
    // Before: 3.0 opens and 14 stats a frame; a sidecar's sync and its
    // rename, one each, are the save's own.
    assert!(per("open") <= 2.2, "{} opens", per("open"));
    assert!(per("stat") <= 8.5, "{} stats", per("stat"));
    assert!(per("fsync") <= 1.1, "{} syncs", per("fsync"));
    assert!(per("rename") <= 1.1, "{} renames", per("rename"));
}

/// Bytes this process has read so far, the page cache's among them.
fn read_so_far() -> u64 {
    std::fs::read_to_string("/proc/self/io")
        .ok()
        .and_then(|s| {
            s.lines().find_map(|l| {
                l.strip_prefix("rchar: ")
                    .and_then(|v| v.trim().parse().ok())
            })
        })
        .unwrap_or(0)
}

#[test]
#[ignore = "a measurement, run by hand"]
fn lrcat_bench() {
    let n: usize = std::env::var("LRCAT_BENCH_N")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(2000);
    let raws = PathBuf::from(std::env::var("LRCAT_BENCH_RAWS").expect("LRCAT_BENCH_RAWS"));
    let dir = PathBuf::from(std::env::var("LRCAT_BENCH_DIR").expect("LRCAT_BENCH_DIR"));
    let work = dir.join(format!("n{n}"));
    if work.exists() {
        greycard_core::testing::remove_dir_retry(&work);
    }
    std::fs::create_dir_all(&work).unwrap();
    let catalog = work.join("Archive.lrcat");
    let here = work.join("photos");
    // What a frame's read of its raw costs, by file.
    for (src, _) in sources(&raws) {
        let at = Instant::now();
        let read = FrameRead::of(&src);
        let took = at.elapsed().as_secs_f64() * 1000.0;
        let len = std::fs::metadata(&src).unwrap().len();
        eprintln!(
            "read {:>14}: {took:7.1} ms, {:6.1} of {:6.1} MB",
            src.file_name().unwrap().to_string_lossy(),
            read.bytes as f64 / 1e6,
            len as f64 / 1e6
        );
    }
    let built = Instant::now();
    archive(&catalog, &here, &raws, n);
    eprintln!("built {n} frames in {:.1} s", built.elapsed().as_secs_f64());
    let options = Options {
        roots: vec![("D:/Archive".into(), here.clone())],
        library: work.join("library").join("library.sqlite"),
        write: true,
        ..Options::default()
    };
    for run in ["first", "again"] {
        snapshot(&format!("{run}-start"));
        let start = Instant::now();
        let mut phases: Vec<(&'static str, Instant, u64)> = vec![("read", start, read_so_far())];
        let report = import_with(&catalog, &options, &mut |p| {
            let name = match p {
                Progress::Mapping { .. } => "map",
                Progress::Looking { .. } => "look",
                Progress::Writing { .. } => "write",
                Progress::Finishing => "finish",
            };
            if phases.last().map(|(n, _, _)| *n) != Some(name) {
                snapshot(&format!("{run}-{name}"));
                phases.push((name, Instant::now(), read_so_far()));
            }
        })
        .unwrap();
        let end = Instant::now();
        let end_read = read_so_far();
        snapshot(&format!("{run}-end"));
        let w = report.written.as_ref().unwrap();
        let total = (end - start).as_secs_f64();
        eprintln!(
            "{run}: {n} frames, {} found, {} written, {} left alone, {} failed, \
             {} collections: {total:.2} s, {:.2} ms a frame",
            report.found,
            w.sidecars,
            w.left_alone,
            w.failed.len(),
            w.collections + w.joined,
            total * 1000.0 / n as f64
        );
        if run == "first" {
            bounded(&format!("{run}-look"), &format!("{run}-end"), w.sidecars);
        }
        for (i, (name, at, bytes)) in phases.iter().enumerate() {
            let (until, until_read) = phases
                .get(i + 1)
                .map_or((end, end_read), |(_, t, b)| (*t, *b));
            eprintln!(
                "  {name:>7}: {:8.3} s, {:9.1} MB read",
                (until - *at).as_secs_f64(),
                (until_read - bytes) as f64 / 1e6
            );
        }
    }
}
