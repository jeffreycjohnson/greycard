//! Lightroom presets read: the `crs:` settings of an XMP file, mapped
//! onto the parts of an edit that mean the same thing.
//!
//! Lightroom's sliders are on scales of its own, most of them -100 to
//! 100 over a tone pipeline this engine does not share, so every
//! mapping here is a scale chosen to land about where the slider
//! lands there; a preset comes across as a starting point, not a
//! match. What has no counterpart, the calibration, masks, is
//! passed over and named, so the user knows what to set by hand.
//!
//! `ConvertToGrayscale` (or a Black & White treatment) turns the
//! black and white section on, and only then are
//! `GrayMixerRed..GrayMixerMagenta` read as its eight weights, band
//! for band; the color mixer keeps its own HSL bands.
//!
//! A Lightroom catalog keeps the same keys for each image as a Lua
//! table rather than XMP ([`read_table`]), and its smart collections'
//! rules in the same form ([`parse_table`]). A preset from before
//! Lightroom 7.3, a `.lrtemplate`, is that table too, around a title
//! and a type ([`read_template`]).

use std::collections::BTreeMap;

pub mod beside;
pub mod crop;
pub mod transform;

use greycard_edit::curve::Point;
use greycard_edit::grading::Wheel;
use greycard_edit::mixer::BANDS;
use greycard_edit::preset::{Preset, Section, shown_name};
use greycard_edit::{Edit, Error, Result, WhiteBalance};

/// The Camera Raw settings namespace.
const CRS: &str = "http://ns.adobe.com/camera-raw-settings/1.0/";

/// A preset read from Lightroom, with what could not come across.
#[derive(Debug, Clone, PartialEq)]
pub struct Imported {
    pub preset: Preset,
    /// Settings the file had, set to something, that have no place
    /// here; Lightroom's names for them.
    pub unmapped: Vec<String>,
    /// The stops added to the Exposure slider for the body the settings
    /// are read for ([`body_offset`]); zero for a preset.
    pub offset: f32,
    /// The group Lightroom kept the preset in (`crs:Group`), when
    /// the file names one; none for a picture's settings.
    pub group: Option<String>,
}

/// The scales the mapper lays Lightroom's sliders onto this engine's
/// with. Each is a number chosen to land about where the slider lands
/// there, measured against Lightroom's own exports where the archive
/// allowed (`greycard-ui --fit-lightroom` proposes them; the shipped
/// values are [`Scales::DEFAULT`]). The fit is a tool that proposes
/// constants, not a table shipped per user, since the mapping is
/// between two programs and not between a body and a style.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scales {
    /// Contrast: ±100 onto a contrast of 1 ± this.
    pub contrast: f32,
    /// Highlights: ±100 onto ± this of the slider (whose range is ±2).
    pub highlights: f32,
    /// Shadows: ±100 onto ± this.
    pub shadows: f32,
    /// Whites: ±100 onto ± this.
    pub whites: f32,
    /// Blacks: ±100 onto ± this (the slider's range is ±0.3).
    pub blacks: f32,
    /// Vibrance and Saturation: ±100 onto ± this.
    pub vibrance: f32,
    pub saturation: f32,
    /// The tone curve: a point's departure from the diagonal, and a
    /// parametric amount, times this.
    pub curve: f32,
    /// The mixer's luminance and saturation bands: ±100 onto ± this.
    pub mixer_luminance: f32,
    pub mixer_saturation: f32,
    /// The grading wheels: a saturation of 100 onto this of a wheel,
    /// whose 1 is the full shift.
    pub grading: f32,
    /// Tint: Lightroom's units to one of Duv.
    pub tint_per_duv: f32,
}

impl Scales {
    /// The shipped scales.
    pub const DEFAULT: Scales = Scales {
        contrast: 0.5,
        highlights: 2.0,
        shadows: 0.6,
        whites: 0.75,
        blacks: 0.3,
        vibrance: 1.0,
        saturation: 1.0,
        curve: 1.0,
        mixer_luminance: 1.0,
        mixer_saturation: 1.0,
        // Not fitted: a wheel at Lightroom's 100 is a shift of 0.2
        // in a and b, and at one to one the warm highlights of a
        // graded frame came in well past Lightroom's, the whites
        // yellow. Two thirds by eye until the wheels get a fit of
        // their own from exports.
        grading: 2.0 / 3.0,
        // The DNG SDK's `dng_temperature` sets it at about 3000 a unit
        // of Duv.
        tint_per_duv: 3000.0,
    };
}

impl Scales {
    /// The scales by name, as a tool's command line names one.
    pub const NAMES: [&'static str; 12] = [
        "contrast",
        "highlights",
        "shadows",
        "whites",
        "blacks",
        "vibrance",
        "saturation",
        "curve",
        "mixer_luminance",
        "mixer_saturation",
        "grading",
        "tint_per_duv",
    ];

    fn field(&mut self, name: &str) -> Option<&mut f32> {
        Some(match name {
            "contrast" => &mut self.contrast,
            "highlights" => &mut self.highlights,
            "shadows" => &mut self.shadows,
            "whites" => &mut self.whites,
            "blacks" => &mut self.blacks,
            "vibrance" => &mut self.vibrance,
            "saturation" => &mut self.saturation,
            "curve" => &mut self.curve,
            "mixer_luminance" => &mut self.mixer_luminance,
            "mixer_saturation" => &mut self.mixer_saturation,
            "grading" => &mut self.grading,
            "tint_per_duv" => &mut self.tint_per_duv,
            _ => return None,
        })
    }

    /// The scale named `name`; none for a name not in [`Self::NAMES`].
    pub fn get(&self, name: &str) -> Option<f32> {
        let mut s = *self;
        s.field(name).map(|v| *v)
    }

    /// Set the scale named `name`; false for a name not in
    /// [`Self::NAMES`].
    pub fn set(&mut self, name: &str, value: f32) -> bool {
        match self.field(name) {
            Some(v) => {
                *v = value;
                true
            }
            None => false,
        }
    }

    /// `NAME=VALUE` as a command line gives it, onto `self`.
    pub fn set_from(&mut self, given: &str) -> std::result::Result<(), String> {
        let (name, value) = given
            .split_once('=')
            .ok_or_else(|| format!("{given}: not NAME=VALUE"))?;
        let value = finite(value).ok_or_else(|| format!("{given}: not a number"))?;
        if self.set(name.trim(), value) {
            Ok(())
        } else {
            Err(format!("{given}: no scale named {}", name.trim()))
        }
    }
}

impl Default for Scales {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Where Lightroom's Exposure zero sits against this engine's, per
/// body, in stops: what the Exposure slider is moved by when a body's
/// settings come across, so the import lands at Lightroom's brightness
/// rather than the engine's default. Measured on Lightroom's own
/// exports (`greycard-ui --measure-lightroom`, then `--fit-lightroom
/// --offsets-only` over its blocks): the median, over the body's
/// history pairs, of the stops the Exposure slider moved to match the
/// export (`matched_offset`), with the body's camera-matched look
/// tables as the user's store has them, the fit-1 tables. A look
/// table carries some brightness of its own, so installing refitted
/// tables means measuring again and changing the constant in the same
/// commit. Measured against a default develop of
/// [`greycard_edit::baseline::BEFORE_BODIES`] for every body; [`body_offset`]
/// takes off the change of a body's own baseline
/// ([`greycard_edit::baseline::BODIES`]), so an imported frame lands where it
/// did before and a change to that table is the one change to make. A
/// body not here takes [`UNKNOWN_BODY_OFFSET`]. The names are as the
/// library names a camera (`camera_name`), compared with case, spaces
/// and punctuation dropped.
pub const BODY_OFFSETS: &[(&str, f32)] = &[
    ("Fujifilm GFX 100S II", -0.90),
    ("Canon EOS R5 Mark II", 0.0),
];

/// The offset for a body not in [`BODY_OFFSETS`]: nothing, as the R5
/// Mark II measured on history pairs takes nothing. The R6 Mark II
/// read about -0.8 on name pairs alone (exports of another catalog's
/// settings), a lead and not a number, and was not adopted.
pub const UNKNOWN_BODY_OFFSET: f32 = 0.0;

/// The stops the Exposure slider is moved by for `camera` (as the
/// library names one): its measured offset less the change of its
/// baseline since the measurement; [`UNKNOWN_BODY_OFFSET`] for none or
/// one not measured.
pub fn body_offset(camera: Option<&str>) -> f32 {
    let key = greycard_edit::baseline::key;
    let Some(camera) = camera else {
        return UNKNOWN_BODY_OFFSET;
    };
    let want = key(camera);
    BODY_OFFSETS
        .iter()
        .find(|(name, _)| key(name) == want)
        .map_or(UNKNOWN_BODY_OFFSET, |(_, measured)| {
            measured
                - (greycard_edit::baseline::for_body(Some(camera))
                    - greycard_edit::baseline::BEFORE_BODIES)
        })
}

/// [`body_offset`] for a frame whose file gives a new edit of it
/// `file_lift` stops (`baseline::file_lift`: a DNG's own
/// `BaselineExposure` against its body's number). A measured body's
/// offset was taken on its native raws, whose start carries no file
/// lift, and Lightroom opens an Adobe DNG of that body as it opens the
/// raw, so the lift comes off and the DNG lands where the raw does. A
/// body not measured takes nothing either way: Lightroom opens a DNG
/// at its tag, which is where the file lift opens it here.
pub fn frame_offset(camera: Option<&str>, file_lift: Option<f32>) -> f32 {
    let key = greycard_edit::baseline::key;
    let measured = camera.is_some_and(|c| BODY_OFFSETS.iter().any(|(n, _)| key(n) == key(c)));
    body_offset(camera)
        - if measured {
            file_lift.unwrap_or(0.0)
        } else {
            0.0
        }
}

/// Read a Lightroom preset or a picture's XMP sidecar. `fallback` is
/// the name when the file gives none, usually its stem.
pub fn read(xml: &str, fallback: &str) -> Result<Imported> {
    read_with(xml, fallback, &Scales::DEFAULT, 0.0)
}

/// [`read`] for a frame of `camera`'s (as the library names a body):
/// the body's offset ([`body_offset`]) goes onto the Exposure slider,
/// as a catalog's table is read ([`read_table_for`]).
pub fn read_for(xml: &str, fallback: &str, camera: Option<&str>) -> Result<Imported> {
    read_with(xml, fallback, &Scales::DEFAULT, body_offset(camera))
}

/// [`read`] under `scales` with `offset` stops added to the Exposure
/// slider.
pub fn read_with(xml: &str, fallback: &str, scales: &Scales, offset: f32) -> Result<Imported> {
    let Settings {
        keys,
        curves,
        name,
        group,
    } = settings_in(xml)?;
    let name = name
        .map(|n| shown_name(&n))
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| fallback.to_string());
    let mut imported = map(name, &keys, &curves, scales, offset);
    imported.group = group.filter(|g| !g.trim().is_empty());
    Ok(imported)
}

/// The `crs:` settings of an XMP as written: the keys with their
/// values (a structure as its key alone), the point curves, and the
/// preset's name and group when it has them.
struct Settings {
    keys: BTreeMap<String, String>,
    curves: BTreeMap<String, Vec<Point>>,
    name: Option<String>,
    group: Option<String>,
}

/// The settings an XMP holds; an error when it holds none.
fn settings_in(xml: &str) -> Result<Settings> {
    let doc = roxmltree::Document::parse(xml).map_err(|e| Error::Preset(e.to_string()))?;
    let mut keys: BTreeMap<String, String> = BTreeMap::new();
    let mut curves: BTreeMap<String, Vec<Point>> = BTreeMap::new();
    let mut name = None;
    let mut group = None;
    // The top-level descriptions only: a profile's look (`crs:Look`)
    // carries the profile's own settings in a description of its own,
    // its tone curve and its `CameraProfile` among them, which are not
    // the picture's and would otherwise be read over them.
    for desc in crate::xmp::descriptions(&doc) {
        for a in desc.attributes().filter(|a| a.namespace() == Some(CRS)) {
            keys.insert(a.name().to_string(), a.value().to_string());
        }
        for child in desc
            .children()
            .filter(|n| n.is_element() && n.tag_name().namespace() == Some(CRS))
        {
            let key = child.tag_name().name();
            if key == "Name" || key == "Group" {
                let text = alt_text(&child).map(localized);
                if key == "Name" {
                    name = text;
                } else {
                    group = text;
                }
            } else if key.starts_with("ToneCurve") && !key.ends_with("Name") {
                curves.insert(key.to_string(), seq_points(&child));
            } else if let Some(text) = child.text().map(str::trim).filter(|t| !t.is_empty())
                && !child.children().any(|n| n.is_element())
            {
                keys.insert(key.to_string(), text.to_string());
            } else if child.descendants().any(|n| {
                n.is_element()
                    && n != child
                    && !matches!(n.tag_name().name(), "Seq" | "Bag" | "Alt")
            }) {
                // A structure (the masks, the spots healed, the lens
                // blur) is kept as its key alone, as a catalog's
                // table is, so what it holds is named among what did
                // not come across. An empty list holds nothing.
                keys.insert(key.to_string(), String::new());
            }
        }
    }
    if keys.is_empty() && curves.is_empty() {
        return Err(Error::Preset("no Camera Raw settings in the file".into()));
    }
    Ok(Settings {
        keys,
        curves,
        name,
        group,
    })
}

/// Read the develop settings a Lightroom catalog keeps for an image:
/// the same Camera Raw keys as a preset's XMP, written as a Lua table
/// (`s = { Exposure2012 = 0.5, ToneCurvePV2012 = { 0, 0, 255, 255 },
/// ... }`), mapped as [`read`] maps them. The tables inside it that
/// are not curves (the masks, the spots healed, the Enhance filters)
/// are kept as their key alone, so what they hold is named among what
/// did not come across. With no body named, no offset is applied.
pub fn read_table(text: &str, name: &str) -> Result<Imported> {
    read_table_with(text, name, &Scales::DEFAULT, 0.0)
}

/// [`read_table`] for a frame of `camera`'s (as the library names a
/// body): the body's offset ([`body_offset`]) goes onto the Exposure
/// slider.
pub fn read_table_for(text: &str, name: &str, camera: Option<&str>) -> Result<Imported> {
    read_table_with(text, name, &Scales::DEFAULT, body_offset(camera))
}

