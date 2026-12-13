//! Lateral CA measured at the frame's edges, for the lens's fit.
//!
//! The tiles' votes are biased where the picture is: across a colored
//! edge (sky against dark wood) red less green steps with no
//! aberration at all, and a tile's vote reads that step as a shift, so
//! the tiles with edges vote too much and the tiles without vote
//! nothing. Here the shift is read where it can be read cleanly: at
//! strong straight edges whose normal points along the radius, each
//! color's position across the edge taken from that color's own sites,
//! its profile scaled to its own contrast, so a color's contrast does
//! not move it. Red's and blue's offsets from green there, along the
//! outward normal, are what the lens's fit ([`super::Radial`]) is made
//! to cancel.
//!
//! The stages are the GPU's (`ca_xtrans.wgsl`'s `edges`) and in its
//! order: the structure tensor of green at every fourth site of the
//! frame, over the 15x15 round it (here by running sums, on the GPU
//! summed outright); in each cell of 24x24 sites, the candidate with
//! the strongest edge, of those that are straight and face the center;
//! and that candidate's profiles. What becomes of the profiles (which
//! edges read cleanly, their offsets) is [`edges`], which both paths
//! run on the CPU.

use rayon::prelude::*;

use super::Colors;
use crate::raw::CfaPattern;

/// No candidate is nearer the frame's edge than this, so that its
/// window and its profile's sites are inside. Shared.
pub const MARGIN: usize = 16;
/// The candidates are every this many sites, down and across. Shared.
pub const GRID: usize = 4;
/// The side of a cell, which gives one edge at most. Shared.
pub const CELL: usize = 24;
/// Half the side of the window the structure tensor sums over. Shared.
pub const WINDOW: usize = 7;
/// A straight edge's coherence, `((l1 - l2) / (l1 + l2))^2` of the
/// tensor's eigenvalues, is at least this. Shared.
pub const COHERENCE: f32 = 0.85;
/// The cosine between an edge's normal and the radius is at least
/// this. Shared.
pub const FACING: f32 = 0.85;
/// No edge nearer the center than this, in half diagonals: the shift
/// there is too small to read. Shared.
pub const INNER: f32 = 0.3;
/// A profile reads its sites within this across the edge, either way.
/// The profile's limits sit between the distances an edge along an
/// axis puts its sites at (whole sites across it, whole sites along
/// it, and the bins' centers on them), so that a normal a rounding off
/// the axis moves no site across one: the GPU's normals are the CPU's
/// to a rounding.
const REACH: f32 = 7.25;
/// And within this along it, either way.
const ALONG: f32 = 10.25;
/// Beyond this across the edge are its plateaus; within it, its
/// position is the area under the scaled profile.
const HALF: f32 = 4.5;
/// The profile's bins, half a site wide across the edge, centered on
/// the whole and half sites from -7 to 7.
const BIN: f32 = 0.5;
const BINS: usize = 29;
/// Half the span of the bins within `HALF` of the edge, whose centers
/// run from -4 to 4: the position of a step at the edge is this less
/// the area under the scaled profile there.
const AREA_HALF: f32 = 4.25;
/// The fewest edges the lens is fitted to; with fewer, it is fitted to
/// the votes. Frames of the sensor's size give from none to five
/// thousand; on the frames measured, as few as 78 to 130 fitted closer
/// than the votes, while the tests' 400x320 texture, the same picture
/// in every color, gives 55 soft edges whose offsets read 0.075 px
/// from none and fit 0.16 px of shift. Shared.
pub const MIN_EDGES: usize = 100;

/// Where an edge was found: its site, its unit normal (column, row),
/// `+1` or `-1` for the normal pointing out from the center or in, and
/// its distance from the center in half diagonals. Shared.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Candidate {
    pub y: u32,
    pub x: u32,
    pub normal: [f32; 2],
    pub out: f32,
    pub radius: f32,
}

/// One color's profile across an edge: its position along the normal
/// (where its step is), its contrast (high plateau less low), and its
/// plateaus' noise (the larger standard deviation). Shared.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Profile {
    pub position: f32,
    pub contrast: f32,
    pub noise: f32,
}

/// A cell's edge, as measured: where, and each color's profile, none
/// where too few of its sites fall on a plateau or the bins. Shared.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Measured {
    pub at: Candidate,
    pub profiles: [Option<Profile>; 3],
}

