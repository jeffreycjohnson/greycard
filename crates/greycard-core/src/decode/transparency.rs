// SPDX-License-Identifier: GPL-3.0-or-later
//! A DNG whose picture does not fill its rectangle: a merged panorama,
//! whose stitched area Lightroom marks with a transparency mask (DNG
//! 1.4: an IFD of `NewSubFileType` 4 and `PhotometricInterpretation`
//! 4, the main image's size, opaque where the picture is real) and
//! whose pixels outside it are filler, edges repeated outward. Such a
//! frame opens framed as Lightroom shows it, through the camera frame
//! every reader of a frame already follows (`raw::CameraFrame`: an
//! edit with no crop is framed to it, and the crop can be widened past
//! it, since nothing is cut from the data):
//!
//! - the crop the file's own XMP packet keeps for it, not applied to
//!   its pixels (`HasCrop` true, `AlreadyApplied` not true), read as
//!   the Lightroom import reads `crs:Crop*` ([`super::xmp_crop`]),
//!   when it is not turned: a camera frame has no angle;
//! - else the largest upright rectangle wholly inside the mask, from
//!   the largest mask of [`MASK_PIXELS`] or fewer (a reduced copy,
//!   `NewSubFileType` 5, where the file keeps one): from a reduced copy,
//!   whose reduction we cannot know, one of its pixels in from every
//!   side, so no pixel it blended with filler is in it.
//!
//! A DNG with no mask has no frame, as before. Every size, count and
//! offset is the file's word and is bounded before anything is read or
//! allocated by it, the work of a decode by the mask's own size; a mask
//! or a packet that will not read is no frame, said at debug, and never
//! fails the read it is part of.
//!
//! rawler reads the mask too, but its reader is private, takes only the
//! full-size mask, and sizes its work by the file's tile and codestream
//! sizes unchecked: so the head read keeps a reader of its own.

use std::io::{Read, Seek};

use ::rawler::bits::Endian;

use super::style::{Field, Tiff, find, u16_of, u32_of};
use crate::raw::{CameraFrame, Orientation, Rect};

const NEW_SUBFILE_TYPE: u16 = 0x00fe;
const IMAGE_WIDTH: u16 = 0x0100;
const IMAGE_LENGTH: u16 = 0x0101;
const BITS_PER_SAMPLE: u16 = 0x0102;
const COMPRESSION: u16 = 0x0103;
const PHOTOMETRIC: u16 = 0x0106;
const STRIP_OFFSETS: u16 = 0x0111;
const ORIENTATION: u16 = 0x0112;
const SAMPLES_PER_PIXEL: u16 = 0x0115;
const ROWS_PER_STRIP: u16 = 0x0116;
const STRIP_BYTE_COUNTS: u16 = 0x0117;
const PREDICTOR: u16 = 0x013d;
const TILE_WIDTH: u16 = 0x0142;
const TILE_LENGTH: u16 = 0x0143;
const TILE_OFFSETS: u16 = 0x0144;
const TILE_BYTE_COUNTS: u16 = 0x0145;
const SUB_IFDS: u16 = 0x014a;
const XML_PACKET: u16 = 700;
const DEFAULT_CROP_ORIGIN: u16 = 0xc61f;
const DEFAULT_CROP_SIZE: u16 = 0xc620;
const ACTIVE_AREA: u16 = 0xc68d;

/// `PhotometricInterpretation` of a transparency mask.
const TRANSPARENCY_MASK: i64 = 4;
/// `NewSubFileType` of the mask of the main image, and of a reduced
/// copy of it.
const MASK: i64 = 4;
const REDUCED_MASK: i64 = 5;

