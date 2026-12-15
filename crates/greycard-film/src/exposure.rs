//! How bright the film is exposed and printed.
//!
//! Upstream's auto exposure ([`auto_exposure_ev`]): before the film,
//! the frame is shrunk to a small preview, its luminance metered by one
//! of seven patterns ([`Metering`], center weighted by default), and
//! the frame multiplied by the stops that put that reading at mid grey,
//! 0.184. It scales the frame itself, ahead of the film's exposure
//! compensation, so the print's balance on mid grey
//! (`print_exposure_compensation`) does not see it: the print is
//! balanced as if the metered frame were exposed right.
//!
//! greycard does not meter by default. A frame reaches the film with
//! the body's baseline and the user's Exposure already in it, which is
//! the photographer's meter; a meter of the picture would move the
//! brightness when the crop or a mask moved, and fight the slider. What
//! greycard needs instead is that the film's print of mid grey lands
//! where its own develop puts it, so turning the film on changes the
//! stock's contrast and color and not the picture's brightness:
//! [`match_grey`] finds the correction to the print exposure (for a
//! film scanned, the film's exposure) that renders a neutral scene grey
//! at a given output luminance, the user's own offsets acting on top. Upstream's own print of mid grey sits near 0.18 of
//! white, about half a stop under greycard's display curve, which
//! puts its scene mid grey at 0.267.
//!
//! The meter is ported from spektrafilm
//! (https://github.com/andreavolpato/spektrafilm),
//! `src/spektrafilm/utils/autoexposure.py` (`measure_autoexposure_ev`,
//! `_normalized_coords`, `_luminance_y`), `runtime/stages/filming.py`
//! (`FilmingStage.auto_exposure`), and `runtime/services/resize.py`
//! (`ResizingService.small_preview`), copyright 2026 Andrea Volpato,
//! GPL-3.0-or-later as the project's CITATION.cff states it. The
//! preview is written to give what scikit-image's `transform.rescale`
//! gives as upstream calls it, `order=0` on a float frame: its
//! anti-aliasing Gaussian of `(factor - 1) / 2` with SciPy's `mirror`
//! edge and four-sigma cut, then the nearest sample of SciPy's
//! `ndimage.zoom` with `grid_mode=True`.

use crate::Error;
use crate::color::RgbSpace;
use crate::frame::Image;
use crate::pixel::{Model, Params, Path};

/// The grey the meter places a reading at.
pub const METER_GREY: f64 = 0.184;

/// The long edge of the preview upstream meters
/// (`small_preview`'s `max_size`).
pub const PREVIEW_MAX: usize = 256;

/// `camera.auto_exposure_method`: the pattern the meter reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum Metering {
    /// The mean over the frame.
    Average,
    /// The median over the frame.
    Median,
    /// A Gaussian of 0.2 of the long edge at the center: upstream's
    /// default.
    #[default]
    CenterWeighted,
    /// The mean within 0.15 of the long edge of the center.
    Partial,
    /// A 5 by 5 grid of zones, each weighted by a raised cosine of its
    /// distance from the center.
    Matrix,
    /// Three rings, 0 to 0.05, 0.05 to 0.25, and 0.25 to 0.5 of the
    /// long edge, weighted 50, 30, and 20.
    MultiZone,
    /// Each pixel weighted by its luminance squared.
    HighlightWeighted,
}

/// A frame's luminance, Y of the space's own white, rows first.
pub fn luminance(img: &Image, space: RgbSpace) -> Vec<f64> {
    let y = space.to_xyz()[1];
    img.data
        .as_chunks::<3>()
        .0
        .iter()
        .map(|p| y[0] * p[0] as f64 + y[1] * p[1] as f64 + y[2] * p[2] as f64)
        .collect()
}

/// Upstream's coordinates: the long edge spans -0.5 to 0.5, pixel `i`
/// of `n` at `(i / n - 0.5) * n / long`.
fn coords(n: usize, long: usize) -> impl Iterator<Item = f64> {
    let scale = n as f64 / long as f64;
    (0..n).map(move |i| (i as f64 / n as f64 - 0.5) * scale)
}

fn mean(v: impl Iterator<Item = f64>) -> f64 {
    let (s, n) = v.fold((0.0, 0usize), |(s, n), x| (s + x, n + 1));
    s / n as f64
}