/// An edge that read cleanly: where, and red's and blue's offsets from
/// green along the outward normal, in sites.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Edge {
    pub at: Candidate,
    pub offset: [f32; 2],
}

/// The cells across and down of a `width` by `height` frame. Shared.
pub fn cells(width: usize, height: usize) -> (usize, usize) {
    (width.div_ceil(CELL), height.div_ceil(CELL))
}

/// The frame's center (column, row) and half its diagonal, as the
/// candidates measure from them.
fn center(width: usize, height: usize) -> ([f32; 2], f32) {
    let c = [(width - 1) as f32 / 2.0, (height - 1) as f32 / 2.0];
    (c, (c[0] * c[0] + c[1] * c[1]).sqrt())
}

/// The candidate at (`y`, `x`) by its tensor's sums, and its strength
/// (the larger eigenvalue), where its edge is straight, faces the
/// center, and is not too near it. Shared with the GPU's order of
/// operations: the eigenvector by the closed form, no angle.
pub fn candidate(
    (y, x): (usize, usize),
    [jxx, jyy, jxy]: [f32; 3],
    (width, height): (usize, usize),
) -> Option<(f32, Candidate)> {
    let tr = jxx + jyy;
    if tr <= 0.0 {
        return None;
    }
    let dd = (jxx - jyy) * (jxx - jyy) + 4.0 * jxy * jxy;
    if dd < COHERENCE * tr * tr {
        return None;
    }
    let d = dd.sqrt();
    let l1 = 0.5 * (tr + d);
    // The major eigenvector, from whichever row is the better
    // conditioned.
    let (vx, vy) = if jxx >= jyy {
        (l1 - jyy, jxy)
    } else {
        (jxy, l1 - jxx)
    };
    let len = (vx * vx + vy * vy).sqrt();
    if len <= 0.0 {
        return None;
    }
    let normal = [vx / len, vy / len];
    let ([cx, cy], unit) = center(width, height);
    let (dx, dy) = (x as f32 - cx, y as f32 - cy);
    let dist = (dx * dx + dy * dy).sqrt();
    let radius = dist / unit;
    if radius < INNER {
        return None;
    }
    let facing = (normal[0] * dx + normal[1] * dy) / dist;
    if facing.abs() < FACING {
        return None;
    }
    let out = if facing < 0.0 { -1.0 } else { 1.0 };
    Some((
        l1,
        Candidate {
            y: y as u32,
            x: x as u32,
            normal,
            out,
            radius,
        },
    ))
}

/// Green at (`y`, `x`), smoothed: the mean of the green sites in the
/// 3x3 round it, inside the frame, summed a row at a time and the rows
/// then added, top first. The GPU's candidates take it in this order,
/// and [`smooth_band`] does by sums of three across and three down.
fn smooth_at(
    samples: &[f32],
    colors: &Colors,
    (width, height): (usize, usize),
    (y, x): (usize, usize),
) -> f32 {
    let (mut sum, mut count) = (0.0f32, 0.0f32);
    for yy in y.saturating_sub(1)..=(y + 1).min(height - 1) {
        let mut row = 0.0f32;
        for xx in x.saturating_sub(1)..=(x + 1).min(width - 1) {
            if colors.at(yy, xx) == 1 {
                row += samples[yy * width + xx];
                count += 1.0;
            }
        }
        sum += row;
    }
    sum / count
}

