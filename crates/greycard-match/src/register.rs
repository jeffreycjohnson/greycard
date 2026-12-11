//! Laying the camera's JPEG over the develop.
//!
//! The JPEG is the same frame cropped a little, scaled and possibly a
//! pixel or two off. A similarity about the center is enough: a scale
//! on top of the fit-to-size factor and a shift, searched on
//! luminance at 512 wide and refined at 1024, scored by normalized
//! cross-correlation with the border left out.
//!
//! The camera match then scores the placement again
//! ([`register_through_grain`]) on luminance encoded as sRGB encodes a
//! channel, both sides blurred at the render's scale
//! ([`softened_ncc`]): grain and noise the two do not share lower a
//! correct placement's sharp correlation over the whole frame without
//! moving its peak. Measured on 45 frames from eight makers
//! (2026-12-01), the lowest true pair went from 0.84 to 0.94, two
//! under a camera's grain effect from 0.91 and 0.92 to 0.98; the
//! highest JPEG of another scene from 0.910 to 0.894, and the highest
//! mirrored one from 0.928 to 0.901, a near-symmetric frame with
//! little texture. The same blurred score on linear light left the
//! wrong pictures at 0.915 and 0.931, over the bar. Searching on the
//! encoded luminance too moved 15 placements of the 45 and made none
//! clearly better, so the search stays linear.

use crate::color::{decode3, luminance, srgb_encode};
use rayon::prelude::*;

/// An RGB picture in encoded sRGB, rows top down.
#[derive(Debug, Clone, PartialEq)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    /// `width * height` pixels, row-major.
    pub data: Vec<[f32; 3]>,
}

/// One plane of floats, rows top down.
#[derive(Debug, Clone, PartialEq)]
pub struct Plane {
    pub width: usize,
    pub height: usize,
    pub data: Vec<f32>,
}

/// How the JPEG lays over the render: the scale on top of fitting
/// the JPEG into the render's frame, the shift in render pixels, and
/// the correlation at that placement.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Registration {
    pub scale: f32,
    pub dy: f32,
    pub dx: f32,
    pub ncc: f32,
}

/// A registration under this correlation is not the same picture.
pub const NCC_MIN: f32 = 0.9;

/// The radius of the three box means both planes take at the render's
/// scale before [`softened_ncc`] correlates them: σ = √6, about 2.4
/// render pixels.
const GRAIN_RADIUS: usize = 2;

/// The widest the planes are blurred at for the score: a render wider
/// than this is scored at this width, with the same radius.
const SCORE_WIDTH: usize = 2048;

impl Picture {
    pub fn new(width: usize, height: usize, data: Vec<[f32; 3]>) -> Self {
        assert_eq!(data.len(), width * height);
        Picture {
            width,
            height,
            data,
        }
    }

    pub fn filled(width: usize, height: usize, v: [f32; 3]) -> Self {
        Picture::new(width, height, vec![v; width * height])
    }

    pub fn at(&self, y: usize, x: usize) -> [f32; 3] {
        self.data[y * self.width + x]
    }

    /// Linear luminance of the encoded picture.
    pub fn luminance(&self) -> Plane {
        Plane {
            width: self.width,
            height: self.height,
            data: self.data.iter().map(|p| luminance(decode3(*p))).collect(),
        }
    }

    /// The picture resampled onto a `width × height` grid: this
    /// picture's center at the grid's center, scaled by `scale` on top
    /// of the factor that fits it inside, then shifted by `(dy, dx)`
    /// grid pixels; bilinear, the edge pixel repeated outside.
    pub fn warp_to(&self, width: usize, height: usize, scale: f32, dy: f32, dx: f32) -> Picture {
        let map = Mapping::new(self.width, self.height, width, height, scale, dy, dx);
        let mut data = Vec::with_capacity(width * height);
        for y in 0..height {
            for x in 0..width {
                let (sy, sx) = map.source(y, x);
                data.push(bilinear(
                    self.width,
                    self.height,
                    |yy, xx| self.data[yy * self.width + xx],
                    sy,
                    sx,
                ));
            }
        }
        Picture::new(width, height, data)
    }

