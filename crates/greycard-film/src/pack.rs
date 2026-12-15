//! The pack: spektrafilm's data directory as upstream lays it out
//! (`src/spektrafilm/data`), read and checked. The film and paper
//! profiles, the enlarger's neutral filter values, the KG3 heat
//! filter's curve, and the spectral upsampling table.
//!
//! The profile schema is ported from spektrafilm
//! (https://github.com/andreavolpato/spektrafilm),
//! `src/spektrafilm/profiles/io.py` (`ProfileInfo`, `ProfileData`,
//! `DensityCurvesModel`, `profile_from_dict`, `_validate_profile`), and
//! the neutral filter lookup from `runtime/params_builder.py`
//! (`apply_database_neutral_print_filters`), copyright 2026 Andrea Volpato,
//! GPL-3.0-or-later as the project's CITATION.cff states it. The
//! files themselves are not ours and are not in this repository: the
//! profiles are CC BY-SA 4.0, copyright Andrea Volpato.
//!
//! The pack is untrusted input. Every file is read whole under a size
//! cap, every array's shape is checked before it is used, and a
//! malformed file is an error naming it, never a panic. Upstream writes
//! a NaN as JSON `null`; we read it back as NaN where upstream's data
//! has them (the spectral densities, at bands a datasheet does not
//! cover) and refuse it where a NaN would mean a broken file.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::Error;
use crate::npy;
use crate::spectra::{self, BANDS, Illuminant, Spectrum};

/// Where each part of the pack lives, relative to its root.
pub mod layout {
    pub const PROFILES: &str = "profiles";
    pub const NEUTRAL_FILTERS: &str = "filters/neutral_print_filters.json";
    pub const KG3: &str = "filters/heat_absorbing/schott/KG3.csv";
    pub const SPECTRA: &str = "luts/spectral_upsampling/irradiance_xy_tc.npy";
    pub const LICENSE: &str = "license/SPEKTRAFILM_LICENSE.txt";
}

/// The caps on what we read. Upstream's own files are far under each:
/// a profile is about 206 KB, the table 6 MB, the filters 22 KB.
pub mod limits {
    pub const PROFILE_BYTES: u64 = 4 << 20;
    pub const PROFILES: usize = 256;
    pub const NEUTRAL_BYTES: u64 = 4 << 20;
    pub const NEUTRAL_ENTRIES: usize = 100_000;
    pub const CSV_BYTES: u64 = 1 << 20;
    pub const SPECTRA_BYTES: u64 = 64 << 20;
    /// The upsampling table's side, at most.
    pub const SPECTRA_SIDE: usize = 1024;
    /// The longest density curve.
    pub const CURVE_POINTS: usize = 4096;
    pub const ID_CHARS: usize = 128;
}

/// The neutral filters upstream uses when the database has none for a
/// pair: cyan 0, magenta 65, yellow 55, Kodak CC.
pub const NEUTRAL_DEFAULT: [f64; 3] = [0.0, 65.0, 55.0];

/// Negative or positive (a slide film, or a print film from a slide).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Polarity {
    Negative,
    Positive,
}

/// Film or paper.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Support {
    Film,
    Paper,
}

/// Which stage a profile serves: taking the picture, or printing it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Filming,
    Printing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Use {
    Still,
    Cine,
}

/// How strongly the stock's backing stops halation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Antihalation {
    Strong,
    Weak,
    No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channels {
    Color,
    Bw,
}

/// A profile's provenance, as its file states it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Metadata {
    /// The spektrafilm version that wrote it.
    pub version: String,
    pub copyright: String,
    pub created: String,
    pub license: String,
}

/// The parametric density curves, a sum of normal CDFs per channel:
/// `centers`, `amplitudes`, and `sigmas`, each channels by layers.
#[derive(Debug, Clone, PartialEq)]
pub struct CurvesModel {
    pub centers: Vec<Vec<f64>>,
    pub amplitudes: Vec<Vec<f64>>,
    pub sigmas: Vec<Vec<f64>>,
}

