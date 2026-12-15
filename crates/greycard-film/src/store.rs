//! Where a pack lives and what it must hold: the registry entry that
//! pins every file by size and SHA-256, where each file is fetched
//! from, and the store directory the files are kept in. Nothing here
//! downloads: the engine fetches a pack when the user asks, through
//! the models' downloader.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::Error;
use crate::pack::{self, Pack};

/// One file of a pack, at its path in upstream's data directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PackFile {
    pub path: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
    pub license: FileLicense,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct License {
    pub name: &'static str,
    pub url: &'static str,
}

/// What a file of a pack may be used under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileLicense {
    /// A license its author states for it.
    Known(License),
    /// No statement of the file's own: it sits in the source
    /// repository with no terms of its own, so it is under the
    /// repository's license. Kept apart from [`FileLicense::Known`] so
    /// whatever shows a license can say whose statement it is.
    Repository(License),
    /// Upstream states none for the file, and we have asked its author.
    /// Not a guess at one: a pack with such a file is not offered
    /// ([`PackEntry::offerable`]).
    Unstated,
}

impl FileLicense {
    /// The license, stated for the file or the repository's; none
    /// while unstated.
    pub fn license(&self) -> Option<License> {
        match *self {
            FileLicense::Known(l) | FileLicense::Repository(l) => Some(l),
            FileLicense::Unstated => None,
        }
    }
}

/// The profiles' license, as upstream's SPEKTRAFILM_LICENSE.txt states
/// it, which the license file itself is under too.
pub const CC_BY_SA_4: FileLicense = FileLicense::Known(License {
    name: "CC BY-SA 4.0",
    url: "https://creativecommons.org/licenses/by-sa/4.0/",
});

/// spektrafilm's repository's license, for the files in it that state
/// none of their own: the spectral upsampling table, the lamp's heat
/// filter curve, and the neutral print filters (the owner's reading,
/// 2026-12-13: they sit in that repository with no separate terms).
pub const SPEKTRAFILM_REPOSITORY: FileLicense = FileLicense::Repository(License {
    name: "GPL-3.0-or-later",
    url: "https://github.com/andreavolpato/spektrafilm/blob/3bb2c2d2801ff68b92019cf1dbcbb133d60832bc/LICENSE",
});

/// A file upstream states no license for, asked of the author.
pub const UNSTATED: FileLicense = FileLicense::Unstated;

/// Where a pack's files are published: a repository at one commit, the
/// files at their paths under `dir` in it, fetched raw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Upstream {
    /// The base of the repository's raw files, before the commit.
    pub raw: &'static str,
    /// A whole commit hash, never a branch, so what a release fetches
    /// cannot move under it.
    pub commit: &'static str,
    /// The data directory in the repository.
    pub dir: &'static str,
}

/// A pack this build knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PackEntry {
    /// Stable, also the store directory: changes when the files do.
    pub id: &'static str,
    /// The data's name and author, for a listing.
    pub name: &'static str,
    /// Who made the data and where it was published.
    pub source: &'static str,
    /// Where the files are published, by their paths below its data
    /// directory; none for a pack that is not fetched.
    pub upstream: Option<Upstream>,
    /// A mirror of ours to fetch from instead, by the files' paths
    /// below it; none, and the files come from upstream.
    pub mirror: Option<&'static str>,
    pub files: &'static [PackFile],
}

impl PackEntry {
    pub fn bytes(&self) -> u64 {
        self.files.iter().map(|f| f.bytes).sum()
    }

    /// The files whose license is [`FileLicense::Unstated`].
    pub fn unstated(&self) -> impl Iterator<Item = &PackFile> {
        self.files
            .iter()
            .filter(|f| f.license == FileLicense::Unstated)
    }

    /// Whether every file's license is known, so a fetch may offer the
    /// pack. Not while any file is unstated, nor with nowhere to fetch
    /// it from.
    pub fn offerable(&self) -> bool {
        self.unstated().next().is_none() && (self.upstream.is_some() || self.mirror.is_some())
    }

    /// Where `file` is fetched from: the mirror's, or upstream's raw
    /// file at the pinned commit.
    pub fn url(&self, file: &PackFile) -> Option<String> {
        if let Some(mirror) = self.mirror {
            return Some(format!("{}/{}", mirror.trim_end_matches('/'), file.path));
        }
        self.upstream
            .map(|u| format!("{}/{}/{}/{}", u.raw, u.commit, u.dir, file.path))
    }

