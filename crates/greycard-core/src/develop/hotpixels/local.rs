//! Lone defects on a lit background, found by local contrast.
//!
//! A defect adds its signal to what the scene put on the site, so on a
//! midtone it can stand a dozen sigmas out and still be under twice its
//! neighbors, where a fixed ratio misses it. This test has no such
//! ratio: a site's departure from the median of its same-color
//! neighbors is compared with the departures of the rest of its 5x5, as
//! in RawTherapee's hot pixel filter (`badpixels.cc`, copyright
//! 2004-2019 Gabor Horvath, `findHotDeadPixels` from Emil Martinec's
//! idea and optimized by Ingo Weyrich, GPL-3.0-or-later). Ours asks
//! besides that the site be past the noise, and that the sites beside
//! it show no point of light.
//!
//! **Light or defect.** A point the lens draws lights the sites on
//! every side of it: a Gaussian of 0.4 photosites centered on a site,
//! about the sharpest star, puts 0.13 of its excess on each of the four
//! beside it, and one off center puts more on them together. So the
//! four are judged by their mean, which a defect with one neighbor a
//! little bright passes and a star does not. The samples are as shot,
//! before the white balance, where white reads otherwise on each color,
//! and otherwise again by lamplight or in shade, so the shares are
//! compared by the response to each ([`RESPONSES`]).
//!
//! **Defect or detail.** On a busy background a crest of the picture
//! departs like a defect, and the 5x5's sum alone lets many by. Round a
//! defect the rest of the 5x5 is the noise's: no other site departs by
//! much of the defect's excess ([`OTHER_MOST`]), and together they
//! depart by little more than the noise does ([`QUIET`]).
//!
//! **Past the scan's ratio.** There the scan judges a site by the
//! other colors, and a night sky's stars are its business. On a lit
//! background the ratio says nothing, so a site past it that the scan
//! spares is judged here as well ([`LIT`]).
//!
//! **Three in a row.** Some Nikon bodies show a green defect with both
//! its row neighbors raised by a fifth to a half of it, and nothing
//! above or below. A lamp's color can do nearly that to a point of
//! light, but the four sites diagonal to a green are green too, and a
//! light raises those whatever its color ([`ROW_CORNERS`]). So the three
//! are taken together: on Bayer's greens, where it has been seen.

use rayon::prelude::*;

use super::{MIN_SIGMA, XTRANS_SAME, darkest_and_level, linear};
use crate::develop::noise::NoiseModel;
use crate::develop::sites::{Phases, of_color};
use crate::raw::CfaPattern;

/// The share of the summed departures of the other 24 sites of its 5x5
/// a defect's own must exceed: RawTherapee's at a threshold of 50.
pub const LOCAL_CONTRAST: f32 = 11.0 / 24.0;
/// The least factor over the reference neighbor, for fine texture at
/// base ISO, where the sigmas are next to nothing.
const LEAST_RATIO: f32 = 1.2;
/// How high white light reads on red, green and blue before the white
/// balance, to green's, on a typical body: in daylight, under tungsten,
/// and in open shade. Shares between colors are compared by each, and a
/// site that is light by any is light.
const RESPONSES: [[f32; 3]; 3] = [[0.5, 1.0, 0.65], [0.83, 1.0, 0.36], [0.4, 1.0, 0.85]];
/// The mean share of the excess on the four sites beside a site, with
/// one deviation of its noise added, from which it is light: under the
/// 0.13 of the sharpest star.
const LIGHT_MEAN: f32 = 0.1;
/// The share any one of the four may have.
const LIGHT_ONE: f32 = 0.25;
/// The sigmas of its noise a background is at from which a site past the
/// scan's ratio is judged here too. A defect adds the same on any
/// background, so on a lit one the ratio parts nothing; on a dark sky
/// past it are the stars, which the scan's own test is for.
const LIT: f32 = 5.0;
/// The sigmas of its noise any of the eight round such a site may be
/// raised by: past the scan's three, which one of eight is at now and
/// then by the noise alone.
const LIT_BESIDE: f32 = 5.0;
/// The share of a defect's excess any other site of its 5x5 may depart
/// by, either way.
const OTHER_MOST: f32 = 0.3;
/// The root mean square of those departures, in sigmas of the noise, up
/// to which the surroundings are quiet: on Bayer, and on X-Trans, whose
/// same-color sites lie farther apart and so read more of the picture.
const QUIET: [f32; 2] = [1.8, 1.5];
/// The shares each row neighbor of a three in a row lies between, as
/// shot, and the sigmas it is past.
const ROW_SHARES: std::ops::Range<f32> = 0.1..0.75;
const ROW_SIGMAS: f32 = 3.0;
/// The most the sites above and below a three in a row may be raised on
/// the mean, their noise added, to its weaker side. A light's color can
/// part the two by a factor of three, a defect by far more.
const ROW_ACROSS: f32 = 0.15;
/// The mean share of the excess that the four greens diagonal to a
/// three in a row's center may have; its noise is added where the older
/// rules have judged the site, so their verdict goes only on a sure one.
const ROW_CORNERS: f32 = 0.03;
/// How far from the edge a site is judged: its 5x5's own 7x7s.
const MARGIN: usize = 5;

