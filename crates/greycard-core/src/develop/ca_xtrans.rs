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
//! the median and the gate over the votes, which decide whether there
//! is a shift to correct, the iterations, the guards of the resample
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
//! - **The fit**, once the reference's gate has found a shift to
//!   correct, is the lens's ([`Radial`]): a translation and a radial
//!   magnification, four coefficients a color, fitted robustly to the
//!   tiles' votes, in place of the reference's polynomial, which
//!   followed the votes the picture biased in the corners.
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
//!   The guard that takes a correction only where it lessens the color
//!   difference also takes one that grows it by less than green changes
//!   between the site and the shifted points (their mean, by the read's
//!   positive part): a real shift moves the difference about as much as
//!   the picture moves there, a defocused light's color does not follow
//!   green. The reference's guard alone refuses near half the sites,
//!   and on X-Trans, whose read is softer than Bayer's, it held the
//!   correction short of Bayer's. The guard that desaturates an
//!   overshoot (the difference crossing zero) does so only where it
//!   crosses by at least that much: a real shift carries it across by
//!   about as much as green changes, and halving those left a fringe on
//!   each flank of an edge. Both fade over a ramp from that change to
//!   twice it rather than switch, so a last-bit difference in their
//!   inputs moves a sample by about as much, not by the change.
//! - **The color-shift avoidance** gathers its factors on a grid of 3x3
//!   cells, the X-Trans counterpart of the reference's 2x2 (every 3x3
//!   holds red and blue), each cell's factor the mean of its sites',
//!   and its blur's sigma is two thirds of the reference's, so that it
//!   spans the same photosites.
//!
//! The GPU's correction (`greycard_gpu`'s `ca_xtrans.wgsl`) runs the
//! same stages and takes from here what it does not make itself: the
//! tiles' reads ([`Reads`]), whose weights are solved in double, and
//! the fit ([`fit_votes`]).

use rayon::prelude::*;

use super::ca::{
    BlockVote, CaFit, CaOptions, CaStats, EPS, Fit, MIN_SIDE, NoFit, SHIFT_BLUR_SIGMA, SHIFT_LIMIT,
    STEP, gaussian_blur_approx, measure_votes, origins, shift_factor, solve,
};
use super::noise::{NoiseModel, estimate_noise};
use super::sites::{Phases, Tap, interpolation, planar_weights_kernel};
use crate::error::{Error, Result};
use crate::raw::CfaPattern;

/// How much the resample's measure of green's change, between a site
/// and the points its read takes, reads from noise alone, in standard
/// deviations of the mosaic's green there: the measure is a mean of
/// absolute differences, so it is never zero in a noisy green. On a
/// flat, noisy mosaic with a shift of half a pixel to two forced on it,
/// the widened guards depart from the reference's at 11% to 23% of the
/// sites with no floor, 1% at half a sigma, 0.01% at one and none
/// from 1.25.
const FLOOR_SIGMAS: f32 = 1.25;

/// The floor under green's change that the resample's guards discount:
/// [`FLOOR_SIGMAS`] standard deviations of the mosaic's green, a
/// straight line in level as the noise model's variance is, so that
/// at high ISO the guards fall back to the reference's on flat green
/// instead of taking nearly everything. Squared: `a * level + b`.
/// Zero where the noise could not be measured. Shared.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Floor {
    /// Per unit of green's level.
    pub a: f32,
    /// At zero level.
    pub b: f32,
}

impl Floor {
    /// The floor for a mosaic of this noise: green's line scaled by
    /// [`FLOOR_SIGMAS`] squared.
    pub fn of_noise(model: &NoiseModel) -> Self {
        let k = FLOOR_SIGMAS * FLOOR_SIGMAS;
        Self {
            a: k * model.a[1].max(0.0),
            b: k * model.b[1].max(0.0),
        }
    }

    /// The floor for `samples`, an X-Trans mosaic: from its `noise` where
    /// that is known, else measured ([`Floor::measure`]).
    pub fn of(
        noise: Option<&NoiseModel>,
        samples: &[f32],
        width: usize,
        height: usize,
        pattern: &CfaPattern,
    ) -> Self {
        noise.map_or_else(
            || Self::measure(samples, width, height, pattern),
            Self::of_noise,
        )
    }

    /// The floor for `samples`, an X-Trans mosaic, from the noise
    /// measured on it ([`estimate_noise`]); zero where it measures none.
    pub fn measure(samples: &[f32], width: usize, height: usize, pattern: &CfaPattern) -> Self {
        estimate_noise(samples, width, height, pattern)
            .map(|estimate| Self::of_noise(&estimate.model))
            .unwrap_or_default()
    }

    /// The floor at green's `level`.
    fn at(&self, level: f32) -> f32 {
        (self.a * level.max(0.0) + self.b).max(0.0).sqrt()
    }
}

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
/// [`super::ca::fit_ca`] has it for Bayer. The guards' floor is
/// measured on `samples`.
pub fn fit_ca(
    samples: &[f32],
    width: usize,
    height: usize,
    pattern: &CfaPattern,
    options: &CaOptions,
) -> Result<(Vec<f32>, CaFit)> {
    fit_ca_knowing(samples, width, height, pattern, options, None)
}