/// The most IFDs looked at, SubIFDs and the chain from IFD 0 together:
/// a panorama's DNG keeps a dozen.
const MAX_IFDS: usize = 32;
/// The most pixels of a mask read when the file has a smaller one to
/// read instead: a reduced copy 2048 wide, as Lightroom writes one,
/// is about half of it.
const MASK_PIXELS: u64 = 1 << 22;
/// The most pixels of any mask read: past it a mask is not read, and
/// the frame has no default from it. Every reader of the frame reads it
/// again (the index, the decode, a thumbnail's key), so a full-size mask
/// of a large panorama with no reduced copy and no crop in its packet,
/// which would take seconds each time, gives no frame.
const MASK_MOST: u64 = 1 << 23;
/// The most bytes of a mask's strips or tiles read, all together.
const MASK_BYTES: u64 = 64 << 20;
/// The most bytes a JPEG XL tile's decode may allocate.
const JXL_BYTES: usize = 512 << 20;
/// The samples a mask's chunks may decode beyond its own pixels, at the
/// most: tiles reach past its right and bottom edges by less than one.
const OVERHANG: u64 = 1 << 16;
/// The longest packet read, as the rating's reader holds one.
const PACKET_MOST: u64 = super::rating::MOST;

/// One IFD that holds an image: its entries, its kind, its
/// photometric interpretation, and its size.
struct Image {
    fields: Vec<Field>,
    kind: i64,
    photometric: Option<i64>,
    width: u64,
    height: u64,
}

impl Image {
    fn of<R: Read + Seek>(tiff: &mut Tiff<R>, fields: Vec<Field>) -> Option<Image> {
        let mut int = |tag| find(&fields, tag).and_then(|f| tiff.int(&f));
        let (width, height) = (int(IMAGE_WIDTH)?, int(IMAGE_LENGTH)?);
        let kind = int(NEW_SUBFILE_TYPE).unwrap_or(0);
        let photometric = int(PHOTOMETRIC);
        let size = |v: i64| u64::try_from(v).ok().filter(|v| (1..=1 << 20).contains(v));
        Some(Image {
            kind,
            photometric,
            width: size(width)?,
            height: size(height)?,
            fields,
        })
    }

    fn pixels(&self) -> u64 {
        self.width * self.height
    }

    fn is_mask(&self) -> bool {
        self.photometric == Some(TRANSPARENCY_MASK)
    }
}

/// The camera frame of a DNG with a transparency mask, read from its
/// IFD 0 (`ifd0`, in the byte order `endian`) and what it points to:
/// none for a DNG without one, and for one whose picture fills its
/// rectangle.
pub(super) fn dng_frame<R: Read + Seek>(
    tiff: &mut Tiff<R>,
    ifd0: &[Field],
    endian: Endian,
) -> Option<CameraFrame> {
    dng_frame_within(tiff, ifd0, endian, MASK_PIXELS)
}

/// [`dng_frame`] with the most pixels of a mask read when a smaller
/// one is there, `budget`, named: [`MASK_PIXELS`].
fn dng_frame_within<R: Read + Seek>(
    tiff: &mut Tiff<R>,
    ifd0: &[Field],
    endian: Endian,
    budget: u64,
) -> Option<CameraFrame> {
    let images = images(tiff, ifd0, endian);
    let main = images
        .iter()
        .filter(|i| i.kind == 0 && !i.is_mask())
        .max_by_key(|i| i.pixels())?;
    let full = images.iter().find(|i| {
        i.kind == MASK && i.is_mask() && (i.width, i.height) == (main.width, main.height)
    })?;
    let area = area(tiff, main);
    let orientation = find(ifd0, ORIENTATION)
        .and_then(|f| tiff.int(&f))
        .and_then(|o| u16::try_from(o).ok())
        .and_then(Orientation::from_exif)
        .unwrap_or_default();
    let frame = match packet_crop(tiff, ifd0, area) {
        Some(frame) => frame,
        None => {
            let reduced: Vec<&Image> = images
                .iter()
                .filter(|i| i.kind == REDUCED_MASK && i.is_mask() && same_shape(i, main))
                .collect();
            mask_crop(tiff, endian, main, full, &reduced, area, budget)?
        }
    };
    if frame == area {
        log::debug!("a transparency mask opaque over the whole picture: no frame");
        return None;
    }
    log::debug!("a transparency mask: the frame defaults to {frame:?} of {area:?}");
    Some(CameraFrame {
        area,
        frame,
        orientation,
    })
}

