//! The film data's download, when the user asks for it: the pack this
//! build pins (`greycard_film::SPEKTRAFILM`), every file from its
//! upstream repository's raw file at the pinned commit, through the
//! models' downloader (`greycard_ai::whole`): each file size-capped and
//! hashed before it is kept, the pack whole or not there, and a note of
//! each file's license and source kept beside it. Nothing fetches it
//! unasked: not at start, not in a headless export, not the command
//! line.

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, LazyLock};

use greycard_ai::registry::File;
use greycard_ai::store::{Error, Progress};
use greycard_film::{PackEntry, SPEKTRAFILM, Store};

/// What a file of the pack may be used under, for the window to say.
pub use greycard_film::{FileLicense, License};

/// The note's name beside the pack's files: what they are, where each
/// came from, and its license.
pub const NOTE: &str = "LICENSE.txt";

/// The pack the editor offers.
pub const ENTRY: PackEntry = SPEKTRAFILM;

/// The URLs of [`ENTRY`]'s files, in order; none for a pack with
/// nowhere to fetch it from.
static URLS: LazyLock<Option<Vec<String>>> =
    LazyLock::new(|| ENTRY.files.iter().map(|f| ENTRY.url(f)).collect());

/// [`ENTRY`]'s files as the downloader takes them.
static FILES: LazyLock<Option<Vec<File>>> = LazyLock::new(|| {
    let urls: &'static [String] = URLS.as_deref()?;
    Some(
        ENTRY
            .files
            .iter()
            .zip(urls)
            .map(|(f, url)| file(f, url))
            .collect(),
    )
});

/// One file of a pack as the downloader takes it: its path in the pack
/// as its name, from `url`.
pub fn file(f: &greycard_film::PackFile, url: &'static str) -> File {
    File {
        name: f.path,
        url,
        bytes: f.bytes,
        sha256: f.sha256,
    }
}

/// [`ENTRY`]'s size, for an offer.
pub fn bytes() -> u64 {
    ENTRY.bytes()
}

/// The host [`ENTRY`]'s files come from, for an offer.
pub fn host() -> Option<&'static str> {
    URLS.as_ref()?.first()?.split('/').nth(2)
}

/// Fetch [`ENTRY`] into the user's store and read it, so the develop
/// and the panel have it from here on (`film::reload`). A pack there
/// whose pinned files all pass their size and hash is neither fetched
/// again nor removed, whatever else is beside it; one with a file that
/// fails is replaced whole, decided under the fetch's lock
/// (`greycard_ai::whole::fetch`). `stop` ends it, leaving nothing.
pub fn fetch(stop: &Arc<AtomicBool>, progress: impl FnMut(Progress)) -> Result<(), String> {
    let store = Store::user().map_err(|e| e.to_string())?;
    let files = FILES
        .as_deref()
        .ok_or("the film data has nowhere to be fetched from")?;
    fetch_into(&store, &ENTRY, files, stop, progress).map_err(|e| e.to_string())?;
    match crate::film::reload() {
        Some(_) => Ok(()),
        None => Err("the film data came but does not read".into()),
    }
}