/// [`read_table`] under `scales` with `offset` stops added to the
/// Exposure slider: the fit's way in, and the two above.
pub fn read_table_with(text: &str, name: &str, scales: &Scales, offset: f32) -> Result<Imported> {
    let top = parse_table(text).map_err(Error::Preset)?;
    let (keys, curves) = table_settings(&top);
    if keys.is_empty() && curves.is_empty() {
        return Err(Error::Preset("no Camera Raw settings in the table".into()));
    }
    Ok(map(name.to_string(), &keys, &curves, scales, offset))
}

/// The most of a `.lrtemplate` read: Lightroom's run to tens of
/// kilobytes, a few hundred with many brush strokes in them. A table
/// takes many times its text in memory, so the bound is kept close.
pub const TEMPLATE_MOST: usize = 2 << 20;

/// The most of an XMP preset read: Lightroom's run to tens of
/// kilobytes, a megabyte or two with many brush strokes or a mask's
/// points in them.
pub const XMP_MOST: usize = 16 << 20;

/// The refusal of a file past `most` bytes.
pub(crate) fn too_large(most: usize) -> Error {
    Error::Preset(format!("larger than {} MB", most >> 20))
}

/// Read a Lightroom develop preset of the kind Lightroom wrote before
/// 7.3, a `.lrtemplate`: a Lua table, `s = { title = "...", type =
/// "Develop", value = { settings = { ... } } }`, whose settings are the
/// Camera Raw keys a catalog's table holds, mapped as [`read`] maps an
/// XMP's. The name is the title, or `fallback` when it is blank. Read
/// strictly ([`parse_lua`]): this is a file from anywhere. A preset of
/// another type (an export's, a metadata one) is refused, as an XMP
/// with no Camera Raw settings is.
pub fn read_template(text: &str, fallback: &str) -> Result<Imported> {
    read_template_with(text, fallback, &Scales::DEFAULT, 0.0)
}

/// [`read_template`] under `scales` with `offset` stops added to the
/// Exposure slider.
pub fn read_template_with(
    text: &str,
    fallback: &str,
    scales: &Scales,
    offset: f32,
) -> Result<Imported> {
    if text.len() > TEMPLATE_MOST {
        return Err(too_large(TEMPLATE_MOST));
    }
    let top = parse_lua(text, true).map_err(Error::Preset)?;
    // The last of a key written twice, as Lua takes it.
    fn entry<'a>(items: &'a [(Option<String>, Value)], k: &str) -> Option<&'a Value> {
        items
            .iter()
            .rev()
            .find(|(key, _)| key.as_deref() == Some(k))
            .map(|(_, v)| v)
    }
    let no_settings = || Error::Preset("no Camera Raw settings in the file".into());
    match entry(&top, "type") {
        Some(Value::Word(t)) if t == "Develop" => {}
        other => {
            let kind = match other {
                Some(Value::Word(t)) => format!("{:?}", t.chars().take(40).collect::<String>()),
                Some(Value::Table(_)) => "a table".into(),
                None => "none".into(),
            };
            log::debug!("lrtemplate of type {kind}, not Develop");
            return Err(no_settings());
        }
    }
    let Some(Value::Table(value)) = entry(&top, "value") else {
        return Err(no_settings());
    };
    let Some(Value::Table(settings)) = entry(value, "settings") else {
        return Err(no_settings());
    };
    let (keys, curves) = table_settings(settings);
    if keys.is_empty() && curves.is_empty() {
        return Err(no_settings());
    }
    let name = match entry(&top, "title") {
        Some(Value::Word(t)) => shown_name(&localized(t.trim())),
        _ => String::new(),
    };
    let name = if name.trim().is_empty() {
        fallback.to_string()
    } else {
        name
    };
    Ok(map(name, &keys, &curves, scales, offset))
}

/// The keys and point curves of a settings table, as [`map`] takes
/// them from an XMP: a word as written, a curve's flat list as its
/// points, and a table that is not a curve (the masks, the spots
/// healed, the Enhance filters) as its key alone, so what it holds is
/// named among what did not come across.
fn table_settings(
    top: &[(Option<String>, Value)],
) -> (BTreeMap<String, String>, BTreeMap<String, Vec<Point>>) {
    let mut keys: BTreeMap<String, String> = BTreeMap::new();
    let mut curves: BTreeMap<String, Vec<Point>> = BTreeMap::new();
    for (key, value) in top {
        let Some(key) = key.clone() else { continue };
        match value {
            Value::Word(word) => {
                keys.insert(key, word.clone());
            }
            Value::Table(items) if key.starts_with("ToneCurve") && !key.ends_with("Name") => {
                // The points flat, x then y, on 0..255. A word that is
                // no finite number, or a table where a number belongs,
                // keeps its place, so the pairs after it stay paired,
                // and takes its point out.
                let numbers: Vec<Option<f32>> = items
                    .iter()
                    .map(|(_, v)| match v {
                        Value::Word(w) => finite(w),
                        Value::Table(_) => None,
                    })
                    .collect();
                let points = numbers
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .filter_map(|[x, y]| Some([(*x)? / 255.0, (*y)? / 255.0]))
                    .collect();
                curves.insert(key, points);
            }
            Value::Table(items) if !items.is_empty() => {
                keys.insert(key, String::new());
            }
            Value::Table(_) => {}
        }
    }
    (keys, curves)
}

/// One value of a serialized table: a word as written (a string's
/// text, a number, `true`), or a table of its own, each entry under
/// its key or, for a list, none.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Word(String),
    Table(Vec<(Option<String>, Value)>),
}

/// The entries of a Lua table as Lightroom writes one, `name = { ...
/// }` or the bare table: keys as names or `["quoted"]`, values strings,
/// numbers, booleans, `nil` and tables. Comments (`--`) and a byte-order
/// mark are passed over; nothing else of Lua is read.
pub fn parse_table(text: &str) -> std::result::Result<Vec<(Option<String>, Value)>, String> {
    parse_lua(text, false)
}

/// [`parse_table`], or with `strict` the same subset read as Lua
/// reads it, for a file from anywhere (a `.lrtemplate`): a bare word
/// is `true`, `false`, `nil`, or a number, else an error; a string's
/// escapes are Lua's and no line ends inside one; and an entry set to
/// `nil` is no entry. A catalog's text is read without, as it always
/// was.
fn parse_lua(
    text: &str,
    strict: bool,
) -> std::result::Result<Vec<(Option<String>, Value)>, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut p = Lua {
        s: text.as_bytes(),
        at: 0,
        depth: 0,
        strict,
        nil: false,
        named: false,
        unclosed: false,
        entries: 0,
    };
    p.space();
    // `s = ` before the table, when there is one.
    let mark = p.at;
    if p.name().is_some() {
        p.space();
        if !p.eat(b'=') {
            p.at = mark;
        }
        p.space();
    }
    let Value::Table(items) = p.value()? else {
        return Err("the settings are not a table".into());
    };
    p.space();
    if p.unclosed {
        return Err("a comment runs to the end".into());
    }
    if p.at < p.s.len() {
        return Err(format!("text after the table, at byte {}", p.at));
    }
    Ok(items)
}

/// How deep tables may nest: Lightroom's go five or six deep, and a
/// damaged or hostile text nested further would run the stack out.
const DEEPEST: usize = 64;

/// The most entries, in all its tables together, a strict reading
/// takes: a template with many brush strokes holds some tens of
/// thousands, and each costs some tens of bytes held.
const MOST_ENTRIES: usize = 250_000;

/// The most `=` a long string's or comment's brackets may hold
/// (`[==[ ... ]==]`): Lightroom writes two at most, and a long run of
/// them would make each `]` inside a long search.
const LONGEST: usize = 16;

struct Lua<'a> {
    s: &'a [u8],
    at: usize,
    /// The tables open around the reader.
    depth: usize,
    /// Read as Lua reads it ([`parse_lua`]).
    strict: bool,
    /// The value just read was the bare word `nil`.
    nil: bool,
    /// The value next read is a preset's `title` or `internalName`,
    /// which Adobe's own presets write as `ZSTR "..."`.
    named: bool,
    /// A long comment ran to the end of the text.
    unclosed: bool,
    /// The entries read so far, in every table.
    entries: usize,
}

impl Lua<'_> {
    fn peek(&self) -> Option<u8> {
        self.s.get(self.at).copied()
    }

    fn eat(&mut self, c: u8) -> bool {
        let ate = self.peek() == Some(c);
        if ate {
            self.at += 1;
        }
        ate
    }

    /// Past white space and comments: `--` to the end of the line, or
    /// `--[[ ... ]]` as long as it runs.
    fn space(&mut self) {
        loop {
            while self.peek().is_some_and(|c| c.is_ascii_whitespace()) {
                self.at += 1;
            }
            if !self.s[self.at..].starts_with(b"--") {
                return;
            }
            self.at += 2;
            if let Some(level) = self.long_open() {
                if self.long_close(level).is_none() {
                    self.unclosed = true;
                    self.at = self.s.len();
                }
            } else {
                while self.peek().is_some_and(|c| c != b'\n') {
                    self.at += 1;
                }
            }
        }
    }

    fn name(&mut self) -> Option<String> {
        let start = self.at;
        if !self
            .peek()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == b'_')
        {
            return None;
        }
        while self
            .peek()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == b'_')
        {
            self.at += 1;
        }
        Some(String::from_utf8_lossy(&self.s[start..self.at]).into_owned())
    }

    fn value(&mut self) -> std::result::Result<Value, String> {
        self.space();
        self.nil = false;
        let named = std::mem::take(&mut self.named);
        match self.peek() {
            Some(b'{') => {
                let table = self.table();
                // A `nil` inside is not this value.
                self.nil = false;
                table
            }
            Some(q @ (b'"' | b'\'')) => {
                self.at += 1;
                self.quoted(q).map(Value::Word)
            }
            Some(b'[') if matches!(self.s.get(self.at + 1), Some(b'[' | b'=')) => {
                self.long().map(Value::Word)
            }
            Some(c) if c == b'-' || c == b'.' || c == b'+' || c.is_ascii_alphanumeric() => {
                let start = self.at;
                while self.peek().is_some_and(|c| {
                    c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'+' | b'_')
                }) {
                    self.at += 1;
                }
                let word = String::from_utf8_lossy(&self.s[start..self.at]).into_owned();
                if !self.strict {
                    return Ok(Value::Word(word));
                }
                match word.as_str() {
                    "true" | "false" => Ok(Value::Word(word)),
                    // `ZSTR "$$$/Key=Name"`, a call Lightroom makes to
                    // look the name up: the string, the one call read.
                    "ZSTR" if named => {
                        self.space();
                        match self.peek() {
                            Some(q @ (b'"' | b'\'')) => {
                                self.at += 1;
                                self.quoted(q).map(Value::Word)
                            }
                            Some(b'[') => self.long().map(Value::Word),
                            _ => Err(format!("\"ZSTR\" at byte {start}")),
                        }
                    }
                    "nil" => {
                        self.nil = true;
                        Ok(Value::Word(word))
                    }
                    _ => lua_number(&word).map(Value::Word).ok_or_else(|| {
                        let shown: String = word.chars().take(24).collect();
                        format!("{shown:?} at byte {start}")
                    }),
                }
            }
            Some(c) => Err(format!("{:?} at byte {}", c as char, self.at)),
            None => Err("the text ends inside the table".into()),
        }
    }

    fn table(&mut self) -> std::result::Result<Value, String> {
        if self.depth == DEEPEST {
            return Err(format!("tables nested past {DEEPEST}, at byte {}", self.at));
        }
        self.depth += 1;
        let read = self.entries();
        self.depth -= 1;
        read
    }

    /// A table's entries, at its opening brace.
    fn entries(&mut self) -> std::result::Result<Value, String> {
        self.at += 1;
        let mut items = Vec::new();
        loop {
            self.space();
            if self.eat(b'}') {
                return Ok(Value::Table(items));
            }
            // `name = value`, `["key"] = value`, or a list's value.
            let mark = self.at;
            let key = if self.peek() == Some(b'[')
                && matches!(self.s.get(self.at + 1), Some(b'"' | b'\''))
            {
                self.at += 1;
                let q = self.s[self.at];
                self.at += 1;
                let key = self.quoted(q)?;
                self.space();
                if !self.eat(b']') {
                    return Err(format!("no ] after a key, at byte {}", self.at));
                }
                self.space();
                if !self.eat(b'=') {
                    return Err(format!("no = after a key, at byte {}", self.at));
                }
                Some(key)
            } else if let Some(name) = self.name() {
                self.space();
                if self.eat(b'=') {
                    Some(name)
                } else {
                    // A bare word in a list: `true`, say.
                    self.at = mark;
                    None
                }
            } else {
                None
            };
            self.named = self.strict
                && self.depth == 1
                && matches!(key.as_deref(), Some("title" | "internalName"));
            let value = self.value()?;
            // `Key = nil` is no key, to Lua; a list's nil keeps its
            // place, so the pairs after it stay paired.
            if !(self.strict && self.nil && key.is_some()) {
                items.push((key, value));
            }
            if self.strict {
                self.entries += 1;
                if self.entries > MOST_ENTRIES {
                    return Err(format!("more than {MOST_ENTRIES} entries"));
                }
            }
            self.space();
            if !self.eat(b',') && !self.eat(b';') {
                self.space();
                if !self.eat(b'}') {
                    return Err(format!("no , or }} at byte {}", self.at));
                }
                return Ok(Value::Table(items));
            }
        }
    }

    /// A quoted string's text, the opening quote read already.
    fn quoted(&mut self, q: u8) -> std::result::Result<String, String> {
        let mut out: Vec<u8> = Vec::new();
        loop {
            let Some(c) = self.peek() else {
                return Err("a string runs to the end".into());
            };
            self.at += 1;
            match c {
                c if c == q => break,
                b'\n' | b'\r' if self.strict => {
                    return Err(format!(
                        "a line ends inside a string, at byte {}",
                        self.at - 1
                    ));
                }
                b'\\' => {
                    let Some(e) = self.peek() else {
                        return Err("a string runs to the end".into());
                    };
                    self.at += 1;
                    match e {
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'a' => out.push(0x07),
                        b'b' => out.push(0x08),
                        b'f' => out.push(0x0c),
                        b'v' => out.push(0x0b),
                        b'\\' | b'"' | b'\'' => out.push(e),
                        // A backslash before a line's end is the line's
                        // end, `\r\n` one.
                        b'\n' | b'\r' => {
                            let pair = if e == b'\n' { b'\r' } else { b'\n' };
                            self.eat(pair);
                            out.push(b'\n');
                        }
                        b'0'..=b'9' => {
                            // Up to three digits, a byte.
                            let mut n = u32::from(e - b'0');
                            for _ in 0..2 {
                                match self.peek() {
                                    Some(d @ b'0'..=b'9') => {
                                        n = n * 10 + u32::from(d - b'0');
                                        self.at += 1;
                                    }
                                    _ => break,
                                }
                            }
                            if n > 255 && self.strict {
                                return Err(format!("an escape past 255, at byte {}", self.at));
                            }
                            out.push(n.min(255) as u8);
                        }
                        other if self.strict => {
                            return Err(format!(
                                "an escape {:?} at byte {}",
                                other as char,
                                self.at - 1
                            ));
                        }
                        other => out.push(other),
                    }
                }
                c => out.push(c),
            }
        }
        Ok(String::from_utf8_lossy(&out).into_owned())
    }

    /// At a `[`, a long bracket's opening (`[[`, `[=[`, ...) read, and
    /// its level, the `=` in it; none, and nothing read, for another
    /// `[` or one past [`LONGEST`].
    fn long_open(&mut self) -> Option<usize> {
        let mark = self.at;
        if !self.eat(b'[') {
            return None;
        }
        let mut level = 0;
        while self.eat(b'=') {
            level += 1;
        }
        if level <= LONGEST && self.eat(b'[') {
            Some(level)
        } else {
            self.at = mark;
            None
        }
    }

    /// Past the closing bracket of `level`, its opening read: what it
    /// holds; none, and nothing read, when no close comes.
    fn long_close(&mut self, level: usize) -> Option<std::ops::Range<usize>> {
        let start = self.at;
        let mut from = start;
        while let Some(off) = self.s[from..].iter().position(|&c| c == b']') {
            let close = from + off;
            let end = close + 1 + level;
            if self
                .s
                .get(close + 1..end)
                .is_some_and(|e| e.iter().all(|&c| c == b'='))
                && self.s.get(end) == Some(&b']')
            {
                self.at = end + 1;
                return Some(start..close);
            }
            from = close + 1;
        }
        None
    }

    /// A long string, `[[...]]` or `[==[...]==]`.
    fn long(&mut self) -> std::result::Result<String, String> {
        let Some(level) = self.long_open() else {
            return Err(format!("a [ that opens nothing, at byte {}", self.at));
        };
        let body = self
            .long_close(level)
            .ok_or("a long string runs to the end")?;
        // A newline straight after the opening is not part of it.
        let body = &self.s[body];
        let body = body
            .strip_prefix(b"\r\n")
            .or_else(|| body.strip_prefix(b"\n"))
            .unwrap_or(body);
        Ok(String::from_utf8_lossy(body).into_owned())
    }
}