    /// Which grid pixels the warp fills from inside this picture,
    /// 1 where every corner of the sample lies in the source.
    ///
    /// The script this came from warped a plane of ones with the edge
    /// repeated, so its inside mask was one everywhere and cut nothing;
    /// this is the mask it meant to have, and block pairs near the
    /// border differ from the script's for it.
    pub fn coverage(&self, width: usize, height: usize, scale: f32, dy: f32, dx: f32) -> Plane {
        let map = Mapping::new(self.width, self.height, width, height, scale, dy, dx);
        let mut data = Vec::with_capacity(width * height);
        for y in 0..height {
            for x in 0..width {
                let (sy, sx) = map.source(y, x);
                let inside = sy >= 0.0
                    && sx >= 0.0
                    && sy <= (self.height - 1) as f32
                    && sx <= (self.width - 1) as f32;
                data.push(if inside { 1.0 } else { 0.0 });
            }
        }
        Plane {
            width,
            height,
            data,
        }
    }
}

/// The source coordinate a grid pixel samples under a similarity.
struct Mapping {
    fit: f32,
    sh: f32,
    sw: f32,
    th: f32,
    tw: f32,
    dy: f32,
    dx: f32,
}

impl Mapping {
    fn new(sw: usize, sh: usize, tw: usize, th: usize, scale: f32, dy: f32, dx: f32) -> Self {
        let fit = (th as f32 / sh as f32).min(tw as f32 / sw as f32) * scale;
        Mapping {
            fit,
            sh: sh as f32,
            sw: sw as f32,
            th: th as f32,
            tw: tw as f32,
            dy,
            dx,
        }
    }

    fn source(&self, y: usize, x: usize) -> (f32, f32) {
        (
            (y as f32 - self.th / 2.0 - self.dy) / self.fit + self.sh / 2.0,
            (x as f32 - self.tw / 2.0 - self.dx) / self.fit + self.sw / 2.0,
        )
    }
}

/// Bilinear sample of a `width × height` field at a fractional
/// position, clamped to the edge (scipy's `mode="nearest"`).
fn bilinear<T, F>(width: usize, height: usize, at: F, y: f32, x: f32) -> T
where
    T: Lerp,
    F: Fn(usize, usize) -> T,
{
    let y = y.clamp(0.0, (height - 1) as f32);
    let x = x.clamp(0.0, (width - 1) as f32);
    let y0 = y.floor() as usize;
    let x0 = x.floor() as usize;
    let y1 = (y0 + 1).min(height - 1);
    let x1 = (x0 + 1).min(width - 1);
    let fy = y - y0 as f32;
    let fx = x - x0 as f32;
    let top = at(y0, x0).lerp(at(y0, x1), fx);
    let bottom = at(y1, x0).lerp(at(y1, x1), fx);
    top.lerp(bottom, fy)
}

trait Lerp: Copy {
    fn lerp(self, other: Self, t: f32) -> Self;
}

impl Lerp for f32 {
    fn lerp(self, other: f32, t: f32) -> f32 {
        self + (other - self) * t
    }
}

impl Lerp for [f32; 3] {
    fn lerp(self, other: [f32; 3], t: f32) -> [f32; 3] {
        [0, 1, 2].map(|k| self[k] + (other[k] - self[k]) * t)
    }
}

impl Plane {
    pub fn at(&self, y: usize, x: usize) -> f32 {
        self.data[y * self.width + x]
    }

    /// The plane resampled to `width` across, keeping the aspect,
    /// bilinear.
    pub fn resized_to_width(&self, width: usize) -> Plane {
        let f = self.width as f32 / width as f32;
        let height = ((self.height as f32 / f).round() as usize).max(1);
        let mut data = Vec::with_capacity(width * height);
        for y in 0..height {
            for x in 0..width {
                data.push(bilinear(
                    self.width,
                    self.height,
                    |yy, xx| self.at(yy, xx),
                    y as f32 * f,
                    x as f32 * f,
                ));
            }
        }
        Plane {
            width,
            height,
            data,
        }
    }