    /// The license of the profiles, and the one the other files are
    /// under, for a listing: each with whether it is the repository's
    /// rather than stated for the files. None for either while any of
    /// its files is unstated or they disagree.
    pub fn licenses(&self) -> (Option<FileLicense>, Option<FileLicense>) {
        let one = |profiles: bool| {
            let mut of = self.files.iter().filter(|f| {
                f.path.starts_with("profiles/") == profiles && f.path != pack::layout::LICENSE
            });
            let first = of.next()?.license;
            (first != FileLicense::Unstated && of.all(|f| f.license == first)).then_some(first)
        };
        (one(true), one(false))
    }

    /// The note kept beside the files: what they are, where they came
    /// from, and each one's license, saying which is the repository's.
    pub fn license_note(&self) -> String {
        let mut out = format!("{}\n\nSource: {}\n\nFiles:\n", self.name, self.source);
        for f in self.files {
            let lic = match f.license {
                FileLicense::Known(l) => format!("{} <{}>", l.name, l.url),
                FileLicense::Repository(l) => {
                    format!(
                        "no license of its own; the repository's, {} <{}>",
                        l.name, l.url
                    )
                }
                FileLicense::Unstated => "unstated".into(),
            };
            out.push_str(&format!(
                "  {} ({} bytes, sha256 {})\n    {lic}\n",
                f.path, f.bytes, f.sha256
            ));
            if let Some(url) = self.url(f) {
                out.push_str(&format!("    from {url}\n"));
            }
        }
        out.push_str(
            "\nDownloaded by greycard when asked, unmodified. greycard does not redistribute these files.\n",
        );
        out
    }

    /// The pack id [`Pack::id`] gives for exactly these files.
    pub fn pack_id(&self) -> String {
        let hashes: BTreeMap<String, String> = self
            .model_files()
            .map(|f| (f.path.to_string(), f.sha256.to_string()))
            .collect();
        pack::pack_id(&hashes)
    }

    /// The files [`Pack::open`] reads: all but the license.
    fn model_files(&self) -> impl Iterator<Item = &PackFile> {
        self.files
            .iter()
            .filter(|f| f.path != pack::layout::LICENSE)
    }
}