/// Smoothed green on rows `top..top + rows` and columns `left..left +
/// cols`, as [`smooth_at`] has it, to the bit: inside the frame by
/// green masked (other sites zero, which adds nothing), summed three
/// across and then three down, over the 3x3's count of green sites,
/// which there depends on the site of the period alone; into
/// `band.green`, `cols` a row.
fn smooth_band(
    samples: &[f32],
    colors: &Colors,
    (width, height): (usize, usize),
    (top, rows): (usize, usize),
    (left, cols): (usize, usize),
    band: &mut Band,
) {
    let Band {
        across,
        masked,
        green: out,
        ..
    } = band;
    let counts: [[f32; 6]; 6] = std::array::from_fn(|py| {
        std::array::from_fn(|px| {
            let mut n = 0.0;
            for dy in 0..3 {
                for dx in 0..3 {
                    if colors.at(py + 5 + dy, px + 5 + dx) == 1 {
                        n += 1.0;
                    }
                }
            }
            n
        })
    });
    // Sums of three across, of green masked, on the rows the band
    // reads (one above it to one below) and the columns, inside the
    // frame.
    let first = top.saturating_sub(1);
    let last = (top + rows).min(height - 1);
    let m_left = left.saturating_sub(1);
    let m_cols = (left + cols).min(width - 1) + 1 - m_left;
    refill(across, (last + 1 - first) * cols, 0.0);
    refill(masked, m_cols, 0.0);
    for (y, row) in (first..=last).zip(across.chunks_mut(cols)) {
        // A period at a time, the row's colors known.
        let period: [u8; 6] = std::array::from_fn(|k| colors.at(y, m_left + k));
        let source = &samples[y * width + m_left..y * width + m_left + m_cols];
        for (m, s) in masked.chunks_mut(6).zip(source.chunks(6)) {
            for (k, (m, &s)) in m.iter_mut().zip(s).enumerate() {
                *m = if period[k] == 1 { s } else { 0.0 };
            }
        }
        for (c, a) in row.iter_mut().enumerate() {
            let x = left + c;
            if x > 0 && x + 1 < width {
                let i = x - m_left;
                *a = (masked[i - 1] + masked[i]) + masked[i + 1];
            }
        }
    }
    refill(out, rows * cols, 0.0);
    for (k, row) in out.chunks_mut(cols).enumerate() {
        let y = top + k;
        if y == 0 || y + 1 >= height {
            for (c, o) in row.iter_mut().enumerate() {
                *o = smooth_at(samples, colors, (width, height), (y, left + c));
            }
            continue;
        }
        let at = |yy: usize| &across[(yy - first) * cols..(yy - first + 1) * cols];
        let (above, here, below) = (at(y - 1), at(y), at(y + 1));
        // A period at a time; a site at the frame's side is taken alone
        // below.
        let count: [f32; 6] = std::array::from_fn(|k| counts[y % 6][(left + k) % 6]);
        let rows = above.chunks(6).zip(here.chunks(6)).zip(below.chunks(6));
        for (o, ((a, b), c)) in row.chunks_mut(6).zip(rows) {
            for k in 0..o.len() {
                o[k] = ((a[k] + b[k]) + c[k]) / count[k];
            }
        }
        for x in [left, left + cols - 1] {
            if x == 0 || x + 1 >= width {
                row[x - left] = smooth_at(samples, colors, (width, height), (y, x));
            }
        }
    }
}

/// A block's working rows: green smoothed, its sums across, its
/// gradient's products, and the tensor's sums down and across. A
/// thread keeps them from one block to the next.
#[derive(Default)]
struct Band {
    across: Vec<f32>,
    masked: Vec<f32>,
    green: Vec<f32>,
    products: Vec<[f32; 3]>,
    down: Vec<[f64; 3]>,
    prefix: Vec<[f64; 3]>,
}

/// `v` as `len` of `value`, its allocation kept.
fn refill<T: Clone>(v: &mut Vec<T>, len: usize, value: T) {
    v.clear();
    v.resize(len, value);
}

/// Green's gradient products at (`y`, `x`) of `green`, rows `width`
/// long: `gx^2`, `gy^2`, `gx gy`, by central differences.
#[inline]
fn products(green: &[f32], width: usize, y: usize, x: usize) -> [f32; 3] {
    let g = |yy: usize, xx: usize| green[yy * width + xx];
    let gx = (g(y, x + 1) - g(y, x - 1)) * 0.5;
    let gy = (g(y + 1, x) - g(y - 1, x)) * 0.5;
    [gx * gx, gy * gy, gx * gy]
}

/// The cells a block spans across: a row of cells is measured a block
/// at a time, so that a block's rows (some 50 sites deep, its green,
/// sums and products) stay in a core's cache, where a row of cells the
/// frame's width did not: at 40 MP it took twice as long.
const STRIP: usize = 16;