    /// The plane at `width` across: averaged down over the source
    /// pixels each sample's step covers, centered where
    /// [`Plane::resized_to_width`] samples, or resized up as it does.
    fn to_width(&self, width: usize) -> Plane {
        if width >= self.width {
            return self.resized_to_width(width);
        }
        let f = self.width as f64 / width as f64;
        let height = ((self.height as f64 / f).round() as usize).max(1);
        let fy = self.height as f64 / height as f64;
        // The source pixels about `i * step`, about a step of them.
        let span = |i: usize, step: f64, n: usize| {
            let a = ((i as f64 - 0.5) * step + 0.5).round().max(0.0) as usize;
            let b = (((i as f64 + 0.5) * step + 0.5).round() as usize).min(n);
            (a.min(n - 1), b.max(a.min(n - 1) + 1))
        };
        let spans: Vec<(usize, usize)> = (0..width).map(|x| span(x, f, self.width)).collect();
        let mut across = vec![0.0f32; self.height * width];
        for (row, out) in self
            .data
            .chunks_exact(self.width)
            .zip(across.chunks_exact_mut(width))
        {
            for (o, &(a, b)) in out.iter_mut().zip(&spans) {
                *o = row[a..b].iter().sum::<f32>() / (b - a) as f32;
            }
        }
        let mut data = vec![0.0f32; width * height];
        for y in 0..height {
            let (a, b) = span(y, fy, self.height);
            let out = &mut data[y * width..(y + 1) * width];
            for yy in a..b {
                for (o, &v) in out.iter_mut().zip(&across[yy * width..(yy + 1) * width]) {
                    *o += v;
                }
            }
            let n = (b - a) as f32;
            out.iter_mut().for_each(|o| *o /= n);
        }
        Plane {
            width,
            height,
            data,
        }
    }

    /// A centered box mean of radius `r` across and then down, the
    /// edge cut short.
    fn boxed(&self, r: usize) -> Plane {
        if r == 0 {
            return self.clone();
        }
        let (w, h) = (self.width, self.height);
        let mut across = vec![0.0f32; w * h];
        let mut sums = vec![0.0f64; w + 1];
        for y in 0..h {
            let row = &self.data[y * w..(y + 1) * w];
            for x in 0..w {
                sums[x + 1] = sums[x] + row[x] as f64;
            }
            for x in 0..w {
                let (x0, x1) = (x.saturating_sub(r), (x + r).min(w - 1));
                across[y * w + x] = ((sums[x1 + 1] - sums[x0]) / (x1 - x0 + 1) as f64) as f32;
            }
        }
        // Down the columns a row at a time: a running sum of the rows
        // in the window, so every pass reads memory in order.
        let mut data = vec![0.0f32; w * h];
        let mut acc = vec![0.0f64; w];
        let (mut lo, mut hi) = (0usize, 0usize);
        for y in 0..h {
            let (y0, y1) = (y.saturating_sub(r), (y + r).min(h - 1));
            if y == 0 {
                for yy in y0..=y1 {
                    for (a, &v) in acc.iter_mut().zip(&across[yy * w..(yy + 1) * w]) {
                        *a += v as f64;
                    }
                }
            } else {
                for yy in hi + 1..=y1 {
                    for (a, &v) in acc.iter_mut().zip(&across[yy * w..(yy + 1) * w]) {
                        *a += v as f64;
                    }
                }
                for yy in lo..y0 {
                    for (a, &v) in acc.iter_mut().zip(&across[yy * w..(yy + 1) * w]) {
                        *a -= v as f64;
                    }
                }
            }
            (lo, hi) = (y0, y1);
            let n = (y1 - y0 + 1) as f64;
            for (d, &a) in data[y * w..(y + 1) * w].iter_mut().zip(&acc) {
                *d = (a / n) as f32;
            }
        }
        Plane {
            width: w,
            height: h,
            data,
        }
    }

    /// Three box means of radius `r` in a row: about a Gaussian of
    /// σ = √(r(r + 1)).
    fn blurred(&self, r: usize) -> Plane {
        self.boxed(r).boxed(r).boxed(r)
    }

    /// The plane laid onto a grid by a similarity, as [`Picture::warp_to`].
    pub fn warp_to(&self, width: usize, height: usize, scale: f32, dy: f32, dx: f32) -> Plane {
        let map = Mapping::new(self.width, self.height, width, height, scale, dy, dx);
        let mut data = Vec::with_capacity(width * height);
        for y in 0..height {
            for x in 0..width {
                let (sy, sx) = map.source(y, x);
                data.push(bilinear(
                    self.width,
                    self.height,
                    |yy, xx| self.at(yy, xx),
                    sy,
                    sx,
                ));
            }
        }
        Plane {
            width,
            height,
            data,
        }
    }
}

