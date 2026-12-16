//! False color suppression after the demosaic: a 3x3 median of the
//! chroma, then a 3x3 mean of the medians, the luma kept, repeated for
//! a number of steps.
//!
//! Ported from RawTherapee's `rtengine/rawimagesource.cc` (dev branch),
//! GPL-3.0-or-later, Copyright (c) 2004-2010 Gabor Horvath:
//! `processFalseColorCorrection` and `processFalseColorCorrectionThread`,
//! with `convert_row_to_YIQ` and `convert_to_RGB` from
//! `rawimagesource_i.h`; its vectorized loop and its median networks are
//! Ingo Weyrich's and Flössie's. RawTherapee calls it "False color
//! suppression steps" (`CcSteps`) and runs it after either sensor's
//! demosaic, at the full size only. The YIQ constants, which pixels are
//! filtered, and the order of the sums are theirs; the planes, the
//! threading, and the median by sorted columns, which picks the same
//! element as their networks, are ours.
//!
//! Each step, on the picture as the step found it:
//!
//! 1. Every pixel to YIQ.
//! 2. I and Q of rows `1..h-1` and columns `1..w-2` replaced by the
//!    median of their 3x3 neighbors. Column `w-2` keeps its own, as the
//!    reference's paired loop leaves it.
//! 3. Rows `1..h-1` back to RGB from their own Y and, in columns
//!    `1..w-1`, the 3x3 mean of step 2's I and Q, summed in the
//!    reference's order; the first and the
//!    last column take step 2's own. The first and the last row are
//!    left as they are.
//!
//! Departures from the reference:
//!
//! - The rows are filtered in the order of one thread. RawTherapee gives
//!   each thread a band of rows, and a band's first and last rows take
//!   their neighbor across the band's edge unfiltered, so its picture
//!   along those rows moves with the number of threads. Here every row
//!   is filtered as the one-thread run filters it, whatever the threads.
//! - The result is clamped to `0..=max(1, largest value in)`, as the
//!   engine's demosaics clamp: a saturated color's chroma smoothed can
//!   take a channel below zero. Once, after the last step: the steps
//!   between take each other's unclamped, as the reference's do.

use rayon::prelude::*;

/// The most steps the edit offers, as RawTherapee's slider has it.
pub const MAX_STEPS: u8 = 5;

/// The rows a band of the picture takes at once. Each band holds the
/// chroma and the medians of its own rows and two rows round them, so a
/// step's memory is a few bands a thread, whatever the picture's size.
const BAND: usize = 64;

/// Suppress false color in `rgb` (interleaved camera RGB, `width` by
/// `height`) by `steps` steps of RawTherapee's chroma median. No steps,
/// or a picture under four pixels either way, leaves it as it is.
pub fn suppress_false_color(rgb: &mut [f32], width: usize, height: usize, steps: u8) {
    assert_eq!(rgb.len(), width * height * 3, "interleaved RGB");
    if steps == 0 || width < 4 || height < 4 {
        return;
    }
    let ceiling = rgb.par_iter().copied().reduce(|| 1.0f32, f32::max);
    for _ in 0..steps {
        step(rgb, width, height);
    }
    rgb.par_iter_mut().for_each(|v| *v = v.clamp(0.0, ceiling));
}

/// One step, in bands of [`BAND`] rows from row 1, run in parallel.
fn step(rgb: &mut [f32], width: usize, height: usize) {
    let row_len = width * 3;
    let shared = shared_rows(rgb, width, height);
    rgb[row_len..(height - 1) * row_len]
        .par_chunks_mut(BAND * row_len)
        .enumerate()
        .for_each_init(Band::default, |band, (b, rows)| {
            band.run(rows, 1 + b * BAND, width, height, &shared);
        });
}

