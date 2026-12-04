//! Lateral chromatic aberration correction on the X-Trans mosaic.
//!
//! RawTherapee's automatic correction, which [`super::ca`] ports, does
//! not run on X-Trans: `RawImageSource::preprocess`
//! (`rtengine/rawimagesource.cc`) calls `CA_correct_RT` for a Bayer
//! sensor only, under the comment "Auto CA correction disabled for
//! X-Trans, for now...", and RawPedia sends an X-Trans user to the
//! manual correction after the demosaic, which this engine has as the
//! lens correction's red and blue scale. darktable's port of the same
//! code (`src/iop/cacorrect.c`) is Bayer only too. darktable's answer
//! for X-Trans is another algorithm, its "chromatic aberrations" module
//! (`src/iop/cacorrectrgb.c`), which runs on the demosaiced picture and
//! pulls red and blue toward green's local detail through two guided
//! manifolds: it treats axial aberration and blur as much as a shift,
//! moves color everywhere a little, and darktable leaves it off by
//! default. The engine runs the lateral correction by default on Bayer,
//! and the same correction on both mosaics is what a user can reason
//! about, so this carries RawTherapee's to X-Trans rather than port the
//! other.
//!
//! Built on RawTherapee's `rtengine/CA_correct_RT.cc`, GPL-3.0-or-later:
//! copyright (c) 2008-2010 Emil Martinec <ejmartin@uchicago.edu>;
//! copyright (c) 2018 Ingo Weyrich for the iterated correction and the
//! color-shift avoidance. Theirs, through [`super::ca`] unchanged: the
//! tiles, each tile's vote for a shift of red and of blue against green,
//! the median and the gate over the votes, the polynomial fit of the
//! shift over the frame, the iterations, the guards of the resample
//! (take a correction only where it lessens the color difference, weigh
//! the color differences by how like the green is where the plain mean
//! strays, desaturate an overshoot), and the color-shift avoidance's
//! factor and its wide blur.
//!
//! Ours is how X-Trans reaches them:
//!
//! - **The votes** are cast on a Bayer mosaic made of the X-Trans one:
//!   at every site the color an RGGB pattern puts there, the X-Trans
//!   sample where the colors match and an estimate where they do not.
//!   The estimates are exact on a plane ([`super::sites`]): green at a
//!   red or blue site from its five greens, red and blue from their
//!   sites in the 3x3, or the 5x5 where the 3x3 holds two. A plain mean
//!   of a site's X-Trans neighbors reads the picture a fraction of a
//!   pixel away (a fifth, for green), in a direction that depends on
//!   the site, and the
//!   stand-in mosaic samples the 6x6 period at only some of its phases,
//!   so those offsets would not cancel: they would be measured as
//!   aberration.
//! - **The resample** works on the X-Trans sites. The reference takes,
//!   at each red or blue site, green at the point the fitted shift says
//!   the site's light came from, the color difference there, and
//!   interpolates those differences back to the site from its
//!   neighbors of the same color two photosites away, which on Bayer
//!   sit on a lattice, and are read bilinearly: exact on a plane, and
//!   the site's own difference when the point is on it. Here they sit
//!   where the pattern puts them, so the differences are read from the
//!   site's color round the point with weights that are exact on a
//!   plane and held to a kernel ([`super::sites::planar_weights_kernel`]):
//!   a tent over the square of side five round the point, divided by
//!   the squared distance, so the read leans on the nearest sites and
//!   is the site's own difference as the point reaches it. A tile's
//!   shift is one for all its sites, so each tile reads by a table, a
//!   read for each site of the period. Green is the plane-exact
//!   estimate, and the guard's weighted mean is the reference's weights
//!   times the read's positive part. The point is the site moved back
//!   by the whole shift; the reference moves it by the shift's
//!   fractional part, which is the same for the shifts under a pixel
//!   that nearly all frames have.
//!   Each site's color difference is taken once, by its own tile's
//!   shift; the reference's tile buffers take a site near a seam by the
//!   shift of the tile being corrected, so the two part by the
//!   difference between neighboring tiles' shifts there.
//! - **The color-shift avoidance** gathers its factors on a grid of 3x3
//!   cells, the X-Trans counterpart of the reference's 2x2 (every 3x3
//!   holds red and blue), each cell's factor the mean of its sites',
//!   and its blur's sigma is two thirds of the reference's, so that it
//!   spans the same photosites.
//!
//! The GPU's correction (`greycard_gpu`'s `ca_xtrans.wgsl`) runs the
//! same stages and takes from here what it does not make itself: the
//! tiles' reads ([`Reads`]), whose weights are solved in double, and
//! the fit.

use rayon::prelude::*;

use super::ca::{
    BlockVote, CaFit, CaOptions, CaStats, EPS, Fit, MIN_SIDE, SHIFT_BLUR_SIGMA, STEP, fit_votes,
    gaussian_blur_approx, measure_votes, origins, shift_factor,
};
use super::sites::{Phases, Tap, interpolation, planar_weights_kernel};
use crate::error::{Error, Result};
use crate::raw::CfaPattern;

/// Correct lateral CA in a white-balanced X-Trans mosaic. Returns the
/// corrected mosaic (green untouched) and what was measured, as
/// [`super::ca::correct_ca`] does for Bayer.
pub fn correct_ca(
    samples: &[f32],
    width: usize,
    height: usize,
    pattern: &CfaPattern,
    options: &CaOptions,
) -> Result<(Vec<f32>, CaStats)> {
    fit_ca(samples, width, height, pattern, options).map(|(out, fit)| (out, fit.stats))
}