/// Each cell's edge in row-major order, measured on `samples`: the
/// strongest candidate of the cell (the first in row-major order of
/// equals); none where the cell has none. Shared.
pub fn measure(
    samples: &[f32],
    width: usize,
    height: usize,
    pattern: &CfaPattern,
) -> Vec<Option<Measured>> {
    let colors = Colors::of(pattern);
    let (across, down) = cells(width, height);
    let mut out = vec![None; across * down];
    if width <= 2 * MARGIN || height <= 2 * MARGIN {
        return out;
    }
    let xs: Vec<usize> = (MARGIN..width - MARGIN).step_by(GRID).collect();
    let blocks: Vec<(usize, usize)> = (0..down)
        .flat_map(|cy| (0..across.div_ceil(STRIP)).map(move |s| (cy, s)))
        .collect();
    let found: Vec<Vec<(usize, Measured)>> = blocks
        .par_iter()
        .map_init(Band::default, |band, &(cy, s)| {
            let lo = (cy * CELL).max(MARGIN).next_multiple_of(GRID);
            let hi = ((cy + 1) * CELL).min(height - MARGIN);
            let (c0, c1) = (s * STRIP, ((s + 1) * STRIP).min(across));
            let xs =
                &xs[xs.partition_point(|&x| x < c0 * CELL)..xs.partition_point(|&x| x < c1 * CELL)];
            let (Some(&first), Some(&last)) = (xs.first(), xs.last()) else {
                return Vec::new();
            };
            if lo >= hi {
                return Vec::new();
            }
            // Smoothed green over the rows and columns the block's
            // windows and their gradients reach.
            let (top, left) = (lo - WINDOW - 1, first - WINDOW - 1);
            let (rows, cols) = (hi + WINDOW + 1 - top, last + WINDOW + 2 - left);
            smooth_band(
                samples,
                &colors,
                (width, height),
                (top, rows),
                (left, cols),
                band,
            );
            let Band {
                green,
                products: prods,
                down: down_sums,
                prefix,
                ..
            } = band;
            // Its gradient's products where the windows reach, once
            // each.
            refill(prods, rows * cols, [0.0; 3]);
            for k in 1..rows - 1 {
                for c in 1..cols - 1 {
                    prods[k * cols + c] = products(green, cols, k, c);
                }
            }
            // The tensor's sums down the window, by column, kept
            // running from one candidate row to the next.
            refill(down_sums, cols, [0.0; 3]);
            let prods = &*prods;
            let add = |sums: &mut [[f64; 3]], yy: usize, sign: f64| {
                let row = &prods[(yy - top) * cols..(yy - top + 1) * cols];
                for (s, p) in sums.iter_mut().zip(row) {
                    for k in 0..3 {
                        s[k] += sign * f64::from(p[k]);
                    }
                }
            };
            for yy in lo - WINDOW..=lo + WINDOW {
                add(down_sums, yy, 1.0);
            }
            let mut best: Vec<Option<(f32, Candidate)>> = vec![None; c1 - c0];
            refill(prefix, cols + 1, [0.0; 3]);
            let mut y = lo;
            loop {
                for c in 0..cols {
                    for k in 0..3 {
                        prefix[c + 1][k] = prefix[c][k] + down_sums[c][k];
                    }
                }
                for &x in xs {
                    let c = x - left;
                    let sums: [f32; 3] = std::array::from_fn(|k| {
                        (prefix[c + WINDOW + 1][k] - prefix[c - WINDOW][k]) as f32
                    });
                    let Some((strength, at)) = candidate((y, x), sums, (width, height)) else {
                        continue;
                    };
                    let slot = &mut best[x / CELL - c0];
                    if slot.is_none_or(|(s, _)| strength > s) {
                        *slot = Some((strength, at));
                    }
                }
                let next = y + GRID;
                if next >= hi {
                    break;
                }
                for k in 0..GRID {
                    add(down_sums, y + WINDOW + 1 + k, 1.0);
                    add(down_sums, y - WINDOW + k, -1.0);
                }
                y = next;
            }
            best.into_iter()
                .enumerate()
                .filter_map(|(i, b)| {
                    let (_, at) = b?;
                    let profiles = std::array::from_fn(|c| {
                        profile(samples, width, height, &colors, &at, c as u8)
                    });
                    Some((cy * across + c0 + i, Measured { at, profiles }))
                })
                .collect()
        })
        .collect();
    for (i, m) in found.into_iter().flatten() {
        out[i] = Some(m);
    }
    out
}

/// A plateau's sums: its anchor (the first sample taken), how many
/// samples, and the sums of their differences from the anchor and of
/// their squares, which keep the variance from cancelling.
type Plateau = (f32, u32, f32, f32);

/// A profile's sums over some rows of its window: each bin's sum and
/// count, and each plateau's.
#[derive(Clone, Copy)]
struct Sums {
    sum: [f32; BINS],
    count: [u32; BINS],
    plateau: [Plateau; 2],
}