/// A Lua number as written, decimal or hexadecimal, a minus before it
/// or not: as text [`finite`] reads, or none for a word that is no
/// number. One too large for a float is still a number, and reads as
/// absent.
fn lua_number(word: &str) -> Option<String> {
    let negative = word.starts_with('-');
    let digits = word.strip_prefix('-').unwrap_or(word);
    if let Some(hex) = digits
        .strip_prefix("0x")
        .or_else(|| digits.strip_prefix("0X"))
    {
        if hex.is_empty() || !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let v = hex.chars().fold(0f64, |v, c| {
            v * 16.0 + f64::from(c.to_digit(16).unwrap_or(0))
        });
        return Some(format!("{:e}", if negative { -v } else { v }));
    }
    let b = digits.as_bytes();
    let run = |i: usize| b[i..].iter().take_while(|c| c.is_ascii_digit()).count();
    let whole = run(0);
    let mut i = whole;
    let mut fraction = 0;
    if b.get(i) == Some(&b'.') {
        fraction = run(i + 1);
        i += 1 + fraction;
    }
    if whole + fraction == 0 {
        return None;
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        i += 1;
        if matches!(b.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        let exponent = run(i);
        if exponent == 0 {
            return None;
        }
        i += exponent;
    }
    (i == b.len()).then(|| word.to_string())
}

/// The `x-default` (or the first) text of an `rdf:Alt`.
fn alt_text<'a>(node: &roxmltree::Node<'a, 'a>) -> Option<&'a str> {
    let items: Vec<_> = node
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "li")
        .collect();
    items
        .iter()
        .find(|n| {
            n.attribute(("http://www.w3.org/XML/1998/namespace", "lang")) == Some("x-default")
        })
        .or(items.first())
        .and_then(|n| n.text())
        .map(str::trim)
}

/// A name or a group as Adobe writes a shipped one, a localization key
/// with its English after the last `=` (`$$$/AgPresets/Group=Portraits`):
/// the English alone, or nothing for a key without one. Any other
/// text as it is.
fn localized(text: &str) -> String {
    match text.strip_prefix("$$$/") {
        Some(key) => key
            .rsplit_once('=')
            .map_or("", |(_, t)| t)
            .trim()
            .to_string(),
        None => text.to_string(),
    }
}

/// The points of an `rdf:Seq` of "x, y" pairs on 0..255.
fn seq_points(node: &roxmltree::Node) -> Vec<Point> {
    node.descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "li")
        .filter_map(|n| n.text())
        .filter_map(|t| {
            let (x, y) = t.split_once(',')?;
            Some([finite(x)? / 255.0, finite(y)? / 255.0])
        })
        .collect()
}

/// A number, finite: `NaN` and `inf` parse as floats, and either
/// carried into an edit would write a sidecar that does not read back
/// (JSON has no word for them). One that is not finite is taken as
/// absent.
fn finite(text: &str) -> Option<f32> {
    text.trim().parse::<f32>().ok().filter(|v| v.is_finite())
}