/// [`fit_ca`] on a mosaic whose `noise` is known, in its own units
/// (the prepare's, `Prepared::noise_model`): the guards' floor is
/// taken from it rather than measured again. With none, measured.
pub fn fit_ca_knowing(
    samples: &[f32],
    width: usize,
    height: usize,
    pattern: &CfaPattern,
    options: &CaOptions,
    noise: Option<&NoiseModel>,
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
    fit.floor = Floor::of(noise, samples, width, height, pattern);
    for it in 0..options.iterations.max(1) {
        let (green, standin) = planes(&current, width, height, pattern, &table);
        let votes = measure_votes(&standin, width, height, &bayer)?;
        drop(standin);
        let stats = &mut fit.stats;
        let made = match fit_votes(&votes, width, height) {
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
        current = resample(&current, &green, width, height, &reads, &made, &fit.floor);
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
        current = resample(&current, &green, width, height, &reads, pass, &fit.floor);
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

/// One pass's fit from its votes, one a tile in row-major order, on a
/// `width` by `height` frame: [`super::ca::fit_votes`] decides whether
/// there is a shift to correct, and the shift is then the lens's,
/// [`Radial`], fitted to the same votes; the polynomial's where that
/// fit cannot be made. Shared.
pub fn fit_votes(
    votes: &[BlockVote],
    width: usize,
    height: usize,
) -> std::result::Result<Fit, NoFit> {
    let (down, across) = (origins(height).len(), origins(width).len());
    let mut fit = super::ca::fit_votes(votes, down, across)?;
    if let Some(radial) = Radial::fit(votes, across, width, height) {
        fit.radial = Some(radial);
        fit.max_shift = fit.largest_shift(down, across);
    }
    Ok(fit)
}

/// Coefficients of the lens's shift a color: the translation, vertical
/// then horizontal, and the radial terms.
const RADIAL_TERMS: usize = 4;

/// Passes of the reweighting that sets aside the tiles the lens does
/// not explain.
const ROBUST_PASSES: usize = 12;

/// Tukey's biweight's cut, in robust standard deviations: a tile whose
/// votes miss the model by more has no weight.
const TUKEY_CUT: f64 = 4.685;

/// The most the lens may shift a tile, against the largest shift the
/// tiles it kept voted: half again that, and a quarter of a pixel.
/// `solve` refuses only an exact zero pivot, and tiles that span little
/// of the frame's radii (a ring, a strip) leave the magnification's two
/// terms nearly one: their coefficients come out large and opposite,
/// agreeing with the votes where the tiles are and running away
/// between them. A ring of 40 tiles voting 0.8 px give or take 1.5
/// came out at `a` 29.6 and `b` -75.6, 8.2 px of shift inside it.
const PLAUSIBLE_GAIN: f64 = 1.5;
const PLAUSIBLE_SLACK: f64 = 0.25;

/// The lens's lateral CA as a shift of each of red and blue against
/// green: at a point `u` from the frame's center, in half diagonals,
/// `t + u (a + b |u|^2)`, a translation for a lens off the sensor's
/// center and a magnification that grows to the corners. The reference
/// fits a polynomial of order four in tile position to the 3x3 medians
/// of the votes, each direction on its own: sixteen coefficients free
/// to follow where the picture, not the lens, biases the votes, which
/// on X-Trans's softer stand-in is in the corners, where the shift is
/// largest. A lens's shift points along the radius, so this one has
/// four a color for both directions, fitted by weighted least squares
/// to the tiles' own votes, the tiles that miss it reweighted away
/// (Tukey's biweight on the robust scale of the misses). Past the
/// farthest tile the fit kept, the magnification is held at what it is
/// there: nothing measured it further out, and the cubic term, set by
/// tiles nearer the center, would otherwise run on to the limit in
/// corners no tile voted for. Shared.
#[derive(Debug, Clone, PartialEq)]
pub struct Radial {
    /// `[color]`, red then blue: `[t_v, t_h, a, b]`.
    coefficients: [[f64; RADIAL_TERMS]; 2],
    /// The frame's center, row then column.
    center: [f64; 2],
    /// Half the frame's diagonal, the unit of `u`.
    unit: f64,
    /// `[color]`: the radius, in half diagonals, of the farthest tile
    /// the fit kept, past which the magnification is held.
    reach: [f64; 2],
}

impl Radial {
    /// The model fitted to the tiles' `votes`, `across` a row, on a
    /// `width` by `height` frame; none where too few tiles vote a
    /// plausible shift, the equations have no solution, or the solution
    /// is not finite or shifts a tile further than the votes it kept
    /// allow ([`PLAUSIBLE_GAIN`]).
    fn fit(votes: &[BlockVote], across: usize, width: usize, height: usize) -> Option<Self> {
        let center = [height as f64 / 2.0, width as f64 / 2.0];
        let mut model = Self {
            coefficients: [[0.0; RADIAL_TERMS]; 2],
            center,
            unit: center[0].hypot(center[1]),
            reach: [0.0; 2],
        };
        let half = (STEP / 2) as f64;
        // Each color's largest vote among the tiles the fit kept.
        let mut largest = [0.0f64; 2];
        for c in 0..2 {
            // Each voting tile's two equations, vertical then
            // horizontal: the terms, the vote and the tile's weight.
            let mut tiles: Vec<[([f64; RADIAL_TERMS], f64); 2]> = Vec::new();
            let mut weights = Vec::new();
            let mut radii = Vec::new();
            for (i, vote) in votes.iter().enumerate() {
                let s = vote.shift[c].map(f64::from);
                if !(vote.weight > 0.0 && vote.weight.is_finite())
                    || s.iter().any(|s| s.is_nan() || s.abs() >= SHIFT_LIMIT)
                {
                    continue;
                }
                let y = ((i / across) * STEP) as f64 + half;
                let x = ((i % across) * STEP) as f64 + half;
                let (u, r2) = model.position(y, x);
                tiles.push(std::array::from_fn(|dir| {
                    let mut terms = [0.0; RADIAL_TERMS];
                    terms[dir] = 1.0;
                    terms[2] = u[dir];
                    terms[3] = u[dir] * r2;
                    (terms, s[dir])
                }));
                weights.push(f64::from(vote.weight));
                radii.push(r2.sqrt());
            }
            if tiles.len() < 2 * RADIAL_TERMS {
                return None;
            }
            let mut robust = vec![1.0f64; tiles.len()];
            let mut p = [0.0f64; RADIAL_TERMS];
            for _ in 0..ROBUST_PASSES {
                let n = RADIAL_TERMS;
                let (mut m, mut b) = (vec![0.0f64; n * n], vec![0.0f64; n]);
                for ((tile, w), r) in tiles.iter().zip(&weights).zip(&robust) {
                    let w = w * r;
                    for (terms, s) in tile {
                        for j in 0..n {
                            b[j] += w * terms[j] * s;
                            for k in 0..n {
                                m[j * n + k] += w * terms[j] * terms[k];
                            }
                        }
                    }
                }
                p.copy_from_slice(&solve(n, &mut m, &mut b)?);
                // Each tile's miss, the robust scale of the misses (the
                // median as a standard deviation), and the biweight.
                let misses: Vec<f64> = tiles
                    .iter()
                    .map(|tile| {
                        tile.iter()
                            .map(|(terms, s)| {
                                let e = s - terms.iter().zip(&p).map(|(t, p)| t * p).sum::<f64>();
                                e * e
                            })
                            .sum::<f64>()
                            .sqrt()
                    })
                    .collect();
                let mut sorted = misses.clone();
                sorted.sort_by(f64::total_cmp);
                let scale = 1.4826 * sorted[sorted.len() / 2].max(1e-3);
                for (r, miss) in robust.iter_mut().zip(&misses) {
                    let u = miss / (TUKEY_CUT * scale);
                    *r = if u < 1.0 { (1.0 - u * u).powi(2) } else { 0.0 };
                }
            }
            model.coefficients[c] = p;
            // The last pass's weights are the final fit's.
            model.reach[c] = radii
                .iter()
                .zip(&robust)
                .filter(|(_, r)| **r > 0.0)
                .map(|(radius, _)| *radius)
                .fold(0.0, f64::max);
            largest[c] = tiles
                .iter()
                .zip(&robust)
                .filter(|(_, r)| **r > 0.0)
                .map(|(tile, _)| tile[0].1.hypot(tile[1].1))
                .fold(0.0, f64::max);
        }
        let down = votes.len().div_ceil(across);
        model.plausible(largest, down, across).then_some(model)
    }

    /// Whether the fit is finite and, at every tile of a grid `down` by
    /// `across`, shifts each color by no more than [`PLAUSIBLE_GAIN`]
    /// times the `largest` shift its kept tiles voted, and
    /// [`PLAUSIBLE_SLACK`]. Past the reach the shift is held, so the
    /// tiles bound it everywhere.
    fn plausible(&self, largest: [f64; 2], down: usize, across: usize) -> bool {
        let finite = self.coefficients.iter().flatten().all(|k| k.is_finite())
            && self.reach.iter().all(|r| r.is_finite());
        let half = (STEP / 2) as f64;
        finite
            && (0..down).all(|v| {
                (0..across).all(|h| {
                    let s = self.unclamped((v * STEP) as f64 + half, (h * STEP) as f64 + half);
                    (0..2).all(|c| {
                        let shift = s[c][0].hypot(s[c][1]);
                        shift.is_finite() && shift <= PLAUSIBLE_GAIN * largest[c] + PLAUSIBLE_SLACK
                    })
                })
            })
    }

    /// The point (`y`, `x`) from the center in half diagonals, and its
    /// squared distance.
    fn position(&self, y: f64, x: f64) -> ([f64; 2], f64) {
        let u = [
            (y - self.center[0]) / self.unit,
            (x - self.center[1]) / self.unit,
        ];
        (u, u[0] * u[0] + u[1] * u[1])
    }

    /// The shift at (`y`, `x`), `[color][direction]`, the magnification
    /// held past the color's reach, clamped to [`SHIFT_LIMIT`].
    fn at(&self, y: f64, x: f64) -> [[f64; 2]; 2] {
        self.unclamped(y, x)
            .map(|s| s.map(|s| s.clamp(-SHIFT_LIMIT, SHIFT_LIMIT)))
    }

    /// The shift at (`y`, `x`), `[color][direction]`, the magnification
    /// held past the color's reach.
    fn unclamped(&self, y: f64, x: f64) -> [[f64; 2]; 2] {
        let (u, r2) = self.position(y, x);
        std::array::from_fn(|c| {
            let [tv, th, a, b] = self.coefficients[c];
            let (r, reach) = (r2.sqrt(), self.reach[c]);
            // Past the reach, the radial part as it is there, along the
            // same radius.
            let (u, r2) = if r > reach {
                let s = reach / r;
                ([u[0] * s, u[1] * s], reach * reach)
            } else {
                (u, r2)
            };
            let k = a + b * r2;
            [tv + u[0] * k, th + u[1] * k]
        })
    }

    /// The shift at the center of the interior of tile (`v`, `h`),
    /// counted from one as [`Fit::shift_at`] counts them.
    pub(super) fn at_tile(&self, v: usize, h: usize) -> [[f64; 2]; 2] {
        let half = (STEP / 2) as f64;
        self.at(
            ((v - 1) * STEP) as f64 + half,
            ((h - 1) * STEP) as f64 + half,
        )
    }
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
/// otherwise, then read the patch's edge otherwise (§821).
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
/// tile, kept at or above zero; green as it was. The guards discount
/// `floor` from green's change.
fn resample(
    samples: &[f32],
    green: &[f32],
    width: usize,
    height: usize,
    reads: &Reads,
    fit: &Fit,
    floor: &Floor,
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
                        .resample(samples, green, &shifted, reads, floor, (width, height))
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
    /// from the site's color round the point its light came from, the
    /// first widened by how much green changes there.
    fn resample(
        &self,
        samples: &[f32],
        green: &[f32],
        shifted: &[(f32, f32)],
        reads: &Reads,
        floor: &Floor,
        (width, height): (usize, usize),
    ) -> f32 {
        let i = self.y * width + self.x;
        let g0 = green[i];
        let cur = samples[i];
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
        // How much green changes between here and the shifted points,
        // by the read's positive part: a correction is also taken where
        // it grows the color difference by less than that, and an
        // overshoot that small is kept.
        let (mut change, mut weight) = (0.0f32, 0.0f32);
        for &(w, _, gs) in taps {
            let w = w.max(0.0);
            change += w * (g0 - gs).abs();
            weight += w;
        }
        // Less what noise alone reads there: on flat green the guards
        // are the reference's, however noisy it is.
        let change = (change / weight.max(1e-12) - floor.at(g0)).max(0.0);
        let rbint = g0 - int;
        if (rbint - cur).abs() >= 0.25 * (rbint + cur) {
            // Weight by how far green at the shifted points is from
            // green here.
            let (mut num, mut den) = (0.0f32, 0.0f32);
            for &(w, d, gs) in taps {
                let p = w.max(0.0) / (EPS + (g0 - gs).abs());
                num += p * d;
                den += p;
            }
            int = num / den;
        }
        guarded(g0, cur, int, change)
    }
}

/// The value at a site of green `g0` and value `cur` after a
/// correction to the color difference `int`, through the guards:
/// [`taken`] of the way to it, then [`desaturated`] of the way to the
/// mean of the two differences.
fn guarded(g0: f32, cur: f32, int: f32, change: f32) -> f32 {
    let old = g0 - cur;
    let value = toward(cur, g0 - int, taken(old, int, change));
    toward(value, g0 - 0.5 * (old + int), desaturated(old, int, change))
}

/// How much of a correction from the color difference `old` to `int`
/// the resample takes: all where it lessens the difference, as the
/// reference does, or grows it by less than `change`, how much green
/// changes between the site and the shifted points; none where it grows
/// it by `2 change` or more; in between, a ramp. A hard switch at
/// `change` jumped by `change` as the decision flipped on the last bit
/// of its operands (on one GPU against the reference) or between
/// neighbors alike; the ramp is continuous. At `change` zero it is the
/// reference's switch, which jumps by nothing there.
fn taken(old: f32, int: f32, change: f32) -> f32 {
    let grows = int.abs() - old.abs();
    if grows < change {
        1.0
    } else {
        ((2.0 * change - grows) / change.max(1e-12)).clamp(0.0, 1.0)
    }
}

/// How far the resample desaturates (the mean of `old` and `int` in
/// the correction's place) where the correction overshot: none where
/// the difference does not change sign, as the reference has it, or
/// crosses zero by no more than `change` (a real shift moves the
/// difference across zero by as much as green moves there; the
/// reference halves those, and left a fringe on each flank of an
/// edge); all from `2 change`, a ramp between, as [`taken`]'s.
fn desaturated(old: f32, int: f32, change: f32) -> f32 {
    if old * int >= 0.0 {
        0.0
    } else {
        ((int.abs() - change) / change.max(1e-12)).clamp(0.0, 1.0)
    }
}

/// `from` moved `share` of the way to `to`: each of them exactly at the
/// ends, so where a ramp is not on the value is the switch's.
fn toward(from: f32, to: f32, share: f32) -> f32 {
    if share >= 1.0 {
        to
    } else if share <= 0.0 {
        from
    } else {
        from + share * (to - from)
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

    /// A correction that lessens the color difference is taken, as the
    /// reference takes it; one that grows it is taken only while it
    /// grows by less than green changes there, so on flat green (a
    /// defocused light's colored rim) it is refused as the reference
    /// refuses it.
    #[test]
    fn a_correction_is_taken_where_green_changes_as_much() {
        assert_eq!(taken(0.10, 0.04, 0.0), 1.0);
        assert_eq!(taken(-0.10, 0.04, 0.0), 1.0);
        assert_eq!(taken(0.04, 0.10, 0.0), 0.0);
        assert_eq!(taken(0.04, 0.10, 0.02), 0.0);
        assert_eq!(taken(0.04, 0.10, 0.07), 1.0);
        assert_eq!(taken(0.04, -0.10, 0.07), 1.0);
        assert_eq!(taken(0.04, 0.04, 0.0), 0.0);
        // Grown by 0.06 against a change of 0.05: on the ramp.
        assert!((taken(0.04, 0.10, 0.05) - 0.8).abs() < 1e-5);
    }

    /// An overshoot is desaturated where the difference crosses zero by
    /// at least as much as green changes there, as the reference does
    /// on flat green; one that crosses by less is the shift's, kept.
    #[test]
    fn an_overshoot_smaller_than_green_s_change_is_kept() {
        assert_eq!(desaturated(0.10, -0.04, 0.0), 1.0);
        assert_eq!(desaturated(-0.10, 0.04, 0.02), 1.0);
        assert_eq!(desaturated(0.10, -0.04, 0.05), 0.0);
        assert_eq!(desaturated(0.10, -0.04, 0.04), 0.0);
        assert_eq!(desaturated(0.10, 0.04, 0.0), 0.0);
        assert_eq!(desaturated(0.0, -0.04, 0.0), 0.0);
        // Crossed by 0.04 against a change of 0.03: on the ramp.
        assert!((desaturated(-0.10, 0.04, 0.03) - 1.0 / 3.0).abs() < 1e-5);
    }

    /// The guards are continuous in green's change: a nudge of 1e-6 to
    /// it moves no value by more than a few times that, at their
    /// thresholds (a correction growing the difference by exactly the
    /// change, one crossing zero by exactly it) and off them. A switch
    /// there jumped by the change, at least 5e-3 here, as one GPU's
    /// last bits flipped it against the reference's. The ramp's slope
    /// grows with the old difference over the change, so the bound is
    /// taken with that.
    #[test]
    fn a_last_bit_of_green_s_change_moves_no_value_by_a_step() {
        let g0 = 0.5f32;
        let mut cases = Vec::new();
        for i in 0..=20 {
            let old = -0.2 + 0.02 * i as f32;
            for c in [0.005f32, 0.01, 0.03, 0.1] {
                // On the take's threshold, both ways round.
                cases.push((old, old.signum() * (old.abs() + c), c));
                // On the desaturation's, and at twice it.
                cases.push((old, -old.signum() * c, c));
                cases.push((old, -old.signum() * 2.0 * c, c));
                // And a spread off them.
                for j in 0..=20 {
                    cases.push((old, -0.2 + 0.02 * j as f32, c));
                }
            }
        }
        let nudge = 1e-6f32;
        let mut worst = 0f32;
        for (old, int, c) in cases {
            let cur = g0 - old;
            let a = guarded(g0, cur, int, c);
            let b = guarded(g0, cur, int, c + nudge);
            let bound = nudge * (4.0 + old.abs() / c) + 1e-6;
            assert!(
                (a - b).abs() <= bound,
                "old {old} int {int} change {c}: {a} to {b}"
            );
            worst = worst.max((a - b).abs());
        }
        assert!(worst < 5e-5, "{worst}");
    }

    /// Votes on a 6000x4000 frame's tiles from a lens's shift, a
    /// little noise on each, and a tenth of the tiles voting what the
    /// picture made of them (shifts out to three pixels, which the
    /// reference's polynomial follows): the lens's shift comes back at
    /// every tile, the tiles that missed it set aside.
    #[test]
    fn the_lens_s_shift_is_fitted_past_the_tiles_that_miss_it() {
        let (w, h) = (6000, 4000);
        let (down, across) = (origins(h).len(), origins(w).len());
        let lens = Radial {
            coefficients: [[0.15, -0.1, 0.6, 0.5], [-0.05, 0.2, -0.4, -0.3]],
            center: [h as f64 / 2.0, w as f64 / 2.0],
            unit: (h as f64 / 2.0).hypot(w as f64 / 2.0),
            reach: [f64::INFINITY; 2],
        };
        // A fixed scramble of the tile index, for noise and outliers.
        let hash = |i: usize, k: usize| {
            let z = (i as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)
                ^ (k as u64).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            ((z.wrapping_mul(0x94d0_49bb_1331_11eb) >> 40) as f64) / f64::from(1u32 << 24)
        };
        let votes: Vec<BlockVote> = (0..down * across)
            .map(|i| {
                let truth = lens.at_tile(i / across + 1, i % across + 1);
                let wrong = hash(i, 0) < 0.1;
                let shift = std::array::from_fn(|c| {
                    std::array::from_fn(|d| {
                        let k = 1 + 2 * c + d;
                        let s = if wrong {
                            6.0 * hash(i, k) - 3.0
                        } else {
                            truth[c][d] + 0.1 * (hash(i, k) - 0.5)
                        };
                        s as f32
                    })
                });
                BlockVote {
                    shift,
                    weight: 1.0 + hash(i, 9) as f32,
                }
            })
            .collect();
        let fitted = Radial::fit(&votes, across, w, h).expect("a fit");
        let mut worst = 0.0f64;
        for v in 1..=down {
            for hh in 1..=across {
                let (a, b) = (fitted.at_tile(v, hh), lens.at_tile(v, hh));
                for c in 0..2 {
                    for d in 0..2 {
                        worst = worst.max((a[c][d] - b[c][d]).abs());
                    }
                }
            }
        }
        assert!(worst < 0.05, "worst miss {worst} px: {fitted:?}");
    }

    /// Votes only from the tiles within 0.4 of the half diagonal, from
    /// a lens whose shift would reach the limit in the corners: the
    /// shift is fitted where they voted, and past the farthest of them
    /// the magnification is held, so the corners get what the edge of
    /// the votes measured, not the cubic term run on to the limit.
    #[test]
    fn the_lens_is_held_past_the_tiles_that_voted() {
        let (w, h) = (6000, 4000);
        let (down, across) = (origins(h).len(), origins(w).len());
        let lens = Radial {
            coefficients: [[0.0, 0.0, 0.5, 6.0], [0.0, 0.0, -0.3, -4.0]],
            center: [h as f64 / 2.0, w as f64 / 2.0],
            unit: (h as f64 / 2.0).hypot(w as f64 / 2.0),
            reach: [f64::INFINITY; 2],
        };
        let near = |v: usize, hh: usize| {
            let y = ((v - 1) * STEP + STEP / 2) as f64;
            let x = ((hh - 1) * STEP + STEP / 2) as f64;
            lens.position(y, x).1.sqrt() < 0.4
        };
        let votes: Vec<BlockVote> = (0..down * across)
            .map(|i| {
                let (v, hh) = (i / across + 1, i % across + 1);
                let truth = lens.at_tile(v, hh);
                BlockVote {
                    shift: truth.map(|s| s.map(|s| s as f32)),
                    weight: if near(v, hh) { 1.0 } else { 0.0 },
                }
            })
            .collect();
        let fitted = Radial::fit(&votes, across, w, h).expect("a fit");
        for reach in fitted.reach {
            assert!(reach > 0.35 && reach < 0.4, "{reach}");
        }
        // Where the tiles voted, the lens's shift.
        for v in 1..=down {
            for hh in (1..=across).filter(|&hh| near(v, hh)) {
                let (a, b) = (fitted.at_tile(v, hh), lens.at_tile(v, hh));
                for c in 0..2 {
                    for d in 0..2 {
                        assert!((a[c][d] - b[c][d]).abs() < 1e-3, "{a:?} {b:?}");
                    }
                }
            }
        }
        // In a corner, the shift at the reach along the same radius,
        // well inside the limit the cubic term would have run to.
        let corner = fitted.at(0.0, 0.0);
        let (u, r2) = fitted.position(0.0, 0.0);
        for c in 0..2 {
            let s = fitted.reach[c] / r2.sqrt();
            let held = fitted.at(
                fitted.center[0] + u[0] * s * fitted.unit,
                fitted.center[1] + u[1] * s * fitted.unit,
            );
            for d in 0..2 {
                assert!((corner[c][d] - held[c][d]).abs() < 1e-9);
                assert!(corner[c][d].abs() < 1.0, "{corner:?}");
            }
        }
        assert!(lens.at(0.0, 0.0)[0][1].abs() >= SHIFT_LIMIT);
    }

    /// Too few tiles voting a plausible shift make no lens fit, and the
    /// polynomial's shift is read.
    #[test]
    fn too_few_plausible_votes_make_no_lens_fit() {
        let vote = |s: f32| BlockVote {
            shift: [[s; 2]; 2],
            weight: 1.0,
        };
        let mut votes = vec![vote(5.0); 40];
        votes[..7].fill(vote(0.3));
        assert!(Radial::fit(&votes, 8, 900, 600).is_none());
    }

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
        assert!(fit.passes.iter().all(|pass| pass.radial.is_some()));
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

    /// Gaussian noise of `sigma` on `base`, from a fixed scramble.
    fn noisy(base: &[f32], sigma: f32, seed: u64) -> Vec<f32> {
        let uniform = |i: usize, k: u64| {
            let z = (i as u64 ^ seed.wrapping_mul(0x632b_e59b_d9b4_e019))
                .wrapping_mul(0x9e37_79b9_7f4a_7c15)
                ^ k.wrapping_mul(0xbf58_476d_1ce4_e5b9);
            let z = (z ^ (z >> 31)).wrapping_mul(0x94d0_49bb_1331_11eb);
            ((z >> 40) as f64 + 0.5) / f64::from(1u32 << 24)
        };
        base.iter()
            .enumerate()
            .map(|(i, &v)| {
                let (u1, u2) = (uniform(i, 1), uniform(i, 2));
                let g = (-2.0 * u1.ln()).sqrt() * (std::f64::consts::TAU * u2).cos();
                v + sigma * g as f32
            })
            .collect()
    }

    /// A pass's fit whose shift is `shift` everywhere: the reference's
    /// gate passed on votes scattered about zero, the lens then set to
    /// that translation.
    fn translation(width: usize, height: usize, shift: [[f64; 2]; 2]) -> Fit {
        let tiles = origins(height).len() * origins(width).len();
        let votes: Vec<BlockVote> = (0..tiles)
            .map(|i| BlockVote {
                shift: [[(i * 7 % 11) as f32 / 5.0 - 1.0; 2]; 2],
                weight: 1.0,
            })
            .collect();
        let mut fit = fit_votes(&votes, width, height).expect("a fit");
        let center = [height as f64 / 2.0, width as f64 / 2.0];
        fit.radial = Some(Radial {
            coefficients: shift.map(|[v, h]| [v, h, 0.0, 0.0]),
            center,
            unit: center[0].hypot(center[1]),
            reach: [f64::INFINITY; 2],
        });
        fit
    }

    /// The guards on flat green: noise alone, which the measure of
    /// green's change reads as change, does not widen them. On a flat,
    /// noisy mosaic with a shift forced on it, the resample with the
    /// floor measured on the mosaic is the reference's, whose guards
    /// green's change does not widen; without the floor, a tenth or more
    /// of the sites take what the reference refuses.
    #[test]
    fn noise_alone_does_not_widen_the_guards() {
        let (w, h) = (600, 480);
        let p = CfaPattern::xtrans();
        let base: Vec<f32> = (0..w * h)
            .map(|i| match p.color_at(i / w, i % w) {
                CfaColor::Red => 0.2,
                CfaColor::Blue => 0.25,
                _ => 0.3,
            })
            .collect();
        let sites = (0..w * h)
            .filter(|&i| p.color_at(i / w, i % w) != CfaColor::Green)
            .count();
        let (table, reads) = (interpolation(&p), Reads::new(&p));
        for (sigma, shift) in [
            (0.01, [[0.6, -0.4], [-0.5, 0.3]]),
            (0.03, [[1.7, -1.3], [-1.5, 2.2]]),
        ] {
            let mosaic = noisy(&base, sigma, 7);
            let fit = translation(w, h, shift);
            let green = green_plane(&mosaic, w, h, &p, &table);
            let run = |floor: Floor| resample(&mosaic, &green, w, h, &reads, &fit, &floor);
            let reference = run(Floor { a: 0.0, b: 1e6 });
            let differ = |out: Vec<f32>| {
                out.iter().zip(&reference).filter(|(a, b)| a != b).count() as f64 / sites as f64
            };
            let floor = Floor::measure(&mosaic, w, h, &p);
            let read = floor.at(0.3) / (FLOOR_SIGMAS * sigma);
            assert!(
                (read - 1.0).abs() < 0.1,
                "the floor read {read} of its sigma"
            );
            let (floored, bare) = (differ(run(floor)), differ(run(Floor::default())));
            assert!(
                floored < 1e-3,
                "{floored} differ with the floor, sigma {sigma}"
            );
            assert!(bare > 0.1, "{bare} differ without it, sigma {sigma}");
        }
    }

    /// The guards at edges, in a little noise: the floor discounts what
    /// noise reads, and where green changes by more, at the texture's
    /// edges, the guards still widen: at more than half the sites they
    /// widen at without the floor.
    #[test]
    fn the_guards_still_widen_at_noisy_edges() {
        let (w, h) = (400, 320);
        let p = CfaPattern::xtrans();
        let (_, shifted) = aberrated(w, h, &p, 0.005, -0.004);
        let (_, fit) = fit_ca(&shifted, w, h, &p, &CaOptions::default()).unwrap();
        let mosaic = noisy(&shifted, 0.002, 3);
        let (table, reads) = (interpolation(&p), Reads::new(&p));
        let green = green_plane(&mosaic, w, h, &p, &table);
        let run = |floor: Floor| resample(&mosaic, &green, w, h, &reads, &fit.passes[0], &floor);
        let reference = run(Floor { a: 0.0, b: 1e6 });
        let count = |out: Vec<f32>| out.iter().zip(&reference).filter(|(a, b)| a != b).count();
        let floor = Floor::measure(&mosaic, w, h, &p);
        let (floored, bare) = (count(run(floor)), count(run(Floor::default())));
        assert!(floor.at(0.4) > 0.0);
        assert!(
            2 * floored > bare,
            "{floored} sites widen with the floor, {bare} without"
        );
    }

    /// A fit told the frame's noise takes its floor from it, and the
    /// noise it would have measured gives the fit that measures it, to
    /// the bit: what the develop hands it is that noise, measured once.
    #[test]
    fn a_known_noise_is_the_floor_and_measuring_it_agrees() {
        let (w, h) = (400, 320);
        let p = CfaPattern::xtrans();
        let (_, shifted) = aberrated(w, h, &p, 0.005, -0.004);
        let mosaic = noisy(&shifted, 0.004, 5);
        let options = CaOptions::default();
        let (measuring, fit) = fit_ca(&mosaic, w, h, &p, &options).unwrap();
        assert!(fit.stats.corrected && fit.floor.at(0.4) > 0.0);

        let measured = estimate_noise(&mosaic, w, h, &p).unwrap().model;
        let (told, same) = fit_ca_knowing(&mosaic, w, h, &p, &options, Some(&measured)).unwrap();
        assert_eq!(same.floor, fit.floor);
        assert_eq!(told, measuring);

        let louder = NoiseModel {
            a: measured.a.map(|a| 4.0 * a),
            b: measured.b.map(|b| 4.0 * b),
        };
        let (_, loud) = fit_ca_knowing(&mosaic, w, h, &p, &options, Some(&louder)).unwrap();
        assert_eq!(loud.floor, Floor::of_noise(&louder));
        assert_ne!(loud.floor, fit.floor);
    }

    /// Votes only from a thin ring of tiles, 0.8 px give or take 1.5:
    /// the ring spans so little of the frame's radii that the
    /// magnification's two terms are nearly one, and the fit agrees with
    /// the votes on the ring by large, opposite coefficients that shift
    /// the tiles inside it past anything the ring voted. That fit is
    /// refused, and the polynomial is read.
    #[test]
    fn a_lens_running_away_between_its_tiles_is_refused() {
        let (w, h) = (6000, 4000);
        let (down, across) = (origins(h).len(), origins(w).len());
        let frame = Radial {
            coefficients: [[0.0; RADIAL_TERMS]; 2],
            center: [h as f64 / 2.0, w as f64 / 2.0],
            unit: (h as f64 / 2.0).hypot(w as f64 / 2.0),
            reach: [f64::INFINITY; 2],
        };
        let hash = |i: usize, k: usize| {
            let z = (i as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)
                ^ (k as u64).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            ((z.wrapping_mul(0x94d0_49bb_1331_11eb) >> 40) as f64) / f64::from(1u32 << 24)
        };
        let votes: Vec<BlockVote> = (0..down * across)
            .map(|i| {
                let y = ((i / across) * STEP + STEP / 2) as f64;
                let x = ((i % across) * STEP + STEP / 2) as f64;
                let radius = frame.position(y, x).1.sqrt();
                BlockVote {
                    shift: std::array::from_fn(|c| {
                        std::array::from_fn(|d| (0.8 + 3.0 * (hash(i, 1 + 2 * c + d) - 0.5)) as f32)
                    }),
                    weight: if (0.62..0.635).contains(&radius) {
                        1.0
                    } else {
                        0.0
                    },
                }
            })
            .collect();
        assert!(votes.iter().filter(|v| v.weight > 0.0).count() >= 2 * RADIAL_TERMS);
        assert!(Radial::fit(&votes, across, w, h).is_none());
    }

    /// A fit that is not finite is not plausible however small its
    /// shift reads: a NaN passes `clamp`, and would pass a bound.
    #[test]
    fn a_fit_that_is_not_finite_is_refused() {
        let (w, h) = (900, 600);
        let (down, across) = (origins(h).len(), origins(w).len());
        let lens = Radial {
            coefficients: [[0.1, -0.1, 0.3, 0.2], [0.0, 0.1, -0.2, -0.1]],
            center: [h as f64 / 2.0, w as f64 / 2.0],
            unit: (h as f64 / 2.0).hypot(w as f64 / 2.0),
            reach: [1.0; 2],
        };
        assert!(lens.plausible([1.0; 2], down, across));
        assert!(!lens.plausible([0.01; 2], down, across));
        for bad in [f64::NAN, f64::INFINITY] {
            let mut broken = lens.clone();
            broken.coefficients[1][3] = bad;
            assert!(!broken.plausible([1.0; 2], down, across));
            let mut broken = lens.clone();
            broken.reach[0] = bad;
            assert!(!broken.plausible([1.0; 2], down, across));
        }
    }
}