/// Whether the DNG is a picture another program merged from several
/// frames: it carries a transparency mask, or its XMP packet says
/// `aux:IsMergedPanorama` true. Lightroom's HDR merge has no marker of
/// its own we can name with certainty, and keeps one frame's geometry,
/// so it is not told here.
pub(super) fn dng_merged<R: Read + Seek>(
    tiff: &mut Tiff<R>,
    ifd0: &[Field],
    endian: Endian,
) -> bool {
    images(tiff, ifd0, endian)
        .iter()
        .any(|i| i.kind & MASK != 0 && i.is_mask())
        || packet(tiff, ifd0).is_some_and(|p| super::xmp_crop::says_merged_panorama(&p))
}

/// IFD 0's XMP packet, none past [`PACKET_MOST`] or not there.
fn packet<R: Read + Seek>(tiff: &mut Tiff<R>, ifd0: &[Field]) -> Option<Vec<u8>> {
    let f = find(ifd0, XML_PACKET).filter(|f| matches!(f.typ, 1 | 7))?;
    let n = u64::from(f.count);
    if n == 0 || n > PACKET_MOST {
        log::debug!("an XMP packet of {n} bytes left");
        return None;
    }
    tiff.read_at(f.at, n).ok()
}

/// IFD 0, its SubIFDs, and the IFDs chained after it, each that holds
/// an image, [`MAX_IFDS`] at the most, none twice.
fn images<R: Read + Seek>(tiff: &mut Tiff<R>, ifd0: &[Field], endian: Endian) -> Vec<Image> {
    let mut seen = Vec::new();
    let mut out: Vec<Image> = Image::of(tiff, ifd0.to_vec()).into_iter().collect();
    let mut at: Vec<u64> = find(ifd0, SUB_IFDS)
        .and_then(|f| tiff.ints(&f))
        .unwrap_or_default()
        .into_iter()
        .filter_map(|v| u64::try_from(v).ok())
        .take(MAX_IFDS)
        .collect();
    // The chain from IFD 0, whose place the header gives.
    let mut next = tiff
        .read_at(4, 4)
        .ok()
        .map(|b| u64::from(u32_of(endian, &b)))
        .and_then(|first| next_ifd(tiff, first, endian));
    while let Some(n) = next.filter(|n| *n != 0 && at.len() < MAX_IFDS && !at.contains(n)) {
        at.push(n);
        next = next_ifd(tiff, n, endian);
    }
    for a in at {
        if seen.contains(&a) || seen.len() >= MAX_IFDS {
            continue;
        }
        seen.push(a);
        match tiff.ifd(a, 0, endian) {
            Ok(fields) => out.extend(Image::of(tiff, fields)),
            Err(e) => log::debug!("an IFD at {a} left: {e}"),
        }
    }
    out
}

/// Where the IFD after the one at `at` is, none at the chain's end or
/// past the file's.
fn next_ifd<R: Read + Seek>(tiff: &mut Tiff<R>, at: u64, endian: Endian) -> Option<u64> {
    let n = u64::from(u16_of(endian, &tiff.read_at(at, 2).ok()?));
    let b = tiff.read_at(at.checked_add(2 + 12 * n)?, 4).ok()?;
    Some(u64::from(u32_of(endian, &b))).filter(|n| *n != 0)
}

/// Whether a reduced copy is of the main image's shape, to within a
/// pixel of its own on each side.
fn same_shape(reduced: &Image, main: &Image) -> bool {
    reduced.width < main.width
        && reduced.height < main.height
        && (reduced.width * main.height).abs_diff(reduced.height * main.width)
            <= main.width.max(main.height)
}

/// A value's elements as rationals, an integer type's over one: what
/// `DefaultCropOrigin` and `DefaultCropSize` may each be.
fn rationals<R: Read + Seek>(tiff: &mut Tiff<R>, f: &Field) -> Option<Vec<(u32, u32)>> {
    match f.typ {
        3 | 4 => Some(
            tiff.ints(f)?
                .into_iter()
                .map(|v| u32::try_from(v).map(|v| (v, 1)))
                .collect::<Result<_, _>>()
                .ok()?,
        ),
        5 => {
            let b = tiff.bytes(f)?;
            Some(
                b.as_chunks::<8>()
                    .0
                    .iter()
                    .map(|c| (u32_of(f.endian, &c[..4]), u32_of(f.endian, &c[4..])))
                    .collect(),
            )
        }
        _ => None,
    }
}