/// `measure_autoexposure_ev` of a luminance plane `w` by `h`, rows
/// first: the stops that bring the reading to [`METER_GREY`],
/// `-log2(reading / 0.184)`.
///
/// Upstream gives zero stops for an infinite answer (a black frame);
/// so do we, and for a NaN as well (a NaN in the frame, or a negative
/// reading), where upstream's NaN would black out the frame.
pub fn meter_ev(y: &[f64], w: usize, h: usize, method: Metering) -> f64 {
    assert_eq!(y.len(), w * h, "a luminance plane of {w} by {h}");
    if y.is_empty() {
        return 0.0;
    }
    let long = w.max(h);
    let xs: Vec<f64> = coords(w, long).collect();
    let ys: Vec<f64> = coords(h, long).collect();
    let radius = |i: usize| {
        let (x, yy) = (xs[i % w], ys[i / w]);
        (x * x + yy * yy).sqrt()
    };
    let reading = match method {
        Metering::Average => mean(y.iter().copied()),
        Metering::Median => {
            let mut v = y.to_vec();
            if v.iter().any(|x| x.is_nan()) {
                f64::NAN
            } else {
                v.sort_by(f64::total_cmp);
                let n = v.len();
                if n % 2 == 1 {
                    v[n / 2]
                } else {
                    (v[n / 2 - 1] + v[n / 2]) / 2.0
                }
            }
        }
        Metering::CenterWeighted => {
            let sigma = 0.2f64;
            let (mut s, mut ws) = (0.0, 0.0);
            for (i, v) in y.iter().enumerate() {
                let (x, yy) = (xs[i % w], ys[i / w]);
                let m = (-(x * x + yy * yy) / (2.0 * sigma * sigma)).exp();
                s += v * m;
                ws += m;
            }
            s / ws
        }
        Metering::Partial => {
            let inside = || (0..y.len()).filter(|&i| radius(i) < 0.15);
            if inside().next().is_none() {
                mean(y.iter().copied())
            } else {
                mean(inside().map(|i| y[i]))
            }
        }
        Metering::Matrix => {
            let (n, cell_h, cell_w) = (5usize, h / 5, w / 5);
            let (mut means, mut weights) = (Vec::new(), Vec::new());
            for r in 0..n {
                for c in 0..n {
                    if cell_h == 0 || cell_w == 0 {
                        continue;
                    }
                    let cell = (r * cell_h..(r + 1) * cell_h)
                        .flat_map(|yy| (c * cell_w..(c + 1) * cell_w).map(move |x| yy * w + x));
                    means.push(mean(cell.map(|i| y[i])));
                    let half = (n - 1) as f64 / 2.0;
                    let dy = (r as f64 - half) / half;
                    let dx = (c as f64 - half) / half;
                    let dist = (dx * dx + dy * dy).sqrt() / 2f64.sqrt();
                    weights.push(0.5 * (1.0 + (std::f64::consts::PI * dist).cos()));
                }
            }
            let total: f64 = weights.iter().sum();
            means.iter().zip(&weights).map(|(m, k)| m * k / total).sum()
        }
        Metering::MultiZone => {
            let rings = [(0.0, 0.05, 0.5), (0.05, 0.25, 0.3), (0.25, 0.5, 0.2)];
            let (mut s, mut total) = (0.0, 0.0);
            for (lo, hi, k) in rings {
                let ring = || (0..y.len()).filter(move |&i| (lo..hi).contains(&radius(i)));
                if ring().next().is_none() {
                    continue;
                }
                s += k * mean(ring().map(|i| y[i]));
                total += k;
            }
            if total > 0.0 {
                s / total
            } else {
                mean(y.iter().copied())
            }
        }
        Metering::HighlightWeighted => {
            let mut total: f64 = y.iter().map(|v| v * v).sum();
            let weight = |v: f64| if total < 1e-12 { 1.0 } else { v * v };
            let s: f64 = y.iter().map(|&v| v * weight(v)).sum();
            if total < 1e-12 {
                total = y.len() as f64;
            }
            s / total
        }
    };
    let ev = -(reading / METER_GREY).log2();
    if ev.is_finite() { ev } else { 0.0 }
}

/// SciPy's `mirror` edge: `d c b | a b c d | c b a`.
fn mirror(i: isize, n: usize) -> usize {
    if n == 1 {
        return 0;
    }
    let p = 2 * (n as isize - 1);
    let i = i.rem_euclid(p);
    (if i >= n as isize { p - i } else { i }) as usize
}