/// The settings, mapped.
fn map(
    name: String,
    keys: &BTreeMap<String, String>,
    curves: &BTreeMap<String, Vec<Point>>,
    s: &Scales,
    offset: f32,
) -> Imported {
    let get = |k: &str| keys.get(k).map(String::as_str);
    let num = |k: &str| get(k).and_then(finite);
    // A key in either the current or the 2010 process's spelling.
    let either = |new: &str, old: &str| num(new).or_else(|| num(old));
    let mut edit = Edit::default();
    let mut sections = Vec::new();
    let mut unmapped = Vec::new();

    // Light: exposure in stops as it is, the rest scaled onto the
    // tone curve's shifts.
    let exposure = either("Exposure2012", "Exposure");
    // The 2010 process's Contrast is on a scale of its own (+25 is its
    // default, no contrast added): in settings of that process it is
    // named below rather than read as the 2012 slider. In later ones
    // that lack `Contrast2012`, which Adobe always writes there, it is
    // another writer's word for it and read as before.
    let old = old_process(keys, curves);
    let contrast = if old {
        num("Contrast2012")
    } else {
        either("Contrast2012", "Contrast")
    };
    let highlights = num("Highlights2012");
    let shadows = num("Shadows2012");
    let whites = num("Whites2012");
    let blacks = either("Blacks2012", "Blacks");
    // The body's offset moves the slider even when the settings leave
    // it alone: the picture lands where Lightroom's does either way.
    if [exposure, contrast, highlights, shadows, whites, blacks]
        .iter()
        .any(Option::is_some)
        || offset != 0.0
    {
        sections.push(Section::Light);
        edit.light.exposure = (exposure.unwrap_or(0.0) + offset).clamp(-5.0, 5.0);
        edit.light.tone.contrast =
            (1.0 + contrast.unwrap_or(0.0) / 100.0 * s.contrast).clamp(0.5, 2.0);
        edit.light.tone.highlights =
            (highlights.unwrap_or(0.0) / 100.0 * s.highlights).clamp(-2.0, 2.0);
        edit.light.tone.shadows = (shadows.unwrap_or(0.0) / 100.0 * s.shadows).clamp(-2.0, 2.0);
        edit.light.tone.whites = (whites.unwrap_or(0.0) / 100.0 * s.whites).clamp(-2.0, 2.0);
        edit.light.tone.blacks = (blacks.unwrap_or(0.0) / 100.0 * s.blacks).clamp(-0.3, 0.3);
    }

    // White balance: a named one at its kelvin, a custom one as it
    // is; a JPEG's offsets (small numbers) have no kelvin to give.
    if let Some(wb) = get("WhiteBalance") {
        let named = match wb {
            "As Shot" | "Auto" => Some(WhiteBalance::AsShot),
            "Daylight" | "Flash" => Some(custom(5500.0, 0.0)),
            "Cloudy" => Some(custom(6500.0, 0.0)),
            "Shade" => Some(custom(7500.0, 0.0)),
            "Tungsten" => Some(custom(2850.0, 0.0)),
            "Fluorescent" => Some(custom(3800.0, 0.0)),
            _ => None,
        };
        let chosen = named.or_else(|| {
            let temperature = num("Temperature")?;
            (1000.0..=50000.0).contains(&temperature).then(|| {
                // Lightroom's tint names the light, as ours does: a
                // positive tint is a green white point that renders
                // magenta.
                let tint = num("Tint").unwrap_or(0.0) / s.tint_per_duv;
                custom(
                    temperature.clamp(2000.0, 12000.0) as f64,
                    f64::from(tint.clamp(-0.05, 0.05)),
                )
            })
        });
        match chosen {
            Some(w) => {
                sections.push(Section::WhiteBalance);
                edit.white_balance = w;
            }
            None => unmapped.push("WhiteBalance".into()),
        }
    }

    // The point curves, 0..255 both ways, each point's departure from
    // the diagonal scaled.
    let curve = |names: [&str; 2]| {
        names
            .iter()
            .find_map(|n| curves.get(*n))
            .filter(|p| p.len() >= 2)
            .map(|p| {
                p.iter()
                    .map(|[x, y]| [*x, (x + (y - x) * s.curve).clamp(0.0, 1.0)])
                    .collect::<Vec<Point>>()
            })
    };
    let rgb = curve(["ToneCurvePV2012", "ToneCurve"]);
    let red = curve(["ToneCurvePV2012Red", "ToneCurveRed"]);
    let green = curve(["ToneCurvePV2012Green", "ToneCurveGreen"]);
    let blue = curve(["ToneCurvePV2012Blue", "ToneCurveBlue"]);
    // The parametric curve: the amounts ±100, the splits 0 to 100
    // along the axis.
    let amount = |k: &str| num(k).map(|v| (v / 100.0 * s.curve).clamp(-1.0, 1.0));
    let split = |k: &str| num(k).map(|v| (v / 100.0).clamp(0.0, 1.0));
    let parametric = [
        amount("ParametricHighlights"),
        amount("ParametricLights"),
        amount("ParametricDarks"),
        amount("ParametricShadows"),
        split("ParametricShadowSplit"),
        split("ParametricMidtoneSplit"),
        split("ParametricHighlightSplit"),
    ];
    if rgb.is_some()
        || red.is_some()
        || green.is_some()
        || blue.is_some()
        || parametric.iter().any(Option::is_some)
    {
        sections.push(Section::Curves);
        let p = &mut edit.curves.parametric;
        let [highlights, lights, darks, shadows, s0, s1, s2] = parametric;
        p.highlights = highlights.unwrap_or(0.0);
        p.lights = lights.unwrap_or(0.0);
        p.darks = darks.unwrap_or(0.0);
        p.shadows = shadows.unwrap_or(0.0);
        p.splits = [
            s0.unwrap_or(p.splits[0]),
            s1.unwrap_or(p.splits[1]),
            s2.unwrap_or(p.splits[2]),
        ];
        p.splits = p.ordered_splits();
        if let Some(p) = rgb {
            edit.curves.rgb = p;
        }
        if let Some(p) = red {
            edit.curves.red = p;
        }
        if let Some(p) = green {
            edit.curves.green = p;
        }
        if let Some(p) = blue {
            edit.curves.blue = p;
        }
    }

    // The mixer: Lightroom's eight bands are these eight.
    const LR_BANDS: [&str; BANDS] = [
        "Red", "Orange", "Yellow", "Green", "Aqua", "Blue", "Purple", "Magenta",
    ];
    let grey = get("ConvertToGrayscale").is_some_and(|v| v.eq_ignore_ascii_case("true"))
        || get("Treatment").is_some_and(|v| v.eq_ignore_ascii_case("Black & White"));
    let mut mixer_touched = false;
    for (i, band) in LR_BANDS.iter().enumerate() {
        if let Some(h) = num(&format!("HueAdjustment{band}")) {
            edit.mixer.hue[i] = (h / 100.0 * 30.0).clamp(-30.0, 30.0);
            mixer_touched = true;
        }
        if let Some(v) = num(&format!("SaturationAdjustment{band}")) {
            edit.mixer.saturation[i] = (v / 100.0 * s.mixer_saturation).clamp(-1.0, 1.0);
            mixer_touched = true;
        }
        if let Some(l) = num(&format!("LuminanceAdjustment{band}")) {
            edit.mixer.luminance[i] = (l / 100.0 * s.mixer_luminance).clamp(-1.0, 1.0);
            mixer_touched = true;
        }
        // GrayMixerRed..GrayMixerMagenta are the black and white
        // section's eight weights, band for band, ±100 to ±1. Only
        // when the conversion is asked for: Lightroom leaves the grey
        // mix in a color preset's file, and a preset that carried
        // the section with its switch off would turn a mono picture
        // back to color when laid over it.
        if grey && let Some(g) = num(&format!("GrayMixer{band}")) {
            edit.bw.weights[i] = (g / 100.0).clamp(-1.0, 1.0);
        }
    }
    if mixer_touched {
        sections.push(Section::Mixer);
    }
    if grey {
        sections.push(Section::BlackWhite);
        edit.bw.enabled = true;
    }

    // Vibrance and Saturation land on the global color, not the
    // mixer's bands.
    let vibrance = num("Vibrance");
    let saturation = num("Saturation");
    if vibrance.is_some() || saturation.is_some() {
        sections.push(Section::Color);
        edit.color.vibrance = (vibrance.unwrap_or(0.0) / 100.0 * s.vibrance).clamp(-1.0, 1.0);
        edit.color.saturation = (saturation.unwrap_or(0.0) / 100.0 * s.saturation).clamp(-1.0, 1.0);
    }

    // Color grading: the split toning keys are the shadows' and the
    // highlights' wheels, the color grade's the mid-tones'.
    let grading = s.grading;
    let wheel = |hue: &str, sat: &str| -> Option<Wheel> {
        let h = num(hue);
        let s = num(sat);
        let saturation = (s.unwrap_or(0.0) / 100.0 * grading).clamp(0.0, 1.0);
        (h.is_some() || s.is_some()).then(|| {
            // A wheel at nothing is the default, whatever its hue.
            if saturation == 0.0 {
                Wheel::default()
            } else {
                Wheel {
                    hue: oklab_hue(h.unwrap_or(0.0)),
                    saturation,
                }
            }
        })
    };
    let shadows = wheel("SplitToningShadowHue", "SplitToningShadowSaturation")
        .or_else(|| wheel("ColorGradeShadowHue", "ColorGradeShadowSat"));
    let midtones = wheel("ColorGradeMidtoneHue", "ColorGradeMidtoneSat");
    let highlights = wheel("SplitToningHighlightHue", "SplitToningHighlightSaturation")
        .or_else(|| wheel("ColorGradeHighlightHue", "ColorGradeHighlightSat"));
    let balance = num("SplitToningBalance");
    if shadows.is_some() || midtones.is_some() || highlights.is_some() || balance.is_some() {
        sections.push(Section::Grading);
        edit.grading.shadows = shadows.unwrap_or_default();
        edit.grading.midtones = midtones.unwrap_or_default();
        edit.grading.highlights = highlights.unwrap_or_default();
        edit.grading.balance = (balance.unwrap_or(0.0) / 100.0).clamp(-1.0, 1.0);
    }

    // Texture and Clarity: ±100 onto ±1 of the local contrast, whose
    // scales are chosen to land about where Lightroom's do.
    // `Clarity2012` is the current one; the older `Clarity` stands in
    // for a file that has only that. Dehaze: ±100 onto ±1, the same
    // dark channel idea at about the same reach. The three are the
    // Detail section.
    let texture = num("Texture");
    let clarity = num("Clarity2012").or_else(|| num("Clarity"));
    let dehaze = num("Dehaze");
    if texture.is_some() || clarity.is_some() || dehaze.is_some() {
        sections.push(Section::Detail);
        edit.detail.texture = (texture.unwrap_or(0.0) / 100.0).clamp(-1.0, 1.0);
        edit.detail.clarity = (clarity.unwrap_or(0.0) / 100.0).clamp(-1.0, 1.0);
        edit.detail.dehaze = (dehaze.unwrap_or(0.0) / 100.0).clamp(-1.0, 1.0);
    }

    // Sharpening: Lightroom's is an unsharp mask, this a deconvolution
    // with its own radius; the switch is what crosses.
    if let Some(amount) = num("Sharpness") {
        sections.push(Section::Sharpen);
        edit.sharpen.enabled = amount > 0.0;
    }

    // Noise: the luminance slider onto the profiled denoiser.
    if let Some(l) = num("LuminanceSmoothing") {
        sections.push(Section::Noise);
        edit.noise.profiled = l > 0.0;
        if l > 0.0 {
            edit.noise.strength = (l / 100.0 * 2.0).clamp(greycard_edit::Noise::STRENGTH_MIN, 2.0);
        }
    }

    // The post-crop vignette; the lens vignette is the profile's.
    let v_amount = num("PostCropVignetteAmount");
    if v_amount.is_some() {
        sections.push(Section::Vignette);
        edit.vignette.amount = (v_amount.unwrap_or(0.0) / 100.0 * 2.0).clamp(-2.0, 2.0);
        edit.vignette.midpoint =
            (num("PostCropVignetteMidpoint").unwrap_or(50.0) / 100.0).clamp(0.0, 1.0);
        edit.vignette.feather =
            (num("PostCropVignetteFeather").unwrap_or(50.0) / 100.0).clamp(0.0, 1.0);
        edit.vignette.roundness =
            (num("PostCropVignetteRoundness").unwrap_or(0.0) / 100.0).clamp(-1.0, 1.0);
        // Its style: Highlight Priority (1) keeps a bright edge bright,
        // as our scene falloff does; Color Priority (2) and Paint
        // Overlay (3) darken the picture as shown. None said is the
        // scene, as before the style was read.
        edit.vignette.place = match num("PostCropVignetteStyle") {
            Some(s) if s == 2.0 || s == 3.0 => greycard_edit::vignette::Place::Display,
            _ => greycard_edit::vignette::Place::Scene,
        };
    }

    // Grain: Lightroom's size 25 is about this engine's default cell;
    // its Roughness (`GrainFrequency`, 0 to 100, 50 by default) is ours
    // on the same scale, its default ours.
    if let Some(amount) = num("GrainAmount") {
        sections.push(Section::Grain);
        edit.grain.amount = (amount / 100.0).clamp(0.0, 1.0);
        edit.grain.size = (num("GrainSize").unwrap_or(25.0) / 50.0).clamp(0.1, 2.0);
        edit.grain.roughness = (num("GrainFrequency").unwrap_or(50.0) / 100.0).clamp(0.0, 1.0);
    }

    // The lens: the profile's switch and the manual distortion, whose
    // positive corrects a barrel there and whose negative does here.
    let profile = num("LensProfileEnable");
    let manual = num("LensManualDistortionAmount");
    if profile.is_some() || manual.is_some() {
        sections.push(Section::Lens);
        if let Some(p) = profile {
            edit.lens.profile = p != 0.0;
        }
        edit.lens.manual = (-manual.unwrap_or(0.0) / 100.0 * 0.2).clamp(-0.5, 0.5);
    }

    // What was set and has no place here.
    const NO_PLACE: &[&str] = &[
        "ColorNoiseReduction",
        "DefringePurpleAmount",
        "DefringeGreenAmount",
        "ColorGradeGlobalSat",
        "RedHue",
        "RedSaturation",
        "GreenHue",
        "GreenSaturation",
        "BlueHue",
        "BlueSaturation",
        "ShadowTint",
    ];
    for k in NO_PLACE {
        if num(k).is_some_and(|v| v != 0.0) {
            unmapped.push(k.to_string());
        }
    }
    // The Transform: the Upright's mode and the sliders, each off its
    // own rest (the scale's is 100). Named here, where the settings are
    // all there is: a preset's Upright is a mode for Lightroom to solve
    // on each frame, and the sliders' transform is by the frame's size
    // and focal length. A frame's own are carried with its crop
    // ([`crop::crop_and_transform_onto`]), and the caller takes their names off
    // ([`transform::is_transform_key`]).
    if num("PerspectiveUpright").is_some_and(|v| v != 0.0) {
        unmapped.push("PerspectiveUpright".to_string());
    }
    for (k, rest) in transform::SLIDERS {
        if num(k).is_some_and(|v| v != rest as f32) {
            unmapped.push(k.to_string());
        }
    }
    // The 2003 and 2010 processes' tone sliders, which mean other
    // things than the 2012 ones and have no counterpart here: named
    // when set off their defaults. Read only for settings of those
    // processes: a later file can carry them at their defaults, inert.
    if old {
        for (k, default) in [
            ("Brightness", 50.0),
            ("Contrast", 25.0),
            ("HighlightRecovery", 0.0),
            ("FillLight", 0.0),
            // Its blacks.
            ("Shadows", 5.0),
        ] {
            if num(k).is_some_and(|v| v != default) {
                unmapped.push(k.to_string());
            }
        }
    }
    // The crop is the frame's, not a preset's. An XMP says so with
    // `HasCrop`; a catalog's table has the edges only when cropped. A
    // crop whose keys do not read is named too: it is not carried.
    let cropped = get("HasCrop").is_some_and(|v| v.eq_ignore_ascii_case("true"))
        || crop::Crop::unreadable(keys)
        || num("CropAngle").is_some_and(|a| a != 0.0)
        || num("CropLeft").is_some_and(|v| v > 0.0)
        || num("CropTop").is_some_and(|v| v > 0.0)
        || num("CropRight").is_some_and(|v| v < 1.0)
        || num("CropBottom").is_some_and(|v| v < 1.0);
    if cropped {
        unmapped.push("crop".into());
    }
    // A catalog's tables of their own, named when they hold anything.
    for (k, what) in [
        ("RetouchAreas", "spots"),
        ("FilterList", "Enhance"),
        ("LensBlur", "lens blur"),
    ] {
        if keys.contains_key(k) {
            unmapped.push(what.into());
        }
    }
    if let Some(look) = get("CameraProfile").filter(|p| !p.starts_with("Adobe") && !p.is_empty()) {
        unmapped.push(format!("CameraProfile {look}"));
    }
    if keys
        .keys()
        .any(|k| k.starts_with("MaskGroupBasedCorrections"))
        || keys
            .keys()
            .any(|k| k.starts_with("CircularGradientBasedCorrections"))
        || keys
            .keys()
            .any(|k| k.starts_with("GradientBasedCorrections"))
        || keys.keys().any(|k| k.starts_with("PaintBasedCorrections"))
    {
        unmapped.push("masks".into());
    }

    let preset = Preset::from_edit(&name, &edit, &sections);
    Imported {
        preset,
        unmapped,
        offset,
        group: None,
    }
}

/// The process version from which the sliders are the current ones:
/// Camera Raw's 2012 process, 6.7 (6.6 was Camera Raw 6.6, of
/// Lightroom 3.6, the 2010 process still). Settings from before it, the
/// 2003 and 2010 processes, carry sliders of other meanings.
pub const PROCESS_2012: f32 = 6.7;

/// Whether settings are of the 2003 or 2010 process: a
/// `ProcessVersion` before [`PROCESS_2012`], or, with none, no key or
/// curve of the 2012 process's (`Exposure2012`, `ToneCurvePV2012Red`).
fn old_process(keys: &BTreeMap<String, String>, curves: &BTreeMap<String, Vec<Point>>) -> bool {
    match keys.get("ProcessVersion").and_then(|v| finite(v)) {
        Some(v) => v < PROCESS_2012,
        None => !keys.keys().chain(curves.keys()).any(|k| k.contains("2012")),
    }
}

fn custom(temperature: f64, tint: f64) -> WhiteBalance {
    WhiteBalance::Custom { temperature, tint }
}