/// [`correct_ca`], with the fit that made the correction, as
/// [`super::ca::fit_ca`] has it for Bayer.
pub fn fit_ca(
    samples: &[f32],
    width: usize,
    height: usize,
    pattern: &CfaPattern,
    options: &CaOptions,
) -> Result<(Vec<f32>, CaFit)> {
    check(samples, width, height, pattern)?;
    let mut current = samples.to_vec();
    let mut fit = CaFit::new(width, height, pattern);
    if width < MIN_SIDE || height < MIN_SIDE {
        return Ok((current, fit));
    }
    let table = interpolation(pattern);
    let reads = Reads::new(pattern);
    let bayer = CfaPattern::rggb();
    let (down, across) = (origins(height).len(), origins(width).len());
    for it in 0..options.iterations.max(1) {
        let (green, standin) = planes(&current, width, height, pattern, &table);
        let votes = measure_votes(&standin, width, height, &bayer)?;
        drop(standin);
        let stats = &mut fit.stats;
        let made = match fit_votes(&votes, down, across) {
            Ok(made) => made,
            Err(no) => {
                stats.corrected = false;
                stats.blocks = no.blocks();
                stats.order = 0;
                break;
            }
        };
        if it == 0 {
            stats.max_shift = made.max_shift;
        }
        stats.corrected = true;
        stats.blocks = made.blocks;
        stats.order = made.order;
        current = resample(&current, &green, width, height, &reads, &made);
        fit.passes.push(made);
    }
    if options.avoid_color_shift && fit.stats.corrected {
        let factors = color_shift_factors(samples, &current, width, height, pattern);
        apply_color_shift(&mut current, &factors, width, pattern);
        fit.factors = Some(factors);
    }
    Ok((current, fit))
}

/// [`super::ca::apply_ca`] on an X-Trans mosaic: each pass's resample,
/// on the green this mosaic has at that pass, then the fit's
/// color-shift factors.
pub fn apply_ca(
    samples: &[f32],
    width: usize,
    height: usize,
    pattern: &CfaPattern,
    fit: &CaFit,
) -> Result<Vec<f32>> {
    check(samples, width, height, pattern)?;
    let mut current = samples.to_vec();
    if fit.passes.is_empty() {
        return Ok(current);
    }
    let table = interpolation(pattern);
    let reads = Reads::new(pattern);
    for pass in &fit.passes {
        let green = green_plane(&current, width, height, pattern, &table);
        current = resample(&current, &green, width, height, &reads, pass);
    }
    if let Some(factors) = &fit.factors {
        apply_color_shift(&mut current, factors, width, pattern);
    }
    Ok(current)
}

/// The first pass's votes, one a tile in row-major order, as
/// [`fit_ca`] measures them: [`super::ca::measure_votes`] on the
/// stand-in Bayer mosaic. For checking another implementation's votes
/// tile by tile. Shared.
pub fn standin_votes(
    samples: &[f32],
    width: usize,
    height: usize,
    pattern: &CfaPattern,
) -> Result<Vec<BlockVote>> {
    check(samples, width, height, pattern)?;
    let (_, standin) = planes(samples, width, height, pattern, &interpolation(pattern));
    measure_votes(&standin, width, height, &CfaPattern::rggb())
}

/// An X-Trans mosaic of `width` by `height`, or the reason it is not
/// one.
fn check(samples: &[f32], width: usize, height: usize, pattern: &CfaPattern) -> Result<()> {
    if !pattern.is_xtrans() {
        return Err(Error::Unsupported(format!(
            "X-Trans CA correction needs an X-Trans pattern, got {pattern}"
        )));
    }
    if samples.len() != width * height {
        return Err(Error::Unsupported(format!(
            "{width}x{height} mosaic with {} samples",
            samples.len()
        )));
    }
    Ok(())
}

/// The pattern's colors as RGB indices, read with the period of six
/// known to the compiler.
struct Colors([[u8; 6]; 6]);

impl Colors {
    fn of(pattern: &CfaPattern) -> Self {
        Self(std::array::from_fn(|y| {
            std::array::from_fn(|x| {
                pattern.color_at(y, x).rgb_index().expect("X-Trans is RGB") as u8
            })
        }))
    }

    #[inline]
    fn at(&self, y: usize, x: usize) -> u8 {
        self.0[y % 6][x % 6]
    }
}

/// Color `c` at (`y`, `x`) by `taps`, its taps in the table, or by
/// [`edge_mean`] within two sites of an edge, where the taps would read
/// past it.
///
/// The weighted sum is taken from the first tap's sample, as that
/// sample and the weighted differences from it (the weights sum to
/// one), so a flat field reads back exactly: summed outright, weights
/// whose sum is one only to rounding leave green an ulp off a clipped
/// patch's level, of either sign, and the resample's overshoot guard
/// turns that sign into half a correction. The GPU's sum, rounded
/// otherwise, then read the patch's edge otherwise (the
/// note `docs/notes/x-trans-ca-correction-on-the-gpu.md`).
#[inline]
fn estimate(
    samples: &[f32],
    (width, height): (usize, usize),
    pattern: &CfaPattern,
    taps: &[Tap],
    (y, x): (usize, usize),
    c: usize,
) -> f32 {
    if y < 2 || x < 2 || y + 2 >= height || x + 2 >= width {
        return edge_mean(samples, (width, height), pattern, (y, x), c);
    }
    let at = |dy: isize, dx: isize| {
        samples[(y as isize + dy) as usize * width + (x as isize + dx) as usize]
    };
    let Some(&(y0, x0, _)) = taps.first() else {
        return 0.0;
    };
    let anchor = at(y0, x0);
    let mut sum = 0.0f32;
    for &(dy, dx, w) in taps {
        sum += w * (at(dy, dx) - anchor);
    }
    anchor + sum
}