/// SciPy's `gaussian_filter1d` weights, truncated at four sigmas.
fn gaussian(sigma: f64) -> Vec<f64> {
    let r = (4.0 * sigma + 0.5) as isize;
    let w: Vec<f64> = (-r..=r)
        .map(|x| (-0.5 / (sigma * sigma) * (x * x) as f64).exp())
        .collect();
    let s: f64 = w.iter().sum();
    w.into_iter().map(|v| v / s).collect()
}

/// One axis of the preview: for each output sample, the input index
/// SciPy's order-0 zoom reads (`floor((o + 0.5) * n / m - 0.5 + 0.5)`)
/// and the anti-aliasing Gaussian's weights about it, mirrored at the
/// edges; no filter when the axis is not shrunk.
fn axis(n: usize, m: usize) -> Vec<Vec<(usize, f64)>> {
    let factor = n as f64 / m as f64;
    let sigma = ((factor - 1.0) / 2.0).max(0.0);
    let k = (sigma > 1e-15).then(|| gaussian(sigma));
    (0..m)
        .map(|o| {
            let cc = (o as f64 + 0.5) * factor - 0.5;
            let at = (cc + 0.5).floor() as isize;
            match &k {
                None => vec![(mirror(at, n), 1.0)],
                Some(k) => {
                    let r = (k.len() / 2) as isize;
                    k.iter()
                        .enumerate()
                        .map(|(j, &v)| (mirror(at + j as isize - r, n), v))
                        .collect()
                }
            }
        })
        .collect()
}

/// `small_preview` of a luminance plane `w` by `h`: the plane as it is
/// when its long edge is `max_size` or less; else scaled to `max_size`
/// on the long edge (each edge `round(edge * max_size / long)`, halves
/// to even, at least one), each axis first blurred by a Gaussian of
/// `(factor - 1) / 2` and then sampled at the nearest pixel. The
/// preview's plane, width, and height.
///
/// Upstream shrinks the RGB frame and takes the luminance after; both
/// are linear, so this is the same to rounding, and a third of the
/// work.
pub fn small_preview(y: &[f64], w: usize, h: usize, max_size: usize) -> (Vec<f64>, usize, usize) {
    assert_eq!(y.len(), w * h, "a luminance plane of {w} by {h}");
    let long = w.max(h);
    if long <= max_size {
        return (y.to_vec(), w, h);
    }
    let scale = max_size as f64 / long as f64;
    let ow = ((scale * w as f64).round_ties_even() as usize).max(1);
    let oh = ((scale * h as f64).round_ties_even() as usize).max(1);
    let (ax, ay) = (axis(w, ow), axis(h, oh));
    // Across at the sampled columns, every row; then down.
    let mut mid = vec![0.0; h * ow];
    for r in 0..h {
        let row = &y[r * w..(r + 1) * w];
        for (o, taps) in ax.iter().enumerate() {
            mid[r * ow + o] = taps.iter().map(|&(i, k)| k * row[i]).sum();
        }
    }
    let mut out = vec![0.0; oh * ow];
    for (o, taps) in ay.iter().enumerate() {
        for x in 0..ow {
            out[o * ow + x] = taps.iter().map(|&(i, k)| k * mid[i * ow + x]).sum();
        }
    }
    (out, ow, oh)
}

/// `FilmingStage.auto_exposure`'s stops for a frame in `space`: the
/// frame shrunk by [`small_preview`] to [`PREVIEW_MAX`] and metered by
/// `method`. Upstream multiplies the frame by two to these stops
/// before anything else, outside the film's exposure compensation.
pub fn auto_exposure_ev(img: &Image, space: RgbSpace, method: Metering) -> f64 {
    let y = luminance(img, space);
    let (p, w, h) = small_preview(&y, img.w, img.h, PREVIEW_MAX);
    meter_ev(&p, w, h, method)
}

/// greycard's display curve at a scene grey of 0.18: Narkowicz's fit
/// of the ACES output transform, which `greycard-render`'s
/// `finish::tone` applies untouched up to mid grey; its AgX mode meets
/// the same value there (to a thousandth of a stop, by its own test).
/// Copied, as a number, because this crate cannot depend on
/// `greycard-render`.
pub const GREYCARD_GREY_DISPLAY: f64 = 0.266_898_920_389_496_8;

/// Where a neutral scene grey should come out: `scene`, R = G = B in
/// the input space, as the frame arrives (before the film's own
/// exposure compensation), renders at luminance `display` of the
/// output's white, linear.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GreyMatch {
    pub scene: f64,
    pub display: f64,
}

/// The most stops [`match_grey`] moves the print (or the film) either
/// way.
pub const MATCH_LIMIT_EV: f64 = 8.0;