/// Fetch `entry`'s `files` (as [`file`] makes them, in its order) into
/// `store`, whole or not at all, with the license note beside them.
/// Not for an entry that is not offerable (a license unstated).
pub fn fetch_into(
    store: &Store,
    entry: &PackEntry,
    files: &[File],
    stop: &Arc<AtomicBool>,
    progress: impl FnMut(Progress),
) -> Result<(), Error> {
    if !entry.offerable() {
        return Err(Error::Io(std::io::Error::other(format!(
            "{} is not offered: a file's license is unstated, or it has no source",
            entry.id
        ))));
    }
    if files.len() != entry.files.len()
        || files
            .iter()
            .zip(entry.files)
            .any(|(a, b)| a.name != b.path || a.bytes != b.bytes || a.sha256 != b.sha256)
    {
        return Err(Error::Io(std::io::Error::other(format!(
            "{}: the files asked for are not the entry's",
            entry.id
        ))));
    }
    let note = entry.license_note();
    greycard_ai::whole::fetch(
        &store.dir(entry),
        files,
        Some((NOTE, &note)),
        stop,
        progress,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use greycard_ai::whole::testing::{Answer, serve};
    use greycard_film::PackFile;
    use greycard_film::store::{CC_BY_SA_4, UNSTATED};

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "greycard-film-fetch-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        greycard_core::testing::remove_dir_retry(&dir);
        dir
    }

    /// The real entry's files are fetched from upstream's raw files at
    /// the pinned commit, in the entry's order, its offer's numbers its
    /// own; the editor fetches only when asked, so nothing here touches
    /// the network.
    #[test]
    fn the_pack_is_fetched_from_upstream_at_its_commit() {
        let files = FILES.as_deref().unwrap();
        assert_eq!(files.len(), ENTRY.files.len());
        for (f, p) in files.iter().zip(ENTRY.files) {
            assert_eq!(
                f.url,
                format!(
                    "https://raw.githubusercontent.com/andreavolpato/spektrafilm/3bb2c2d2801ff68b92019cf1dbcbb133d60832bc/src/spektrafilm/data/{}",
                    p.path
                )
            );
            assert_eq!((f.name, f.bytes, f.sha256), (p.path, p.bytes, p.sha256));
        }
        assert_eq!(host(), Some("raw.githubusercontent.com"));
        assert!((11_000_000..13_000_000).contains(&bytes()));
        assert!(ENTRY.offerable());
    }

    /// Every pack this build knows can stand in one directory with its
    /// note on every OS: no name twice, none another's but for case (as
    /// Windows and macOS see them), none a file where another needs a
    /// folder. A pack that fails here would never land on some OS.
    #[test]
    fn every_packs_names_stand_together_with_the_note() {
        assert!(!greycard_film::PACKS.is_empty());
        for entry in greycard_film::PACKS {
            let files: Vec<File> = entry.files.iter().map(|f| file(f, "")).collect();
            assert_eq!(
                greycard_ai::whole::names_fit(&files, Some(NOTE)),
                Ok(()),
                "{}",
                entry.id
            );
        }
    }

    /// A made-up entry served from the loopback lands whole in the
    /// store, with its note, and is had; one with an unstated license
    /// is refused before anything is asked.
    #[test]
    fn an_entry_lands_whole_with_its_note() {
        let root = scratch("lands");
        let store = Store::at(&root);
        let bodies: Vec<(String, Vec<u8>)> = vec![
            ("license/L.txt".into(), b"License: CC BY-SA 4.0\n".to_vec()),
            ("profiles/a.json".into(), b"{}".repeat(5000)),
        ];
        let served = serve(bodies.clone(), |_, _| Answer::Whole);
        let pinned: Vec<PackFile> = bodies
            .iter()
            .map(|(p, b)| PackFile {
                path: Box::leak(p.clone().into_boxed_str()),
                bytes: b.len() as u64,
                sha256: Box::leak(greycard_film::pack::sha256_hex(b).into_boxed_str()),
                license: CC_BY_SA_4,
            })
            .collect();
        let entry = PackEntry {
            id: "test-pack",
            mirror: Some(Box::leak(served.base.clone().into_boxed_str())),
            files: Box::leak(pinned.into_boxed_slice()),
            ..SPEKTRAFILM
        };
        let files: Vec<File> = entry
            .files
            .iter()
            .map(|f| file(f, Box::leak(entry.url(f).unwrap().into_boxed_str())))
            .collect();
        let go = Arc::new(AtomicBool::new(false));
        fetch_into(&store, &entry, &files, &go, |_| {}).unwrap();
        assert!(store.have(&entry));
        let note = std::fs::read_to_string(store.dir(&entry).join(NOTE)).unwrap();
        assert_eq!(note, entry.license_note());
        assert_eq!(served.asked_for("profiles/a.json"), 1);

        let unstated: &'static [PackFile] = Box::leak(
            entry
                .files
                .iter()
                .map(|f| PackFile {
                    license: UNSTATED,
                    ..*f
                })
                .collect::<Vec<_>>()
                .into_boxed_slice(),
        );
        let held = PackEntry {
            id: "held-pack",
            files: unstated,
            ..entry
        };
        let asked = served.asked.lock().unwrap().len();
        assert!(fetch_into(&store, &held, &files, &go, |_| {}).is_err());
        assert_eq!(served.asked.lock().unwrap().len(), asked);
        assert!(!store.dir(&held).exists());
        // Files that are not the entry's are refused too.
        assert!(fetch_into(&Store::at(root.join("b")), &entry, &files[..1], &go, |_| {}).is_err());
        greycard_core::testing::remove_dir_retry(&root);
    }
}