/// Color `c` at (`y`, `x`) by the bilinear demosaic's sites
/// ([`super::bilinear_pixel`]'s): the site's own sample; else the
/// mean of the color's sites in the 3x3 round it; else in the 5x5;
/// else zero. The mean is the first site's sample and the mean of the
/// differences from it, so that equal samples read back exactly, as
/// [`estimate`] has it: a quotient of their sum by their count is
/// not that sample to the bit, and the GPU's quotient is not rounded
/// as the CPU's is.
fn edge_mean(
    samples: &[f32],
    (width, height): (usize, usize),
    pattern: &CfaPattern,
    (y, x): (usize, usize),
    c: usize,
) -> f32 {
    let color = |yy: usize, xx: usize| pattern.color_at(yy, xx).rgb_index();
    if color(y, x) == Some(c) {
        return samples[y * width + x];
    }
    for radius in [1, 2] {
        let (mut anchor, mut sum, mut count) = (None, 0.0f32, 0u32);
        for ny in y.saturating_sub(radius)..=(y + radius).min(height - 1) {
            for nx in x.saturating_sub(radius)..=(x + radius).min(width - 1) {
                if (ny, nx) == (y, x) || color(ny, nx) != Some(c) {
                    continue;
                }
                let s = samples[ny * width + nx];
                let a = *anchor.get_or_insert(s);
                sum += s - a;
                count += 1;
            }
        }
        if let Some(a) = anchor {
            return a + sum / count as f32;
        }
    }
    0.0
}

/// Green at every site, and the stand-in Bayer mosaic (RGGB from the
/// origin) the votes are cast on.
fn planes(
    samples: &[f32],
    width: usize,
    height: usize,
    pattern: &CfaPattern,
    table: &Phases<[Vec<Tap>; 3]>,
) -> (Vec<f32>, Vec<f32>) {
    let size = (width, height);
    let green = green_plane(samples, width, height, pattern, table);
    let bayer = CfaPattern::rggb();
    let mut standin = vec![0.0f32; width * height];
    standin
        .par_chunks_mut(width)
        .enumerate()
        .for_each(|(y, row)| {
            let taps = table.row(y).iter().cycle();
            for (x, (s, taps)) in row.iter_mut().zip(taps).enumerate() {
                let c = bayer.color_at(y, x).rgb_index().expect("RGGB is RGB");
                *s = if c == 1 {
                    green[y * width + x]
                } else {
                    estimate(samples, size, pattern, &taps[c], (y, x), c)
                };
            }
        });
    (green, standin)
}

/// Green at every site.
fn green_plane(
    samples: &[f32],
    width: usize,
    height: usize,
    pattern: &CfaPattern,
    table: &Phases<[Vec<Tap>; 3]>,
) -> Vec<f32> {
    let size = (width, height);
    let mut green = vec![0.0f32; width * height];
    green
        .par_chunks_mut(width)
        .enumerate()
        .for_each(|(y, row)| {
            let taps = table.row(y).iter().cycle();
            for (x, (g, taps)) in row.iter_mut().zip(taps).enumerate() {
                *g = estimate(samples, size, pattern, &taps[1], (y, x), 1);
            }
        });
    green
}

/// Green at a point between sites, bilinear on the green plane, the
/// point held inside the frame.
#[inline]
fn green_at(green: &[f32], width: usize, height: usize, y: f32, x: f32) -> f32 {
    let y = y.clamp(0.0, (height - 1) as f32);
    let x = x.clamp(0.0, (width - 1) as f32);
    let (y0, x0) = (y.floor() as usize, x.floor() as usize);
    let (y1, x1) = ((y0 + 1).min(height - 1), (x0 + 1).min(width - 1));
    let (fy, fx) = (y - y0 as f32, x - x0 as f32);
    let g = |yy: usize, xx: usize| green[yy * width + xx];
    let top = g(y0, x0) + fx * (g(y0, x1) - g(y0, x0));
    let bottom = g(y1, x0) + fx * (g(y1, x1) - g(y1, x0));
    top + fy * (bottom - top)
}

/// More than the most sites a read takes: those of one color in the
/// open square of side `2 * READ_RADIUS` round the point, four to six
/// on X-Trans (a test holds every phase and shift to it). Shared.
pub const MAX_TAPS: usize = 12;

/// How far a read's sites reach from its site, either way: the
/// square's half side and the largest shift, rounded up. A site this
/// far from every edge reads no site past one. Shared.
pub const READ_REACH: usize = 7;

/// Half the side of the square of sites a read takes, and the radius of
/// its tent.
const READ_RADIUS: f64 = 2.5;

/// A read of the color difference at the point a red or blue site's
/// light came from: the sites of the site's color round the point, by
/// their offsets from the site, and their weights; and the shift, so a
/// site by the frame's edge can weigh its sites inside the frame anew.
/// Shared.
#[derive(Debug, Clone, Copy)]
pub struct Read {
    n: usize,
    taps: [(isize, isize, f32); MAX_TAPS],
    shift: [f64; 2],
}

/// The read's kernel at offset (`oy`, `ox`) from the point: the tent
/// over the square of side `2 * READ_RADIUS`, divided by the squared
/// distance.
#[inline]
fn read_kernel(oy: f64, ox: f64) -> f64 {
    (1.0 - oy.abs() / READ_RADIUS).max(0.0) * (1.0 - ox.abs() / READ_RADIUS).max(0.0)
        / (oy * oy + ox * ox + 1e-6)
}

impl Read {
    const NONE: Self = Self {
        n: 0,
        taps: [(0, 0, 0.0); MAX_TAPS],
        shift: [0.0; 2],
    };

    /// The sites read, by their offsets from the site (row, column),
    /// and their weights; none at a green site.
    pub fn taps(&self) -> &[(isize, isize, f32)] {
        &self.taps[..self.n]
    }
}

/// The resample's reads on one pattern: each tile's, one for each site
/// of the period, and the read a site by the frame's edge takes in its
/// tile's place. What the GPU's resample takes from the CPU, made by
/// the code this one runs. Shared.
pub struct Reads(Colors);

impl Reads {
    pub fn new(pattern: &CfaPattern) -> Self {
        Self(Colors::of(pattern))
    }

    /// A tile's reads by its shift (`[color][direction]`, red then
    /// blue, as [`Fit::shift_at`] gives it), one for each site of the
    /// period in row-major order; empty at the green sites.
    pub fn tile(&self, shift: [[f64; 2]; 2]) -> [Read; 36] {
        let colors = &self.0;
        std::array::from_fn(|k| {
            let (py, px) = (k / 6, k % 6);
            match colors.at(py, px) {
                0 => read_for(colors, (py, px), 0, shift[0], |_, _| true),
                2 => read_for(colors, (py, px), 2, shift[1], |_, _| true),
                _ => Read::NONE,
            }
        })
    }