impl Sums {
    const NONE: Self = Self {
        sum: [0.0; BINS],
        count: [0; BINS],
        plateau: [(0.0, 0, 0.0, 0.0); 2],
    };

    /// `other`'s sums added to these, as the GPU adds its threads'.
    fn add(&mut self, other: &Self) {
        for b in 0..BINS {
            self.sum[b] += other.sum[b];
            self.count[b] += other.count[b];
        }
        for (p, &o) in self.plateau.iter_mut().zip(&other.plateau) {
            if o.1 == 0 {
                continue;
            }
            if p.1 == 0 {
                *p = o;
                continue;
            }
            // The other's differences taken from this anchor.
            let d = o.0 - p.0;
            let n = o.1 as f32;
            p.2 += o.2 + n * d;
            p.3 += (o.3 + 2.0 * d * o.2) + n * d * d;
            p.1 += o.1;
        }
    }
}

/// The rows of a profile's window one GPU thread sums, and how many
/// such blocks span it (`2 * 18 + 1` rows). Shared.
pub const PROFILE_ROWS: usize = 4;
pub const PROFILE_BLOCKS: usize = 10;

/// Color `c`'s profile across the edge at `at`, from its own sites:
/// their mean in bins half a site wide across the edge, the empty bins
/// filled linearly; its position the area under the profile scaled
/// between its plateaus, within `HALF` of the edge. None where a
/// plateau has fewer than six sites or a third of the bins are empty.
/// The window's rows are summed [`PROFILE_ROWS`] at a time and the
/// blocks then added, top first, as the GPU's threads sum them.
fn profile(
    samples: &[f32],
    width: usize,
    height: usize,
    colors: &Colors,
    at: &Candidate,
    c: u8,
) -> Option<Profile> {
    let [nx, ny] = at.normal;
    let (ey, ex) = (at.y as isize, at.x as isize);
    let r = (REACH + ALONG) as isize + 1;
    let rows = PROFILE_ROWS as isize;
    let mut total = Sums::NONE;
    for block in 0..PROFILE_BLOCKS as isize {
        let mut part = Sums::NONE;
        let y0 = ey - r + block * rows;
        let y1 = (y0 + rows - 1).min(ey + r).min(height as isize - 1);
        for yy in y0.max(0)..=y1 {
            for xx in (ex - r).max(0)..=(ex + r).min(width as isize - 1) {
                if colors.at(yy as usize, xx as usize) != c {
                    continue;
                }
                let (dx, dy) = ((xx - ex) as f32, (yy - ey) as f32);
                let t = dx * nx + dy * ny;
                let a = -dx * ny + dy * nx;
                if a.abs() > ALONG || t.abs() >= REACH {
                    continue;
                }
                let v = samples[yy as usize * width + xx as usize];
                let b = (((t + REACH) / BIN) as usize).min(BINS - 1);
                part.sum[b] += v;
                part.count[b] += 1;
                let side = if t < -HALF {
                    0
                } else if t > HALF {
                    1
                } else {
                    continue;
                };
                let p = &mut part.plateau[side];
                if p.1 == 0 {
                    p.0 = v;
                }
                let d = v - p.0;
                p.1 += 1;
                p.2 += d;
                p.3 += d * d;
            }
        }
        total.add(&part);
    }
    finish(&total.sum, &total.count, total.plateau)
}

/// The profile from its bins and plateaus, as the GPU finishes it.
fn finish(sum: &[f32; BINS], count: &[u32; BINS], plateau: [Plateau; 2]) -> Option<Profile> {
    if plateau.iter().any(|p| p.1 < 6) {
        return None;
    }
    let stats = plateau.map(|(a, n, s, ss)| {
        let n = n as f32;
        let m = s / n;
        (a + m, (ss / n - m * m).max(0.0).sqrt())
    });
    let (low, high) = (stats[0].0, stats[1].0);
    let contrast = high - low;
    let noise = stats[0].1.max(stats[1].1);
    let known: Vec<usize> = (0..BINS).filter(|&b| count[b] > 0).collect();
    if known.len() < BINS / 3 || contrast == 0.0 {
        return None;
    }
    let mean = |b: usize| sum[b] / count[b] as f32;
    let mut area = 0.0f32;
    for (b, &n) in count.iter().enumerate() {
        let t = -REACH + (b as f32 + 0.5) * BIN;
        if t.abs() >= HALF {
            continue;
        }
        let v = if n > 0 {
            mean(b)
        } else {
            let before = known.iter().rev().find(|&&k| k < b);
            let after = known.iter().find(|&&k| k > b);
            match (before, after) {
                (Some(&a), Some(&z)) => {
                    let (va, vz) = (mean(a), mean(z));
                    va + (vz - va) * (b - a) as f32 / (z - a) as f32
                }
                (Some(&a), None) => mean(a),
                (None, Some(&z)) => mean(z),
                (None, None) => return None,
            }
        };
        area += (v - low) / contrast * BIN;
    }
    Some(Profile {
        position: AREA_HALF - area,
        contrast,
        noise,
    })
}