/// spektrafilm's data, unmodified, as upstream's repository holds it
/// at commit 3bb2c2d (2026-06-07; its pyproject says 0.3.4): 20 color
/// films and 8 print stocks, the neutral print filters, the KG3 curve,
/// the spectral upsampling table, and the license, which the store
/// keeps beside them unchanged. Its profiles equal darktable's 0.3.3
/// pack's; its neutral filters do not quite (up to a few tenths of a
/// CC), so a mirror of the v0.3.3 tag would change this list.
pub const SPEKTRAFILM: PackEntry = PackEntry {
    id: "spektrafilm-3bb2c2d",
    name: "spektrafilm (Andrea Volpato)",
    source: "spektrafilm by Andrea Volpato, https://github.com/andreavolpato/spektrafilm (src/spektrafilm/data at 3bb2c2d)",
    upstream: Some(Upstream {
        raw: "https://raw.githubusercontent.com/andreavolpato/spektrafilm",
        commit: "3bb2c2d2801ff68b92019cf1dbcbb133d60832bc",
        dir: "src/spektrafilm/data",
    }),
    mirror: None,
    files: &[
        PackFile {
            path: "license/SPEKTRAFILM_LICENSE.txt",
            bytes: 23_677,
            sha256: "76d629501783ae52e8d63aee1e054c1e1a9713b9fe7d36fb306e25b1d14b24e9",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "filters/neutral_print_filters.json",
            bytes: 22_195,
            sha256: "8bbf8d8db76aecdc9e94bc0b1e31f3329553eeda56d210ab36294fa5e4bf3b13",
            license: SPEKTRAFILM_REPOSITORY,
        },
        PackFile {
            path: "filters/heat_absorbing/schott/KG3.csv",
            bytes: 5_609,
            sha256: "7654aa57fa8e42ae280e8d679ae9ebf8cef48ed5cbe6c2ab43eba1c6608f3d1f",
            license: SPEKTRAFILM_REPOSITORY,
        },
        PackFile {
            path: "luts/spectral_upsampling/irradiance_xy_tc.npy",
            bytes: 5_972_096,
            sha256: "52f90c724811f5fab80769f8548bf24d08a521eb09e65ab6e016893258d2a783",
            license: SPEKTRAFILM_REPOSITORY,
        },
        PackFile {
            path: "profiles/fujifilm_c200.json",
            bytes: 206_785,
            sha256: "30db07d88090aadc62e03d18c2c51f67a20a1673390c69f99933b7ed5406d2c8",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/fujifilm_crystal_archive_typeii.json",
            bytes: 206_097,
            sha256: "0db98e5b8e2ed5248696e62bc39b7f21459a8812d64049b1275d7be995af873b",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/fujifilm_pro_400h.json",
            bytes: 207_090,
            sha256: "da1be731ab79fb5535c43042494fa7298c942179abb68270b928aa012c629b31",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/fujifilm_provia_100f.json",
            bytes: 209_348,
            sha256: "f061f7aa55e3fefe1c89ee2edb8555a2d44fe8167d02f663c787067d131137b6",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/fujifilm_velvia_100.json",
            bytes: 209_162,
            sha256: "af696fa9662e0483cb9428d2939675044f2016fc3fad760b50a20a0a586fc04b",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/fujifilm_xtra_400.json",
            bytes: 206_953,
            sha256: "5f2a3642c7c8db5e750d7366c34b47d24b89ad78d2abe41da4b5282fd4286e58",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_2383.json",
            bytes: 206_043,
            sha256: "eb7fdfa3b75a909bf5c400802f7401160c8017ed1ac3e8e0d1c8448d56fbe184",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_2393.json",
            bytes: 206_000,
            sha256: "b564aece5e9fe43a5c7878d661a8c260c9f73a647a55899596c78487c79678dc",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_ektachrome_100.json",
            bytes: 208_738,
            sha256: "ef194fd80c60a1ac42bbbf1df458b4d047fc07bc17eebce674bb3bcba2ccf62a",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_ektacolor_edge.json",
            bytes: 205_422,
            sha256: "5db23694d478c35cc0f96d42f94da79e552b2f8eb0853767449a24ac0f0f890e",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_ektar_100.json",
            bytes: 207_128,
            sha256: "60acbd46c75005771569eafb97f534a4495e9d4e1e9c1e419b90cea2676ec7cf",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_endura_premier.json",
            bytes: 205_653,
            sha256: "fd37807d61eb730cda54e85d36640e35a0f8da58666bfc6aa83db888b2e364c2",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_gold_200.json",
            bytes: 206_865,
            sha256: "aa8a0c1c7851fface3752f968cdf6c6d74a26fc9756a4460d3155d2382506b7c",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_kodachrome_64.json",
            bytes: 208_570,
            sha256: "f88ede487219cf75090ed6663af6923c595707b3c48819f2ccf27122130e921d",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_portra_160.json",
            bytes: 207_062,
            sha256: "1bc9b65a6940f3a4381e8d14d0ac43594aff9495051992ce4d7408e761549992",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_portra_400.json",
            bytes: 207_169,
            sha256: "b5cdc73dbec8f462f488bca70bedf23fd13ce79969c0457e8ac2a2565d92bf5d",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_portra_800.json",
            bytes: 206_916,
            sha256: "5b0c6e861c6273a2ecdf552525e80738037918e650a0dc206e095acfd02f8b43",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_portra_800_push1.json",
            bytes: 207_154,
            sha256: "dac9cbcd2442442d9dee90bd2d6a28dcc4b996635dcac0b44ac8ecd32c4b3a4f",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_portra_800_push2.json",
            bytes: 207_128,
            sha256: "5ee01e4a00c157721738314313a43b46fcd5dae62ed3a7e4730f9054b66f6282",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_portra_endura.json",
            bytes: 205_481,
            sha256: "e3bb6069e02d088d8080d38ce28035816038f62786e2aff9176bf4aeeb4820a0",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_supra_endura.json",
            bytes: 205_758,
            sha256: "3a0928013effbb33e81acd01db426937faa3a12021a267c54b4d96e916286bd6",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_ultra_endura.json",
            bytes: 205_794,
            sha256: "319fa2514e9a6809fd09ce587c4f714effc035e7f9ebaeb3b55d9bc1b52c2a72",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_ultramax_400.json",
            bytes: 206_958,
            sha256: "248b78bdcc4fdbe864e30f193f900059ecd98cbdb276c88ad8f6f5b520137901",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_verita_200d.json",
            bytes: 206_939,
            sha256: "5d71a3f544721a71cfa0b0671ce1b5eda6dc1e6a09273810793d4bc821b272fc",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_vision3_200t.json",
            bytes: 207_307,
            sha256: "4a28f049fd6bad67be98efdb058b413c6b3c022e2932b357b346d902c4c393c8",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_vision3_250d.json",
            bytes: 207_058,
            sha256: "9ab85c8627c0533beb925b747e441e93beabe9e98c2429695b0a53866b56fcc7",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_vision3_500t.json",
            bytes: 206_966,
            sha256: "d7beca68bf16db88dbb7373fd13a6a1150a57a911a54bb0309a760a6f9883329",
            license: CC_BY_SA_4,
        },
        PackFile {
            path: "profiles/kodak_vision3_50d.json",
            bytes: 207_089,
            sha256: "fd426abc9de911682080db222020978dee4e8df7ca939bfcd5c9d0f6df249fa1",
            license: CC_BY_SA_4,
        },
    ],
};