/// The chroma of each row a band reads and does not write, as the step
/// found it, taken before any band writes: a band's first two and last
/// two rows, which its neighbors read, and the first and the last row of
/// the picture, which no band writes. `None` for every other row.
fn shared_rows(rgb: &[f32], width: usize, height: usize) -> Vec<Option<[Vec<f32>; 2]>> {
    let row_len = width * 3;
    (0..height)
        .into_par_iter()
        .map(|r| {
            let k = r.wrapping_sub(1) % BAND;
            let shared = r == 0 || r == height - 1 || !(2..BAND - 2).contains(&k);
            shared.then(|| {
                let mut iq = [vec![0.0f32; width], vec![0.0f32; width]];
                chroma(&rgb[r * row_len..(r + 1) * row_len], &mut iq);
                iq
            })
        })
        .collect()
}

/// The I and Q of a row of interleaved RGB, into `iq`.
#[inline]
fn chroma(row: &[f32], iq: &mut [Vec<f32>; 2]) {
    let [i, q] = iq;
    for (x, p) in row.as_chunks::<3>().0.iter().enumerate() {
        (_, i[x], q[x]) = to_yiq(p[0], p[1], p[2]);
    }
}

/// A band's planes, kept by a thread from one band to the next.
#[derive(Default)]
struct Band {
    /// I and Q of rows `r0-2..=r1+1`, as the step found them.
    iq: [Vec<f32>; 2],
    /// Their medians, rows `r0-1..=r1`.
    medians: [Vec<f32>; 2],
    /// A row's columns of three, sorted.
    sorted: [Vec<f32>; 3],
}

impl Band {
    /// The step on `rows`, the band's rows `r0..` of the picture.
    fn run(
        &mut self,
        rows: &mut [f32],
        r0: usize,
        width: usize,
        height: usize,
        shared: &[Option<[Vec<f32>; 2]>],
    ) {
        let row_len = width * 3;
        let r1 = r0 + rows.len() / row_len;
        // The input rows the medians read, and the median rows the
        // means read.
        let (lo, hi) = (r0.saturating_sub(2), (r1 + 1).min(height - 1));
        let (m_lo, m_hi) = (r0 - 1, r1);
        let Band {
            iq,
            medians,
            sorted,
        } = self;
        for plane in iq.iter_mut() {
            plane.resize((hi - lo + 1) * width, 0.0);
        }
        for r in lo..=hi {
            let at = (r - lo) * width..(r - lo + 1) * width;
            if (r0..r1).contains(&r) {
                let [i, q] = &mut *iq;
                let px = &rows[(r - r0) * row_len..(r - r0 + 1) * row_len];
                for (x, p) in px.as_chunks::<3>().0.iter().enumerate() {
                    (_, i[at.start + x], q[at.start + x]) = to_yiq(p[0], p[1], p[2]);
                }
            } else {
                let from = shared[r]
                    .as_ref()
                    .expect("a row outside the band is shared");
                for (plane, from) in iq.iter_mut().zip(from) {
                    plane[at.clone()].copy_from_slice(from);
                }
            }
        }
        for s in sorted.iter_mut() {
            s.resize(width, 0.0);
        }
        for (plane, out) in iq.iter().zip(medians.iter_mut()) {
            out.resize((m_hi - m_lo + 1) * width, 0.0);
            let input = |r: usize| row_of(plane, r - lo, width);
            for k in m_lo..=m_hi {
                let row = &mut out[(k - m_lo) * width..(k - m_lo + 1) * width];
                if k == 0 || k == height - 1 {
                    row.copy_from_slice(input(k));
                } else {
                    median_row([input(k - 1), input(k), input(k + 1)], row, sorted);
                }
            }
        }
        let [mi, mq] = &*medians;
        for r in r0..r1 {
            // Its rows in the medians, by their place there.
            let (local, last) = (r - m_lo, r == height - 2);
            let [ia, ib, ic] = summed_rows(mi, local, width, last);
            let [qa, qb, qc] = summed_rows(mq, local, width, last);
            let (own_i, own_q) = (row_of(mi, local, width), row_of(mq, local, width));
            let px = rows[(r - r0) * row_len..(r - r0 + 1) * row_len]
                .as_chunks_mut::<3>()
                .0;
            // Each pixel's own Y, from the pixel as the step found it:
            // the row is put back here and read nowhere else.
            let luma = |p: &[f32; 3]| to_yiq(p[0], p[1], p[2]).0;
            for x in [0, width - 1] {
                let (r, g, b) = to_rgb(luma(&px[x]), own_i[x], own_q[x]);
                px[x] = [r, g, b];
            }
            for x in 1..width - 1 {
                let ci = (ia[x - 1]
                    + ia[x]
                    + ia[x + 1]
                    + ib[x - 1]
                    + ib[x]
                    + ib[x + 1]
                    + ic[x - 1]
                    + ic[x]
                    + ic[x + 1])
                    * (1.0 / 9.0);
                let cq = (qa[x - 1]
                    + qa[x]
                    + qa[x + 1]
                    + qb[x - 1]
                    + qb[x]
                    + qb[x + 1]
                    + qc[x - 1]
                    + qc[x]
                    + qc[x + 1])
                    * (1.0 / 9.0);
                let (r, g, b) = to_rgb(luma(&px[x]), ci, cq);
                px[x] = [r, g, b];
            }
        }
    }
}