/// The edges that read cleanly, and red's and blue's offsets at each:
/// green's step stands eight times its noise, and each of red's and
/// blue's six times its own, the same way as green's, and at least a
/// fifth of green's. Shared.
pub fn edges(measured: &[Option<Measured>]) -> Vec<Edge> {
    measured
        .iter()
        .flatten()
        .filter_map(|m| {
            let g = m.profiles[1]?;
            if g.contrast.abs() < 8.0 * g.noise {
                return None;
            }
            let mut offset = [0.0f32; 2];
            for (k, c) in [0, 2].into_iter().enumerate() {
                let p = m.profiles[c]?;
                let clean = p.contrast.abs() > 6.0 * p.noise
                    && p.contrast.signum() == g.contrast.signum()
                    && p.contrast.abs() > 0.2 * g.contrast.abs();
                if !clean {
                    return None;
                }
                offset[k] = (p.position - g.position) * m.at.out;
            }
            Some(Edge { at: m.at, offset })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The running sums are the window's sums: every candidate the
    /// cells pick has the strength its window's sums, taken outright,
    /// give it, and no candidate in its cell is stronger.
    #[test]
    fn the_running_sums_are_the_window_s_sums() {
        let (w, h) = (150, 110);
        let samples: Vec<f32> = (0..w * h)
            .map(|i| {
                let (x, y) = ((i % w) as f32, (i / w) as f32);
                0.4 + 0.3 * ((x - 75.0).hypot(y - 55.0) * 0.21).sin() + 0.01 * (x * 0.7).cos()
            })
            .collect();
        let p = CfaPattern::xtrans();
        let picks = measure(&samples, w, h, &p);
        let colors = Colors::of(&p);
        let mut band = Band::default();
        smooth_band(&samples, &colors, (w, h), (0, h), (0, w), &mut band);
        let green = band.green;
        let direct = |y: usize, x: usize| {
            let mut s = [0.0f64; 3];
            for yy in y - WINDOW..=y + WINDOW {
                for xx in x - WINDOW..=x + WINDOW {
                    let p = products(&green, w, yy, xx);
                    for k in 0..3 {
                        s[k] += f64::from(p[k]);
                    }
                }
            }
            s.map(|v| v as f32)
        };
        let (across, _) = cells(w, h);
        let mut checked = 0;
        for (i, m) in picks.iter().enumerate() {
            let Some(m) = m else { continue };
            let (y, x) = (m.at.y as usize, m.at.x as usize);
            assert_eq!((y / CELL, x / CELL), (i / across, i % across));
            let (s, c) = candidate((y, x), direct(y, x), (w, h)).expect("a candidate");
            for k in 0..2 {
                assert!(
                    (c.normal[k] - m.at.normal[k]).abs() < 1e-4,
                    "{c:?} {:?}",
                    m.at
                );
            }
            for yy in ((y / CELL) * CELL..(y / CELL + 1) * CELL).step_by(GRID) {
                for xx in ((x / CELL) * CELL..(x / CELL + 1) * CELL).step_by(GRID) {
                    if yy < MARGIN || xx < MARGIN || yy >= h - MARGIN || xx >= w - MARGIN {
                        continue;
                    }
                    if let Some((o, _)) = candidate((yy, xx), direct(yy, xx), (w, h)) {
                        assert!(o <= s * (1.0 + 1e-5), "({yy}, {xx}) {o} over {s}");
                    }
                }
            }
            checked += 1;
        }
        assert!(checked >= 10, "{checked} cells");
    }

    /// The band's smoothed green, by sums across and down, is the
    /// site's own, as the GPU takes it, to the bit: inside, at the
    /// frame's edges, and on a band that starts and ends inside, at
    /// every phase of the pattern.
    #[test]
    fn the_band_s_green_is_each_site_s_to_the_bit() {
        let (w, h) = (61, 47);
        let samples: Vec<f32> = (0..w * h)
            .map(|i| ((i as f32 * 0.618_034).fract() * 0.9 + 0.05).powf(1.7))
            .collect();
        for (dx, dy) in [(0, 0), (2, 2), (5, 1), (3, 4)] {
            let colors = Colors::of(&CfaPattern::xtrans().shifted(dx, dy));
            for (top, rows) in [(0, h), (5, 20), (30, h - 30)] {
                for (left, cols) in [(0, w), (7, 31), (40, w - 40)] {
                    let mut band = Band::default();
                    smooth_band(
                        &samples,
                        &colors,
                        (w, h),
                        (top, rows),
                        (left, cols),
                        &mut band,
                    );
                    for k in 0..rows {
                        for c in 0..cols {
                            let (y, x) = (top + k, left + c);
                            let site = smooth_at(&samples, &colors, (w, h), (y, x));
                            assert_eq!(
                                band.green[k * cols + c].to_bits(),
                                site.to_bits(),
                                "({dx}, {dy}) at ({y}, {x})"
                            );
                        }
                    }
                }
            }
        }
    }

    /// A step's profile puts it where it is: an edge at a known
    /// position across the normal reads back there, every color alike,
    /// whatever the step's level and height.
    #[test]
    fn a_step_reads_back_where_it_is() {
        let (w, h) = (80, 80);
        let p = CfaPattern::xtrans();
        let colors = Colors::of(&p);
        for (edge, low, high) in [
            (40.3f32, 0.1f32, 0.7f32),
            (39.75, 0.5, 0.2),
            (40.0, 0.02, 0.05),
        ] {
            // A vertical step, smoothed over a site, at column `edge`.
            let samples: Vec<f32> = (0..w * h)
                .map(|i| {
                    let x = (i % w) as f32;
                    let s = (((x - edge) / 1.0).tanh() + 1.0) / 2.0;
                    low + (high - low) * s
                })
                .collect();
            let at = Candidate {
                y: 40,
                x: 40,
                normal: [1.0, 0.0],
                out: 1.0,
                radius: 0.5,
            };
            for c in 0..3 {
                let prof = profile(&samples, w, h, &colors, &at, c).expect("readable");
                let want = edge - 40.0;
                assert!(
                    (prof.position - want).abs() < 0.05,
                    "{c}: {} vs {want}",
                    prof.position
                );
                assert!((prof.contrast - (high - low)).abs() < 0.02 * (high - low).abs());
            }
        }
    }

    /// An edge whose green does not stand out of its noise, or whose
    /// red steps the other way, is not read.
    #[test]
    fn only_clean_edges_are_read() {
        let at = Candidate {
            y: 0,
            x: 0,
            normal: [1.0, 0.0],
            out: -1.0,
            radius: 0.5,
        };
        let prof = |position, contrast, noise| {
            Some(Profile {
                position,
                contrast,
                noise,
            })
        };
        let good = Measured {
            at,
            profiles: [
                prof(0.3, 0.4, 0.01),
                prof(0.1, 0.5, 0.01),
                prof(-0.2, 0.3, 0.01),
            ],
        };
        let got = edges(&[Some(good)]);
        assert_eq!(got.len(), 1);
        // Outward is -1 here: red is 0.2 further along the normal, so
        // 0.2 inward.
        assert!((got[0].offset[0] + 0.2).abs() < 1e-6 && (got[0].offset[1] - 0.3).abs() < 1e-6);
        let noisy = Measured {
            profiles: [
                prof(0.3, 0.4, 0.01),
                prof(0.1, 0.5, 0.1),
                prof(-0.2, 0.3, 0.01),
            ],
            ..good
        };
        let backwards = Measured {
            profiles: [
                prof(0.3, -0.4, 0.01),
                prof(0.1, 0.5, 0.01),
                prof(-0.2, 0.3, 0.01),
            ],
            ..good
        };
        let unread = Measured {
            profiles: [None, prof(0.1, 0.5, 0.01), prof(-0.2, 0.3, 0.01)],
            ..good
        };
        assert!(edges(&[Some(noisy), Some(backwards), Some(unread), None]).is_empty());
    }
}