/// The main image's area the decode cuts to: its `DefaultCrop` inside
/// its `ActiveArea`, as rawler places it (`DefaultCrop::rect`), else
/// the active area, else the whole image.
fn area<R: Read + Seek>(tiff: &mut Tiff<R>, main: &Image) -> Rect {
    let (w, h) = (main.width as usize, main.height as usize);
    let whole = Rect {
        x: 0,
        y: 0,
        width: w,
        height: h,
    };
    let active = find(&main.fields, ACTIVE_AREA)
        .and_then(|f| tiff.ints(&f))
        .and_then(|v| match v.as_slice() {
            &[t, l, b, r] => {
                let at = |v: i64| usize::try_from(v).ok();
                let (t, l, b, r) = (at(t)?, at(l)?, at(b)?, at(r)?);
                (t < b && l < r && b <= h && r <= w).then_some(Rect {
                    x: l,
                    y: t,
                    width: r - l,
                    height: b - t,
                })
            }
            _ => None,
        });
    let mut pair = |tag| {
        find(&main.fields, tag)
            .and_then(|f| rationals(tiff, &f))
            .and_then(|v| match v.as_slice() {
                &[a, b] => Some([a, b]),
                _ => None,
            })
    };
    let (left, top) = active.map_or((0, 0), |a| (a.x, a.y));
    let crop = pair(DEFAULT_CROP_ORIGIN)
        .zip(pair(DEFAULT_CROP_SIZE))
        .and_then(|(origin, size)| {
            use ::rawler::formats::tiff::Rational;
            // A zero denominator is 0, as rawler reads one.
            let r = |(n, d): (u32, u32)| match d {
                0 => Rational::new(0, 1),
                d => Rational::new(n, d),
            };
            let crop = ::rawler::rawimage::DefaultCrop {
                origin: origin.map(r),
                size: size.map(r),
            };
            let bounds = ::rawler::imgop::Dim2::new(w.saturating_sub(left), h.saturating_sub(top));
            let rect = crop.rect(bounds)?;
            let (x, y) = (rect.p.x + left, rect.p.y + top);
            (x + rect.d.w <= w && y + rect.d.h <= h).then_some(Rect {
                x,
                y,
                width: rect.d.w,
                height: rect.d.h,
            })
        });
    crop.or(active).unwrap_or(whole)
}

/// The frame the file's own packet crops `area` to ([`super::xmp_crop::not_applied`]),
/// its shares taken of the area in the file's way up, each edge on the
/// pixel inward; none for a packet without one, and for a turned one.
fn packet_crop<R: Read + Seek>(tiff: &mut Tiff<R>, ifd0: &[Field], area: Rect) -> Option<Rect> {
    let crop = super::xmp_crop::not_applied(&packet(tiff, ifd0)?)?;
    if crop.angle.abs() > 1e-6 {
        log::debug!(
            "the packet's crop is turned {:.2} degrees, which a camera frame cannot hold: \
             the mask's rectangle instead",
            crop.angle
        );
        return None;
    }
    let (aw, ah) = (area.width as f64, area.height as f64);
    // Inward, so no column or row partly outside the crop is in it; an
    // edge within a millionth of a pixel of a whole one stays on it.
    const EPS: f64 = 1e-6;
    let low = |v: f64, n: f64| (v.clamp(0.0, 1.0) * n - EPS).ceil().max(0.0) as usize;
    let high = |v: f64, n: f64| (v.clamp(0.0, 1.0) * n + EPS).floor() as usize;
    let (x0, x1) = (low(crop.left, aw), high(crop.right, aw).min(area.width));
    let (y0, y1) = (low(crop.top, ah), high(crop.bottom, ah).min(area.height));
    (x1 > x0 && y1 > y0).then_some(Rect {
        x: area.x + x0,
        y: area.y + y0,
        width: x1 - x0,
        height: y1 - y0,
    })
}