/// One film or paper stock.
#[derive(Debug, Clone, PartialEq)]
pub struct Profile {
    /// Upstream's id, `kodak_portra_400`, which is also its file's stem.
    pub id: String,
    /// The stock's name, `Kodak Portra 400`.
    pub name: String,
    pub polarity: Polarity,
    pub support: Support,
    pub stage: Stage,
    pub use_: Use,
    pub antihalation: Antihalation,
    /// The print stock the film is meant for, an id; None for a slide
    /// film and a print stock.
    pub target_print: Option<String>,
    pub channels: Channels,
    /// `status_M` or `status_A`.
    pub densitometer: String,
    pub log_sensitivity_density_over_min: f64,
    /// The light the stock is balanced for.
    pub reference_illuminant: Illuminant,
    /// The light its result is viewed under.
    pub viewing_illuminant: Illuminant,
    pub metadata: Metadata,
    /// Per band, the log10 sensitivity of each layer, red, green, blue.
    pub log_sensitivity: Box<[[f64; 3]; BANDS]>,
    /// Per band, each dye's spectral density, cyan, magenta, yellow.
    /// NaN at bands the data does not cover.
    pub channel_density: Box<[[f64; 3]; BANDS]>,
    /// The base's (and fog's) spectral density. NaN where uncovered.
    pub base_density: Box<Spectrum>,
    /// The spectral density of a mid-scale neutral. NaN where uncovered.
    pub midscale_neutral_density: Box<Spectrum>,
    /// The density curves' log10 exposures, increasing.
    pub log_exposure: Vec<f64>,
    /// Per log exposure, each channel's density.
    pub density_curves: Vec<[f64; 3]>,
    /// Per log exposure, each sublayer's density per channel,
    /// `[sublayer][channel]`; None when the profile has none.
    pub density_curves_layers: Option<Vec<[[f64; 3]; 3]>>,
    pub curves_model: CurvesModel,
    /// The spectral upsampling's band-pass window, four numbers; None
    /// for a print stock.
    pub window: Option<[f64; 4]>,
    /// The surface adaptation's parameters, rows of numbers; empty for a
    /// print stock.
    pub surface: Vec<Vec<f64>>,
}

impl Profile {
    /// A profile from its JSON, named `stem` for the errors and checked
    /// against its own id.
    pub fn from_json(bytes: &[u8], stem: &str) -> Result<Self, Error> {
        let file = format!("{}/{stem}.json", layout::PROFILES);
        let raw: RawProfile = serde_json::from_slice(bytes).map_err(|e| Error::Json {
            file: file.clone(),
            message: e.to_string(),
        })?;
        let invalid = |why: String| Error::Invalid {
            file: file.clone(),
            why,
        };
        convert(raw, stem).map_err(invalid)
    }

    pub fn is_film(&self) -> bool {
        self.support == Support::Film && self.stage == Stage::Filming
    }

    /// A stock prints are made on: a paper, or a cine print film.
    pub fn is_print(&self) -> bool {
        self.stage == Stage::Printing
    }
}

/// The enlarger's neutral filter values, by print stock, then lamp,
/// then film.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NeutralFilters {
    by_print: BTreeMap<String, BTreeMap<String, BTreeMap<String, [f64; 3]>>>,
}

impl NeutralFilters {
    pub fn from_json(bytes: &[u8]) -> Result<Self, Error> {
        let file = layout::NEUTRAL_FILTERS.to_string();
        type Raw = BTreeMap<String, BTreeMap<String, BTreeMap<String, Vec<f64>>>>;
        let raw: Raw = serde_json::from_slice(bytes).map_err(|e| Error::Json {
            file: file.clone(),
            message: e.to_string(),
        })?;
        let mut count = 0usize;
        let mut by_print = BTreeMap::new();
        for (print, lamps) in raw {
            let mut by_lamp = BTreeMap::new();
            for (lamp, films) in lamps {
                let mut by_film = BTreeMap::new();
                for (film, cmy) in films {
                    count += 1;
                    let ok = cmy.len() == 3 && cmy.iter().all(|v| v.is_finite());
                    if !ok || count > limits::NEUTRAL_ENTRIES {
                        return Err(Error::Invalid {
                            file,
                            why: format!("{print}, {lamp}, {film}: three finite numbers wanted"),
                        });
                    }
                    by_film.insert(film, [cmy[0], cmy[1], cmy[2]]);
                }
                by_lamp.insert(lamp, by_film);
            }
            by_print.insert(print, by_lamp);
        }
        Ok(Self { by_print })
    }

    /// The cyan, magenta, and yellow values, Kodak CC, that print `film`
    /// neutral on `print` under `lamp`; None when the database has no
    /// such triple, and the caller falls back to [`NEUTRAL_DEFAULT`] as
    /// upstream does.
    pub fn get(&self, print: &str, lamp: &str, film: &str) -> Option<[f64; 3]> {
        self.by_print.get(print)?.get(lamp)?.get(film).copied()
    }