/// What [`match_grey`] found: the stops to move the print exposure by
/// (two to `stops` times it; a printed film), or to add to the film's
/// exposure (a film scanned), on top of the user's own offsets.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GreyFit {
    pub stops: f64,
    /// False when the stock cannot reach the grey within
    /// ±[`MATCH_LIMIT_EV`]: `stops` is then the limit on the side
    /// nearest it.
    pub reached: bool,
}

impl GreyFit {
    /// `params` with the fit composed onto its own exposure and print
    /// exposure: the print exposure times two to `stops` for a printed
    /// film, `stops` added to `exposure_ev` for one scanned.
    pub fn apply(&self, params: &Params) -> Params {
        if params.scan_film {
            Params {
                exposure_ev: params.exposure_ev + self.stops,
                ..params.clone()
            }
        } else {
            Params {
                print_exposure: params.print_exposure * 2f64.powf(self.stops),
                ..params.clone()
            }
        }
    }
}

/// The interval, in stops, at which [`match_grey`] stops halving.
const MATCH_TOLERANCE_EV: f64 = 1e-7;

/// The correction that makes `m.scene`, neutral, render at `m.display`
/// in the output's linear luminance on `path`, the output compression
/// included, for this stock, paper, and settings. The user's own
/// `exposure_ev` and `print_exposure` are held out of the search (taken
/// as zero stops and one): compose the fit with them by
/// [`GreyFit::apply`], so they still move the picture as they would
/// without it. The scene grey is the frame's value before
/// `exposure_ev`. The search builds the model linear out
/// (`output_encode` off) and otherwise with `params`, so it lands on
/// the path and tables the caller renders with.
///
/// An error for settings or stocks the model refuses, a match that is
/// not one (a scene grey not positive, a display grey not positive or
/// not a number), or a render that is not a number; an unreachable
/// grey is not an error but a [`GreyFit`] not `reached`.
///
/// greycard's own: no upstream counterpart. Upstream balances the
/// print so mid grey on the film exposes the paper at one, and leaves
/// the brightness to `print_exposure`; this finds that print exposure.
pub fn match_grey(
    pack: &crate::Pack,
    film: &str,
    print: &str,
    params: &Params,
    path: Path,
    m: GreyMatch,
) -> Result<GreyFit, Error> {
    check_match(m)?;
    let model = Model::new(pack, film, print, &probe_params(params))?;
    match_grey_on(&model, params.output, path, m)
}

/// The settings [`match_grey`] builds its model with from the caller's
/// `params`: linear out, the user's exposure and print exposure held
/// out. A caller with a [`crate::ModelCache`] builds the model from
/// these there and searches it by [`match_grey_on`], so the match and
/// the render share the parts they both read.
pub fn probe_params(params: &Params) -> Params {
    Params {
        output_encode: false,
        exposure_ev: 0.0,
        print_exposure: 1.0,
        ..params.clone()
    }
}

fn check_match(m: GreyMatch) -> Result<(), Error> {
    if !(m.scene > 0.0 && m.scene.is_finite() && m.display > 0.0 && !m.display.is_nan()) {
        return Err(Error::Params(format!(
            "a grey match wants a positive scene grey and a positive display grey, not {m:?}"
        )));
    }
    Ok(())
}