/// The largest upright rectangle wholly inside the mask, in the main
/// image's pixels and inside `area`: read from the largest of `full`
/// and `reduced` with no more than `budget`, else the smallest
/// of them, and never one past [`MASK_MOST`]. A rectangle found on a
/// reduced copy is taken one of its pixels in from each side; a copy
/// opaque everywhere is the whole picture.
fn mask_crop<R: Read + Seek>(
    tiff: &mut Tiff<R>,
    endian: Endian,
    main: &Image,
    full: &Image,
    reduced: &[&Image],
    area: Rect,
    budget: u64,
) -> Option<Rect> {
    let mut masks: Vec<&Image> = reduced.to_vec();
    masks.push(full);
    let mask = masks
        .iter()
        .filter(|m| m.pixels() <= budget)
        .max_by_key(|m| m.pixels())
        .or_else(|| masks.iter().min_by_key(|m| m.pixels()))
        .copied()
        .filter(|m| m.pixels() <= MASK_MOST)?;
    let started = std::time::Instant::now();
    let found = largest_opaque(tiff, endian, mask);
    log::debug!(
        "a transparency mask of {}x{} read in {:.1} ms",
        mask.width,
        mask.height,
        started.elapsed().as_secs_f64() * 1e3
    );
    let [x0, y0, x1, y1] = found?;
    let (sx, sy) = (
        main.width as f64 / mask.width as f64,
        main.height as f64 / mask.height as f64,
    );
    let scaled = mask.width != main.width;
    // A copy opaque everywhere says the picture fills its rectangle.
    let whole = [x0, y0, x1, y1] == [0, 0, mask.width, mask.height];
    // The full mask's sides are exact; a reduced copy's are each taken
    // one of its pixels in, the picture's edge too: a reduction we
    // cannot know may have kept a pixel opaque over filler.
    let low = |v: u64, s: f64| match (scaled && !whole, v) {
        (false, v) => (v as f64 * s).round() as u64,
        (true, v) => ((v + 1) as f64 * s).ceil() as u64,
    };
    let high = |v: u64, n: u64, big: u64, s: f64| match (scaled && !whole, v) {
        (false, v) if v == n => big,
        (false, v) => (v as f64 * s).round() as u64,
        (true, v) => ((v.saturating_sub(1)) as f64 * s).floor() as u64,
    };
    let (fx0, fy0) = (low(x0, sx), low(y0, sy));
    let (fx1, fy1) = (
        high(x1, mask.width, main.width, sx),
        high(y1, mask.height, main.height, sy),
    );
    // Inside the area the decode cuts to.
    let ax1 = (area.x + area.width) as u64;
    let ay1 = (area.y + area.height) as u64;
    let (fx0, fy0) = (fx0.max(area.x as u64), fy0.max(area.y as u64));
    let (fx1, fy1) = (fx1.min(ax1), fy1.min(ay1));
    (fx1 > fx0 && fy1 > fy0).then(|| Rect {
        x: fx0 as usize,
        y: fy0 as usize,
        width: (fx1 - fx0) as usize,
        height: (fy1 - fy0) as usize,
    })
}

/// How a mask's samples are stored: strips (a tile the image's width)
/// or tiles, each chunk's place and length in the file.
struct Layout {
    tiled: bool,
    chunk_width: u64,
    chunk_height: u64,
    across: u64,
    offsets: Vec<u64>,
    counts: Vec<u64>,
    /// The samples all its chunks decode to, tiles' overhang and all.
    samples: u64,
}

/// The most samples a mask's chunks may decode to: its own pixels
/// twice over, and [`OVERHANG`] for a small one's tile.
fn sample_budget(mask: &Image) -> u64 {
    2 * mask.pixels() + OVERHANG
}