/// Normalized cross-correlation of two same-size planes, with a
/// border of `margin` pixels left out on every side.
pub fn ncc(a: &Plane, b: &Plane, margin: usize) -> f32 {
    ncc_shifted(a, b, 0, 0, margin, 1)
}

/// The correlation of `a` moved down by `dy` and right by `dx` whole
/// pixels against `b`, over `b`'s interior inside `margin`, which must
/// cover the shift, sampling every `step`th pixel each way.
pub fn ncc_shifted(a: &Plane, b: &Plane, dy: i32, dx: i32, margin: usize, step: usize) -> f32 {
    assert_eq!((a.width, a.height), (b.width, b.height));
    assert!(margin as i32 >= dy.abs() && margin as i32 >= dx.abs());
    if a.width <= 2 * margin || a.height <= 2 * margin {
        return 0.0;
    }
    let src = |y: usize, x: usize| a.at((y as i32 - dy) as usize, (x as i32 - dx) as usize);
    let mut n = 0.0f64;
    let (mut sa, mut sb) = (0.0f64, 0.0f64);
    for y in (margin..a.height - margin).step_by(step) {
        for x in (margin..a.width - margin).step_by(step) {
            sa += src(y, x) as f64;
            sb += b.at(y, x) as f64;
            n += 1.0;
        }
    }
    let (ma, mb) = (sa / n, sb / n);
    let (mut sab, mut saa, mut sbb) = (0.0f64, 0.0f64, 0.0f64);
    for y in (margin..a.height - margin).step_by(step) {
        for x in (margin..a.width - margin).step_by(step) {
            let da = src(y, x) as f64 - ma;
            let db = b.at(y, x) as f64 - mb;
            sab += da * db;
            saa += da * da;
            sbb += db * db;
        }
    }
    (sab / (saa * sbb + 1e-12).sqrt()) as f32
}

/// The similarity that lays `jpeg` over `render`, searched on their
/// luminance: scales from 0.94 to 1.06 in 25 steps and shifts of up
/// to six pixels at 512 wide, then ±0.006 in 13 steps and three
/// pixels about the first pass's shift at 1024. The shift comes back
/// in render pixels.
///
/// The second pass searches about the first's answer, not about
/// zero: the script it came from searched about zero and so lost any
/// shift over three of its pixels, letting a frame a dozen render
/// pixels off into the fit with a correlation still over the cutoff.
pub fn register(render: &Picture, jpeg: &Picture) -> Registration {
    let r_lum = render.luminance();
    let j_lum = jpeg.luminance();
    let mut best: Option<Registration> = None;
    for width in [512usize, 1024] {
        let r_small = r_lum.resized_to_width(width);
        let f = render.width as f32 / width as f32;
        let j_width =
            ((width as f32 * jpeg.width as f32 / render.width as f32).round() as usize).max(1);
        let j_small = j_lum.resized_to_width(j_width);
        // The scales and shifts to try, and the sampling step: every
        // other pixel in the coarse pass, where the peak is broad,
        // every pixel in the refinement.
        let (scales, shifts, step): (Vec<f32>, Vec<(i32, i32)>, usize) = match best {
            None => (
                (0..25).map(|i| 0.94 + 0.12 * i as f32 / 24.0).collect(),
                (-6..=6)
                    .flat_map(|dy| (-6..=6).map(move |dx| (dy, dx)))
                    .collect(),
                2,
            ),
            Some(b) => {
                let (cy, cx) = ((b.dy / f).round() as i32, (b.dx / f).round() as i32);
                (
                    (0..13)
                        .map(|i| b.scale - 0.006 + 0.012 * i as f32 / 12.0)
                        .collect(),
                    (-3..=3)
                        .flat_map(|dy| (-3..=3).map(move |dx| (cy + dy, cx + dx)))
                        .collect(),
                    1,
                )
            }
        };
        let margin = shifts
            .iter()
            .map(|(dy, dx)| dy.abs().max(dx.abs()) as usize)
            .max()
            .unwrap_or(0)
            .max(8);
        // Every placement scored across the threads, then the best
        // picked in the order the scales and shifts are listed, as one
        // loop through them picks it: the first of the highest, the
        // same placement to the bit whatever the threads.
        let scores: Vec<Vec<f32>> = scales
            .par_iter()
            .map(|&s| {
                let warped = j_small.warp_to(r_small.width, r_small.height, s, 0.0, 0.0);
                shifts
                    .par_iter()
                    .map(|&(dy, dx)| ncc_shifted(&warped, &r_small, dy, dx, margin, step))
                    .collect()
            })
            .collect();
        let mut cand: Option<Registration> = None;
        for (&s, row) in scales.iter().zip(&scores) {
            for (&(dy, dx), &c) in shifts.iter().zip(row) {
                if cand.is_none_or(|b| c > b.ncc) {
                    cand = Some(Registration {
                        scale: s,
                        dy: dy as f32 * f,
                        dx: dx as f32 * f,
                        ncc: c,
                    });
                }
            }
        }
        best = cand;
    }
    best.expect("two passes ran")
}