/// The color and the same-color neighbors of each site of the pattern:
/// on Bayer the eight two photosites away, on X-Trans the scan's, a
/// green's in its 5x5 and a red's or blue's in its 7x7.
fn rings(pattern: &CfaPattern, width: usize) -> Phases<(usize, Vec<isize>)> {
    Phases::build(pattern, |y, x| {
        let color = pattern
            .color_at(y, x)
            .rgb_index()
            .expect("repaired patterns are RGB");
        let same = if pattern.is_xtrans() {
            of_color(pattern, y, x, color, if color == 1 { 2 } else { 3 })
        } else {
            [-2isize, 0, 2]
                .into_iter()
                .flat_map(|dy| [-2isize, 0, 2].map(|dx| (dy, dx)))
                .filter(|&d| d != (0, 0))
                .collect()
        };
        (color, linear(same, width))
    })
}

/// The lone defects of `samples` past `sigmas` of the noise and
/// `contrast` of their surroundings, and the three-in-a-row ones, each
/// site with its replacement. A site past `ratio` times its brightest
/// neighbor is the scan's to judge, by the other colors, and its verdict
/// stands here but for a three in a row and on a lit background
/// ([`LIT`]). `pattern` is 2x2 or X-Trans.
pub(super) fn find(
    samples: &[f32],
    (width, height): (usize, usize),
    pattern: &CfaPattern,
    model: &NoiseModel,
    (sigmas, ratio): (f32, f32),
    contrast: f32,
) -> Vec<(usize, f32)> {
    if width <= 2 * MARGIN || height <= 2 * MARGIN {
        return Vec::new();
    }
    let rings = rings(pattern, width);
    let bayer = !pattern.is_xtrans();
    let quiet = QUIET[usize::from(!bayer)];
    let ring = |i: usize| rings.at(i / width, i % width);
    let at = |i: usize, o: isize| samples[(i as isize + o) as usize];
    let sigma = |i: usize, level: f32| model.sigma(ring(i).0, level.max(0.0)).max(MIN_SIGMA);
    // The median of a site and its same-color neighbors.
    let median = |i: usize| {
        let same = &ring(i).1;
        let mut s = [samples[i]; XTRANS_SAME + 1];
        for (s, &o) in s.iter_mut().zip(same) {
            *s = at(i, o);
        }
        let s = &mut s[..=same.len()];
        s.sort_unstable_by(f32::total_cmp);
        s[same.len() / 2]
    };
    let w = width as isize;
    let judge = |i: usize| -> Option<[Option<(usize, f32)>; 3]> {
        let v = samples[i];
        // The reference is the brightest same-color neighbor, or the
        // next where the brightest stands out from it as the site does:
        // two defects side by side, which would repair each other. Bayer
        // only: on X-Trans a crest of the picture does the same.
        let mut same = [(f32::NEG_INFINITY, 0); 2];
        for &o in &ring(i).1 {
            let n = at(i, o);
            if n > same[0].0 {
                same = [(n, o), same[0]];
            } else if n > same[1].0 {
                same[1] = (n, o);
            }
        }
        let out = |v: f32, r: f32| v - r > sigmas * sigma(i, r) && v > r * LEAST_RATIO;
        let (reference, partner) = if bayer && out(same[0].0, same[1].0) {
            (same[1].0, Some(same[0].1))
        } else {
            (same[0].0, None)
        };
        if !out(v, reference) {
            return None;
        }
        let excess = v - median(i);
        // The rest of the 5x5 against the site, but for the sites that are
        // of the defect: RawTherapee's sum, and whether it is quiet, the
        // brightest one beside it left to its share.
        let surroundings = |row: bool| {
            let (mut sum, mut squares, mut count, mut most) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
            let mut weak = 0.0f32;
            for dy in -2..=2isize {
                for dx in -2..=2isize {
                    let o = dy * w + dx;
                    if o == 0 {
                        continue;
                    }
                    let j = (i as isize + o) as usize;
                    let m = median(j);
                    let departure = (samples[j] - m).abs();
                    if partner == Some(o) || row && dy == 0 && dx.abs() == 1 {
                        continue;
                    }
                    sum += departure;
                    most = most.max(departure);
                    let square = (departure / sigma(j, m)).powi(2);
                    squares += square;
                    if dy.abs() + dx.abs() == 1 && samples[j] > m {
                        weak = weak.max(square);
                    }
                    count += 1.0;
                }
            }
            excess > contrast * sum
                && most < OTHER_MOST * excess
                && squares - weak < quiet * quiet * count
        };
        // Each site beside it: its share of the excess, and its noise's.
        let near = |o: isize| {
            let j = (i as isize + o) as usize;
            let m = median(j);
            (ring(j).0, (samples[j] - m) / excess, sigma(j, m) / excess)
        };
        let beside = [-1, 1, -w, w].map(near);
        // The mean of some of them and a deviation of its noise, each
        // weighed by its color.
        let mean = |sites: &[(usize, f32, f32)], weigh: &dyn Fn(usize) -> f32| {
            let sum: f32 = sites.iter().map(|s| s.1 * weigh(s.0)).sum();
            let noise: f32 = sites.iter().map(|s| (s.2 * weigh(s.0)).powi(2)).sum();
            (sum + noise.sqrt()) / sites.len() as f32
        };
        let dark = |sites: &[(usize, f32, f32)]| {
            RESPONSES.iter().all(|light| {
                let weigh = |c: usize| light[ring(i).0] / light[c];
                mean(sites, &weigh) < LIGHT_MEAN
                    && sites.iter().all(|s| s.1 * weigh(s.0) < LIGHT_ONE)
            })
        };
        let [left, right, ..] = beside;
        let scanned = v > same[0].0 * ratio;
        let diagonal = [-w - 1, -w + 1, w - 1, w + 1];
        let corners = || {
            let four = diagonal.map(near);
            if scanned {
                mean(&four, &|_| 1.0)
            } else {
                four.iter().map(|s| s.1).sum::<f32>() / 4.0
            }
        };
        let center = Some((i, reference));
        let lit = |s: (usize, f32, f32)| ROW_SHARES.contains(&s.1) && s.1 > ROW_SIGMAS * s.2;
        if bayer
            && ring(i).0 == 1
            && lit(left)
            && lit(right)
            && mean(&beside[2..], &|_| 1.0) < ROW_ACROSS * left.1.min(right.1)
            && corners() < ROW_CORNERS
            && surroundings(true)
        {
            // Each side by its brightest same-color neighbor but the
            // other side, which is two away from it.
            let side = |j: usize, other: isize| {
                let r = ring(j)
                    .1
                    .iter()
                    .filter(|&&o| o != other)
                    .map(|&o| at(j, o))
                    .fold(f32::NEG_INFINITY, f32::max);
                // Only ever down: a brighter neighbor is no repair.
                (r < samples[j]).then_some((j, r))
            };
            return Some([center, side(i - 1, 2), side(i + 1, -2)]);
        }
        // Past the ratio, on a lit background alone, and with none of the
        // eight round it raised past its noise.
        let ours = !scanned
            || reference > LIT * sigma(i, reference)
                && (beside.into_iter().chain(diagonal.map(near))).all(|s| s.1 < LIT_BESIDE * s.2);
        (ours && dark(&beside) && surroundings(false)).then_some([center, None, None])
    };
    (MARGIN..height - MARGIN)
        .into_par_iter()
        .flat_map_iter(|y| {
            let mut row = Vec::new();
            let phases = rings.row(y);
            for x in MARGIN..width - MARGIN {
                let i = y * width + x;
                let base = (3 * width + 3) as isize;
                let near = &samples[i - 3 * width - 3..=i + 3 * width + 3];
                let same = &phases[x % phases.len()].1;
                // Nearly every site is at the level of two neighbors or
                // more, and leaves here.
                let (_, level) = darkest_and_level(same, near, base, LEAST_RATIO, samples[i]);
                if level <= 1
                    && let Some(found) = judge(i)
                {
                    row.extend(found.into_iter().flatten());
                }
            }
            row
        })
        .collect()
}