    /// How many triples there are.
    pub fn len(&self) -> usize {
        self.by_print
            .values()
            .flat_map(|l| l.values())
            .map(|f| f.len())
            .sum()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// The spectral upsampling table: for each of `side` by `side` points
/// in its triangular chromaticity coordinates, an irradiance spectrum
/// on the bands.
#[derive(Debug, Clone, PartialEq)]
pub struct SpectraTable {
    pub side: usize,
    data: Vec<f32>,
}

impl SpectraTable {
    pub fn from_npy(bytes: &[u8]) -> Result<Self, Error> {
        let invalid = |why: String| Error::Invalid {
            file: layout::SPECTRA.into(),
            why,
        };
        let max = limits::SPECTRA_SIDE * limits::SPECTRA_SIDE * BANDS;
        let a = npy::parse(bytes, max).map_err(invalid)?;
        let side = match a.shape[..] {
            [i, j, b] if i == j && b == BANDS && (2..=limits::SPECTRA_SIDE).contains(&i) => i,
            _ => {
                return Err(invalid(format!(
                    "shape {:?}, n by n by {BANDS} wanted",
                    a.shape
                )));
            }
        };
        if let Some(bad) = a.data.iter().position(|v| !v.is_finite()) {
            return Err(invalid(format!("value {bad} is not finite")));
        }
        Ok(Self { side, data: a.data })
    }

    /// The spectrum at row `i`, column `j`; both under [`SpectraTable::side`],
    /// or it panics.
    pub fn at(&self, i: usize, j: usize) -> &[f32] {
        assert!(
            i < self.side && j < self.side,
            "({i}, {j}) is off the table"
        );
        let k = (i * self.side + j) * BANDS;
        &self.data[k..k + BANDS]
    }
}

/// A pack read whole.
#[derive(Debug, Clone)]
pub struct Pack {
    /// By id.
    pub profiles: BTreeMap<String, Profile>,
    pub neutral_filters: NeutralFilters,
    /// The Schott KG3 heat filter's transmittance on the bands.
    pub kg3: Spectrum,
    pub spectra: SpectraTable,
    /// Each file read, by its path in the pack, with its SHA-256.
    pub hashes: BTreeMap<String, String>,
}

impl Pack {
    /// Read the pack at `root`: every `profiles/*.json`, and the other
    /// parts at their places in [`layout`]. The license file is not
    /// read here; the store checks it. Nothing is checked against a
    /// pin: for the store's checked read, see [`Pack::open_pinned`].
    pub fn open(root: &Path) -> Result<Self, Error> {
        Self::read(root, None)
    }

    /// [`Pack::open`] against a pin of every file's path and SHA-256:
    /// the directory must hold exactly the pinned files, and each
    /// file's hash is compared as soon as it is read, before any file
    /// is parsed. A corrupt or tampered file is a [`Error::Mismatch`]
    /// naming it, and never reaches a parser.
    pub fn open_pinned(root: &Path, pin: &BTreeMap<String, String>) -> Result<Self, Error> {
        Self::read(root, Some(pin))
    }

    fn read(root: &Path, pin: Option<&BTreeMap<String, String>>) -> Result<Self, Error> {
        let dir = root.join(layout::PROFILES);
        let mut stems = Vec::new();
        let entries = std::fs::read_dir(&dir).map_err(|e| Error::io(&dir, e))?;
        for entry in entries {
            let entry = entry.map_err(|e| Error::io(&dir, e))?;
            let name = entry.file_name();
            let Some(stem) = name.to_str().and_then(|n| n.strip_suffix(".json")) else {
                continue;
            };
            stems.push(stem.to_string());
            if stems.len() > limits::PROFILES {
                return Err(Error::Invalid {
                    file: layout::PROFILES.into(),
                    why: format!("over {} profiles", limits::PROFILES),
                });
            }
        }
        stems.sort();
        if stems.is_empty() {
            return Err(Error::Invalid {
                file: layout::PROFILES.into(),
                why: "no profiles".into(),
            });
        }

        // Every file the pack is made of, with its cap.
        let mut files: Vec<(String, u64)> = stems
            .iter()
            .map(|stem| {
                (
                    format!("{}/{stem}.json", layout::PROFILES),
                    limits::PROFILE_BYTES,
                )
            })
            .collect();
        files.push((layout::NEUTRAL_FILTERS.into(), limits::NEUTRAL_BYTES));
        files.push((layout::KG3.into(), limits::CSV_BYTES));
        files.push((layout::SPECTRA.into(), limits::SPECTRA_BYTES));

        if let Some(pin) = pin {
            if let Some((extra, _)) = files.iter().find(|(rel, _)| !pin.contains_key(rel)) {
                return Err(Error::Mismatch {
                    file: extra.clone(),
                    why: "not a file of the pack".into(),
                });
            }
            if let Some(missing) = pin.keys().find(|p| !files.iter().any(|(rel, _)| rel == *p)) {
                return Err(Error::Mismatch {
                    file: missing.clone(),
                    why: "missing".into(),
                });
            }
        }

        // Read and hash every file before parsing any.
        let mut hashes = BTreeMap::new();
        let mut bytes: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        for (rel, cap) in files {
            let b = read_capped(&root.join(&rel), cap)?;
            let sha = sha256_hex(&b);
            if let Some(want) = pin.and_then(|p| p.get(&rel))
                && *want != sha
            {
                return Err(Error::Mismatch {
                    file: rel,
                    why: format!("SHA-256 {sha}, {want} wanted"),
                });
            }
            hashes.insert(rel.clone(), sha);
            bytes.insert(rel, b);
        }
        let take = |rel: &str| bytes.get(rel).map(Vec::as_slice).unwrap_or_default();

        let mut profiles = BTreeMap::new();
        for stem in &stems {
            let rel = format!("{}/{stem}.json", layout::PROFILES);
            let p = Profile::from_json(take(&rel), stem)?;
            profiles.insert(p.id.clone(), p);
        }
        let neutral_filters = NeutralFilters::from_json(take(layout::NEUTRAL_FILTERS))?;
        let kg3 = curve_from_csv(take(layout::KG3), 1.0).map_err(|why| Error::Invalid {
            file: layout::KG3.into(),
            why,
        })?;
        let spectra = SpectraTable::from_npy(take(layout::SPECTRA))?;
        Ok(Self {
            profiles,
            neutral_filters,
            kg3,
            spectra,
            hashes,
        })
    }

    pub fn profile(&self, id: &str) -> Option<&Profile> {
        self.profiles.get(id)
    }

    /// The films, in id order.
    pub fn films(&self) -> impl Iterator<Item = &Profile> {
        self.profiles.values().filter(|p| p.is_film())
    }

    /// The print stocks, papers and print films, in id order.
    pub fn prints(&self) -> impl Iterator<Item = &Profile> {
        self.profiles.values().filter(|p| p.is_print())
    }

    /// An illuminant's spectrum, with the pack's KG3 curve for the lamp.
    pub fn illuminant(&self, illuminant: Illuminant) -> Result<Spectrum, Error> {
        illuminant.spectrum(Some(&self.kg3))
    }

    /// The pack's identity: the first 16 hex digits of the SHA-256 of
    /// every file's path and hash, one line each in path order. Another
    /// pack's files give another id.
    pub fn id(&self) -> String {
        pack_id(&self.hashes)
    }
}

/// [`Pack::id`] for a list of files and their hashes.
pub fn pack_id(hashes: &BTreeMap<String, String>) -> String {
    let mut h = Sha256::new();
    for (path, sha) in hashes {
        h.update(path.as_bytes());
        h.update(b"\t");
        h.update(sha.as_bytes());
        h.update(b"\n");
    }
    hex(&h.finalize())[..16].to_string()
}

/// Bytes' SHA-256 in lower-case hex, as an entry pins a file.
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A file read whole, refused past `cap` bytes before and while it is
/// read.
pub(crate) fn read_capped(path: &Path, cap: u64) -> Result<Vec<u8>, Error> {
    use std::io::Read;
    let file = std::fs::File::open(path).map_err(|e| Error::io(path, e))?;
    let too_large = |bytes| Error::TooLarge {
        path: path.to_path_buf(),
        bytes,
        limit: cap,
    };
    let len = file.metadata().map_err(|e| Error::io(path, e))?.len();
    if len > cap {
        return Err(too_large(len));
    }
    let mut out = Vec::with_capacity(len as usize);
    file.take(cap + 1)
        .read_to_end(&mut out)
        .map_err(|e| Error::io(path, e))?;
    if out.len() as u64 > cap {
        return Err(too_large(out.len() as u64));
    }
    Ok(out)
}

/// A filter's curve from upstream's CSV, wavelength and value a line,
/// resampled to the bands ([`spectra::akima_resample`]).
pub fn curve_from_csv(bytes: &[u8], scale: f64) -> Result<Spectrum, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "not text".to_string())?;
    let mut points = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let mut cols = line.split(',').map(str::trim);
        let (Some(x), Some(y), None) = (cols.next(), cols.next(), cols.next()) else {
            return Err(format!("line {}: two columns wanted", n + 1));
        };
        let (Ok(x), Ok(y)) = (x.parse::<f64>(), y.parse::<f64>()) else {
            return Err(format!("line {}: not numbers", n + 1));
        };
        points.push((x, y));
    }
    spectra::akima_resample(&points, scale)
}