/// The farthest shift [`register`] reaches, in pixels at 1024 wide:
/// six at 512, doubled, and three more about it.
const REACH: i32 = 15;

/// [`register`], its correlation taken again by [`softened_ncc`] on
/// both sides' luminance encoded: the camera match's test of whether
/// the JPEG is the same picture, which a camera's grain effect, noise,
/// or another tone curve must not fail.
///
/// A placement whose shift sits at the search's reach on either axis
/// scores zero: the JPEG lies at or past it, so the placement is that
/// many pixels off, and the blurred score is too forgiving of that to
/// refuse it. On 45 frames no true pair lay past 6 of the 15; copies
/// moved 2% of the frame all stopped at the reach, and 39 of 45 passed
/// the blurred score there.
pub fn register_through_grain(render: &Picture, jpeg: &Picture) -> Registration {
    let placed = register(render, jpeg);
    let f = render.width as f32 / 1024.0;
    let at_reach = [placed.dy, placed.dx]
        .iter()
        .any(|d| (d / f).round().abs() as i32 >= REACH);
    let ncc = if at_reach {
        0.0
    } else {
        softened_ncc(&encoded(render), &encoded(jpeg), placed)
    };
    Registration { ncc, ..placed }
}

/// A picture's linear luminance encoded again by sRGB's curve: a
/// lightness whose steps are about even through the tones.
fn encoded(p: &Picture) -> Plane {
    Plane {
        width: p.width,
        height: p.height,
        data: p
            .data
            .iter()
            .map(|c| srgb_encode(luminance(decode3(*c)).max(0.0)))
            .collect(),
    }
}