/// Row `r` of a plane `width` wide.
#[inline]
fn row_of(plane: &[f32], r: usize, width: usize) -> &[f32] {
    &plane[r * width..(r + 1) * width]
}

/// The rows the 3x3 mean at row `r` reads, in the reference's order of
/// the sum: its ring of three rows holds the row, the next, and the one
/// before, until the `last`, which it sums from the top.
#[inline]
fn summed_rows(plane: &[f32], r: usize, width: usize, last: bool) -> [&[f32]; 3] {
    let [above, at, below] = [r - 1, r, r + 1].map(|r| row_of(plane, r, width));
    if last {
        [above, at, below]
    } else {
        [at, below, above]
    }
}

/// The middle row of `rows` into `out`, its columns `1..w-2` the 3x3
/// median and the rest kept. Each column of three is sorted once, for
/// the three windows that share it; a window's median is then the
/// median of the largest of its columns' least, the median of their
/// middles, and the least of their largest.
fn median_row(rows: [&[f32]; 3], out: &mut [f32], sorted: &mut [Vec<f32>; 3]) {
    let [a, b, c] = rows;
    let width = out.len();
    for x in [0, width - 2, width - 1] {
        out[x] = b[x];
    }
    let [lo, mid, hi] = sorted;
    for x in 0..width {
        [lo[x], mid[x], hi[x]] = sort3(a[x], b[x], c[x]);
    }
    for x in 1..width - 2 {
        let most_least = lo[x - 1].max(lo[x]).max(lo[x + 1]);
        let least_most = hi[x - 1].min(hi[x]).min(hi[x + 1]);
        let middle = median3(mid[x - 1], mid[x], mid[x + 1]);
        out[x] = median3(most_least, middle, least_most);
    }
}

/// Three in order.
#[inline]
fn sort3(a: f32, b: f32, c: f32) -> [f32; 3] {
    let (s, l) = (a.min(b), a.max(b));
    [s.min(c), s.max(l.min(c)), l.max(c)]
}

/// The median of three.
#[inline]
fn median3(a: f32, b: f32, c: f32) -> f32 {
    a.min(b).max(a.max(b).min(c))
}

/// RawTherapee's `convert_row_to_YIQ`, one pixel.
#[inline]
fn to_yiq(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    (
        0.299 * r + 0.587 * g + 0.114 * b,
        0.596 * r - 0.275 * g - 0.321 * b,
        0.212 * r - 0.523 * g + 0.311 * b,
    )
}