    /// The read the site at (`y`, `x`) of a `width` by `height` frame
    /// takes in place of its tile's `read`: none when every site of
    /// that read is inside the frame, or when the sites inside do not
    /// span a plane (the tile's read's sites inside are read then);
    /// else those sites weighed exact on a plane anew, round the point
    /// held inside the frame.
    pub fn at_edge(
        &self,
        read: &Read,
        (y, x): (usize, usize),
        size: (usize, usize),
    ) -> Option<Read> {
        let site = Site { y, x, read };
        if read
            .taps()
            .iter()
            .all(|&(dy, dx, _)| site.inside((dy, dx), size))
        {
            return None;
        }
        let edge = site.edge_read(&self.0, size);
        (edge.n > 0).then_some(edge)
    }
}

/// The read for a site at period position (`py`, `px`) of color
/// `color` (an RGB index), its light come from `shift` (vertical,
/// horizontal) away: the color's sites in the open square of side
/// `2 * READ_RADIUS` round the point the site less the shift, weighted
/// exact on a plane and held to a kernel ([`planar_weights_kernel`]):
/// the tent over that square divided by the squared distance to the
/// point. The read is exact on any plane of color difference, where a
/// tent's own weights read the plane at their centroid, which on
/// X-Trans is off the point; and the kernel's pole makes it the site's
/// own difference when the point is on a site, as Bayer's bilinear read
/// is, so a shift near zero moves the site by near nothing. Empty when
/// the sites do not span a plane, which the square of side five always
/// does on X-Trans. Only the sites `keep` takes, by their offsets from
/// the site, are read: every one inside the frame.
fn read_for(
    colors: &Colors,
    (py, px): (usize, usize),
    color: u8,
    shift: [f64; 2],
    keep: impl Fn(isize, isize) -> bool,
) -> Read {
    let [sv, sh] = shift;
    let reach = READ_REACH as isize;
    let (mut offsets, mut sites, mut kernel) = (Vec::new(), Vec::new(), Vec::new());
    for dy in -reach..=reach {
        for dx in -reach..=reach {
            // From the point, which is the site less the shift.
            let (oy, ox) = (dy as f64 + sv, dx as f64 + sh);
            let k = read_kernel(oy, ox);
            if k <= 0.0 {
                continue;
            }
            let (y, x) = (py as isize + dy + 6 * reach, px as isize + dx + 6 * reach);
            if colors.at(y as usize, x as usize) != color || !keep(dy, dx) {
                continue;
            }
            offsets.push((oy, ox));
            sites.push((dy, dx));
            kernel.push(k);
        }
    }
    assert!(sites.len() <= MAX_TAPS, "{} sites", sites.len());
    let mut read = Read {
        shift,
        ..Read::NONE
    };
    let Some(weights) = planar_weights_kernel(&offsets, &kernel) else {
        return read;
    };
    for ((&(dy, dx), w), slot) in sites.iter().zip(weights).zip(read.taps.iter_mut()) {
        *slot = (dy, dx, w);
        read.n += 1;
    }
    read
}

/// One pass's resample of red and blue by the shifts `fit` gives each
/// tile, kept at or above zero; green as it was.
fn resample(
    samples: &[f32],
    green: &[f32],
    width: usize,
    height: usize,
    reads: &Reads,
    fit: &Fit,
) -> Vec<f32> {
    let colors = &reads.0;
    // The shift of each tile's interior, `[color][direction]`: a row's
    // block is its index over the interior plus one, as the fit counts
    // them.
    let (down, across) = (origins(height).len(), origins(width).len());
    let shifts: Vec<[[f64; 2]; 2]> = (1..=down)
        .flat_map(|v| (1..=across).map(move |h| (v, h)))
        .map(|(v, h)| fit.shift_at(v, h))
        .collect();
    let tile_of = |y: usize, x: usize| (y / STEP) * across + x / STEP;
    let shift_of = |y: usize, x: usize, c: usize| shifts[tile_of(y, x)][c].map(|s| s as f32);
    // Each red and blue site's green at the point its light came from,
    // by its tile's shift, and the color difference there: read by the
    // resample of every site round it, made once.
    let mut shifted = vec![(0.0f32, 0.0f32); width * height];
    shifted
        .par_chunks_mut(width)
        .enumerate()
        .for_each(|(y, row)| {
            for (x, out) in row.iter_mut().enumerate() {
                let c = match colors.at(y, x) {
                    0 => 0,
                    2 => 1,
                    _ => continue,
                };
                let [sv, sh] = shift_of(y, x, c);
                let gs = green_at(green, width, height, y as f32 + sv, x as f32 + sh);
                *out = (gs, gs - samples[y * width + x]);
            }
        });
    // Each tile's reads, one for each site of the period, made by the
    // band of rows that tile is in.
    let mut out = samples.to_vec();
    out.par_chunks_mut(width * STEP)
        .enumerate()
        .for_each(|(band, rows)| {
            let tiles: Vec<[Read; 36]> = (0..across)
                .map(|h| reads.tile(shifts[band * across + h]))
                .collect();
            for (r, row) in rows.chunks_mut(width).enumerate() {
                let y = band * STEP + r;
                for (x, value) in row.iter_mut().enumerate() {
                    let color = colors.at(y, x);
                    if color == 1 {
                        continue;
                    }
                    let read = &tiles[x / STEP][(y % 6) * 6 + x % 6];
                    let site = Site { y, x, read };
                    *value = site
                        .resample(samples, green, &shifted, reads, (width, height))
                        .max(0.0);
                }
            }
        });
    out
}

/// A red or blue site and its read.
struct Site<'a> {
    y: usize,
    x: usize,
    read: &'a Read,
}