// The JSON as upstream writes it. Missing fields take upstream's
// dataclass defaults; unknown fields are ignored.

#[derive(Deserialize)]
struct RawProfile {
    #[serde(default)]
    metadata: RawMetadata,
    info: RawInfo,
    data: RawData,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawMetadata {
    version: Option<String>,
    copyright: Option<String>,
    created: Option<String>,
    license: Option<String>,
}

#[derive(Deserialize)]
struct RawInfo {
    stock: Option<String>,
    name: Option<String>,
    #[serde(rename = "type", default = "d_negative")]
    polarity: String,
    #[serde(default = "d_film")]
    support: String,
    #[serde(default = "d_filming")]
    stage: String,
    #[serde(rename = "use", default = "d_still")]
    use_: String,
    #[serde(default = "d_weak")]
    antihalation: String,
    #[serde(default)]
    target_print: Option<String>,
    #[serde(default = "d_color")]
    channel_model: String,
    #[serde(default = "d_status_m")]
    densitometer: String,
    #[serde(default = "d_over_min")]
    log_sensitivity_density_over_min: f64,
    #[serde(default = "d_d55")]
    reference_illuminant: String,
    #[serde(default = "d_d50")]
    viewing_illuminant: String,
}

fn d_negative() -> String {
    "negative".into()
}
fn d_film() -> String {
    "film".into()
}
fn d_filming() -> String {
    "filming".into()
}
fn d_still() -> String {
    "still".into()
}
fn d_weak() -> String {
    "weak".into()
}
fn d_color() -> String {
    "color".into()
}
fn d_status_m() -> String {
    "status_M".into()
}
fn d_over_min() -> f64 {
    0.2
}
fn d_d55() -> String {
    "D55".into()
}
fn d_d50() -> String {
    "D50".into()
}

/// A number, or `null` for upstream's NaN.
type Num = Option<f64>;

#[derive(Deserialize)]
struct RawData {
    wavelengths: Vec<Num>,
    log_sensitivity: Vec<Vec<Num>>,
    #[serde(default)]
    hanatos2025_adaptation_window_params: Vec<Num>,
    #[serde(default)]
    hanatos2025_adaptation_surface_params: Vec<Vec<Num>>,
    channel_density: Vec<Vec<Num>>,
    base_density: Vec<Num>,
    midscale_neutral_density: Vec<Num>,
    log_exposure: Vec<Num>,
    density_curves: Vec<Vec<Num>>,
    #[serde(default)]
    density_curves_layers: Vec<Vec<Vec<Num>>>,
    density_curves_model: RawModel,
}

#[derive(Deserialize)]
struct RawModel {
    #[serde(default = "d_cdfs")]
    model_type: String,
    centers: Vec<Vec<Num>>,
    amplitudes: Vec<Vec<Num>>,
    sigmas: Vec<Vec<Num>>,
}

fn d_cdfs() -> String {
    "cdfs".into()
}

fn convert(raw: RawProfile, stem: &str) -> Result<Profile, String> {
    let info = raw.info;
    let id = info.stock.ok_or("no info.stock")?;
    check_id(&id)?;
    if id != stem {
        return Err(format!("info.stock is {id:?}, the file is {stem:?}"));
    }
    let target_print = match info.target_print {
        Some(t) => {
            check_id(&t).map_err(|e| format!("target_print: {e}"))?;
            Some(t)
        }
        None => None,
    };
    let pick = |what: &str, v: &str, of: &[&str]| -> Result<usize, String> {
        of.iter()
            .position(|o| *o == v)
            .ok_or_else(|| format!("{what} {v:?}, one of {of:?} wanted"))
    };
    let polarity = [Polarity::Negative, Polarity::Positive]
        [pick("type", &info.polarity, &["negative", "positive"])?];
    let support =
        [Support::Film, Support::Paper][pick("support", &info.support, &["film", "paper"])?];
    let stage =
        [Stage::Filming, Stage::Printing][pick("stage", &info.stage, &["filming", "printing"])?];
    let use_ = [Use::Still, Use::Cine][pick("use", &info.use_, &["still", "cine"])?];
    let antihalation = [Antihalation::Strong, Antihalation::Weak, Antihalation::No][pick(
        "antihalation",
        &info.antihalation,
        &["strong", "weak", "no"],
    )?];
    let channels = [Channels::Color, Channels::Bw]
        [pick("channel_model", &info.channel_model, &["color", "bw"])?];
    let illuminant = |what: &str, label: &str| {
        Illuminant::parse(label)
            .map_err(|_| format!("{what} {label:?} is not an illuminant we know"))
    };
    let reference_illuminant = illuminant("reference_illuminant", &info.reference_illuminant)?;
    let viewing_illuminant = illuminant("viewing_illuminant", &info.viewing_illuminant)?;
    if !info.log_sensitivity_density_over_min.is_finite() {
        return Err("log_sensitivity_density_over_min is not finite".into());
    }
    if info.densitometer.len() > limits::ID_CHARS {
        return Err("densitometer is too long".into());
    }

    let d = raw.data;
    let wl = finite_vec("wavelengths", &d.wavelengths)?;
    let on_grid = wl.len() == BANDS
        && wl
            .iter()
            .enumerate()
            .all(|(i, w)| (w - spectra::wavelength(i)).abs() < 1e-6);
    if !on_grid {
        return Err(format!(
            "wavelengths are not {} to {} nm in {} nm steps",
            spectra::FIRST_NM,
            spectra::wavelength(BANDS - 1),
            spectra::STEP_NM
        ));
    }
    let log_sensitivity = bands_by_3("log_sensitivity", &d.log_sensitivity, false)?;
    let channel_density = bands_by_3("channel_density", &d.channel_density, true)?;
    let base_density = bands("base_density", &d.base_density)?;
    let midscale_neutral_density = bands("midscale_neutral_density", &d.midscale_neutral_density)?;

    let log_exposure = finite_vec("log_exposure", &d.log_exposure)?;
    let n = log_exposure.len();
    if !(2..=limits::CURVE_POINTS).contains(&n) {
        return Err(format!(
            "{n} log exposures, 2 to {} wanted",
            limits::CURVE_POINTS
        ));
    }
    if log_exposure.windows(2).any(|w| w[1] <= w[0]) {
        return Err("log_exposure does not increase".into());
    }
    if d.density_curves.len() != n {
        return Err(format!(
            "{} density curve rows for {n} log exposures",
            d.density_curves.len()
        ));
    }
    let density_curves = d
        .density_curves
        .iter()
        .map(|row| triple("density_curves", row, true))
        .collect::<Result<Vec<_>, _>>()?;
    let density_curves_layers = if d.density_curves_layers.is_empty() {
        None
    } else {
        if d.density_curves_layers.len() != n {
            return Err(format!(
                "{} density_curves_layers rows for {n} log exposures",
                d.density_curves_layers.len()
            ));
        }
        let rows = d
            .density_curves_layers
            .iter()
            .map(|layers| {
                if layers.len() != 3 {
                    return Err("density_curves_layers: three sublayers a row wanted".to_string());
                }
                Ok([
                    triple("density_curves_layers", &layers[0], true)?,
                    triple("density_curves_layers", &layers[1], true)?,
                    triple("density_curves_layers", &layers[2], true)?,
                ])
            })
            .collect::<Result<Vec<_>, _>>()?;
        Some(rows)
    };

    let m = d.density_curves_model;
    if m.model_type != "cdfs" {
        return Err(format!(
            "density_curves_model.model_type {:?}, \"cdfs\" wanted",
            m.model_type
        ));
    }
    let centers = matrix("density_curves_model.centers", &m.centers)?;
    let amplitudes = matrix("density_curves_model.amplitudes", &m.amplitudes)?;
    let sigmas = matrix("density_curves_model.sigmas", &m.sigmas)?;
    let shape = |a: &Vec<Vec<f64>>| (a.len(), a.first().map_or(0, Vec::len));
    let (c, l) = shape(&centers);
    if !(1..=3).contains(&c)
        || !(1..=8).contains(&l)
        || shape(&amplitudes) != (c, l)
        || shape(&sigmas) != (c, l)
    {
        return Err("density_curves_model: centers, amplitudes, and sigmas must share a shape of 1 to 3 channels by 1 to 8 layers".into());
    }

    let window = finite_vec(
        "hanatos2025_adaptation_window_params",
        &d.hanatos2025_adaptation_window_params,
    )?;
    let window = match window.len() {
        0 => None,
        4 => Some([window[0], window[1], window[2], window[3]]),
        k => return Err(format!("{k} window parameters, 0 or 4 wanted")),
    };
    let surface = if d.hanatos2025_adaptation_surface_params.is_empty() {
        Vec::new()
    } else {
        let s = matrix(
            "hanatos2025_adaptation_surface_params",
            &d.hanatos2025_adaptation_surface_params,
        )?;
        if s.len() > 8 || s[0].len() > 64 {
            return Err("hanatos2025_adaptation_surface_params is too large".into());
        }
        s
    };

    let md = raw.metadata;
    Ok(Profile {
        name: info.name.unwrap_or_else(|| id.clone()),
        id,
        polarity,
        support,
        stage,
        use_,
        antihalation,
        target_print,
        channels,
        densitometer: info.densitometer,
        log_sensitivity_density_over_min: info.log_sensitivity_density_over_min,
        reference_illuminant,
        viewing_illuminant,
        metadata: Metadata {
            version: md.version.unwrap_or_default(),
            copyright: md.copyright.unwrap_or_default(),
            created: md.created.unwrap_or_default(),
            license: md.license.unwrap_or_default(),
        },
        log_sensitivity,
        channel_density,
        base_density,
        midscale_neutral_density,
        log_exposure,
        density_curves,
        density_curves_layers,
        curves_model: CurvesModel {
            centers,
            amplitudes,
            sigmas,
        },
        window,
        surface,
    })
}

/// An id is upstream's file stem: letters, digits, `_`, `-`, and `.`,
/// not starting with a dot, and short.
fn check_id(id: &str) -> Result<(), String> {
    let ok = !id.is_empty()
        && id.len() <= limits::ID_CHARS
        && !id.starts_with('.')
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
    if ok {
        Ok(())
    } else {
        Err(format!("id {id:?}"))
    }
}

fn finite_vec(what: &str, v: &[Num]) -> Result<Vec<f64>, String> {
    v.iter()
        .map(|x| {
            x.filter(|x| x.is_finite())
                .ok_or_else(|| format!("{what} has a NaN"))
        })
        .collect()
}

fn bands(what: &str, v: &[Num]) -> Result<Box<Spectrum>, String> {
    if v.len() != BANDS {
        return Err(format!("{what}: {} values, {BANDS} wanted", v.len()));
    }
    Ok(Box::new(std::array::from_fn(|i| v[i].unwrap_or(f64::NAN))))
}

fn triple(what: &str, row: &[Num], nan_ok: bool) -> Result<[f64; 3], String> {
    if row.len() != 3 {
        return Err(format!("{what}: a row of {}, 3 wanted", row.len()));
    }
    let mut out = [0.0; 3];
    for (o, v) in out.iter_mut().zip(row) {
        *o = match v {
            Some(x) => *x,
            None if nan_ok => f64::NAN,
            None => return Err(format!("{what} has a NaN")),
        };
    }
    Ok(out)
}

fn bands_by_3(what: &str, v: &[Vec<Num>], nan_ok: bool) -> Result<Box<[[f64; 3]; BANDS]>, String> {
    if v.len() != BANDS {
        return Err(format!("{what}: {} rows, {BANDS} wanted", v.len()));
    }
    let mut out = Box::new([[0.0; 3]; BANDS]);
    for (o, row) in out.iter_mut().zip(v) {
        *o = triple(what, row, nan_ok)?;
    }
    Ok(out)
}

/// A rectangular matrix of finite numbers.
fn matrix(what: &str, v: &[Vec<Num>]) -> Result<Vec<Vec<f64>>, String> {
    let cols = v.first().map_or(0, Vec::len);
    if v.is_empty() || cols == 0 || v.iter().any(|r| r.len() != cols) {
        return Err(format!("{what} is not a matrix"));
    }
    v.iter().map(|r| finite_vec(what, r)).collect()
}

impl Error {
    pub(crate) fn io(path: &Path, source: std::io::Error) -> Self {
        Error::Io {
            path: PathBuf::from(path),
            source,
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::{Value, json};

    pub(crate) use crate::testing::synthetic_profile;

    fn parse(v: &Value, stem: &str) -> Result<Profile, Error> {
        Profile::from_json(v.to_string().as_bytes(), stem)
    }

    #[test]
    fn a_profile_reads_with_its_nans_and_defaults() {
        let p = parse(&synthetic_profile("test_film", true), "test_film").unwrap();
        assert_eq!(p.id, "test_film");
        assert!(p.is_film() && !p.is_print());
        assert_eq!(p.reference_illuminant, Illuminant::Daylight(5500));
        assert_eq!(p.target_print.as_deref(), Some("test_paper"));
        assert!(p.channel_density[0].iter().all(|v| v.is_nan()));
        assert!(p.base_density[0].is_nan() && p.base_density[1] == 0.1);
        assert_eq!(p.log_exposure.len(), 16);
        assert_eq!(
            p.density_curves_layers.as_ref().unwrap()[3][1],
            [0.4, 0.5, 0.6]
        );
        assert_eq!(p.window, Some([430.0, 30.0, 590.0, 70.0]));
        assert_eq!(p.surface.len(), 3);

        let paper = parse(&synthetic_profile("test_paper", false), "test_paper").unwrap();
        assert!(paper.is_print() && paper.window.is_none() && paper.surface.is_empty());
        assert_eq!(paper.reference_illuminant, Illuminant::TungstenKg3);

        // Upstream's defaults stand in for what a file leaves out.
        let mut v = synthetic_profile("bare", true);
        let info = v["info"].as_object_mut().unwrap();
        for k in [
            "type",
            "use",
            "antihalation",
            "reference_illuminant",
            "viewing_illuminant",
        ] {
            info.remove(k);
        }
        let p = parse(&v, "bare").unwrap();
        assert_eq!(
            (p.polarity, p.use_, p.antihalation),
            (Polarity::Negative, Use::Still, Antihalation::Weak)
        );
        assert_eq!(p.viewing_illuminant, Illuminant::Daylight(5000));
    }

    #[test]
    fn a_broken_profile_is_an_error_naming_its_file() {
        let good = synthetic_profile("f", true);
        let broken = |edit: &dyn Fn(&mut Value)| {
            let mut v = good.clone();
            edit(&mut v);
            let e = parse(&v, "f").unwrap_err();
            assert!(e.to_string().contains("profiles/f.json"), "{e}");
        };
        broken(&|v| v["info"]["stock"] = json!("other"));
        broken(&|v| v["info"]["stock"] = json!("../escape"));
        broken(&|v| v["info"]["type"] = json!("sideways"));
        broken(&|v| v["info"]["reference_illuminant"] = json!("F11"));
        broken(&|v| v["data"]["wavelengths"][3] = json!(396.0));
        broken(&|v| {
            v["data"]["wavelengths"]
                .as_array_mut()
                .unwrap()
                .pop()
                .map(drop)
                .unwrap()
        });
        broken(&|v| v["data"]["log_sensitivity"][5] = json!([1.0, null, 2.0]));
        broken(&|v| v["data"]["log_sensitivity"][5] = json!([1.0, 2.0]));
        broken(&|v| v["data"]["log_exposure"][4] = json!(-10.0));
        broken(&|v| v["data"]["log_exposure"][4] = Value::Null);
        broken(&|v| {
            v["data"]["density_curves"]
                .as_array_mut()
                .unwrap()
                .truncate(3)
        });
        broken(&|v| v["data"]["density_curves_layers"][0] = json!([[1, 2, 3]]));
        broken(&|v| v["data"]["density_curves_model"]["sigmas"] = json!([[0.3]]));
        broken(&|v| v["data"]["density_curves_model"]["model_type"] = json!("splines"));
        broken(&|v| v["data"]["hanatos2025_adaptation_window_params"] = json!([1.0, 2.0]));
        broken(&|v| v["data"] = json!("nothing"));
        let e = Profile::from_json(b"{\"info\": ", "f").unwrap_err();
        assert!(matches!(e, Error::Json { .. }));
    }

    #[test]
    fn neutral_filters_look_up_by_print_lamp_and_film() {
        let json = br#"{"paper": {"TH-KG3": {"film": [0.0, 60.5, 50.25], "other": [1, 2, 3]}}}"#;
        let n = NeutralFilters::from_json(json).unwrap();
        assert_eq!(n.len(), 2);
        assert_eq!(n.get("paper", "TH-KG3", "film"), Some([0.0, 60.5, 50.25]));
        assert_eq!(n.get("paper", "TH-KG3", "missing"), None);
        assert_eq!(n.get("paper", "BB3200", "film"), None);
        assert!(NeutralFilters::from_json(br#"{"p": {"l": {"f": [1, 2]}}}"#).is_err());
        assert!(NeutralFilters::from_json(br#"{"p": {"l": {"f": [1, 2, null]}}}"#).is_err());
        assert!(NeutralFilters::from_json(br#"[1, 2, 3]"#).is_err());
    }

    #[test]
    fn a_csv_curve_reads_and_refuses_junk() {
        let mut csv = String::from("# a comment\n");
        for i in 0..40 {
            csv.push_str(&format!("{}, {}\n", 300 + 15 * i, 0.5));
        }
        let s = curve_from_csv(csv.as_bytes(), 1.0).unwrap();
        assert!(s.iter().all(|v| (v - 0.5).abs() < 1e-12));
        assert!(curve_from_csv(b"300, 1\n400, x\n", 1.0).is_err());
        assert!(curve_from_csv(b"300, 1, 2\n", 1.0).is_err());
        assert!(curve_from_csv(&[0xff, 0xfe], 1.0).is_err());
    }
}