/// [`match_grey`] on a model built already from [`probe_params`] of the
/// caller's settings, whose output space is `output`: the search alone,
/// nothing built.
pub fn match_grey_on(
    model: &Model,
    output: crate::color::RgbSpace,
    path: Path,
    m: GreyMatch,
) -> Result<GreyFit, Error> {
    check_match(m)?;
    let yrow = output.to_xyz()[1];
    // A printed film's print darkens as its exposure rises; a film
    // scanned brightens. Searched in stops of the scale.
    let sign = if model.is_printed() { -1.0 } else { 1.0 };
    let luma = |stops: f64| -> Result<f64, Error> {
        let o = model.scaled_by(2f64.powf(stops)).render([m.scene; 3], path);
        let y = yrow[0] * o[0] + yrow[1] * o[1] + yrow[2] * o[2];
        if y.is_nan() {
            return Err(Error::Params(format!(
                "the film renders a grey of {} as no number at {stops} stops",
                m.scene
            )));
        }
        Ok(y)
    };
    // `dark` and `light` in stops of the scale; luma rises from one to
    // the other.
    let (mut dark, mut light) = (-sign * MATCH_LIMIT_EV, sign * MATCH_LIMIT_EV);
    let (y_dark, y_light) = (luma(dark)?, luma(light)?);
    if m.display <= y_dark {
        return Ok(GreyFit {
            stops: dark,
            reached: m.display == y_dark,
        });
    }
    if m.display >= y_light {
        return Ok(GreyFit {
            stops: light,
            reached: m.display == y_light,
        });
    }
    while (light - dark).abs() > MATCH_TOLERANCE_EV {
        let mid = 0.5 * (dark + light);
        if luma(mid)? < m.display {
            dark = mid;
        } else {
            light = mid;
        }
    }
    Ok(GreyFit {
        stops: 0.5 * (dark + light),
        reached: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64, tol: f64) {
        assert!((a - b).abs() <= tol, "{a} against {b}");
    }

    /// Every pattern reads a flat frame as its level: half of mid grey
    /// is one stop up, at sizes odd and even, wide and tall.
    #[test]
    fn a_flat_frame_reads_as_its_level_in_every_pattern() {
        use Metering::*;
        for (w, h) in [(7, 5), (10, 10), (5, 12), (64, 48)] {
            let y = vec![METER_GREY / 2.0; w * h];
            for m in [
                Average,
                Median,
                CenterWeighted,
                Partial,
                Matrix,
                MultiZone,
                HighlightWeighted,
            ] {
                close(meter_ev(&y, w, h, m), 1.0, 1e-12);
            }
        }
    }

    /// Center weighted on two pixels side by side, by hand: the
    /// coordinates are x = -0.5 and 0 across, y = -0.25 (the short edge
    /// scaled by 1/2), so the weights are exp(-0.3125 / 0.08) and
    /// exp(-0.0625 / 0.08). With the reading all in the second pixel at
    /// 0.184, the stops are log2(1 + exp(-3.125)).
    #[test]
    fn center_weighted_by_hand() {
        let ev = meter_ev(&[0.0, METER_GREY], 2, 1, Metering::CenterWeighted);
        close(ev, (1.0 + (-3.125f64).exp()).log2(), 1e-12);
        // The first pixel alone: log2(1 + exp(3.125)), the other way.
        let ev = meter_ev(&[METER_GREY, 0.0], 2, 1, Metering::CenterWeighted);
        close(ev, (1.0 + 3.125f64.exp()).log2(), 1e-12);
    }

    /// Partial on 5 by 5: the coordinates are -0.5, -0.3, -0.1, 0.1,
    /// 0.3 on both axes, so only the four pixels at ±0.1 (radius 0.141)
    /// are within 0.15. Twice mid grey there is a stop down, whatever
    /// the rest; a frame too small to have a center reads it all.
    #[test]
    fn partial_reads_the_center_only() {
        let mut y = vec![100.0; 25];
        for (r, c) in [(2, 2), (2, 3), (3, 2), (3, 3)] {
            y[r * 5 + c] = 2.0 * METER_GREY;
        }
        close(meter_ev(&y, 5, 5, Metering::Partial), -1.0, 1e-12);
        // 2 by 1: x = -0.5 and 0, y = -0.25; no pixel within 0.15.
        let ev = meter_ev(&[0.1, 0.3], 2, 1, Metering::Partial);
        close(ev, -(0.2f64 / METER_GREY).log2(), 1e-12);
    }

    /// Matrix on 12 by 11 by hand: cells of 2 by 2, the last row and
    /// columns outside the grid. The weight of a zone is the raised
    /// cosine of its distance, so the corners weigh nothing; with only
    /// the center zone lit, the reading is its share of the weights:
    /// 1 over 1 + 4c(0.5/√2) + 4c(0.5) + 4c(1/√2) + 8c(√1.25/√2), where
    /// c(d) = (1 + cos πd) / 2.
    #[test]
    fn matrix_by_hand() {
        let (w, h) = (12, 11);
        let mut y = vec![0.0; w * h];
        for r in 4..6 {
            for c in 4..6 {
                y[r * w + c] = METER_GREY;
            }
        }
        // Outside the 5 by 5 grid, and the corners: never read.
        for r in 0..h {
            y[r * w + 10] = 1e6;
            y[r * w + 11] = 1e6;
        }
        for c in 0..w {
            y[10 * w + c] = 1e6;
        }
        for (r, c) in [(0, 0), (1, 9), (8, 1), (9, 8)] {
            y[r * w + c] = 1e6;
        }
        let c = |d: f64| 0.5 * (1.0 + (std::f64::consts::PI * d).cos());
        let s2 = 2f64.sqrt();
        let total = 1.0
            + 4.0 * c(0.5 / s2)
            + 4.0 * c(0.5)
            + 4.0 * c(1.0 / s2)
            + 8.0 * c(1.25f64.sqrt() / s2);
        close(meter_ev(&y, w, h, Metering::Matrix), total.log2(), 1e-12);
        // Too small for a grid: no zones, a reading of zero, zero stops.
        close(meter_ev(&[0.5; 12], 4, 3, Metering::Matrix), 0.0, 0.0);
    }

    /// Multi zone on 5 by 5 (coordinates as in the partial test): no
    /// pixel is within 0.05; the four at radius 0.141 are in the middle
    /// ring; the twelve at 0.316 and 0.424 in the outer ring; and the
    /// nine on the -0.5 row or column, at 0.5 or more, in none. So the
    /// reading is (0.3 mid + 0.2 outer) / 0.5.
    #[test]
    fn multi_zone_by_hand() {
        let xs: [f64; 5] = [-0.5, -0.3, -0.1, 0.1, 0.3];
        let mut y = vec![0.0; 25];
        let (mut mid, mut outer, mut none) = (0, 0, 0);
        for r in 0..5 {
            for c in 0..5 {
                let rad = (xs[r] * xs[r] + xs[c] * xs[c]).sqrt();
                y[r * 5 + c] = if rad < 0.25 {
                    mid += 1;
                    0.4
                } else if rad < 0.5 {
                    outer += 1;
                    0.1
                } else {
                    none += 1;
                    1e6
                };
            }
        }
        assert_eq!((mid, outer, none), (4, 12, 9));
        let want = (0.3 * 0.4 + 0.2 * 0.1) / 0.5;
        close(
            meter_ev(&y, 5, 5, Metering::MultiZone),
            -(want / METER_GREY).log2(),
            1e-12,
        );
    }

    /// The median, the average, and highlight weighting on four
    /// pixels: the median of an even count is the mean of the middle
    /// two; highlight weighting is sum(Y³) / sum(Y²).
    #[test]
    fn median_average_and_highlights_by_hand() {
        let y = [0.1, 0.5, 0.2, 0.9];
        let ev = |reading: f64| -(reading / METER_GREY).log2();
        close(meter_ev(&y, 2, 2, Metering::Median), ev(0.35), 1e-12);
        close(meter_ev(&y, 4, 1, Metering::Average), ev(0.425), 1e-12);
        let cubes: f64 = y.iter().map(|v| v * v * v).sum();
        let squares: f64 = y.iter().map(|v| v * v).sum();
        close(
            meter_ev(&y, 1, 4, Metering::HighlightWeighted),
            ev(cubes / squares),
            1e-12,
        );
        close(meter_ev(&y[..3], 3, 1, Metering::Median), ev(0.2), 1e-12);
    }

    /// A black frame reads zero, and its stops are infinite: upstream
    /// gives zero stops then, and we do for a NaN too.
    #[test]
    fn a_black_frame_or_a_nan_gives_zero_stops() {
        use Metering::*;
        for m in [Average, Median, CenterWeighted, Matrix, HighlightWeighted] {
            assert_eq!(meter_ev(&[0.0; 100], 10, 10, m), 0.0);
            let mut y = vec![0.1; 100];
            y[55] = f64::NAN;
            assert_eq!(meter_ev(&y, 10, 10, m), 0.0);
        }
    }

    /// The preview's size: each edge rounded to the nearest, halves to
    /// even, as NumPy rounds; a frame within the size is kept.
    #[test]
    fn the_preview_size_rounds_as_numpy() {
        let size = |w: usize, h: usize| {
            let (_, a, b) = small_preview(&vec![0.0; w * h], w, h, PREVIEW_MAX);
            (a, b)
        };
        assert_eq!(size(1000, 700), (256, 179)); // 179.2
        assert_eq!(size(700, 1000), (179, 256));
        assert_eq!(size(1024, 10), (256, 2)); // 2.5 to 2
        assert_eq!(size(1024, 14), (256, 4)); // 3.5 to 4
        assert_eq!(size(1024, 1), (256, 1)); // 0.25, at least one
        assert_eq!(size(256, 100), (256, 100));
    }

    /// The preview's kernel by hand: shrinking 768 to 256 is a factor
    /// of three, so a Gaussian of sigma one, cut at radius four, and
    /// output pixel o reads input 3o + 1. With S the sum of exp(-x² / 2)
    /// over -4 to 4: a single lit pixel at (1, 1) gives output (0, 0)
    /// the center weight and, mirrored from -1, the weight two away, so
    /// ((1 + exp(-2)) / S)²; one at the corner (0, 0) is mirrored
    /// without its edge doubled, so it gives exp(-1) / S².
    #[test]
    fn the_preview_kernel_by_hand() {
        let n = 768;
        let s: f64 = (-4..=4).map(|x: i32| (-(x * x) as f64 / 2.0).exp()).sum();
        let lit = |x: usize, y: usize| {
            let mut p = vec![0.0; n * n];
            p[y * n + x] = 1.0;
            small_preview(&p, n, n, PREVIEW_MAX).0
        };
        let p = lit(1, 1);
        close(p[0], ((1.0 + (-2f64).exp()) / s).powi(2), 1e-15);
        let p = lit(0, 0);
        close(p[0], (-1f64).exp() / (s * s), 1e-15);
        // And a flat frame stays flat.
        let (p, _, _) = small_preview(&vec![0.3; 1000 * 700], 1000, 700, PREVIEW_MAX);
        assert!(p.iter().all(|v| (v - 0.3).abs() < 1e-12));
    }

    /// The luminance is Y of the input space: colour-science's
    /// ITU-R BT.2020 row, from the primaries and D65.
    #[test]
    fn the_luminance_row_is_bt2020s() {
        let y = RgbSpace::Rec2020.to_xyz()[1];
        for (a, b) in y.iter().zip([0.262_700_21, 0.677_998_07, 0.059_301_72]) {
            close(*a, b, 1e-7);
        }
    }

    /// The stage on a frame larger than the preview: a flat frame a
    /// quarter of mid grey is two stops up.
    #[test]
    fn auto_exposure_of_a_flat_frame() {
        let mut img = Image::new(600, 400);
        img.data.fill((METER_GREY / 4.0) as f32);
        let ev = auto_exposure_ev(&img, RgbSpace::Rec2020, Metering::CenterWeighted);
        close(ev, 2.0, 1e-6);
    }

    fn y_of(m: &Model, out: RgbSpace, grey: f64, path: Path) -> f64 {
        let o = m.render([grey; 3], path);
        let y = out.to_xyz()[1];
        y[0] * o[0] + y[1] * o[1] + y[2] * o[2]
    }

    const GREY: GreyMatch = GreyMatch {
        scene: 0.18,
        display: GREYCARD_GREY_DISPLAY,
    };

    /// The display grey is the ACES fit at 0.18, as greycard-render's
    /// curve has it.
    #[test]
    fn the_display_grey_is_the_fit_at_mid_grey() {
        let x = 0.18f64;
        let aces = (x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14);
        close(GREYCARD_GREY_DISPLAY, aces, 1e-15);
    }

    /// The fit, applied, lands the grey where it is asked on the path
    /// it was found on, printed or scanned, and moves only the print
    /// exposure, or only the film's exposure.
    #[test]
    fn the_grey_match_lands_the_grey_on_each_path() {
        let pack = crate::pixel::tests::pack_with_slides();
        for path in [Path::Exact, Path::Table, Path::Folded] {
            let printed = Params::new();
            let fit = match_grey(&pack, "test_film", "test_paper", &printed, path, GREY).unwrap();
            assert!(fit.reached);
            let got = fit.apply(&printed);
            assert_eq!(got.exposure_ev, printed.exposure_ev);
            assert_ne!(got.print_exposure, printed.print_exposure);
            let model = Model::new(&pack, "test_film", "test_paper", &got).unwrap();
            close(y_of(&model, got.output, 0.18, path), GREY.display, 1e-6);

            let scanned = Params {
                scan_film: true,
                ..Params::new()
            };
            let fit = match_grey(&pack, "test_slide", "", &scanned, path, GREY).unwrap();
            let got = fit.apply(&scanned);
            assert_eq!(got.print_exposure, scanned.print_exposure);
            assert_ne!(got.exposure_ev, scanned.exposure_ev);
            let model = Model::new(&pack, "test_slide", "", &got).unwrap();
            close(y_of(&model, got.output, 0.18, path), GREY.display, 1e-6);
        }
    }

    /// The match on a model from a cache is the match that builds its
    /// own, and the render's model after it builds nothing the match
    /// had built already but the folded table its print exposure moves
    /// nothing of.
    #[test]
    fn a_match_on_a_cached_model_is_the_match() {
        let pack = std::sync::Arc::new(crate::pixel::tests::pack_with_slides());
        let p = Params::new();
        let direct = match_grey(&pack, "test_film", "test_paper", &p, Path::Folded, GREY).unwrap();
        let mut cache = crate::ModelCache::new(pack.clone());
        let probe = cache
            .model("test_film", "test_paper", &probe_params(&p))
            .unwrap();
        let on = match_grey_on(&probe, p.output, Path::Folded, GREY).unwrap();
        assert_eq!(on, direct);
        let built = cache.builds();
        cache
            .model("test_film", "test_paper", &on.apply(&p))
            .unwrap();
        assert_eq!(cache.builds(), built, "the render's parts are the match's");
    }

    /// The user's own offsets are held out of the fit and act on top of
    /// it: a stop of Exposure renders the grey as a grey twice as
    /// bright renders without it, and twice the print exposure as the
    /// fit's print exposure doubled. Neither is cancelled, and the fit
    /// is the same with them as without.
    #[test]
    fn the_users_offsets_act_on_top_of_the_fit() {
        let pack = crate::pixel::tests::pack_with_slides();
        let at = |p: &Params, film: &str, print: &str, grey: f64| {
            let fit = match_grey(&pack, film, print, p, Path::Exact, GREY).unwrap();
            let p = fit.apply(p);
            (
                fit,
                y_of(
                    &Model::new(&pack, film, print, &p).unwrap(),
                    p.output,
                    grey,
                    Path::Exact,
                ),
            )
        };
        for (film, print, scan) in [("test_film", "test_paper", false), ("test_slide", "", true)] {
            let base = Params {
                scan_film: scan,
                ..Params::new()
            };
            let (fit0, y0) = at(&base, film, print, 0.18);
            let (_, y_double) = at(&base, film, print, 0.36);
            let up = Params {
                exposure_ev: 1.0,
                ..base.clone()
            };
            let (fit1, y1) = at(&up, film, print, 0.18);
            assert_eq!(fit0, fit1);
            close(y0, GREY.display, 1e-6);
            close(y1, y_double, 1e-9);
            // Not cancelled: the synthetic stocks are soft, so a stop is
            // a few percent of output, but it is that stop's.
            assert!(y1 > y0 + 1e-3, "a stop up moved the grey from {y0} to {y1}");
        }
        // The print exposure, on a printed film: doubled on top of the
        // fit, the same as the fit's own doubled.
        let base = Params::new();
        let fit = match_grey(&pack, "test_film", "test_paper", &base, Path::Exact, GREY).unwrap();
        let twice = Params {
            print_exposure: 2.0,
            ..base.clone()
        };
        assert_eq!(
            match_grey(&pack, "test_film", "test_paper", &twice, Path::Exact, GREY).unwrap(),
            fit
        );
        let a = fit.apply(&twice);
        let b = GreyFit {
            stops: fit.stops + 1.0,
            reached: true,
        }
        .apply(&base);
        close(a.print_exposure, b.print_exposure, 1e-12);
        let m = Model::new(&pack, "test_film", "test_paper", &a).unwrap();
        assert!(y_of(&m, a.output, 0.18, Path::Exact) < 0.9 * GREY.display);
    }

    /// A grey the stock cannot print clamps to the limit on its side,
    /// not reached; a match that is not one is an error.
    #[test]
    fn an_unreachable_grey_clamps_and_a_bad_match_is_an_error() {
        let pack = crate::pixel::tests::synthetic_pack();
        let p = Params::new();
        let fit = |display: f64| {
            match_grey(
                &pack,
                "test_film",
                "test_paper",
                &p,
                Path::Exact,
                GreyMatch {
                    scene: 0.18,
                    display,
                },
            )
            .unwrap()
        };
        // Too bright: the print exposure as low as it goes.
        let bright = fit(0.999);
        assert!(!bright.reached);
        assert_eq!(bright.stops, -MATCH_LIMIT_EV);
        // Too dark: as high as it goes.
        let dark = fit(1e-9);
        assert!(!dark.reached);
        assert_eq!(dark.stops, MATCH_LIMIT_EV);
        for (scene, display) in [(0.18, 0.0), (0.0, 0.2), (f64::NAN, 0.2), (0.18, f64::NAN)] {
            let m = GreyMatch { scene, display };
            assert!(match_grey(&pack, "test_film", "test_paper", &p, Path::Exact, m).is_err());
        }
        assert!(match_grey(&pack, "no_film", "test_paper", &p, Path::Exact, GREY).is_err());
    }
}