/// The layout of `mask`'s samples, none for one that does not say or
/// says more than is believed: a strip or a tile reaching past the
/// mask by a whole one of TIFF's 16-pixel steps, chunks decoding to
/// more than [`sample_budget`], or two chunks sharing their bytes.
fn layout<R: Read + Seek>(tiff: &mut Tiff<R>, mask: &Image) -> Option<Layout> {
    let mut ints = |tag| find(&mask.fields, tag).and_then(|f| tiff.ints(&f));
    let positive = |v: i64| u64::try_from(v).ok().filter(|v| *v >= 1);
    let (tiled, offsets, counts, cw, ch) = match (ints(TILE_OFFSETS), ints(TILE_BYTE_COUNTS)) {
        (Some(o), Some(c)) => {
            let cw = positive(*ints(TILE_WIDTH)?.first()?)?;
            let ch = positive(*ints(TILE_LENGTH)?.first()?)?;
            (true, o, c, cw, ch)
        }
        _ => {
            let rows = ints(ROWS_PER_STRIP)
                .and_then(|v| v.first().copied())
                .and_then(positive)
                .unwrap_or(mask.height)
                .min(mask.height);
            (
                false,
                ints(STRIP_OFFSETS)?,
                ints(STRIP_BYTE_COUNTS)?,
                mask.width,
                rows,
            )
        }
    };
    // A chunk past the mask by a whole step of 16 is no tile of it.
    if cw > mask.width.next_multiple_of(16) || ch > mask.height.next_multiple_of(16) {
        log::debug!(
            "a transparency mask's chunks of {cw}x{ch} for {}x{}",
            mask.width,
            mask.height
        );
        return None;
    }
    let across = mask.width.div_ceil(cw);
    let down = mask.height.div_ceil(ch);
    // Strips decode the rows left, tiles whole.
    let samples = if tiled {
        across.checked_mul(cw)?.checked_mul(down)?.checked_mul(ch)?
    } else {
        mask.pixels()
    };
    if samples > sample_budget(mask) {
        log::debug!("a transparency mask whose chunks decode {samples} samples");
        return None;
    }
    let chunks = usize::try_from(across.checked_mul(down)?).ok()?;
    if offsets.len() != chunks || counts.len() != chunks {
        return None;
    }
    let unsigned = |v: Vec<i64>| {
        v.into_iter()
            .map(|v| u64::try_from(v).ok())
            .collect::<Option<Vec<u64>>>()
    };
    let (offsets, counts) = (unsigned(offsets)?, unsigned(counts)?);
    let total = counts.iter().try_fold(0u64, |t, &c| t.checked_add(c))?;
    if total > MASK_BYTES || counts.contains(&0) {
        return None;
    }
    // Every chunk's bytes its own: none shared or overlapping, so the
    // work of a decode is bounded by the file's bytes as well.
    let mut spans: Vec<(u64, u64)> = offsets
        .iter()
        .zip(&counts)
        .map(|(&at, &n)| at.checked_add(n).map(|end| (at, end)))
        .collect::<Option<_>>()?;
    spans.sort_unstable();
    if spans.windows(2).any(|w| w[1].0 < w[0].1) {
        log::debug!("a transparency mask whose chunks share their bytes");
        return None;
    }
    Some(Layout {
        tiled,
        chunk_width: cw,
        chunk_height: ch,
        across,
        offsets,
        counts,
        samples,
    })
}

/// How a mask's chunks are compressed.
#[derive(Clone, Copy)]
enum Codec {
    None,
    /// Deflate, its predictor's stride in samples (0 for none).
    Deflate(usize),
    JpegXl,
}