impl Site<'_> {
    /// Whether the site at offset (`dy`, `dx`) from this one is inside
    /// the frame.
    fn inside(&self, (dy, dx): (isize, isize), (width, height): (usize, usize)) -> bool {
        let (jy, jx) = (self.y as isize + dy, self.x as isize + dx);
        jy >= 0 && jx >= 0 && jy < height as isize && jx < width as isize
    }

    /// The read for a site by the frame's edge whose tile's read reaches
    /// past it: the color's sites inside the frame round the point held
    /// inside the frame (as the tent's read held it), weighed exact on a
    /// plane anew. Empty where they do not span one.
    fn edge_read(&self, colors: &Colors, size: (usize, usize)) -> Read {
        let (width, height) = size;
        let [sv, sh] = self.read.shift;
        let py = (self.y as f64 - sv).clamp(0.0, (height - 1) as f64);
        let px = (self.x as f64 - sh).clamp(0.0, (width - 1) as f64);
        read_for(
            colors,
            (self.y % 6, self.x % 6),
            colors.at(self.y, self.x),
            [self.y as f64 - py, self.x as f64 - px],
            |dy, dx| self.inside((dy, dx), size),
        )
    }

    /// The site's value after the resample, before it is kept at or
    /// above zero: the reference's guards on color differences read
    /// from the site's color round the point its light came from.
    fn resample(
        &self,
        samples: &[f32],
        green: &[f32],
        shifted: &[(f32, f32)],
        reads: &Reads,
        (width, height): (usize, usize),
    ) -> f32 {
        let i = self.y * width + self.x;
        let g0 = green[i];
        let cur = samples[i];
        let old = g0 - cur;
        // Near an edge some of the tile's read's sites are past it: the
        // sites inside are read anew, exact on a plane where they span
        // one; where they do not, the tile's read's sites inside, their
        // weights scaled to one below, unless they held less than half
        // the weight.
        let size = (width, height);
        let edge = reads.at_edge(self.read, (self.y, self.x), size);
        let read = edge.as_ref().unwrap_or(self.read);
        // (weight, color difference, green there) of each site of the
        // read inside the frame.
        let mut taps = [(0.0f32, 0.0f32, 0.0f32); MAX_TAPS];
        let mut n = 0;
        for &(dy, dx, w) in read.taps() {
            if !self.inside((dy, dx), size) {
                continue;
            }
            let (jy, jx) = (self.y as isize + dy, self.x as isize + dx);
            let (gs, d) = shifted[jy as usize * width + jx as usize];
            taps[n] = (w, d, gs);
            n += 1;
        }
        let taps = &taps[..n];
        let total: f32 = taps.iter().map(|t| t.0).sum();
        if total <= 0.5 {
            return cur;
        }
        let mut int = taps.iter().map(|t| t.0 * t.1).sum::<f32>() / total;
        let rbint = g0 - int;
        let mut value = cur;
        if (rbint - cur).abs() < 0.25 * (rbint + cur) {
            if old.abs() > int.abs() {
                value = rbint;
            }
        } else {
            // Weight by how far green at the shifted points is from
            // green here.
            let (mut num, mut den) = (0.0f32, 0.0f32);
            for &(w, d, gs) in taps {
                let p = w.max(0.0) / (EPS + (g0 - gs).abs());
                num += p * d;
                den += p;
            }
            int = num / den;
            if old.abs() > int.abs() {
                value = g0 - int;
            }
        }
        // Overshot the correction: desaturate instead.
        if old * int < 0.0 {
            value = g0 - 0.5 * (old + int);
        }
        value
    }
}

/// Keep the local average of each of red and blue what it was: the
/// ratio of old to new at every red and blue site, gathered on 3x3
/// cells, blurred widely, multiplies the corrected value. What
/// [`correct_ca`] does after its passes when asked to avoid a color
/// shift.
pub fn avoid_color_shift(
    original: &[f32],
    corrected: &mut [f32],
    width: usize,
    height: usize,
    pattern: &CfaPattern,
) {
    let factors = color_shift_factors(original, corrected, width, height, pattern);
    apply_color_shift(corrected, &factors, width, pattern);
}

/// [`avoid_color_shift`]'s factors, red's then blue's, a 3x3 cell
/// each, blurred.
fn color_shift_factors(
    original: &[f32],
    corrected: &[f32],
    width: usize,
    height: usize,
    pattern: &CfaPattern,
) -> [Vec<f32>; 2] {
    let colors = Colors::of(pattern);
    let (cw, ch) = (width.div_ceil(3), height.div_ceil(3));
    let mut factor = [vec![1.0f32; cw * ch], vec![1.0f32; cw * ch]];
    // A factor row covers three mosaic rows; rows in parallel.
    let [red, blue] = &mut factor;
    red.par_chunks_mut(cw)
        .zip(blue.par_chunks_mut(cw))
        .enumerate()
        .for_each(|(fy, (fr, fb))| {
            let mut sum = [vec![0.0f32; cw], vec![0.0f32; cw]];
            let mut count = [vec![0u32; cw], vec![0u32; cw]];
            for y in (3 * fy)..(3 * fy + 3).min(height) {
                for x in 0..width {
                    let c = match colors.at(y, x) {
                        0 => 0,
                        2 => 1,
                        _ => continue,
                    };
                    let i = y * width + x;
                    sum[c][x / 3] += shift_factor(original[i], corrected[i]);
                    count[c][x / 3] += 1;
                }
            }
            for (c, f) in [fr, fb].into_iter().enumerate() {
                for (k, v) in f.iter_mut().enumerate() {
                    if count[c][k] > 0 {
                        *v = sum[c][k] / count[c][k] as f32;
                    }
                }
            }
        });
    for f in factor.iter_mut() {
        gaussian_blur_approx(f, cw, ch, SHIFT_BLUR_SIGMA * 2.0 / 3.0);
    }
    factor
}