/// The Oklab hue, in degrees, of a Lightroom hue: an HSL hue angle
/// taken as the fully saturated sRGB color of that angle.
pub fn oklab_hue(hsl_degrees: f32) -> f32 {
    let h = hsl_degrees.rem_euclid(360.0) / 60.0;
    let x = 1.0 - (h % 2.0 - 1.0).abs();
    let (r, g, b) = match h as u32 {
        0 => (1.0, x, 0.0),
        1 => (x, 1.0, 0.0),
        2 => (0.0, 1.0, x),
        3 => (0.0, x, 1.0),
        4 => (x, 0.0, 1.0),
        _ => (1.0, 0.0, x),
    };
    let lin = |c: f32| {
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let (r, g, b) = (lin(r), lin(g), lin(b));
    // Björn Ottosson's Oklab, from linear sRGB.
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    let a = 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s;
    let bb = 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s;
    bb.atan2(a).to_degrees().rem_euclid(360.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use greycard_edit::preset::Section;

    const SAMPLE: &str = r#"<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/" x:xmptk="Adobe XMP Core 7.0-c000">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/"
   crs:PresetType="Normal"
   crs:Version="15.0"
   crs:ProcessVersion="11.0"
   crs:WhiteBalance="Custom"
   crs:Temperature="4800"
   crs:Tint="+15"
   crs:Exposure2012="+0.50"
   crs:Contrast2012="+20"
   crs:Highlights2012="-40"
   crs:Shadows2012="+30"
   crs:Whites2012="+10"
   crs:Blacks2012="-25"
   crs:Texture="+10"
   crs:Clarity2012="-35"
   crs:Dehaze="0"
   crs:Vibrance="+20"
   crs:Saturation="-10"
   crs:HueAdjustmentRed="0"
   crs:HueAdjustmentOrange="-10"
   crs:SaturationAdjustmentBlue="+30"
   crs:LuminanceAdjustmentGreen="-50"
   crs:SplitToningShadowHue="220"
   crs:SplitToningShadowSaturation="20"
   crs:SplitToningHighlightHue="45"
   crs:SplitToningHighlightSaturation="10"
   crs:SplitToningBalance="+25"
   crs:ColorGradeMidtoneHue="0"
   crs:ColorGradeMidtoneSat="0"
   crs:Sharpness="40"
   crs:LuminanceSmoothing="25"
   crs:ColorNoiseReduction="25"
   crs:PostCropVignetteAmount="-30"
   crs:PostCropVignetteMidpoint="40"
   crs:PostCropVignetteFeather="60"
   crs:PostCropVignetteRoundness="+20"
   crs:GrainAmount="30"
   crs:GrainSize="40"
   crs:GrainFrequency="70"
   crs:LensProfileEnable="1"
   crs:LensManualDistortionAmount="+10"
   crs:ToneCurveName2012="Custom"
   crs:ParametricShadows="-15"
   crs:ParametricDarks="0"
   crs:ParametricLights="+20"
   crs:ParametricHighlights="-30"
   crs:ParametricShadowSplit="20"
   crs:ParametricMidtoneSplit="50"
   crs:ParametricHighlightSplit="80"
   crs:CameraProfile="Adobe Color"
   crs:HasSettings="True">
   <crs:Name>
    <rdf:Alt>
     <rdf:li xml:lang="x-default">Warm Film</rdf:li>
    </rdf:Alt>
   </crs:Name>
   <crs:Group>
    <rdf:Alt>
     <rdf:li xml:lang="x-default">Mine</rdf:li>
    </rdf:Alt>
   </crs:Group>
   <crs:ToneCurvePV2012>
    <rdf:Seq>
     <rdf:li>0, 10</rdf:li>
     <rdf:li>128, 120</rdf:li>
     <rdf:li>255, 245</rdf:li>
    </rdf:Seq>
   </crs:ToneCurvePV2012>
   <crs:ToneCurvePV2012Red>
    <rdf:Seq>
     <rdf:li>0, 0</rdf:li>
     <rdf:li>255, 255</rdf:li>
    </rdf:Seq>
   </crs:ToneCurvePV2012Red>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>
<?xpacket end="w"?>"#;

    #[test]
    fn a_lightroom_preset_comes_across() {
        let Imported {
            preset, unmapped, ..
        } = read(SAMPLE, "file").unwrap();
        assert_eq!(preset.name, "Warm Film");
        assert_eq!(read(SAMPLE, "file").unwrap().group.as_deref(), Some("Mine"));
        assert_eq!(
            localized("$$$/AgSettingNames/Name=Soft Portrait"),
            "Soft Portrait"
        );
        assert_eq!(localized("$$$/NoEnglish"), "");
        assert_eq!(localized("Mine"), "Mine");
        assert_eq!(
            preset.sections,
            vec![
                Section::WhiteBalance,
                Section::Light,
                Section::Color,
                Section::Curves,
                Section::Mixer,
                Section::Grading,
                Section::Noise,
                Section::Lens,
                Section::Detail,
                Section::Sharpen,
                Section::Vignette,
                Section::Grain,
            ]
        );
        let e = &preset.edit;
        assert_eq!(e.light.exposure, 0.5);
        assert!((e.light.tone.contrast - 1.1).abs() < 1e-6);
        assert!((e.light.tone.highlights + 0.8).abs() < 1e-6);
        assert!((e.light.tone.shadows - 0.3 * Scales::DEFAULT.shadows).abs() < 1e-6);
        assert!((e.light.tone.whites - 0.075).abs() < 1e-6);
        assert!((e.light.tone.blacks + 0.075).abs() < 1e-6);
        match e.white_balance {
            WhiteBalance::Custom { temperature, tint } => {
                assert_eq!(temperature, 4800.0);
                assert!((tint - 0.005).abs() < 1e-6, "a green light is positive Duv");
            }
            _ => panic!("custom"),
        }
        assert_eq!(e.curves.rgb.len(), 3);
        assert!((e.curves.rgb[1][0] - 128.0 / 255.0).abs() < 1e-6);
        assert!((e.curves.rgb[2][1] - 245.0 / 255.0).abs() < 1e-6);
        assert_eq!(e.curves.green, greycard_edit::curve::identity());
        let p = &e.curves.parametric;
        assert!((p.shadows + 0.15).abs() < 1e-6);
        assert_eq!(p.darks, 0.0);
        assert!((p.lights - 0.2).abs() < 1e-6);
        assert!((p.highlights + 0.3).abs() < 1e-6);
        assert_eq!(p.splits, [0.2, 0.5, 0.8]);
        // Orange's hue, blue's saturation band alone, green's
        // luminance; vibrance and saturation land on the color instead.
        assert!((e.mixer.hue[1] + 3.0).abs() < 1e-6);
        assert!((e.mixer.saturation[5] - 0.3).abs() < 1e-6);
        assert!((e.mixer.saturation[0] - 0.0).abs() < 1e-6);
        assert!((e.mixer.luminance[3] + 0.5).abs() < 1e-6);
        assert!((e.color.vibrance - 0.2).abs() < 1e-6);
        assert!((e.color.saturation + 0.1).abs() < 1e-6);
        let g = Scales::DEFAULT.grading;
        assert!((e.grading.shadows.saturation - 0.2 * g).abs() < 1e-6);
        assert!((e.grading.highlights.saturation - 0.1 * g).abs() < 1e-6);
        assert_eq!(e.grading.midtones, Wheel::default());
        assert!((e.grading.balance - 0.25).abs() < 1e-6);
        // Hue 220 is a blue; 45 an orange.
        assert!(
            (240.0..290.0).contains(&e.grading.shadows.hue),
            "{}",
            e.grading.shadows.hue
        );
        assert!(
            (40.0..90.0).contains(&e.grading.highlights.hue),
            "{}",
            e.grading.highlights.hue
        );
        assert!(e.detail.enabled);
        assert!((e.detail.texture - 0.1).abs() < 1e-6);
        assert!((e.detail.clarity + 0.35).abs() < 1e-6);
        assert!(e.sharpen.enabled);
        assert!(e.noise.profiled);
        assert!((e.noise.strength - 0.5).abs() < 1e-6);
        assert!((e.vignette.amount + 0.6).abs() < 1e-6);
        assert!((e.vignette.midpoint - 0.4).abs() < 1e-6);
        assert!((e.vignette.feather - 0.6).abs() < 1e-6);
        assert!((e.vignette.roundness - 0.2).abs() < 1e-6);
        assert!((e.grain.amount - 0.3).abs() < 1e-6);
        assert!((e.grain.size - 0.8).abs() < 1e-6);
        assert!((e.grain.roughness - 0.7).abs() < 1e-6);
        assert!(e.lens.profile);
        assert!((e.lens.manual + 0.02).abs() < 1e-6);
        assert_eq!(unmapped, vec!["ColorNoiseReduction"]);
        // Not touched: the demosaic and the geometry are not a preset's.
        assert_eq!(e.demosaic, greycard_edit::Demosaic::default());
        assert_eq!(e.geometry, greycard_edit::Geometry::default());
        // And it writes and reads as a preset of this engine's.
        assert_eq!(Preset::from_json(&preset.to_json()).unwrap(), preset);
    }

    /// A light Luminance comes in as a light Strength, down to the
    /// slider's lowest, rather than floored where the slider once began.
    #[test]
    fn a_light_luminance_smoothing_is_a_light_strength() {
        for (l, want) in [("10", 0.2f32), ("2", greycard_edit::Noise::STRENGTH_MIN)] {
            let xml = SAMPLE.replace(
                "crs:LuminanceSmoothing=\"25\"",
                &format!("crs:LuminanceSmoothing=\"{l}\""),
            );
            let e = read(&xml, "file").unwrap().preset.edit;
            assert!(e.noise.profiled);
            assert!(
                (e.noise.strength - want).abs() < 1e-6,
                "{l}: {}",
                e.noise.strength
            );
        }
    }

    #[test]
    fn a_black_and_white_preset_turns_the_section_on() {
        let xml = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
          <rdf:Description xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/"
            crs:ConvertToGrayscale="True" crs:GrayMixerRed="+40" crs:GrayMixerBlue="-60"
            crs:Exposure2012="0.00"/></rdf:RDF></x:xmpmeta>"#;
        let Imported { preset, .. } = read(xml, "Mono").unwrap();
        assert_eq!(preset.name, "Mono", "the fallback when the file gives none");
        assert_eq!(preset.sections, vec![Section::Light, Section::BlackWhite]);
        // The mixer is left alone: the grey is the section's now.
        assert_eq!(preset.edit.mixer, greycard_edit::Mixer::default());
        assert!(preset.edit.bw.enabled);
        assert!((preset.edit.bw.weights[0] - 0.4).abs() < 1e-6);
        assert!((preset.edit.bw.weights[5] + 0.6).abs() < 1e-6);
        // The same keys without the conversion asked for are a color
        // preset with a stale grey mix in the file: the section is not
        // carried at all, so laying it over a mono picture leaves that
        // picture mono.
        let color = xml.replace(r#"crs:ConvertToGrayscale="True""#, "");
        let Imported { preset, .. } = read(&color, "Color").unwrap();
        assert_eq!(preset.sections, vec![Section::Light]);
        assert_eq!(preset.edit.bw, greycard_edit::BlackWhite::OFF);
    }

    #[test]
    fn keys_as_elements_and_named_whites_read_too() {
        let xml = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
          <rdf:Description xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/">
            <crs:WhiteBalance>Tungsten</crs:WhiteBalance>
            <crs:Exposure>-1.0</crs:Exposure>
            <crs:Sharpness>0</crs:Sharpness>
          </rdf:Description></rdf:RDF></x:xmpmeta>"#;
        let Imported {
            preset, unmapped, ..
        } = read(xml, "x").unwrap();
        assert!(
            matches!(preset.edit.white_balance, WhiteBalance::Custom { temperature, .. } if temperature == 2850.0)
        );
        assert_eq!(preset.edit.light.exposure, -1.0);
        assert!(!preset.edit.sharpen.enabled);
        assert!(unmapped.is_empty());
        // A JPEG preset's white is an offset with no kelvin in it.
        let xml = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
          <rdf:Description xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/"
            crs:WhiteBalance="Custom" crs:Temperature="+12" crs:Tint="0"/></rdf:RDF></x:xmpmeta>"#;
        let Imported {
            preset, unmapped, ..
        } = read(xml, "x").unwrap();
        assert!(preset.sections.is_empty());
        assert_eq!(unmapped, vec!["WhiteBalance"]);
    }

    /// A profile's look, as Lightroom writes one into every sidecar for
    /// its default profile, keeps the profile's own settings in a
    /// description inside the look's. They are not the picture's: the
    /// picture's curve and profile are the top level's, and the look's
    /// later ones do not take their place. Found by the review of the
    /// fuzzing branch.
    #[test]
    fn a_profiles_look_is_not_the_pictures_settings() {
        let xml = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
          <rdf:Description rdf:about="" xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/"
            crs:Exposure2012="+0.5" crs:CameraProfile="Camera Faithful">
           <crs:ToneCurvePV2012>
            <rdf:Seq><rdf:li>0, 0</rdf:li><rdf:li>128, 160</rdf:li><rdf:li>255, 255</rdf:li></rdf:Seq>
           </crs:ToneCurvePV2012>
           <crs:Look>
            <rdf:Description crs:Name="Adobe Standard" crs:Amount="1">
             <crs:Parameters>
              <rdf:Description crs:Version="15.0" crs:ProcessVersion="11.0"
                crs:ConvertToGrayscale="False" crs:CameraProfile="Adobe Standard">
               <crs:ToneCurvePV2012>
                <rdf:Seq>
                 <rdf:li>0, 0</rdf:li><rdf:li>22, 16</rdf:li><rdf:li>40, 35</rdf:li>
                 <rdf:li>127, 127</rdf:li><rdf:li>224, 230</rdf:li><rdf:li>240, 246</rdf:li>
                 <rdf:li>255, 255</rdf:li>
                </rdf:Seq>
               </crs:ToneCurvePV2012>
              </rdf:Description>
             </crs:Parameters>
            </rdf:Description>
           </crs:Look>
          </rdf:Description></rdf:RDF></x:xmpmeta>"#;
        let Imported {
            preset, unmapped, ..
        } = read(xml, "x").unwrap();
        assert_eq!(
            preset.edit.curves.rgb,
            vec![[0.0, 0.0], [128.0 / 255.0, 160.0 / 255.0], [1.0, 1.0]]
        );
        assert_eq!(preset.edit.light.exposure, 0.5);
        assert!(
            unmapped
                .iter()
                .any(|u| u == "CameraProfile Camera Faithful"),
            "{unmapped:?}"
        );
    }

    /// A preset's masks and spots are structures in its XMP, not
    /// values: named among what did not come across, as a catalog's
    /// are, and an empty list of them is nothing to name.
    #[test]
    fn an_xmp_presets_masks_and_spots_are_named() {
        let xml = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
          <rdf:Description xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/" crs:Exposure2012="+0.5">
            <crs:MaskGroupBasedCorrections>
              <rdf:Seq><rdf:li rdf:parseType="Resource"><crs:What>Correction</crs:What></rdf:li></rdf:Seq>
            </crs:MaskGroupBasedCorrections>
            <crs:RetouchAreas><rdf:Seq><rdf:li>x</rdf:li></rdf:Seq></crs:RetouchAreas>
            <crs:PaintBasedCorrections><rdf:Seq/></crs:PaintBasedCorrections>
          </rdf:Description></rdf:RDF></x:xmpmeta>"#;
        let Imported {
            preset, unmapped, ..
        } = read(xml, "x").unwrap();
        assert_eq!(preset.edit.light.exposure, 0.5);
        assert_eq!(unmapped, vec!["spots", "masks"]);
        // Only an empty list: nothing.
        let xml = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
          <rdf:Description xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/" crs:Exposure2012="+0.5">
            <crs:PaintBasedCorrections><rdf:Seq/></crs:PaintBasedCorrections>
          </rdf:Description></rdf:RDF></x:xmpmeta>"#;
        assert!(read(xml, "x").unwrap().unmapped.is_empty());
    }

    #[test]
    fn a_catalog_table_reads_as_lightroom_writes_it() {
        let text = "s = { Name = \"x\",\n\
            Quoted = \"a \\\"b\\\"\\n\\065\",\n\
            [\"Odd key\"] = -1.5e-1,\n\
            Long = [==[one]]\ntwo]==],\n\
            Flag = true,\n\
            Nothing = nil,\n\
            List = { 1, \"two\", { Deep = false } },\n\
            Empty = {  },\n\
            }\n";
        let items = parse_table(text).unwrap();
        let get = |k: &str| {
            items
                .iter()
                .find(|(key, _)| key.as_deref() == Some(k))
                .map(|(_, v)| v)
        };
        let word = |w: &str| Value::Word(w.to_string());
        assert_eq!(get("Name"), Some(&word("x")));
        assert_eq!(get("Quoted"), Some(&word("a \"b\"\nA")));
        assert_eq!(get("Odd key"), Some(&word("-1.5e-1")));
        assert_eq!(get("Long"), Some(&word("one]]\ntwo")));
        assert_eq!(get("Flag"), Some(&word("true")));
        assert_eq!(get("Nothing"), Some(&word("nil")));
        assert_eq!(
            get("List"),
            Some(&Value::Table(vec![
                (None, word("1")),
                (None, word("two")),
                (
                    None,
                    Value::Table(vec![(Some("Deep".into()), word("false"))])
                ),
            ]))
        );
        assert_eq!(get("Empty"), Some(&Value::Table(Vec::new())));
        // The bare table reads too; what is not one is refused.
        assert_eq!(parse_table("{ a = 1 }").unwrap().len(), 1);
        assert!(parse_table("s = { a = 1").is_err());
        assert!(parse_table("s = { a = \"open }").is_err());
        assert!(parse_table("s = { a = 1 } extra").is_err());
        assert!(parse_table("s = 3").is_err());
        // Nesting past reason is refused rather than run the stack out.
        let deep = format!("s = {}{}", "{ ".repeat(100_000), "}".repeat(100_000));
        assert!(parse_table(&deep).unwrap_err().contains("nested"));
    }

    /// The post-crop vignette's style picks where it acts, in an XMP
    /// and in a catalog's table alike: Highlight Priority the scene,
    /// Color Priority and Paint Overlay the display, none said the
    /// scene.
    #[test]
    fn the_vignette_style_picks_where_it_acts() {
        use greycard_edit::vignette::Place;
        for (style, place) in [
            (None, Place::Scene),
            (Some(1), Place::Scene),
            (Some(2), Place::Display),
            (Some(3), Place::Display),
        ] {
            let attr = style.map_or(String::new(), |s| {
                format!("crs:PostCropVignetteStyle=\"{s}\"\n   ")
            });
            let xmp = SAMPLE.replace(
                "crs:PostCropVignetteAmount=\"-30\"",
                &format!("{attr}crs:PostCropVignetteAmount=\"-30\""),
            );
            assert_eq!(xmp.contains("PostCropVignetteStyle"), style.is_some());
            let e = read(&xmp, "file").unwrap().preset.edit;
            assert_eq!(e.vignette.place, place, "XMP, style {style:?}");
            let entry = style.map_or(String::new(), |s| format!("PostCropVignetteStyle = {s},\n"));
            let table = format!("s = {{ PostCropVignetteAmount = -30,\n{entry}}}\n");
            let imported = read_table(&table, "x").unwrap();
            assert_eq!(
                imported.preset.edit.vignette.place, place,
                "table, style {style:?}"
            );
            assert!(imported.unmapped.is_empty(), "{:?}", imported.unmapped);
        }
    }

    #[test]
    fn the_transform_is_named_by_each_key_off_its_rest() {
        // As Lightroom writes a frame nobody transformed: nothing named.
        let rest = "s = { PerspectiveUpright = 0, PerspectiveVertical = 0, \
            PerspectiveHorizontal = 0, PerspectiveRotate = 0, PerspectiveAspect = 0, \
            PerspectiveScale = 100, PerspectiveX = 0, PerspectiveY = 0, \
            UprightTransformCount = 6, UprightVersion = 151388160, \
            UprightCenterNormX = 0.5, UprightFocalLength35mm = 35 }";
        assert_eq!(read_table(rest, "").unwrap().unmapped, Vec::<String>::new());
        // The sliders, the scale against its rest of 100; a mode, which
        // a preset can only ask Lightroom to solve.
        let moved = "s = { PerspectiveUpright = 5, PerspectiveVertical = 16, \
            PerspectiveHorizontal = -56, PerspectiveRotate = 0.5, PerspectiveAspect = -3, \
            PerspectiveScale = 114, PerspectiveX = 1.5, PerspectiveY = -2, \
            UprightTransform_5 = \"1,0,0.01,0,1,0,0,0,1\" }";
        assert_eq!(
            read_table(moved, "").unwrap().unmapped,
            [
                "PerspectiveUpright",
                "PerspectiveVertical",
                "PerspectiveHorizontal",
                "PerspectiveRotate",
                "PerspectiveAspect",
                "PerspectiveScale",
                "PerspectiveX",
                "PerspectiveY",
            ]
        );
    }

    #[test]
    fn a_catalog_table_maps_as_the_xmp_does_and_names_its_tables() {
        let text = "s = { Exposure2012 = 0.5,\n\
            Contrast2012 = 20,\n\
            WhiteBalance = \"Custom\",\n\
            Temperature = 4800,\n\
            Tint = 15,\n\
            ConvertToGrayscale = false,\n\
            CropLeft = 0.05,\n\
            CropAngle = 1.2,\n\
            ToneCurvePV2012 = { 0,\n10,\n128,\n120,\n255,\n245 },\n\
            MaskGroupBasedCorrections = { { What = \"Correction\" } },\n\
            RetouchAreas = { { SpotType = \"heal\" } },\n\
            FilterList = { Filters = { { Name = \"Enhance\" } } },\n\
            LensBlur = {  },\n\
            }\n";
        let Imported {
            preset, unmapped, ..
        } = read_table(text, "From the catalog").unwrap();
        assert_eq!(preset.name, "From the catalog");
        let e = &preset.edit;
        assert_eq!(e.light.exposure, 0.5);
        assert!((e.light.tone.contrast - 1.1).abs() < 1e-6);
        assert!(
            matches!(e.white_balance, WhiteBalance::Custom { temperature, .. } if temperature == 4800.0)
        );
        assert_eq!(e.curves.rgb.len(), 3);
        assert!((e.curves.rgb[2][1] - 245.0 / 255.0).abs() < 1e-6);
        assert!(!e.bw.enabled);
        // The crop, the masks, the spots and the Enhance named; an empty
        // lens blur is nothing.
        for what in ["crop", "masks", "spots", "Enhance"] {
            assert!(unmapped.iter().any(|u| u == what), "{what}: {unmapped:?}");
        }
        assert!(!unmapped.iter().any(|u| u == "lens blur"));
        assert!(read_table("s = { }", "x").is_err());
        assert!(read_table("not a table", "x").is_err());
    }

    /// An imported frame lands where it did before the bodies had
    /// baselines of their own: the baseline its develop now starts from
    /// and the offset the import puts on the slider add up to the 0.8
    /// stops every body started from and Lightroom's measured offset,
    /// for every body measured. A GFX frame at Lightroom's zero renders
    /// at the same stops over the scene as it did.
    #[test]
    fn an_imported_frame_lands_where_it_did_before_the_baselines() {
        for (body, measured) in BODY_OFFSETS {
            let now = greycard_edit::baseline::for_body(Some(body)) + body_offset(Some(body));
            let before = greycard_edit::baseline::BEFORE_BODIES + measured;
            assert!(
                (now - before).abs() < 1e-6,
                "{body}: {now} against {before}"
            );
        }
        let gfx = "Fujifilm GFX 100S II";
        let at_zero = read_table_for("s = { Exposure2012 = 0 }", "x", Some(gfx)).unwrap();
        let stops =
            greycard_edit::baseline::for_body(Some(gfx)) + at_zero.preset.edit.light.exposure;
        assert!((stops - (0.8 - 0.90)).abs() < 1e-6, "{stops}");
        assert_eq!(at_zero.preset.edit.light.baseline, None);
    }

    /// A DNG of a measured body (an Adobe DNG of a GFX, its tag the
    /// body's panoramas' -0.01) lands where an import of the body's raw
    /// does: the file lift its start carries comes off the slider, so
    /// the stops over the scene are the raw's. A body not measured (a
    /// phone, a Leica) lands at Lightroom's zero for the file, which is
    /// the neutral plus its tag: its offset is nothing, lift or none.
    #[test]
    fn an_imported_dng_lands_where_its_raw_or_its_tag_does() {
        use greycard_edit::baseline::{NEUTRAL, file_lift, for_make_model};
        let (make, model) = ("FUJIFILM", "GFX100S II");
        let gfx = "Fujifilm GFX 100S II";
        let lift = file_lift(Some(-0.01), make, model);
        assert!(lift.is_some_and(|l| l < 0.0), "{lift:?}");
        let raw = for_make_model(make, model) + frame_offset(Some(gfx), None);
        let dng = for_make_model(make, model) + lift.unwrap() + frame_offset(Some(gfx), lift);
        assert!((dng - raw).abs() < 1e-6, "{dng} against {raw}");
        assert_eq!(frame_offset(Some(gfx), None), body_offset(Some(gfx)));
        for camera in [Some("Google Pixel 9"), None] {
            let lift = file_lift(Some(0.9), "Google", "Pixel 9");
            assert_eq!(frame_offset(camera, lift), 0.0, "{camera:?}");
            let opens = for_make_model("Google", "Pixel 9") + lift.unwrap();
            assert!((opens - (NEUTRAL + 0.9)).abs() < 0.006, "{opens}");
        }
    }

    /// A body in the table moves the Exposure slider by its offset,
    /// however its name is spelled; one not in it, or none, by the
    /// fallback; the Light section is carried for the offset alone.
    #[test]
    fn a_body_s_offset_goes_onto_the_exposure() {
        let gfx = "Fujifilm GFX 100S II";
        let want = body_offset(Some(gfx));
        let moved =
            greycard_edit::baseline::for_body(Some(gfx)) - greycard_edit::baseline::BEFORE_BODIES;
        assert!(
            (want - (BODY_OFFSETS[0].1 - moved)).abs() < 1e-6,
            "the GFX offset"
        );
        assert_eq!(body_offset(Some("fujifilm gfx-100s ii")), want);
        assert_eq!(body_offset(Some("Some Other Body")), UNKNOWN_BODY_OFFSET);
        assert_eq!(body_offset(None), UNKNOWN_BODY_OFFSET);
        let settings = "s = { Exposure2012 = 0.5, Highlights2012 = -40 }";
        let on = read_table_for(settings, "x", Some(gfx)).unwrap();
        assert_eq!(on.offset, want);
        assert!((on.preset.edit.light.exposure - (0.5 + want)).abs() < 1e-6);
        let off = read_table_for(settings, "x", Some("Some Other Body")).unwrap();
        assert_eq!(off.offset, UNKNOWN_BODY_OFFSET);
        assert!((off.preset.edit.light.exposure - 0.5).abs() < 1e-6);
        assert_eq!(read_table(settings, "x").unwrap(), off);
        // The highlights come across the same either way: the offset
        // touches the exposure alone.
        assert_eq!(
            on.preset.edit.light.tone.highlights,
            off.preset.edit.light.tone.highlights
        );
        // Settings with no Light key still carry the section when the
        // body has an offset, and do not when it has none.
        let bare = "s = { Saturation = -10 }";
        let on = read_table_for(bare, "x", Some(gfx)).unwrap();
        assert!(on.preset.sections.contains(&Section::Light));
        assert!((on.preset.edit.light.exposure - want).abs() < 1e-6);
        let off = read_table_for(bare, "x", None).unwrap();
        assert!(!off.preset.sections.contains(&Section::Light));
    }

    /// The scales scale: each slider's mapped value is its Lightroom
    /// value over 100 times the scale, the curve's departure from the
    /// diagonal and the parametric amounts with it.
    #[test]
    fn the_scales_scale_the_sliders() {
        let settings = "s = { Highlights2012 = -50, Shadows2012 = 50, Whites2012 = 40,\n\
            Blacks2012 = -20, Contrast2012 = 40, Saturation = 20, Vibrance = -10,\n\
            LuminanceAdjustmentGreen = -60, SaturationAdjustmentBlue = 30,\n\
            ParametricLights = 20, ToneCurvePV2012 = { 0, 0, 128, 148, 255, 255 },\n\
            WhiteBalance = \"Custom\", Temperature = 5000, Tint = 30 }";
        let scales = Scales {
            contrast: 0.25,
            highlights: 1.0,
            shadows: 0.5,
            whites: 2.0,
            blacks: 1.0,
            vibrance: 2.0,
            saturation: 0.5,
            curve: 0.5,
            mixer_luminance: 0.5,
            mixer_saturation: 2.0,
            grading: 1.0,
            tint_per_duv: 1500.0,
        };
        let e = read_table_with(settings, "x", &scales, 0.0)
            .unwrap()
            .preset
            .edit;
        let near = |a: f32, b: f32| (a - b).abs() < 1e-5;
        assert!(near(e.light.tone.highlights, -0.5));
        assert!(near(e.light.tone.shadows, 0.25));
        assert!(near(e.light.tone.whites, 0.8));
        assert!(near(e.light.tone.blacks, -0.2));
        assert!(near(e.light.tone.contrast, 1.1));
        assert!(near(e.color.saturation, 0.1));
        assert!(near(e.color.vibrance, -0.2));
        assert!(near(e.mixer.luminance[3], -0.3));
        assert!(near(e.mixer.saturation[5], 0.6));
        assert!(near(e.curves.parametric.lights, 0.1));
        // The curve's middle point halfway back toward the diagonal.
        assert!(
            near(e.curves.rgb[1][1], (128.0 + 10.0) / 255.0),
            "{:?}",
            e.curves.rgb
        );
        match e.white_balance {
            WhiteBalance::Custom { tint, .. } => assert!((tint - 0.02).abs() < 1e-6),
            _ => panic!("custom"),
        }
        // The shipped scales are the defaults, and read_table is them.
        assert_eq!(Scales::default(), Scales::DEFAULT);
        assert_eq!(
            read_table_with(settings, "x", &Scales::DEFAULT, 0.0).unwrap(),
            read_table(settings, "x").unwrap()
        );
    }

    #[test]
    fn a_file_without_settings_is_refused() {
        assert!(read("<a/>", "x").is_err());
        assert!(read("not xml", "x").is_err());
    }

    #[test]
    fn oklab_hues_land_where_the_bands_are() {
        // Red, yellow, green, blue in HSL land near the mixer's red,
        // yellow, green and blue centers in Oklab.
        let near = |h: f32, center: f32| {
            ((oklab_hue(h) - center + 180.0).rem_euclid(360.0) - 180.0).abs() < 20.0
        };
        assert!(near(0.0, 25.0), "{}", oklab_hue(0.0));
        assert!(near(60.0, 100.0), "{}", oklab_hue(60.0));
        assert!(near(120.0, 140.0), "{}", oklab_hue(120.0));
        assert!(near(240.0, 265.0), "{}", oklab_hue(240.0));
        assert!(near(360.0, 25.0));
    }

    /// An edit and a preset each write as JSON and read back as they
    /// were: a float that is not finite writes as `null` and does not.
    fn round_trips(imported: &Imported, what: &str) {
        let preset = &imported.preset;
        let back = Preset::from_json(&preset.to_json()).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!(&back, preset, "{what}");
        let mut edit = Edit::default();
        preset.apply(&mut edit);
        let back = Edit::from_json(&edit.to_json()).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!(back, edit, "{what}");
    }

    /// `NaN` and `inf` parse as floats; each is taken as absent in an
    /// XMP's attributes and its curve points, and in a catalog's table
    /// and its flat curve, and what is mapped reads back. A crop key
    /// that holds one is a crop that does not read: none carried, and
    /// named as not carried.
    #[test]
    fn a_number_that_is_not_finite_is_taken_as_absent() {
        for v in ["nan", "NaN", "inf", "-inf", "infinity"] {
            let xmp = format!(
                r#"<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/"
   crs:Exposure2012="{v}"
   crs:Contrast2012="+20"
   crs:CropLeft="{v}"
   crs:CropAngle="{v}">
   <crs:ToneCurvePV2012>
    <rdf:Seq>
     <rdf:li>0, 0</rdf:li>
     <rdf:li>128, {v}</rdf:li>
     <rdf:li>255, 255</rdf:li>
    </rdf:Seq>
   </crs:ToneCurvePV2012>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>"#
            );
            let imported = read(&xmp, "x").unwrap();
            let e = &imported.preset.edit;
            assert_eq!(e.light.exposure, 0.0, "{v}");
            assert!((e.light.tone.contrast - 1.1).abs() < 1e-6, "{v}");
            assert_eq!(e.curves.rgb, vec![[0.0, 0.0], [1.0, 1.0]], "{v}");
            assert!(imported.unmapped.iter().any(|u| u == "crop"), "{v}");
            round_trips(&imported, v);

            // A catalog's table: the bad point goes and the pairs after
            // it stay paired.
            let table = format!(
                "s = {{ Exposure2012 = {v}, Contrast2012 = 20, \
                 CropLeft = {v}, CropAngle = {v}, \
                 ToneCurvePV2012 = {{ 0, 0, 128, {v}, 255, 255 }} }}"
            );
            let imported = read_table(&table, "x").unwrap();
            let e = &imported.preset.edit;
            assert_eq!(e.light.exposure, 0.0, "{v}");
            assert_eq!(e.curves.rgb, vec![[0.0, 0.0], [1.0, 1.0]], "{v}");
            assert!(imported.unmapped.iter().any(|u| u == "crop"), "{v}");
            round_trips(&imported, v);

            // The crop the catalog carries beside the preset: none,
            // rather than one with the file's edge or no angle put in
            // for the keys that do not read.
            let words: BTreeMap<String, String> = [
                ("CropLeft", v),
                ("CropTop", "0.1"),
                ("CropAngle", v),
                ("CropBottom", v),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
            assert!(crop::Crop::unreadable(&words), "{v}");
            assert_eq!(crop::Crop::of(&words), None, "{v}");

            // A scale given on the command line is refused.
            let mut scales = Scales::DEFAULT;
            assert!(
                scales
                    .set_from(&format!("{}={v}", Scales::NAMES[0]))
                    .is_err(),
                "{v}"
            );
        }
        // A table where a number belongs keeps its place as a bad word
        // does.
        let nested = read_table(
            "s = { ToneCurvePV2012 = { 0, 0, 128, { 1 }, 255, 255 } }",
            "x",
        )
        .unwrap();
        assert_eq!(nested.preset.edit.curves.rgb, vec![[0.0, 0.0], [1.0, 1.0]]);
    }

    /// Every number the mapper reads at `NaN` at once: what is mapped
    /// still writes and reads back, whichever key a later change
    /// forgets to guard.
    #[test]
    fn a_settings_map_all_nan_writes_a_sidecar_that_reads_back() {
        const NUMBERS: &[&str] = &[
            "Exposure2012",
            "Exposure",
            "Contrast2012",
            "Contrast",
            "Highlights2012",
            "Shadows2012",
            "Whites2012",
            "Blacks2012",
            "Blacks",
            "Temperature",
            "Tint",
            "ParametricHighlights",
            "ParametricLights",
            "ParametricDarks",
            "ParametricShadows",
            "ParametricShadowSplit",
            "ParametricMidtoneSplit",
            "ParametricHighlightSplit",
            "Vibrance",
            "Saturation",
            "SplitToningShadowHue",
            "SplitToningShadowSaturation",
            "ColorGradeShadowHue",
            "ColorGradeShadowSat",
            "ColorGradeMidtoneHue",
            "ColorGradeMidtoneSat",
            "SplitToningHighlightHue",
            "SplitToningHighlightSaturation",
            "ColorGradeHighlightHue",
            "ColorGradeHighlightSat",
            "SplitToningBalance",
            "Texture",
            "Clarity2012",
            "Clarity",
            "Dehaze",
            "Sharpness",
            "LuminanceSmoothing",
            "PostCropVignetteAmount",
            "PostCropVignetteMidpoint",
            "PostCropVignetteFeather",
            "PostCropVignetteRoundness",
            "GrainAmount",
            "GrainSize",
            "GrainFrequency",
            "LensProfileEnable",
            "LensManualDistortionAmount",
            "CropAngle",
            "CropLeft",
            "CropTop",
            "CropRight",
            "CropBottom",
        ];
        let mut keys: BTreeMap<String, String> = NUMBERS
            .iter()
            .map(|k| (k.to_string(), "NaN".to_string()))
            .collect();
        for band in [
            "Red", "Orange", "Yellow", "Green", "Aqua", "Blue", "Purple", "Magenta",
        ] {
            for k in [
                "HueAdjustment",
                "SaturationAdjustment",
                "LuminanceAdjustment",
                "GrayMixer",
            ] {
                keys.insert(format!("{k}{band}"), "NaN".into());
            }
        }
        // The switches that send the mapper on to the keys behind them.
        keys.insert("WhiteBalance".into(), "Custom".into());
        keys.insert("ConvertToGrayscale".into(), "True".into());
        // The readers drop a bad point before the mapper sees it; a
        // curve beside the bad keys is mapped with them.
        let curves: BTreeMap<String, Vec<Point>> = [(
            "ToneCurvePV2012".to_string(),
            vec![[0.0, 0.0], [0.5, 0.6], [1.0, 1.0]],
        )]
        .into_iter()
        .collect();
        for offset in [0.0, 0.3] {
            let imported = map("x".into(), &keys, &curves, &Scales::DEFAULT, offset);
            round_trips(&imported, &format!("offset {offset}"));
        }
    }

    /// A `.lrtemplate` as Lightroom wrote one before 7.3, hand-written:
    /// a byte-order mark, comments of both kinds, escapes in the
    /// title, trailing commas, and a gradient's nested tables.
    const TEMPLATE: &str = "\u{feff}-- a comment before it\n\
        s = {\n\
        \tid = \"6A1C2E00-0000-4000-8000-000000000001\",\n\
        \tinternalName = \"Warm Film\",\n\
        \ttitle = \"Warm \\\"Film\\\"\\t\\065\",\n\
        \ttype = \"Develop\",\n\
        \tvalue = {\n\
        \t\tsettings = {\n\
        \t\t\tExposure2012 = 0.35, -- in stops\n\
        \t\t\tContrast2012 = 10,\n\
        \t\t\tWhiteBalance = \"Custom\",\n\
        \t\t\tTemperature = 4800,\n\
        \t\t\tTint = 15,\n\
        \t\t\tConvertToGrayscale = true,\n\
        \t\t\tGrayMixerRed = 40,\n\
        \t\t\tToneCurveName2012 = \"Custom\",\n\
        \t\t\tToneCurvePV2012 = { 0, 0, 64, 60, 255, 255, },\n\
        \t\t\tEnableSplitToning = true,\n\
        \t\t\tSplitToningShadowHue = 220,\n\
        \t\t\tSplitToningShadowSaturation = 20,\n\
        \t\t\tSharpness = 40,\n\
        \t\t\tLensProfileEnable = 1,\n\
        \t\t\tCameraProfile = nil,\n\
        \t\t\t--[==[ a long comment\n\
        \t\t\tExposure2012 = 3, ]] still in it ]==]\n\
        \t\t\tGradientBasedCorrections = {\n\
        \t\t\t\t{\n\
        \t\t\t\t\tCorrectionAmount = 1,\n\
        \t\t\t\t\tCorrectionMasks = { { What = \"Mask/Gradient\", ZeroX = 0.5, }, },\n\
        \t\t\t\t\tLocalExposure2012 = -0.4,\n\
        \t\t\t\t},\n\
        \t\t\t},\n\
        \t\t\tProcessVersion = \"6.7\",\n\
        \t\t},\n\
        \t\tuuid = \"6A1C2E00-0000-4000-8000-000000000002\",\n\
        \t},\n\
        \tversion = 0,\n\
        }\n";

    /// The same settings as an XMP preset says them.
    const TEMPLATE_AS_XMP: &str = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
      <rdf:Description rdf:about="" xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/"
        crs:Exposure2012="+0.35" crs:Contrast2012="+10" crs:WhiteBalance="Custom"
        crs:Temperature="4800" crs:Tint="+15" crs:ConvertToGrayscale="True"
        crs:GrayMixerRed="+40" crs:ToneCurveName2012="Custom" crs:EnableSplitToning="True"
        crs:SplitToningShadowHue="220" crs:SplitToningShadowSaturation="20"
        crs:Sharpness="40" crs:LensProfileEnable="1" crs:ProcessVersion="6.7">
       <crs:Name><rdf:Alt><rdf:li xml:lang="x-default">Warm "Film"&#9;A</rdf:li></rdf:Alt></crs:Name>
       <crs:ToneCurvePV2012><rdf:Seq><rdf:li>0, 0</rdf:li><rdf:li>64, 60</rdf:li><rdf:li>255, 255</rdf:li></rdf:Seq></crs:ToneCurvePV2012>
       <crs:GradientBasedCorrections><rdf:Seq><rdf:li rdf:parseType="Resource">
        <crs:CorrectionAmount>1</crs:CorrectionAmount></rdf:li></rdf:Seq></crs:GradientBasedCorrections>
      </rdf:Description></rdf:RDF></x:xmpmeta>"#;

    /// A template comes across as the XMP of the same settings does:
    /// one mapping serves both.
    #[test]
    fn a_template_maps_as_the_same_xmp_does() {
        let from_template = read_template(TEMPLATE, "file").unwrap();
        let from_xmp = read(TEMPLATE_AS_XMP, "file").unwrap();
        assert_eq!(from_template, from_xmp);
        let Imported {
            preset, unmapped, ..
        } = from_template;
        // The tab a space, as a name is shown.
        assert_eq!(preset.name, "Warm \"Film\" A");
        let e = &preset.edit;
        assert!(
            (e.light.exposure - 0.35).abs() < 1e-6,
            "not the comment's 3"
        );
        assert!(e.bw.enabled);
        assert!((e.bw.weights[0] - 0.4).abs() < 1e-6);
        assert_eq!(e.curves.rgb.len(), 3);
        assert!((e.curves.rgb[1][1] - 60.0 / 255.0).abs() < 1e-6);
        assert!(e.sharpen.enabled && e.lens.profile);
        // The gradient is named; `CameraProfile = nil` is no profile.
        assert_eq!(unmapped, vec!["masks"]);
    }

    /// The title's name, or the file's when blank; Adobe's localized
    /// title as its English.
    #[test]
    fn a_templates_name_is_its_title() {
        let titled = |t: &str| {
            format!(
                "s = {{ title = {t}, type = \"Develop\", value = {{ settings = {{ Exposure2012 = 1 }} }} }}"
            )
        };
        let name = |t: &str| read_template(&titled(t), "stem").unwrap().preset.name;
        assert_eq!(name("\"  \""), "stem");
        assert_eq!(name("'Single'"), "Single");
        assert_eq!(name("\"$$$/AgDevelop/Name=Soft\""), "Soft");
        assert_eq!(name("[[Long]]"), "Long");
        let untitled = "s = { type = \"Develop\", value = { settings = { Exposure2012 = 1 } } }";
        assert_eq!(read_template(untitled, "stem").unwrap().preset.name, "stem");
        // Control characters, a terminal's escapes among them, go;
        // a title of nothing else is the stem's.
        assert_eq!(name("\"a\\0b\\n\\27[31mred\""), "ab [31mred");
        assert_eq!(name("\"\\0\\n\\t\\127\""), "stem");
        // The last of a key written twice, as Lua takes it.
        let twice = "s = { title = \"First\", type = \"Export\", title = \"Second\", \
             type = \"Develop\", value = { settings = { Exposure2012 = 1 } } }";
        assert_eq!(read_template(twice, "stem").unwrap().preset.name, "Second");
        // An XMP's name the same.
        let xmp = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
          <rdf:Description xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/" crs:Exposure2012="+1">
           <crs:Name><rdf:Alt><rdf:li xml:lang="x-default">a&#155;[2Jb&#10;c&#127;</rdf:li></rdf:Alt></crs:Name>
          </rdf:Description></rdf:RDF></x:xmpmeta>"#;
        assert_eq!(read(xmp, "stem").unwrap().preset.name, "a[2Jb c");
        let blank = xmp.replace("a&#155;[2Jb&#10;c&#127;", "&#155;&#127;");
        assert_eq!(read(&blank, "stem").unwrap().preset.name, "stem");
    }

    /// Another type of preset, or a template with no settings, is
    /// refused as an XMP with none is.
    #[test]
    fn a_template_of_another_type_is_refused() {
        let refused = |text: &str| match read_template(text, "x") {
            Err(Error::Preset(why)) => why,
            other => panic!("{other:?}"),
        };
        for text in [
            "s = { title = \"Export\", type = \"Export\", value = { settings = { Exposure2012 = 1 } } }",
            "s = { title = \"Typeless\", value = { settings = { Exposure2012 = 1 } } }",
            "s = { type = 3, value = { settings = { Exposure2012 = 1 } } }",
            "s = { type = \"Develop\", value = { uuid = \"x\" } }",
            "s = { type = \"Develop\", value = { settings = 1 } }",
            "s = { type = \"Develop\", value = { settings = { } } }",
            "s = { type = \"Develop\" }",
        ] {
            assert_eq!(
                refused(text),
                "no Camera Raw settings in the file",
                "{text}"
            );
        }
    }

    /// What is not the subset is an error, never a panic: a file cut
    /// short anywhere, nesting past reason, a call, a name where a
    /// value belongs, an escape Lua does not have, a line inside a
    /// string.
    #[test]
    fn a_template_outside_the_subset_is_an_error() {
        let end = TEMPLATE.rfind('}').unwrap();
        for cut in (0..=end).filter(|&i| TEMPLATE.is_char_boundary(i)) {
            assert!(
                read_template(&TEMPLATE[..cut], "x").is_err(),
                "cut at {cut}"
            );
        }
        let deep = format!(
            "s = {{ type = \"Develop\", value = {} }}",
            "{ a = ".repeat(10_000)
        );
        assert!(parse_lua(&deep, true).unwrap_err().contains("nested"));
        let settings = |inside: &str| {
            format!("s = {{ type = \"Develop\", value = {{ settings = {{ {inside} }} }} }}")
        };
        for bad in [
            "Exposure2012 = foo",
            "Exposure2012 = print(\"a\")",
            "Exposure2012 = +5",
            "Exposure2012 = 1e",
            "Exposure2012 = 1.2.3",
            "Exposure2012 = 0x",
            "Exposure2012 = - 1",
            "Exposure2012 = 1 .. 2",
            "Exposure2012 = 1 Contrast2012 = 2",
            "[1] = 2",
            "Name = \"\\q\"",
            "Name = \"\\300\"",
            "Name = \"a\nb\"",
            "Name = [=[open",
            "Name = [==================[x]==================]",
            "Exposure2012 = 1 --[[ never closed",
        ] {
            assert!(read_template(&settings(bad), "x").is_err(), "{bad}");
        }
        // Text after the table, and none at all.
        assert!(read_template(&format!("{TEMPLATE} t = {{}}"), "x").is_err());
        assert!(read_template("", "x").is_err());
        assert!(read_template("\u{feff}", "x").is_err());
        // Past the most a template may be, unread.
        let large = format!(
            "{}{}",
            settings("Exposure2012 = 1"),
            " ".repeat(TEMPLATE_MOST)
        );
        assert_eq!(
            read_template(&large, "x").unwrap_err().to_string(),
            too_large(TEMPLATE_MOST).to_string()
        );
        // Lua's own escapes, a backslash before a line's end, and a
        // list's nil keeping its place.
        let got = read_template(
            &settings(
                "WhiteBalance = \"Cus\\\ntom\", \
                 ToneCurvePV2012 = { 0, 0, nil, 9, 255, 255 }, \
                 ShadowTint = \"\\a\\b\\f\\v\\r\\n\\\\\\'\"",
            ),
            "x",
        )
        .unwrap();
        // "Cus\ntom" is no white balance, so it is named.
        assert_eq!(got.unmapped, vec!["WhiteBalance"]);
        assert_eq!(
            got.preset.edit.curves.rgb,
            vec![[0.0, 0.0], [1.0, 1.0]],
            "the pair with a nil in it is dropped, the rest stay paired"
        );
        // A hexadecimal number.
        let wb = read_template(
            &settings("WhiteBalance = \"Custom\", Temperature = 0x12C0"),
            "x",
        )
        .unwrap();
        assert!(matches!(
            wb.preset.edit.white_balance,
            WhiteBalance::Custom { temperature, .. } if temperature == 4800.0
        ));
    }

    /// A number too large for a float is absent, one merely large is
    /// held to the slider, and a long run of digits is no trouble.
    #[test]
    fn a_templates_huge_numbers_are_held_or_dropped() {
        let exposure = |inside: &str| {
            let text =
                format!("s = {{ type = \"Develop\", value = {{ settings = {{ {inside} }} }} }}");
            read_template(&text, "x")
                .unwrap()
                .preset
                .edit
                .light
                .exposure
        };
        assert_eq!(exposure("Exposure2012 = 1e30"), 5.0);
        assert_eq!(exposure("Exposure2012 = -1e30"), -5.0);
        assert_eq!(exposure("Exposure2012 = 1e400, Contrast2012 = 1"), 0.0);
        let nines = "9".repeat(5000);
        assert_eq!(
            exposure(&format!("Exposure2012 = {nines}, Contrast2012 = 1")),
            0.0
        );
        let effs = "F".repeat(5000);
        assert_eq!(
            exposure(&format!("Exposure2012 = 0x{effs}, Contrast2012 = 1")),
            0.0
        );
        assert_eq!(exposure("Exposure2012 = .5"), 0.5);
        assert_eq!(exposure("Exposure2012 = 5E-1"), 0.5);
    }

    /// A template of the 2010 process (or older) reads through the
    /// older names that mean what the 2012 ones do: Exposure, Clarity,
    /// and the curve. Brightness, Contrast (on its own scale, +25 its
    /// default), Recovery, Fill Light, and the old Shadows (its blacks)
    /// have no counterpart: named when off their defaults, never
    /// mapped. The XMP of the same settings comes across the same.
    #[test]
    fn an_old_process_preset_names_its_older_sliders() {
        let text = "s = { title = \"Old\", type = \"Develop\", value = { settings = {\n\
            Exposure = 0.5, Brightness = 60, Contrast = 40, Shadows = 9,\n\
            FillLight = 10, HighlightRecovery = 20, Clarity = 30,\n\
            ToneCurve = { 0, 0, 128, 140, 255, 255 }, ProcessVersion = \"5.7\",\n\
            } } }";
        let xmp = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
          <rdf:Description xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/"
            crs:Exposure="+0.50" crs:Brightness="+60" crs:Contrast="+40" crs:Shadows="9"
            crs:FillLight="10" crs:HighlightRecovery="20" crs:Clarity="+30"
            crs:ProcessVersion="5.7">
           <crs:Name><rdf:Alt><rdf:li xml:lang="x-default">Old</rdf:li></rdf:Alt></crs:Name>
           <crs:ToneCurve><rdf:Seq><rdf:li>0, 0</rdf:li><rdf:li>128, 140</rdf:li><rdf:li>255, 255</rdf:li></rdf:Seq></crs:ToneCurve>
          </rdf:Description></rdf:RDF></x:xmpmeta>"#;
        let imported = read_template(text, "x").unwrap();
        assert_eq!(imported, read(xmp, "x").unwrap());
        let Imported {
            preset, unmapped, ..
        } = imported;
        let e = &preset.edit;
        assert_eq!(e.light.exposure, 0.5);
        assert_eq!(e.light.tone.contrast, 1.0, "the old Contrast is not ours");
        assert_eq!(e.light.tone.highlights, 0.0);
        assert_eq!(e.light.tone.shadows, 0.0);
        assert_eq!(e.light.tone.blacks, 0.0);
        assert!((e.detail.clarity - 0.3).abs() < 1e-6);
        assert!((e.curves.rgb[1][1] - 140.0 / 255.0).abs() < 1e-6);
        assert_eq!(
            unmapped,
            [
                "Brightness",
                "Contrast",
                "HighlightRecovery",
                "FillLight",
                "Shadows"
            ]
        );

        // At their defaults, nothing is named; the old Contrast's 25
        // adds no contrast here either.
        let defaults = |pv: &str| {
            format!(
                "s = {{ type = \"Develop\", value = {{ settings = {{ Exposure = 0.5, \
                 Brightness = 50, Contrast = 25, Shadows = 5, FillLight = 0, \
                 HighlightRecovery = 0{pv} }} }} }}"
            )
        };
        let at = read_template(&defaults(", ProcessVersion = \"5.0\""), "x").unwrap();
        assert!(at.unmapped.is_empty(), "{:?}", at.unmapped);
        assert_eq!(at.preset.edit.light.tone.contrast, 1.0);
        // No process named and no 2012 key: the old process.
        let unnamed = defaults("").replace("Brightness = 50", "Brightness = 70");
        assert_eq!(
            read_template(&unnamed, "x").unwrap().unmapped,
            ["Brightness"]
        );
        // A 2012 file that carries the old keys, off their defaults or
        // not, is read by its 2012 sliders alone.
        let new = "s = { type = \"Develop\", value = { settings = { Exposure2012 = 0.5, \
             Contrast2012 = 20, Brightness = 70, Contrast = 40, Shadows = 9, \
             ProcessVersion = \"6.7\" } } }";
        let new = read_template(new, "x").unwrap();
        assert!(new.unmapped.is_empty(), "{:?}", new.unmapped);
        let want = 1.0 + 0.2 * Scales::DEFAULT.contrast;
        assert!((new.preset.edit.light.tone.contrast - want).abs() < 1e-6);
        let unversioned = "s = { type = \"Develop\", value = { settings = { \
             Exposure2012 = 0.5, Brightness = 70 } } }";
        assert!(read_template(unversioned, "x").unwrap().unmapped.is_empty());
        // A 2012 curve alone says the process too.
        let curved = "s = { type = \"Develop\", value = { settings = { Brightness = 70, \
             ToneCurvePV2012Red = { 0, 0, 255, 250 } } } }";
        assert!(read_template(curved, "x").unwrap().unmapped.is_empty());
        // 6.6 was Camera Raw's last of the 2010 process.
        let six_six =
            defaults(", ProcessVersion = \"6.6\"").replace("Brightness = 50", "Brightness = 70");
        assert_eq!(
            read_template(&six_six, "x").unwrap().unmapped,
            ["Brightness"]
        );

        // Another writer's `Contrast` in a 2012 file without
        // `Contrast2012` is read as that, as before; in an old file it
        // is the old scale, named, and a preset of that alone carries
        // nothing.
        let contrast = |pv: &str| {
            format!(
                "s = {{ type = \"Develop\", value = {{ settings = {{ Contrast = 40, \
                 ProcessVersion = \"{pv}\" }} }} }}"
            )
        };
        let new = read_template(&contrast("11.0"), "x").unwrap();
        let want = 1.0 + 0.4 * Scales::DEFAULT.contrast;
        assert!((new.preset.edit.light.tone.contrast - want).abs() < 1e-6);
        assert!(new.unmapped.is_empty());
        let old = read_template(&contrast("5.7"), "x").unwrap();
        assert!(old.preset.is_empty());
        assert_eq!(old.unmapped, ["Contrast"]);
        let xmp = |pv: &str| {
            format!(
                r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
              <rdf:Description xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/"
                crs:Contrast="+40" crs:ProcessVersion="{pv}"/></rdf:RDF></x:xmpmeta>"#
            )
        };
        assert_eq!(read(&xmp("11.0"), "x").unwrap(), new);
        assert_eq!(read(&xmp("5.7"), "x").unwrap(), old);
    }

    /// A strict reading takes no more than its most entries, in all
    /// its tables together: the guard on what a small text can hold.
    #[test]
    fn a_template_of_too_many_entries_is_refused() {
        let with = |n: usize| {
            format!(
                "s = {{ type = \"Develop\", value = {{ settings = {{ Exposure2012 = 1, \
                 Many = {{ {} }} }} }} }}",
                "{},".repeat(n)
            )
        };
        // Its own entries and the five around them.
        assert!(read_template(&with(MOST_ENTRIES - 5), "x").is_ok());
        assert!(
            read_template(&with(MOST_ENTRIES - 4), "x")
                .unwrap_err()
                .to_string()
                .contains("entries")
        );
        assert!(
            parse_table(&with(MOST_ENTRIES)).is_ok(),
            "a catalog's is not counted"
        );
    }

    /// The peak memory of the worst template within the bounds, for the
    /// notes: run alone under `/usr/bin/time -v`, the entry's shape in
    /// `GREYCARD_TEMPLATE_SHAPE` (`{},` unless set; `"…",` for a
    /// string's).
    #[test]
    #[ignore = "a measurement, not a test"]
    fn the_worst_template_within_the_bound_timed() {
        let each = std::env::var("GREYCARD_TEMPLATE_SHAPE").unwrap_or_else(|_| "{},".into());
        let mut text = String::from(
            "s = { type = \"Develop\", value = { settings = { Exposure2012 = 1, Many = { ",
        );
        let room = TEMPLATE_MOST - text.len() - 16;
        text.push_str(&each.repeat((room / each.len()).min(MOST_ENTRIES - 10)));
        text.push_str("} } } }");
        // The peak resident size so far, where Linux says it.
        let peak = || {
            std::fs::read_to_string("/proc/self/status")
                .ok()
                .and_then(|s| {
                    s.lines()
                        .find(|l| l.starts_with("VmHWM"))
                        .map(str::to_string)
                })
                .unwrap_or_default()
        };
        let before = peak();
        let at = std::time::Instant::now();
        let read = read_template(&text, "x");
        eprintln!(
            "{each} {} bytes: {:?} in {:?}; peak {before} before, {} after",
            text.len(),
            read.map(|_| ()),
            at.elapsed(),
            peak()
        );
    }

    /// Adobe's presets write the title as a call, `ZSTR "$$$/Key=Name"`:
    /// read for the title and the internal name, the English after the
    /// last `=`, and nowhere else; any other call is still an error.
    #[test]
    fn a_zstr_title_is_its_string() {
        let with = |title: &str, settings: &str| {
            format!(
                "s = {{ id = \"x\", internalName = ZSTR \"$$$/AgDevelop/Internal=In\", \
                 title = {title}, type = \"Develop\", value = {{ settings = {{ {settings} }} }} }}"
            )
        };
        let name = |title: &str| {
            read_template(&with(title, "Exposure2012 = 1"), "stem")
                .unwrap()
                .preset
                .name
        };
        assert_eq!(
            name("ZSTR \"$$$/AgSettingNames/Name=Aged Photo\""),
            "Aged Photo"
        );
        assert_eq!(name("ZSTR \"$$$/A/B=C=Last Part\""), "Last Part");
        assert_eq!(name("ZSTR 'Plain'"), "Plain");
        assert_eq!(name("ZSTR [[Long]]"), "Long");
        assert_eq!(name("ZSTR \"$$$/NoEnglish\""), "stem");
        assert_eq!(name("ZSTR \"  \""), "stem");
        for bad in [
            "ZSTR",
            "ZSTR 5",
            "ZSTR(\"x\")",
            "LOC \"$$$/A=B\"",
            "zstr \"x\"",
            "ZSTR \"x\" .. \"y\"",
        ] {
            assert!(
                read_template(&with(bad, "Exposure2012 = 1"), "stem").is_err(),
                "{bad}"
            );
        }
        // Not a value elsewhere: in the settings, or a nested title.
        assert!(read_template(&with("\"T\"", "CameraProfile = ZSTR \"x\""), "s").is_err());
        assert!(read_template(&with("\"T\"", "title = ZSTR \"x\""), "s").is_err());
        // The lenient catalog reading is as it was.
        assert!(parse_table("s = { title = ZSTR \"x\" }").is_err());
    }

    /// A catalog's table reads leniently as it always has, comments
    /// and a byte-order mark aside; a template's reading is strict.
    #[test]
    fn a_catalog_table_is_read_leniently_and_a_template_strictly() {
        let text = "\u{feff}s = { -- a note\n A = bare, B = nil, C = \"\\q\" }";
        let items = parse_table(text).unwrap();
        assert_eq!(items.len(), 3);
        assert_eq!(items[2].1, Value::Word("q".into()));
        assert!(parse_lua(text, true).is_err());
        let word = |w: &str| Value::Word(w.into());
        assert_eq!(
            parse_lua("s = { B = nil, L = { nil, 1 } }", true).unwrap(),
            vec![(
                Some("L".into()),
                Value::Table(vec![(None, word("nil")), (None, word("1"))])
            )]
        );
    }
}