/// The largest upright rectangle of opaque pixels of `mask` (each at
/// the most its samples hold), `[x0, y0, x1, y1]` in its pixels, the
/// ends past it: the mask read a band of chunks at a time, each row
/// laid onto the heights of the opaque runs above it, and the largest
/// rectangle under those heights taken at each row. None for a mask
/// that will not read, or holds no opaque pixel.
fn largest_opaque<R: Read + Seek>(
    tiff: &mut Tiff<R>,
    endian: Endian,
    mask: &Image,
) -> Option<[u64; 4]> {
    let mut int = |tag| find(&mask.fields, tag).and_then(|f| tiff.int(&f));
    if int(SAMPLES_PER_PIXEL).unwrap_or(1) != 1 {
        return None;
    }
    let bits = int(BITS_PER_SAMPLE)?;
    if bits != 8 && bits != 16 {
        log::debug!("a transparency mask of {bits} bits left");
        return None;
    }
    let codec = match int(COMPRESSION).unwrap_or(1) {
        1 => Codec::None,
        8 | 32946 => Codec::Deflate(match int(PREDICTOR).unwrap_or(1) {
            1 => 0,
            2 => 1,
            34892 => 2,
            34893 => 4,
            other => {
                log::debug!("a transparency mask's predictor {other} left");
                return None;
            }
        }),
        52546 => Codec::JpegXl,
        other => {
            log::debug!("a transparency mask's compression {other} left");
            return None;
        }
    };
    let layout = layout(tiff, mask)?;
    let (w, h) = (mask.width as usize, mask.height as usize);
    let (cw, ch) = (layout.chunk_width as usize, layout.chunk_height as usize);
    let mut heights = vec![0u32; w];
    let mut best: Option<(u64, [u64; 4])> = None;
    // A band holds the mask's rows, never a tile's rows past them.
    let mut band = vec![false; w * ch.min(h)];
    // Every sample decoded is charged to one budget, the mask's own.
    let budget = sample_budget(mask).min(layout.samples);
    let mut spent = 0u64;
    for (row, y0) in (0..h).step_by(ch).enumerate() {
        let rows = ch.min(h - y0);
        for col in 0..layout.across as usize {
            let i = row * layout.across as usize + col;
            let (at, n) = (layout.offsets[i], layout.counts[i]);
            let src = match tiff.read_at(at, n) {
                Ok(src) => src,
                Err(e) => {
                    log::debug!("a transparency mask's chunk {i}: {e}");
                    return None;
                }
            };
            // A strip holds the rows left; a tile is whole.
            let chunk_rows = if layout.tiled { ch } else { rows };
            spent += (cw * chunk_rows) as u64;
            if spent > budget {
                log::debug!("a transparency mask past its budget of {budget} samples");
                return None;
            }
            #[cfg(test)]
            tests::DECODED.with(|d| d.set(d.get() + (cw * chunk_rows) as u64));
            let opaque = chunk(&src, cw, chunk_rows, bits as u32, codec, endian)?;
            let x0 = col * cw;
            let span = cw.min(w - x0);
            for r in 0..rows {
                band[r * w + x0..r * w + x0 + span].copy_from_slice(&opaque[r * cw..r * cw + span]);
            }
        }
        for r in 0..rows {
            for (h, &o) in heights.iter_mut().zip(&band[r * w..(r + 1) * w]) {
                *h = if o { *h + 1 } else { 0 };
            }
            let y = (y0 + r) as u64;
            if let Some((a, x0, x1, hgt)) = largest_under(&heights)
                && best.is_none_or(|(b, _)| a > b)
            {
                best = Some((a, [x0, y + 1 - hgt, x1, y + 1]));
            }
        }
    }
    best.map(|(_, r)| r)
}

/// The largest rectangle under a row of heights: its area, its first
/// and past-last columns, and its height; none when every height is 0.
fn largest_under(heights: &[u32]) -> Option<(u64, u64, u64, u64)> {
    let mut best: Option<(u64, u64, u64, u64)> = None;
    let mut stack: Vec<usize> = Vec::new();
    for i in 0..=heights.len() {
        let here = heights.get(i).copied().unwrap_or(0);
        while let Some(&top) = stack.last() {
            if heights[top] <= here {
                break;
            }
            stack.pop();
            let hgt = u64::from(heights[top]);
            let start = stack.last().map_or(0, |&s| s + 1);
            let area = hgt * (i - start) as u64;
            if best.is_none_or(|(b, ..)| area > b) {
                best = Some((area, start as u64, i as u64, hgt));
            }
        }
        stack.push(i);
    }
    best.filter(|(a, ..)| *a > 0)
}