/// [`avoid_color_shift`]'s factors multiplied into `corrected`.
fn apply_color_shift(
    corrected: &mut [f32],
    factor: &[Vec<f32>; 2],
    width: usize,
    pattern: &CfaPattern,
) {
    let colors = Colors::of(pattern);
    let cw = width.div_ceil(3);
    corrected
        .par_chunks_mut(width)
        .enumerate()
        .for_each(|(y, row)| {
            for (x, v) in row.iter_mut().enumerate() {
                let c = match colors.at(y, x) {
                    0 => 0,
                    2 => 1,
                    _ => continue,
                };
                *v *= factor[c][(y / 3) * cw + x / 3];
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::develop::ca::SHIFT_LIMIT;
    use crate::develop::ca::tests::{sample, texture};
    use crate::raw::CfaColor;

    /// Mosaic a grey texture on `pattern` with lateral CA: red
    /// magnified about the center by `1 + red`, blue by `1 + blue`.
    fn aberrated(
        width: usize,
        height: usize,
        pattern: &CfaPattern,
        red: f32,
        blue: f32,
    ) -> (Vec<f32>, Vec<f32>) {
        let tex = texture(width, height);
        let (cx, cy) = ((width - 1) as f32 / 2.0, (height - 1) as f32 / 2.0);
        let mut shifted = vec![0.0f32; width * height];
        for y in 0..height {
            for x in 0..width {
                let scale = match pattern.color_at(y, x) {
                    CfaColor::Red => 1.0 + red,
                    CfaColor::Blue => 1.0 + blue,
                    _ => 1.0,
                };
                let sx = cx + (x as f32 - cx) / scale;
                let sy = cy + (y as f32 - cy) / scale;
                shifted[y * width + x] = sample(&tex, width, height, sx, sy);
            }
        }
        (tex, shifted)
    }

    fn rms_error(
        a: &[f32],
        b: &[f32],
        width: usize,
        height: usize,
        pattern: &CfaPattern,
        color: CfaColor,
    ) -> f32 {
        let (mut sum, mut n) = (0.0f64, 0usize);
        for y in 32..height - 32 {
            for x in 32..width - 32 {
                if pattern.color_at(y, x) != color {
                    continue;
                }
                let d = f64::from(a[y * width + x] - b[y * width + x]);
                sum += d * d;
                n += 1;
            }
        }
        (sum / n as f64).sqrt() as f32
    }

    const PHASES: [(usize, usize); 3] = [(0, 0), (2, 2), (5, 1)];

    #[test]
    fn an_unaberrated_mosaic_is_left_nearly_alone() {
        let (w, h) = (400, 320);
        for (dx, dy) in PHASES {
            let p = CfaPattern::xtrans().shifted(dx, dy);
            let (clean, _) = aberrated(w, h, &p, 0.0, 0.0);
            let (out, stats) = correct_ca(&clean, w, h, &p, &CaOptions::default()).unwrap();
            assert!(
                stats.max_shift[0] < 0.15 && stats.max_shift[1] < 0.15,
                "({dx}, {dy}): {stats:?}"
            );
            for color in [CfaColor::Red, CfaColor::Blue] {
                let err = rms_error(&clean, &out, w, h, &p, color);
                assert!(err < 2e-3, "({dx}, {dy}) {color:?}: {err} {stats:?}");
            }
        }
    }

    #[test]
    fn radial_aberration_is_measured_and_removed() {
        // 0.5% magnification of red and -0.4% of blue: about 1.3 and 1.0
        // pixels of displacement at the corners of a 400x320 frame.
        let (w, h) = (400, 320);
        for (dx, dy) in PHASES {
            let p = CfaPattern::xtrans().shifted(dx, dy);
            let (clean, shifted) = aberrated(w, h, &p, 0.005, -0.004);
            let (out, stats) = correct_ca(&shifted, w, h, &p, &CaOptions::default()).unwrap();
            assert!(stats.corrected, "({dx}, {dy}): {stats:?}");
            assert!(
                stats.max_shift[0] > 0.4 && stats.max_shift[0] < 2.0,
                "({dx}, {dy}): {stats:?}"
            );
            for color in [CfaColor::Red, CfaColor::Blue] {
                let before = rms_error(&clean, &shifted, w, h, &p, color);
                let after = rms_error(&clean, &out, w, h, &p, color);
                assert!(
                    after < 0.5 * before,
                    "({dx}, {dy}) {color:?}: {before} -> {after} {stats:?}"
                );
            }
            for (i, (a, b)) in out.iter().zip(&shifted).enumerate() {
                if p.color_at(i / w, i % w) == CfaColor::Green {
                    assert_eq!(a, b, "green at {i} untouched");
                }
            }
        }
    }

    /// The resample's read of a field sampled at a color's sites, at the
    /// point a site's light came from: each site of the period at
    /// every phase, for red and blue, over shifts out to the largest
    /// the correction applies either way.
    fn each_read(mut check: impl FnMut((usize, usize), [f64; 2], &Read)) {
        let shift = |s: i32, off: f64| (s as f64 * 0.25 + off).clamp(-SHIFT_LIMIT, SHIFT_LIMIT);
        for dy in 0..6 {
            for dx in 0..6 {
                let colors = Colors::of(&CfaPattern::xtrans().shifted(dx, dy));
                for k in 0..36 {
                    let (py, px) = (k / 6, k % 6);
                    let color = colors.at(py, px);
                    if color == 1 {
                        continue;
                    }
                    for sy in -16..=16 {
                        for sx in -16..=16 {
                            let shift = [shift(sy, 0.01), shift(sx, -0.02)];
                            let read = read_for(&colors, (py, px), color, shift, |_, _| true);
                            for &(ty, tx, _) in read.taps() {
                                let (y, x) = (
                                    (py as isize + ty + 12) as usize,
                                    (px as isize + tx + 12) as usize,
                                );
                                assert_eq!(colors.at(y, x), color, "a tap of another color");
                            }
                            check((py, px), shift, &read);
                        }
                    }
                }
            }
        }
    }

    /// A flat field read back is the field, and a ramp read back is the
    /// ramp at the point: the read is exact on a plane wherever the
    /// point falls, which a tent's weights are not on X-Trans.
    #[test]
    fn a_plane_read_back_is_the_plane() {
        let ramp = |y: f64, x: f64| 0.3 + 0.011 * y - 0.017 * x;
        let mut least = 0.0f32;
        each_read(|(py, px), [sv, sh], read| {
            assert!(
                (4..=6).contains(&read.n),
                "({py}, {px}) {sv} {sh}: {} sites",
                read.n
            );
            let flat: f32 = read.taps().iter().map(|t| t.2 * 0.42).sum();
            assert!((flat - 0.42).abs() < 1e-5, "flat: {flat}");
            let (y, x) = (py as f64 - sv, px as f64 - sh);
            let got: f64 = read
                .taps()
                .iter()
                .map(|&(ty, tx, w)| {
                    f64::from(w) * ramp(py as f64 + ty as f64, px as f64 + tx as f64)
                })
                .sum();
            assert!(
                (got - ramp(y, x)).abs() < 1e-5,
                "ramp at ({y}, {x}): {got} vs {}",
                ramp(y, x)
            );
            // Nearly every weight is positive, and none below -0.02:
            // the guard's mean, which takes the positive part, reads
            // nearly the same sites.
            least = read.taps().iter().map(|t| t.2).fold(least, f32::min);
        });
        assert!(least > -0.025, "least weight {least}");
    }

    /// By the frame's edge a read whose sites reach past it weighs the
    /// sites inside anew: a ramp read back there is the ramp at the
    /// point held inside the frame, on every row and column within
    /// three of each edge.
    #[test]
    fn a_ramp_read_back_at_the_edge_is_the_ramp() {
        let (w, h) = (40, 34);
        let ramp = |y: f64, x: f64| 0.3 + 0.011 * y - 0.017 * x;
        let (mut checked, mut dropped) = (0, 0);
        for (dx, dy) in PHASES {
            let colors = Colors::of(&CfaPattern::xtrans().shifted(dx, dy));
            for shift in [[0.7, -1.3], [-2.2, 0.4], [3.99, 3.99], [-1.1, -3.5]] {
                for y in 0..h {
                    for x in 0..w {
                        let color = colors.at(y, x);
                        if color == 1 || y.min(x).min(h - 1 - y).min(w - 1 - x) >= 3 {
                            continue;
                        }
                        let read = read_for(&colors, (y % 6, x % 6), color, shift, |_, _| true);
                        let site = Site { y, x, read: &read };
                        if read.taps().iter().all(|t| site.inside((t.0, t.1), (w, h))) {
                            continue;
                        }
                        dropped += 1;
                        let edge = site.edge_read(&colors, (w, h));
                        if edge.n == 0 {
                            continue;
                        }
                        assert!(edge.taps().iter().all(|t| site.inside((t.0, t.1), (w, h))));
                        let py = (y as f64 - shift[0]).clamp(0.0, (h - 1) as f64);
                        let px = (x as f64 - shift[1]).clamp(0.0, (w - 1) as f64);
                        let got: f64 = edge
                            .taps()
                            .iter()
                            .map(|&(ty, tx, wt)| {
                                f64::from(wt) * ramp(y as f64 + ty as f64, x as f64 + tx as f64)
                            })
                            .sum();
                        assert!(
                            (got - ramp(py, px)).abs() < 1e-5,
                            "({y}, {x}) {shift:?}: {got} vs {}",
                            ramp(py, px)
                        );
                        checked += 1;
                    }
                }
            }
        }
        // Most reads that lose sites keep enough to span a plane (1,136
        // of 1,280 here); the rest are at the corners.
        assert!(checked * 10 >= dropped * 8, "{checked} of {dropped}");
    }

    /// The reach the reads are searched over, and the GPU's edge band
    /// sized by, is the square's half side and the largest shift.
    #[test]
    fn the_read_reach_is_the_square_and_the_largest_shift() {
        assert_eq!(READ_REACH as f64, (READ_RADIUS + SHIFT_LIMIT).ceil());
    }

    /// With no shift the read is the site's own color difference, as
    /// Bayer's bilinear read is: a fit that finds nothing moves nothing.
    #[test]
    fn a_read_with_no_shift_is_the_site() {
        let colors = Colors::of(&CfaPattern::xtrans());
        for k in 0..36 {
            let (py, px) = (k / 6, k % 6);
            let color = colors.at(py, px);
            if color == 1 {
                continue;
            }
            let read = read_for(&colors, (py, px), color, [0.0, 0.0], |_, _| true);
            for &(ty, tx, w) in read.taps() {
                let want = if (ty, tx) == (0, 0) { 1.0 } else { 0.0 };
                assert!((w - want).abs() < 1e-4, "({py}, {px}): ({ty}, {tx}) {w}");
            }
        }
    }

    /// The Bayer correction is not this file's: a Bayer frame through
    /// the engine's entry point gives the same bits it gave before the
    /// X-Trans read changed (the digest is of that build). The last
    /// bits of the float math differ between platforms' math
    /// libraries (Windows' gave another digest on CI), so the digest
    /// is pinned where it was taken, and every platform checks that
    /// the correction removes the error a Bayer frame should lose.
    #[test]
    fn a_bayer_frame_s_correction_is_the_same_bits() {
        let (w, h) = (400, 320);
        let p = CfaPattern::rggb();
        let (clean, shifted) = aberrated(w, h, &p, 0.005, -0.004);
        let (out, stats) =
            crate::develop::ca::correct_ca(&shifted, w, h, &p, &CaOptions::default()).unwrap();
        assert!(stats.corrected);
        for color in [CfaColor::Red, CfaColor::Blue] {
            let before = rms_error(&clean, &shifted, w, h, &p, color);
            let after = rms_error(&clean, &out, w, h, &p, color);
            assert!(after < 0.4 * before, "{color:?}: {after} of {before}");
        }
        if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
            let digest = out.iter().fold(0xcbf2_9ce4_8422_2325u64, |d, v| {
                (d ^ u64::from(v.to_bits())).wrapping_mul(0x0100_0000_01b3)
            });
            assert_eq!(digest, 0xe656_0455_a985_3fe1, "digest {digest:#018x}");
        }
    }

    /// A fit applied to the X-Trans frame it was made on is that
    /// frame's correction, to the bit; applied to the frame at half
    /// its exposure, it corrects that; applied to another phase of
    /// the pattern, it is refused.
    #[test]
    fn a_fit_applied_is_the_correction() {
        let (w, h) = (400, 320);
        let p = CfaPattern::xtrans().shifted(2, 1);
        let (clean, shifted) = aberrated(w, h, &p, 0.005, -0.004);
        let ca = crate::develop::ca::apply_ca;
        let (out, fit) = fit_ca(&shifted, w, h, &p, &CaOptions::default()).unwrap();
        assert!(fit.stats.corrected && !fit.passes.is_empty() && fit.factors.is_some());
        let (plain, _) = correct_ca(&shifted, w, h, &p, &CaOptions::default()).unwrap();
        let applied = ca(&shifted, w, h, &p, &fit).unwrap();
        for (a, b) in [(&out, &plain), (&applied, &plain)] {
            assert!(a.iter().zip(b).all(|(a, b)| a.to_bits() == b.to_bits()));
        }
        let half: Vec<f32> = shifted.iter().map(|v| v * 0.5).collect();
        let half_clean: Vec<f32> = clean.iter().map(|v| v * 0.5).collect();
        let at_half = ca(&half, w, h, &p, &fit).unwrap();
        for color in [CfaColor::Red, CfaColor::Blue] {
            let before = rms_error(&half_clean, &half, w, h, &p, color);
            let after = rms_error(&half_clean, &at_half, w, h, &p, color);
            assert!(after < 0.4 * before, "{color:?}: {after} of {before}");
        }
        assert!(ca(&shifted, w, h, &CfaPattern::xtrans(), &fit).is_err());
    }

    /// The stand-in Bayer mosaic of a plane is the plane: every
    /// estimate is exact on one, away from the edges, so the votes see
    /// no shift that the X-Trans layout made.
    #[test]
    fn the_stand_in_of_a_plane_is_the_plane() {
        let (w, h) = (48, 40);
        let plane = |y: usize, x: usize| 0.2 + 0.004 * y as f32 + 0.003 * x as f32;
        for (dx, dy) in PHASES {
            let p = CfaPattern::xtrans().shifted(dx, dy);
            // A grey plane with each color at its own level.
            let level = [0.8f32, 1.0, 0.6];
            let samples: Vec<f32> = (0..w * h)
                .map(|i| {
                    let c = p.color_at(i / w, i % w).rgb_index().unwrap();
                    level[c] * plane(i / w, i % w)
                })
                .collect();
            let (green, standin) = planes(&samples, w, h, &p, &interpolation(&p));
            let bayer = CfaPattern::rggb();
            for y in 2..h - 2 {
                for x in 2..w - 2 {
                    let c = bayer.color_at(y, x).rgb_index().unwrap();
                    let want = level[c] * plane(y, x);
                    let got = standin[y * w + x];
                    assert!((got - want).abs() < 1e-5, "({y}, {x}): {got} vs {want}");
                    let g = green[y * w + x];
                    assert!((g - plane(y, x)).abs() < 1e-5, "green ({y}, {x})");
                }
            }
        }
    }

    /// A flat field's green and stand-in are its level to the bit, at
    /// every site and every edge: a clipped patch leaves the resample's
    /// guards no ulp to decide by, here or on the GPU.
    #[test]
    fn a_flat_field_reads_back_to_the_bit() {
        let (w, h) = (31, 26);
        for (dx, dy) in PHASES {
            let p = CfaPattern::xtrans().shifted(dx, dy);
            for level in [0.9f32, 1.0, 0.123_456_7] {
                let samples = vec![level; w * h];
                let (green, standin) = planes(&samples, w, h, &p, &interpolation(&p));
                assert!(
                    green
                        .iter()
                        .chain(&standin)
                        .all(|v| v.to_bits() == level.to_bits())
                );
            }
        }
    }

    /// The avoidance puts each color's local average back: a red and a
    /// blue the correction moved uniformly come back to their level,
    /// and green is not touched.
    #[test]
    fn the_color_shift_avoidance_restores_the_local_average() {
        let (w, h) = (90, 75);
        let p = CfaPattern::xtrans().shifted(1, 3);
        let level = [0.4f32, 0.5, 0.3];
        let original: Vec<f32> = (0..w * h)
            .map(|i| level[p.color_at(i / w, i % w).rgb_index().unwrap()])
            .collect();
        let moved = [1.25f32, 1.0, 0.8];
        let mut corrected: Vec<f32> = (0..w * h)
            .map(|i| {
                let c = p.color_at(i / w, i % w).rgb_index().unwrap();
                level[c] * moved[c]
            })
            .collect();
        avoid_color_shift(&original, &mut corrected, w, h, &p);
        for (i, (a, b)) in corrected.iter().zip(&original).enumerate() {
            assert!((a - b).abs() < 1e-4, "{i}: {a} vs {b}");
        }
    }

    #[test]
    fn refuses_bayer_and_skips_small_images() {
        let p = CfaPattern::xtrans();
        assert!(correct_ca(&[0.0; 16], 4, 4, &CfaPattern::rggb(), &CaOptions::default()).is_err());
        assert!(correct_ca(&[0.0; 16], 5, 3, &p, &CaOptions::default()).is_err());
        let small = vec![0.5f32; 200 * 300];
        let (out, stats) = correct_ca(&small, 300, 200, &p, &CaOptions::default()).unwrap();
        assert_eq!(out, small);
        assert!(!stats.corrected);
        // Through the engine's entry point, too.
        let (out, _) =
            crate::develop::ca::correct_ca(&small, 300, 200, &p, &CaOptions::default()).unwrap();
        assert_eq!(out, small);
    }
}