/// The correlation of `jpeg` laid over `render` at `at`, scored on
/// both planes blurred at the render's scale: each first averaged to
/// the render's pixels (at most [`SCORE_WIDTH`] across), then three box
/// means of [`GRAIN_RADIUS`], then sampled at the refinement's 1024
/// wide. What the two share once film grain and noise, which neither
/// shares with the other, are averaged away; the reduction first keeps
/// the blur's cost and memory those of a 2048-wide plane, whatever the
/// JPEG's size, and gives both sides the same blur in render pixels.
pub fn softened_ncc(render: &Plane, jpeg: &Plane, at: Registration) -> f32 {
    let r_width = render.width.min(SCORE_WIDTH);
    // The JPEG at the render's scale, as the warp fits it into the frame.
    let fit = (render.height as f32 / jpeg.height as f32)
        .min(render.width as f32 / jpeg.width as f32)
        * r_width as f32
        / render.width as f32;
    let j_width = ((jpeg.width as f32 * fit).round() as usize).max(1);
    let r_soft = render.to_width(r_width).blurred(GRAIN_RADIUS);
    let j_soft = jpeg.to_width(j_width).blurred(GRAIN_RADIUS);
    let width = 1024usize;
    let f = render.width as f32 / width as f32;
    let r_small = r_soft.resized_to_width(width);
    let j_small = j_soft.resized_to_width(
        ((j_width as f32 * width as f32 / r_width as f32).round() as usize).max(1),
    );
    let (dy, dx) = ((at.dy / f).round() as i32, (at.dx / f).round() as i32);
    let margin = (dy.abs().max(dx.abs()) as usize + 3).max(8);
    let warped = j_small.warp_to(r_small.width, r_small.height, at.scale, 0.0, 0.0);
    ncc_shifted(&warped, &r_small, dy, dx, margin, 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture with structure at every scale: sums of sines plus a
    /// few blobs, so a correlation has something to lock onto.
    fn scene(width: usize, height: usize) -> Picture {
        let mut data = Vec::with_capacity(width * height);
        for y in 0..height {
            for x in 0..width {
                let (fx, fy) = (x as f32 / width as f32, y as f32 / height as f32);
                // Waves at several scales, the finest a few pixels
                // wide, so the correlation has a sharp peak.
                let mut v = 0.5
                    + 0.15 * (fx * 23.0).sin() * (fy * 17.0).cos()
                    + 0.1 * (fx * 61.0 + fy * 43.0).sin()
                    + 0.08 * (fx * 7.0).cos()
                    + 0.06 * (fx * 397.0).sin() * (fy * 311.0).sin();
                for (cx, cy, rad) in [(0.3, 0.4, 0.05), (0.7, 0.6, 0.08), (0.5, 0.2, 0.03)] {
                    let d = ((fx - cx).powi(2) + (fy - cy).powi(2)).sqrt();
                    if d < rad {
                        v += 0.25;
                    }
                }
                let v = v.clamp(0.05, 0.95);
                data.push([v, v * 0.9, v * 0.8]);
            }
        }
        Picture::new(width, height, data)
    }

    /// The "render" is the scene at 1365 × 2048 (a portrait frame);
    /// the "JPEG" is a crop of a bigger version of it, so that it lays
    /// over the render at a scale a little under one and a shift. A
    /// JPEG showing 1/`crop` of the frame is magnified by `crop` once
    /// fitted to the render's size, so the warp that lays it back
    /// samples it at 1/`crop`; and a window cut `dy` render pixels up
    /// in the scene has its content `dy` down, so the warp's shift is
    /// the window's offset negated.
    fn recover(crop: f32, dy: f32, dx: f32) -> Registration {
        let render = scene(1365, 2048);
        let big = scene(1365 * 3, 2048 * 3);
        let (jw, jh) = (
            (1365.0 * 3.0 / crop) as usize,
            (2048.0 * 3.0 / crop) as usize,
        );
        let (oy, ox) = (
            ((2048.0 * 3.0 - jh as f32) / 2.0 - dy * 3.0) as usize,
            ((1365.0 * 3.0 - jw as f32) / 2.0 - dx * 3.0) as usize,
        );
        let mut data = Vec::with_capacity(jw * jh);
        for y in 0..jh {
            for x in 0..jw {
                data.push(big.at(oy + y, ox + x));
            }
        }
        let jpeg = Picture::new(jw, jh, data);
        let r = register(&render, &jpeg);
        assert!(r.ncc > 0.95, "{r:?}");
        assert!((r.scale - 1.0 / crop).abs() <= 0.006, "{r:?}");
        assert!((r.dy + dy).abs() <= 2.5, "{r:?}");
        assert!((r.dx + dx).abs() <= 2.5, "{r:?}");
        // And the warp under it lays the JPEG back over the render.
        let laid = jpeg.warp_to(render.width, render.height, r.scale, r.dy, r.dx);
        let c = ncc(&laid.luminance(), &render.luminance(), 32);
        assert!(c > 0.98, "{c}");
        r
    }

    #[test]
    fn a_known_scale_and_shift_are_recovered() {
        recover(1.02, 4.0, -3.0);
    }

    #[test]
    fn a_shift_past_the_refinement_window_is_recovered() {
        // Over eight render pixels: more than the second pass's
        // window about zero, so only a search about the first pass's
        // answer finds it.
        // The crop leaves room for the window to move by the shift
        // (at 1.03 the big scene has 89 rows and 60 columns spare).
        let r = recover(1.03, 10.0, -9.0);
        assert!(r.dy < -7.0 && r.dx > 6.0, "{r:?}");
        let r = recover(1.03, 16.0, 0.0);
        assert!(r.dy < -13.0, "{r:?}");
    }

    /// The "JPEG" of [`recover`]: the scene cut at `crop` and shifted
    /// by `(dy, dx)` render pixels.
    fn jpeg_of(crop: f32, dy: f32, dx: f32) -> Picture {
        let big = scene(1365 * 3, 2048 * 3);
        let (jw, jh) = (
            (1365.0 * 3.0 / crop) as usize,
            (2048.0 * 3.0 / crop) as usize,
        );
        let (oy, ox) = (
            ((2048.0 * 3.0 - jh as f32) / 2.0 - dy * 3.0) as usize,
            ((1365.0 * 3.0 - jw as f32) / 2.0 - dx * 3.0) as usize,
        );
        let mut data = Vec::with_capacity(jw * jh);
        for y in 0..jh {
            for x in 0..jw {
                data.push(big.at(oy + y, ox + x));
            }
        }
        Picture::new(jw, jh, data)
    }

    /// The search across the threads lands where one thread does, to
    /// the bit: the scores are the same function at each placement,
    /// and the pick goes through them in the listed order either way.
    #[test]
    fn the_search_across_threads_is_the_search_on_one() {
        let render = scene(1365, 2048);
        let jpeg = jpeg_of(1.02, 4.0, -3.0);
        let on = |threads: usize| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .unwrap()
                .install(|| register(&render, &jpeg))
        };
        let one = on(1);
        for threads in [2, 5, 8] {
            let many = on(threads);
            assert_eq!(
                [one.scale, one.dy, one.dx, one.ncc].map(f32::to_bits),
                [many.scale, many.dy, many.dx, many.ncc].map(f32::to_bits),
                "{threads} threads: {many:?} against {one:?}"
            );
        }
    }

    /// Every pixel of `p` through `curve` on linear light.
    fn toned(p: &Picture, curve: impl Fn(f32) -> f32) -> Picture {
        use crate::color::encode3;
        let data = p
            .data
            .iter()
            .map(|&c| encode3(decode3(c).map(&curve)))
            .collect();
        Picture::new(p.width, p.height, data)
    }

    /// A camera that underexposed the raw by a stop and a half to keep
    /// its highlights, and rolled them off in its JPEG: the develop is
    /// dark and the JPEG's brights are compressed. Linear light still
    /// finds the placement, though its own score drops to 0.93; the
    /// encoded score passes it over 0.95.
    #[test]
    fn a_jpeg_under_another_tone_curve_registers() {
        let render = toned(&scene(1365, 2048), |l| l * 0.35);
        let jpeg = toned(&jpeg_of(1.02, 4.0, -3.0), |l| 1.15 * l / (l + 0.15));
        let r = register_through_grain(&render, &jpeg);
        assert!(r.ncc > 0.95, "{r:?}");
        assert!((r.scale - 1.0 / 1.02).abs() <= 0.006, "{r:?}");
        assert!(
            (r.dy + 4.0).abs() <= 2.5 && (r.dx - 3.0).abs() <= 2.5,
            "{r:?}"
        );
    }

    /// A JPEG cut well off the frame's center, past the shifts the
    /// search tries, or of another picture, is still refused.
    #[test]
    fn a_misplaced_or_wrong_jpeg_is_refused() {
        let render = scene(1365, 2048);
        let jpeg = jpeg_of(1.02, 0.0, 0.0);
        let w = jpeg.width;
        // Moved three percent of its width, about forty render pixels,
        // the edge repeated.
        let data = (0..jpeg.data.len())
            .map(|i| jpeg.data[i - i % w + (i % w).saturating_sub(w * 3 / 100)])
            .collect();
        let off = register_through_grain(&render, &Picture::new(w, jpeg.height, data));
        assert!(off.ncc < NCC_MIN, "{off:?}");
        // The frame mirrored: the same tones, another picture.
        let data = (0..jpeg.data.len())
            .map(|i| jpeg.data[i - i % w + (w - 1 - i % w)])
            .collect();
        let wrong = register_through_grain(&render, &Picture::new(w, jpeg.height, data));
        assert!(wrong.ncc < NCC_MIN, "{wrong:?}");
    }

    /// The grain's amplitude on the encoded value.
    const GRAIN: f32 = 0.25;

    /// Film grain laid on a picture, as a camera's grain effect lays
    /// it on its JPEG: a deterministic noise of amplitude `a` on the
    /// encoded value, half of it per pixel and half in clumps of two
    /// pixels, the same in every channel.
    fn grained(p: &Picture, a: f32) -> Picture {
        let noise = |y: usize, x: usize, seed: u64| {
            let mut h = (y as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
                ^ (x as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F)
                ^ seed;
            h ^= h >> 31;
            h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
            h ^= h >> 29;
            (h >> 40) as f32 / (1u64 << 24) as f32 * 2.0 - 1.0
        };
        let data = (0..p.data.len())
            .map(|i| {
                let (y, x) = (i / p.width, i % p.width);
                let g = a * (0.5 * noise(y, x, 1) + 0.5 * noise(y / 2, x / 2, 2));
                p.data[i].map(|c| (c + g).clamp(0.0, 1.0))
            })
            .collect();
        Picture::new(p.width, p.height, data)
    }

    /// A JPEG under heavy grain registers, at the placement it has
    /// without the grain.
    #[test]
    fn a_grainy_jpeg_registers_where_it_lies() {
        let render = scene(1365, 2048);
        let jpeg = grained(&jpeg_of(1.02, 4.0, -3.0), GRAIN);
        let r = register_through_grain(&render, &jpeg);
        assert!(r.ncc > NCC_MIN + 0.03, "{r:?}");
        assert!((r.scale - 1.0 / 1.02).abs() <= 0.003, "{r:?}");
        assert!(
            (r.dy + 4.0).abs() <= 2.0 && (r.dx - 3.0).abs() <= 2.0,
            "{r:?}"
        );
    }

    /// Grain lifts no wrong JPEG over the bar: another picture or the
    /// same one mirrored, well under it, and the same one moved past
    /// the search, under it. A guard on the softened score, which
    /// passes without it too: it fails if the score ever lifts a wrong
    /// JPEG too far. The softening lifts the moved one a little even
    /// without grain: a frame moved that far is still much the same
    /// picture, and only its distance from the bar is kept here.
    #[test]
    fn grain_lifts_no_wrong_jpeg_over_the_bar() {
        let render = scene(1365, 2048);
        let jpeg = jpeg_of(1.02, 0.0, 0.0);
        let w = jpeg.width;
        let off = Picture::new(
            w,
            jpeg.height,
            (0..jpeg.data.len())
                .map(|i| jpeg.data[i - i % w + (i % w).saturating_sub(w * 3 / 100)])
                .collect(),
        );
        let mirrored = Picture::new(
            w,
            jpeg.height,
            (0..jpeg.data.len())
                .map(|i| jpeg.data[i - i % w + (w - 1 - i % w)])
                .collect(),
        );
        // Another scene: the same kind of texture at other frequencies.
        let other = scene(2048, 1365).warp_to(w, jpeg.height, 1.0, 0.0, 0.0);
        for (name, wrong, under) in [
            ("moved", off, NCC_MIN),
            ("mirrored", mirrored, NCC_MIN - 0.3),
            ("other", other, NCC_MIN - 0.3),
        ] {
            let r = register_through_grain(&render, &grained(&wrong, GRAIN));
            assert!(r.ncc < under, "{name}: {r:?}");
        }
    }

    /// A grainy copy moved past the search's reach is refused: its
    /// placement stops at the reach, a few pixels off, where the blurred
    /// score alone would pass it.
    #[test]
    fn a_grainy_jpeg_past_the_reach_is_refused() {
        let render = scene(1365, 2048);
        let jpeg = jpeg_of(1.02, 0.0, 0.0);
        let w = jpeg.width;
        let moved = Picture::new(
            w,
            jpeg.height,
            (0..jpeg.data.len())
                .map(|i| jpeg.data[i - i % w + (i % w).saturating_sub(w * 2 / 100)])
                .collect(),
        );
        let r = register_through_grain(&render, &grained(&moved, GRAIN));
        assert!(r.ncc < NCC_MIN, "{r:?}");
    }

    #[test]
    fn a_featureless_frame_does_not_register() {
        let flat = Picture::filled(400, 300, [0.5, 0.5, 0.5]);
        let render = scene(400, 300);
        let r = register(&render, &flat);
        assert!(r.ncc < NCC_MIN, "{r:?}");
    }

    #[test]
    fn coverage_marks_the_border_the_jpeg_does_not_reach() {
        let jpeg = Picture::filled(100, 100, [0.5; 3]);
        // Scaled down, the JPEG leaves a border of the grid unfilled.
        let cov = jpeg.coverage(100, 100, 0.9, 0.0, 0.0);
        assert_eq!(cov.at(50, 50), 1.0);
        assert_eq!(cov.at(0, 0), 0.0);
        assert_eq!(cov.at(99, 99), 0.0);
    }

    #[test]
    fn warp_at_identity_is_the_picture() {
        let p = scene(64, 48);
        let w = p.warp_to(64, 48, 1.0, 0.0, 0.0);
        for (a, b) in p.data.iter().zip(&w.data) {
            assert!((a[0] - b[0]).abs() < 1e-5);
        }
    }
}