/// One chunk of a mask decoded, `width` by `rows` samples of `bits`,
/// as whether each is opaque (at the most its samples hold): none for
/// a chunk that will not decode to that size.
fn chunk(
    src: &[u8],
    width: usize,
    rows: usize,
    bits: u32,
    codec: Codec,
    endian: Endian,
) -> Option<Vec<bool>> {
    let samples = width * rows;
    let bytes = samples * (bits as usize / 8);
    let stored = match codec {
        Codec::None => src.get(..bytes)?.to_vec(),
        Codec::Deflate(stride) => {
            let mut out = Vec::with_capacity(bytes);
            flate2::read::ZlibDecoder::new(src)
                .take(bytes as u64 + 1)
                .read_to_end(&mut out)
                .ok()?;
            if out.len() != bytes {
                log::debug!("a deflated mask chunk of {} bytes, not {bytes}", out.len());
                return None;
            }
            if stride > 0 {
                undo_predictor(&mut out, width, bits, stride, endian);
            }
            out
        }
        Codec::JpegXl => return jxl_chunk(src, width, rows, bits),
    };
    Some(match bits {
        8 => stored.iter().map(|&v| v == u8::MAX).collect(),
        _ => stored
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16_of(endian, c) == u16::MAX)
            .collect(),
    })
}

/// TIFF's horizontal differencing undone, each row on its own: every
/// sample the sum of its stored difference and the sample `stride`
/// before it, wrapping at the sample's size.
fn undo_predictor(data: &mut [u8], width: usize, bits: u32, stride: usize, endian: Endian) {
    let row_bytes = width * (bits as usize / 8);
    for row in data.chunks_exact_mut(row_bytes) {
        match bits {
            8 => {
                for i in stride..row.len() {
                    row[i] = row[i].wrapping_add(row[i - stride]);
                }
            }
            _ => {
                for i in stride..width {
                    let prev = u16_of(endian, &row[2 * (i - stride)..]);
                    let v = u16_of(endian, &row[2 * i..]).wrapping_add(prev);
                    let b = match endian {
                        Endian::Little => v.to_le_bytes(),
                        Endian::Big => v.to_be_bytes(),
                    };
                    row[2 * i..2 * i + 2].copy_from_slice(&b);
                }
            }
        }
    }
}

/// A JPEG XL chunk decoded, as [`chunk`] gives one: a grey codestream
/// of exactly `width` by `rows` pixels, its allocations held to
/// [`JXL_BYTES`], with 32-bit buffers as rawler decodes one (Lightroom's
/// codestreams break the flag that would have them 16).
fn jxl_chunk(src: &[u8], width: usize, rows: usize, bits: u32) -> Option<Vec<bool>> {
    let image = jxl_oxide::JxlImage::builder()
        .alloc_tracker(jxl_oxide::AllocTracker::with_limit(JXL_BYTES))
        .force_wide_buffers(true)
        .read(src)
        .map_err(|e| log::debug!("a JPEG XL mask chunk: {e}"))
        .ok()?;
    if (image.width() as usize, image.height() as usize) != (width, rows) {
        log::debug!(
            "a JPEG XL mask chunk of {}x{}, not {width}x{rows}",
            image.width(),
            image.height()
        );
        return None;
    }
    let render = image
        .render_frame(0)
        .map_err(|e| log::debug!("a JPEG XL mask chunk: {e}"))
        .ok()?;
    let mut stream = render.stream_no_alpha();
    if stream.channels() != 1 {
        return None;
    }
    let n = width * rows;
    Some(if bits == 8 {
        let mut buf = vec![0u8; n];
        (stream.write_to_buffer(&mut buf) == n).then_some(())?;
        buf.into_iter().map(|v| v == u8::MAX).collect()
    } else {
        let mut buf = vec![0u16; n];
        (stream.write_to_buffer(&mut buf) == n).then_some(())?;
        buf.into_iter().map(|v| v == u16::MAX).collect()
    })
}

#[cfg(test)]
mod tests;