/// The packs this build knows, newest first.
pub const PACKS: &[PackEntry] = &[SPEKTRAFILM];

/// The store tests hand in for the user's ([`Store::user`]).
#[cfg(any(test, feature = "testing"))]
static TEST_STORE: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

/// The packs' places on this machine.
#[derive(Debug, Clone)]
pub struct Store {
    root: PathBuf,
}

impl Store {
    /// The user's cache: `$XDG_CACHE_HOME/greycard/film` when that is
    /// set, else `greycard/film` under the platform's cache directory,
    /// as the lens database keeps its own. In a test build (this crate's
    /// tests, or the `testing` feature other crates' tests turn on) never
    /// the user's: the store a test handed in ([`Store::use_for_tests`]),
    /// else none, whatever `XDG_CACHE_HOME` says.
    pub fn user() -> Result<Self, Error> {
        #[cfg(any(test, feature = "testing"))]
        {
            TEST_STORE
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
                .map(Self::at)
                .ok_or(Error::NoCacheDir)
        }
        #[cfg(not(any(test, feature = "testing")))]
        Self::users()
    }

    /// The test build's stand-in for the user's store: `root`, or none.
    #[cfg(any(test, feature = "testing"))]
    pub fn use_for_tests(root: Option<PathBuf>) {
        *TEST_STORE.lock().unwrap_or_else(|e| e.into_inner()) = root;
    }

    /// The user's own store, as a build that is not a test's has it.
    #[cfg_attr(any(test, feature = "testing"), allow(dead_code))]
    fn users() -> Result<Self, Error> {
        let base = std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(dirs::cache_dir)
            .ok_or(Error::NoCacheDir)?;
        Ok(Self::at(base.join("greycard").join("film")))
    }

    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The directory a pack's files keep, laid out as upstream's data
    /// directory is.
    pub fn dir(&self, entry: &PackEntry) -> PathBuf {
        self.root.join(entry.id)
    }

    /// Whether every file of the pack is here at its size. A cheap
    /// look; [`Store::load`] checks the contents.
    pub fn have(&self, entry: &PackEntry) -> bool {
        let dir = self.dir(entry);
        entry.files.iter().all(|f| {
            std::fs::metadata(dir.join(f.path)).is_ok_and(|m| m.is_file() && m.len() == f.bytes)
        })
    }

    /// The pack read, every file checked against the entry before it
    /// is parsed: the license unchanged, the same files, no more and no
    /// fewer, and each of its hash ([`Pack::open_pinned`]).
    pub fn load(&self, entry: &PackEntry) -> Result<Pack, Error> {
        let dir = self.dir(entry);
        if let Some(lic) = entry.files.iter().find(|f| f.path == pack::layout::LICENSE) {
            let bytes = pack::read_capped(&dir.join(lic.path), 1 << 20)?;
            let sha = pack::sha256_hex(&bytes);
            if sha != lic.sha256 {
                return Err(Error::Mismatch {
                    file: lic.path.into(),
                    why: format!("SHA-256 {sha}, {} wanted", lic.sha256),
                });
            }
        }
        let pin: BTreeMap<String, String> = entry
            .model_files()
            .map(|f| (f.path.to_string(), f.sha256.to_string()))
            .collect();
        let pack = Pack::open_pinned(&dir, &pin)?;
        log::info!(
            "film pack {} ({}): {} profiles",
            entry.id,
            pack.id(),
            pack.profiles.len()
        );
        Ok(pack)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BANDS;
    use crate::pack::layout;
    use crate::pack::tests::synthetic_profile;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "greycard-film-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        greycard_core::testing::remove_dir_retry(&dir);
        dir
    }