/// RawTherapee's `convert_to_RGB`.
#[inline]
fn to_rgb(y: f32, i: f32, q: f32) -> (f32, f32, f32) {
    (
        y + 0.956 * i + 0.621 * q,
        y - 0.272 * i - 0.647 * q,
        y - 1.105 * i + 1.702 * q,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The median of nine by selection, as the reference's network
    /// gives it: the test's own, apart from the port's sorted columns.
    fn median9(mut nine: [f32; 9]) -> f32 {
        *nine.select_nth_unstable_by(4, f32::total_cmp).1
    }

    /// The sorted columns give the median of nine for every window,
    /// ties and all.
    #[test]
    fn the_sorted_columns_give_the_median_of_nine() {
        let values = noise(3000, 1, 5);
        // Few distinct values, so ties are common.
        let coarse: Vec<f32> = values.iter().map(|v| (v * 4.0).floor()).collect();
        for set in [&values, &coarse] {
            for nine in set.as_chunks::<9>().0 {
                let cols = [0, 1, 2].map(|c| sort3(nine[c], nine[c + 3], nine[c + 6]));
                let most_least = cols[0][0].max(cols[1][0]).max(cols[2][0]);
                let middle = median3(cols[0][1], cols[1][1], cols[2][1]);
                let least_most = cols[0][2].min(cols[1][2]).min(cols[2][2]);
                assert_eq!(
                    median3(most_least, middle, least_most),
                    median9(*nine),
                    "{nine:?}"
                );
            }
        }
    }

    /// A picture of `w` by `h` from a hash: colors everywhere, values
    /// in `0..1`.
    fn noise(w: usize, h: usize, seed: u64) -> Vec<f32> {
        (0..w * h * 3)
            .map(|k| {
                let mut z = (k as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ seed;
                z = (z ^ (z >> 31)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
                z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
                ((z >> 40) as f32) / (1u64 << 24) as f32
            })
            .collect()
    }

    /// RawTherapee's `processFalseColorCorrectionThread` over the
    /// whole picture in one band, as one thread runs it: three rows of
    /// YIQ in a ring, the median written along each row in pairs, and
    /// each row put back as the next one's medians are made. Its
    /// unclamped result, which the port must give to the bit.
    fn reference(rgb: &mut [f32], w: usize, h: usize, steps: u8) {
        let px = |rgb: &[f32], r: usize, x: usize, c: usize| rgb[(r * w + x) * 3 + c];
        let yiq_row = |rgb: &[f32], r: usize, y: &mut [f32], i: &mut [f32], q: &mut [f32]| {
            for j in 0..w {
                (y[j], i[j], q[j]) = to_yiq(px(rgb, r, j, 0), px(rgb, r, j, 1), px(rgb, r, j, 2));
            }
        };
        let put = |rgb: &mut [f32], r: usize, x: usize, (a, b, c): (f32, f32, f32)| {
            let at = (r * w + x) * 3;
            rgb[at] = a;
            rgb[at + 1] = b;
            rgb[at + 2] = c;
        };
        for _ in 0..steps {
            let (mut cy, mut ci, mut cq) = (
                vec![vec![0.0; w]; 3],
                vec![vec![0.0; w]; 3],
                vec![vec![0.0; w]; 3],
            );
            let (mut oi, mut oq) = (vec![vec![0.0; w]; 3], vec![vec![0.0; w]; 3]);
            let (row_from, row_to) = (1, h - 1);
            let (mut p, mut c, mut n) = ((row_from - 1) % 3, row_from % 3, 0);
            yiq_row(rgb, row_from - 1, &mut cy[p], &mut ci[p], &mut cq[p]);
            yiq_row(rgb, row_from, &mut cy[c], &mut ci[c], &mut cq[c]);
            oi[p] = ci[p].clone();
            oq[p] = cq[p].clone();
            for r in row_from..row_to {
                (p, c, n) = ((r - 1) % 3, r % 3, (r + 1) % 3);
                yiq_row(rgb, r + 1, &mut cy[n], &mut ci[n], &mut cq[n]);
                for (conv, out) in [(&ci, &mut oi), (&cq, &mut oq)] {
                    out[c][0] = conv[c][0];
                    let mut j = 1;
                    while j < w - 2 {
                        for jj in [j, j + 1] {
                            let mut nine = [0.0; 9];
                            for (k, v) in nine.iter_mut().enumerate() {
                                *v = conv[[p, c, n][k % 3]][jj + k / 3 - 1];
                            }
                            out[c][jj] = median9(nine);
                        }
                        j += 2;
                    }
                    out[c][w - 1] = conv[c][w - 1];
                    out[c][w - 2] = conv[c][w - 2];
                }
                if r > row_from {
                    put(rgb, r - 1, 0, to_rgb(cy[p][0], oi[p][0], oq[p][0]));
                    for j in 1..w - 1 {
                        let s = |o: &Vec<Vec<f32>>| {
                            (o[p][j - 1]
                                + o[p][j]
                                + o[p][j + 1]
                                + o[c][j - 1]
                                + o[c][j]
                                + o[c][j + 1]
                                + o[n][j - 1]
                                + o[n][j]
                                + o[n][j + 1])
                                * (1.0 / 9.0)
                        };
                        put(rgb, r - 1, j, to_rgb(cy[p][j], s(&oi), s(&oq)));
                    }
                    put(
                        rgb,
                        r - 1,
                        w - 1,
                        to_rgb(cy[p][w - 1], oi[p][w - 1], oq[p][w - 1]),
                    );
                }
            }
            let r = row_to - 1;
            put(rgb, r, 0, to_rgb(cy[c][0], oi[c][0], oq[c][0]));
            for j in 1..w - 1 {
                let s = |o: &Vec<Vec<f32>>, conv: &Vec<Vec<f32>>| {
                    (o[p][j - 1]
                        + o[p][j]
                        + o[p][j + 1]
                        + o[c][j - 1]
                        + o[c][j]
                        + o[c][j + 1]
                        + conv[n][j - 1]
                        + conv[n][j]
                        + conv[n][j + 1])
                        * (1.0 / 9.0)
                };
                put(rgb, r, j, to_rgb(cy[c][j], s(&oi, &ci), s(&oq, &cq)));
            }
            put(
                rgb,
                r,
                w - 1,
                to_rgb(cy[c][w - 1], oi[c][w - 1], oq[c][w - 1]),
            );
        }
    }

    #[test]
    fn matches_rawtherapees_loop_to_the_bit() {
        // Even and odd widths, which the reference's paired loop ends
        // differently, and the smallest it takes.
        // And taller than a band, so its edges are crossed: two whole
        // bands, a band and one row, three bands and a short one.
        for (w, h) in [
            (4, 4),
            (5, 4),
            (17, 9),
            (32, 21),
            (33, 20),
            (6, 2 * BAND + 2),
            (7, BAND + 3),
            (9, 3 * BAND + 40),
        ] {
            for steps in 1..=3 {
                let input = noise(w, h, (w * 1000 + h) as u64);
                let mut want = input.clone();
                reference(&mut want, w, h, steps);
                let mut got = input.clone();
                suppress_false_color(&mut got, w, h, steps);
                // The reference is unclamped; noise in 0..1 smoothed
                // can leave 0..1 by a little, which the port clamps
                // after its last step. Clamped alike, every value is
                // the reference's.
                let ceiling = input.iter().copied().fold(1.0f32, f32::max);
                for (k, (g, r)) in got.iter().zip(&want).enumerate() {
                    assert_eq!(
                        g.to_bits(),
                        r.clamp(0.0, ceiling).to_bits(),
                        "{w}x{h}, {steps} steps, at {k}"
                    );
                }
            }
        }
    }

    /// The time a step takes on a 6000x4000 picture, the size of an
    /// X-T5's frame: run it in release,
    /// `cargo test --release -p greycard-core --lib false_color -- --ignored --nocapture`.
    #[test]
    #[ignore = "a timing, for a release build"]
    fn time_on_a_full_frame() {
        let (w, h) = (6000, 4000);
        let input = noise(w, h, 7);
        // The best of five, which a busy machine moves least.
        for steps in [1, MAX_STEPS] {
            let s = (0..5)
                .map(|_| {
                    let mut rgb = input.clone();
                    let started = std::time::Instant::now();
                    suppress_false_color(&mut rgb, w, h, steps);
                    started.elapsed().as_secs_f64()
                })
                .fold(f64::INFINITY, f64::min);
            println!(
                "{w}x{h}, {steps} step(s): {s:.3} s, {:.3} s a step",
                s / f64::from(steps)
            );
        }
    }

    #[test]
    fn no_steps_or_a_small_picture_is_left_alone() {
        let input = noise(16, 16, 1);
        let mut out = input.clone();
        suppress_false_color(&mut out, 16, 16, 0);
        assert_eq!(out, input);
        for (w, h) in [(3, 16), (16, 3), (1, 1)] {
            let input = noise(w, h, 2);
            let mut out = input.clone();
            suppress_false_color(&mut out, w, h, MAX_STEPS);
            assert_eq!(out, input, "{w}x{h}");
        }
    }

    #[test]
    fn the_first_and_last_rows_are_kept() {
        let (w, h) = (12, 10);
        let input = noise(w, h, 3);
        let mut out = input.clone();
        suppress_false_color(&mut out, w, h, 2);
        let row = w * 3;
        assert_eq!(out[..row], input[..row]);
        assert_eq!(out[(h - 1) * row..], input[(h - 1) * row..]);
        assert_ne!(out[row..2 * row], input[row..2 * row]);
    }

    /// A grey stays grey: no chroma to smooth, and the round trip
    /// through YIQ gives each channel back to within float rounding.
    #[test]
    fn a_grey_picture_stays_grey() {
        let (w, h) = (20, 14);
        let input: Vec<f32> = noise(w, h, 4)
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|p| [p[0] * 4.0; 3])
            .collect();
        let mut out = input.clone();
        suppress_false_color(&mut out, w, h, MAX_STEPS);
        for (o, i) in out.iter().zip(&input) {
            assert!((o - i).abs() <= 1e-5 * i.max(1.0), "{o} against {i}");
        }
    }

    /// A speck of false color on a grey takes the grey's chroma, its
    /// luma kept: what the pass is for.
    #[test]
    fn a_colored_speck_on_grey_loses_its_color_and_keeps_its_luma() {
        let (w, h) = (9, 9);
        let mut rgb = vec![0.4f32; w * h * 3];
        let at = (4 * w + 4) * 3;
        rgb[at..at + 3].copy_from_slice(&[0.7, 0.3, 0.5]);
        let (luma, ..) = to_yiq(0.7, 0.3, 0.5);
        suppress_false_color(&mut rgb, w, h, 1);
        let p = &rgb[at..at + 3];
        let (y, i, q) = to_yiq(p[0], p[1], p[2]);
        assert!(i.abs() < 1e-3 && q.abs() < 1e-3, "{p:?}");
        assert!((y - luma).abs() < 1e-3, "{y} against {luma}");
        // Before it, the chroma was large.
        let (_, i0, q0) = to_yiq(0.7, 0.3, 0.5);
        assert!(i0.abs() > 0.05 || q0.abs() > 0.05);
    }

    /// A saturated color over a dark ground can be smoothed past zero;
    /// the result stays in the demosaics' range.
    #[test]
    fn the_result_stays_in_range() {
        let (w, h) = (16, 16);
        let mut rgb: Vec<f32> = (0..w * h)
            .flat_map(|k| {
                if (k / w + k % w) % 3 == 0 {
                    [1.6, 0.0, 0.0]
                } else {
                    [0.0, 0.0, 0.02]
                }
            })
            .collect();
        suppress_false_color(&mut rgb, w, h, MAX_STEPS);
        assert!(rgb.iter().all(|v| (0.0..=1.6).contains(v)));
    }
}