    fn write(root: &Path, rel: &str, bytes: &[u8]) {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    /// A pack of two profiles, the other files small and made up, at
    /// `root`; and an entry pinning exactly its files.
    fn synthetic_pack(root: &Path) -> PackEntry {
        let film = synthetic_profile("test_film", true).to_string();
        let paper = synthetic_profile("test_paper", false).to_string();
        let mut kg3 = String::new();
        for i in 0..50 {
            kg3.push_str(&format!("{}, {}\n", 250 + 15 * i, 0.9 - 0.01 * i as f64));
        }
        let side = 4;
        let table: Vec<f32> = (0..side * side * BANDS)
            .map(|i| (i % 7) as f32 * 0.125)
            .collect();
        let files: Vec<(String, Vec<u8>)> = vec![
            (layout::LICENSE.into(), b"License: CC BY-SA 4.0\n".to_vec()),
            (
                layout::NEUTRAL_FILTERS.into(),
                br#"{"test_paper": {"TH-KG3": {"test_film": [0.0, 60.0, 50.0]}}}"#.to_vec(),
            ),
            (layout::KG3.into(), kg3.into_bytes()),
            (
                layout::SPECTRA.into(),
                crate::npy::write_f16(&[side, side, BANDS], &table),
            ),
            ("profiles/test_film.json".into(), film.into_bytes()),
            ("profiles/test_paper.json".into(), paper.into_bytes()),
        ];
        let mut pinned = Vec::new();
        for (rel, bytes) in &files {
            write(root, rel, bytes);
            pinned.push(PackFile {
                path: Box::leak(rel.clone().into_boxed_str()),
                bytes: bytes.len() as u64,
                sha256: Box::leak(pack::sha256_hex(bytes).into_boxed_str()),
                license: CC_BY_SA_4,
            });
        }
        PackEntry {
            id: "test-pack",
            name: "made up",
            source: "made up",
            upstream: None,
            mirror: None,
            files: Box::leak(pinned.into_boxed_slice()),
        }
    }

    #[test]
    fn a_pack_reads_whole_and_checks_against_its_entry() {
        let root = scratch("whole");
        let store = Store::at(&root);
        let entry = synthetic_pack(&store.dir(&PackEntry {
            id: "test-pack",
            ..SPEKTRAFILM
        }));
        assert!(store.have(&entry));
        let pack = store.load(&entry).unwrap();
        assert_eq!(
            pack.films().map(|p| p.id.as_str()).collect::<Vec<_>>(),
            ["test_film"]
        );
        assert_eq!(
            pack.prints().map(|p| p.id.as_str()).collect::<Vec<_>>(),
            ["test_paper"]
        );
        assert_eq!(pack.spectra.side, 4);
        assert_eq!(
            pack.spectra.at(1, 2)[3],
            (((4 + 2) * BANDS + 3) % 7) as f32 * 0.125
        );
        assert_eq!(
            pack.neutral_filters
                .get("test_paper", "TH-KG3", "test_film"),
            Some([0.0, 60.0, 50.0])
        );
        let lamp = pack.illuminant(crate::Illuminant::TungstenKg3).unwrap();
        assert!((lamp.iter().sum::<f64>() / BANDS as f64 - 1.0).abs() < 1e-12);
        // The id is the entry's, and moves with any file's contents.
        assert_eq!(pack.id(), entry.pack_id());
        assert_eq!(pack.id().len(), 16);
        greycard_core::testing::remove_dir_retry(&root);
    }

    #[test]
    fn a_changed_extra_or_missing_file_is_refused() {
        let root = scratch("refused");
        let store = Store::at(&root);
        let dir = store.dir(&PackEntry {
            id: "test-pack",
            ..SPEKTRAFILM
        });
        let entry = synthetic_pack(&dir);
        let before = store.load(&entry).unwrap().id();

        // One value changed: the same size, another hash.
        let rel = layout::NEUTRAL_FILTERS;
        let good = std::fs::read(dir.join(rel)).unwrap();
        let changed = String::from_utf8(good.clone())
            .unwrap()
            .replace("60.0", "61.0");
        write(&dir, rel, changed.as_bytes());
        assert!(store.have(&entry), "have() looks at sizes only");
        assert!(matches!(store.load(&entry), Err(Error::Mismatch { .. })));
        assert_ne!(Pack::open(&dir).unwrap().id(), before);
        write(&dir, rel, &good);

        // A license changed.
        let lic = std::fs::read(dir.join(layout::LICENSE)).unwrap();
        write(&dir, layout::LICENSE, b"License: something else\n");
        assert!(matches!(store.load(&entry), Err(Error::Mismatch { .. })));
        write(&dir, layout::LICENSE, &lic);

        // A profile more than the entry pins.
        let extra = synthetic_profile("extra", true).to_string();
        write(&dir, "profiles/extra.json", extra.as_bytes());
        assert!(matches!(store.load(&entry), Err(Error::Mismatch { .. })));
        std::fs::remove_file(dir.join("profiles/extra.json")).unwrap();

        // A profile fewer.
        let paper = dir.join("profiles/test_paper.json");
        let kept = std::fs::read(&paper).unwrap();
        std::fs::remove_file(&paper).unwrap();
        assert!(!store.have(&entry));
        assert!(matches!(store.load(&entry), Err(Error::Mismatch { .. })));
        std::fs::write(&paper, kept).unwrap();

        assert_eq!(store.load(&entry).unwrap().id(), before);
        greycard_core::testing::remove_dir_retry(&root);
    }

    #[test]
    fn a_changed_byte_is_a_mismatch_before_any_parse() {
        let root = scratch("byte");
        let store = Store::at(&root);
        let dir = store.dir(&PackEntry {
            id: "test-pack",
            ..SPEKTRAFILM
        });
        let entry = synthetic_pack(&dir);
        let rel = "profiles/test_film.json";
        let good = std::fs::read(dir.join(rel)).unwrap();
        // The opening brace made a bracket: unparseable, and a parse
        // would say so; the pin must say it first.
        let mut bad = good.clone();
        bad[0] = b'[';
        write(&dir, rel, &bad);
        assert!(matches!(Pack::open(&dir), Err(Error::Json { .. })));
        match store.load(&entry) {
            Err(Error::Mismatch { file, .. }) => assert_eq!(file, rel),
            other => panic!("{other:?}"),
        }
        // A digit changed: still parseable, still refused.
        let text = String::from_utf8(good.clone()).unwrap();
        let at = text.find("0.2").unwrap() + 2;
        let mut bad = good.clone();
        bad[at] = b'3';
        write(&dir, rel, &bad);
        assert!(Pack::open(&dir).is_ok());
        match store.load(&entry) {
            Err(Error::Mismatch { file, .. }) => assert_eq!(file, rel),
            other => panic!("{other:?}"),
        }
        write(&dir, rel, &good);
        store.load(&entry).unwrap();
        greycard_core::testing::remove_dir_retry(&root);
    }

    #[test]
    fn malformed_files_are_errors_not_panics() {
        let root = scratch("malformed");
        synthetic_pack(&root);
        let cases: &[(&str, &[u8])] = &[
            (layout::SPECTRA, b"\x93NUMPY\x01\x00\xff\xff"),
            (layout::SPECTRA, b""),
            (layout::KG3, b"380, 1\n"),
            (layout::NEUTRAL_FILTERS, b"{\"a\": "),
            ("profiles/test_film.json", b"[]"),
            ("profiles/test_film.json", &[0xff; 64]),
        ];
        for (rel, bytes) in cases {
            let good = std::fs::read(root.join(rel)).unwrap();
            write(&root, rel, bytes);
            assert!(Pack::open(&root).is_err(), "{rel} as {bytes:?}");
            write(&root, rel, &good);
        }
        // Every truncation of a profile and of the table.
        for rel in ["profiles/test_paper.json", layout::SPECTRA] {
            let good = std::fs::read(root.join(rel)).unwrap();
            for cut in (0..good.len()).step_by(997) {
                write(&root, rel, &good[..cut]);
                assert!(Pack::open(&root).is_err(), "{rel} cut at {cut}");
            }
            write(&root, rel, &good);
        }
        Pack::open(&root).unwrap();
        greycard_core::testing::remove_dir_retry(&root);
    }

    #[test]
    fn an_oversized_file_is_refused_before_it_is_read() {
        let root = scratch("oversized");
        synthetic_pack(&root);
        let big = vec![b' '; pack::limits::PROFILE_BYTES as usize + 1];
        write(&root, "profiles/test_film.json", &big);
        assert!(matches!(Pack::open(&root), Err(Error::TooLarge { .. })));
        greycard_core::testing::remove_dir_retry(&root);
    }

    #[test]
    fn the_registry_entry_is_whole() {
        let e = SPEKTRAFILM;
        assert!(e.mirror.is_none(), "fetched from upstream, not a mirror");
        let profiles = e
            .files
            .iter()
            .filter(|f| f.path.starts_with("profiles/"))
            .count();
        assert_eq!(profiles, 28);
        for required in [
            layout::LICENSE,
            layout::NEUTRAL_FILTERS,
            layout::KG3,
            layout::SPECTRA,
        ] {
            assert!(e.files.iter().any(|f| f.path == required), "{required}");
        }
        let mut paths: Vec<&str> = e.files.iter().map(|f| f.path).collect();
        paths.sort();
        paths.dedup();
        assert_eq!(paths.len(), e.files.len());
        for f in e.files {
            assert_eq!(f.sha256.len(), 64);
            assert!(
                f.sha256
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            );
            assert!(!f.path.contains("..") && !f.path.starts_with('/'));
        }
        assert!((11_000_000..13_000_000).contains(&e.bytes()));
        // The profiles and the license file are CC BY-SA 4.0, as the
        // license file says; the rest state none of their own and are
        // under the repository's GPL-3.0-or-later.
        for f in e.files {
            let want = if f.path.starts_with("profiles/") || f.path == layout::LICENSE {
                CC_BY_SA_4
            } else {
                SPEKTRAFILM_REPOSITORY
            };
            assert_eq!(f.license, want, "{}", f.path);
        }
        assert!(matches!(
            SPEKTRAFILM_REPOSITORY,
            FileLicense::Repository(l) if l.name == "GPL-3.0-or-later"
        ));
        assert_eq!(e.unstated().count(), 0);
        assert!(e.offerable());
        assert_eq!(
            e.licenses(),
            (Some(CC_BY_SA_4), Some(SPEKTRAFILM_REPOSITORY))
        );
        // Each file from upstream's raw file at the whole commit.
        let up = e.upstream.unwrap();
        assert_eq!(up.commit.len(), 40);
        assert!(up.commit.starts_with("3bb2c2d"));
        assert!(e.id.ends_with(&up.commit[..7]));
        assert_eq!(
            e.url(&e.files[3]).unwrap(),
            "https://raw.githubusercontent.com/andreavolpato/spektrafilm/3bb2c2d2801ff68b92019cf1dbcbb133d60832bc/src/spektrafilm/data/luts/spectral_upsampling/irradiance_xy_tc.npy"
        );
        let note = e.license_note();
        assert!(note.contains("the repository's, GPL-3.0-or-later"));
        assert_eq!(note.matches("the repository's").count(), 3);
        assert_eq!(note.matches("CC BY-SA 4.0").count(), 29);
    }

    /// A file whose license is unstated keeps the pack from being
    /// offered, as does a pack with nowhere to fetch it from.
    #[test]
    fn an_unstated_license_or_no_source_blocks_the_offer() {
        let files: &'static [PackFile] = Box::leak(
            SPEKTRAFILM
                .files
                .iter()
                .map(|f| PackFile {
                    license: if f.path == layout::KG3 {
                        UNSTATED
                    } else {
                        f.license
                    },
                    ..*f
                })
                .collect::<Vec<_>>()
                .into_boxed_slice(),
        );
        let held = PackEntry {
            files,
            ..SPEKTRAFILM
        };
        assert_eq!(
            held.unstated().map(|f| f.path).collect::<Vec<_>>(),
            [layout::KG3]
        );
        assert!(!held.offerable());
        assert_eq!(held.licenses(), (Some(CC_BY_SA_4), None));
        assert!(held.license_note().contains("unstated"));
        let nowhere = PackEntry {
            upstream: None,
            ..SPEKTRAFILM
        };
        assert!(!nowhere.offerable());
        assert_eq!(nowhere.url(&SPEKTRAFILM.files[0]), None);
        // A mirror stands in for upstream when there is one.
        let mirrored = PackEntry {
            mirror: Some("https://example.org/pack/"),
            ..SPEKTRAFILM
        };
        assert_eq!(
            mirrored.url(&SPEKTRAFILM.files[0]).unwrap(),
            "https://example.org/pack/license/SPEKTRAFILM_LICENSE.txt"
        );
    }
}
