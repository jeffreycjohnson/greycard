//! Black and white: the conversion to a neutral picture, with the
//! grey of each hue band weighted, as a photographer's contrast
//! filter over the lens weights it.
//!
//! The bands, their centers, and the chroma weighting are the color
//! mixer's ([`crate::mixer`]), so a near-neutral pixel is left alone.
//! A weight is a gain on that band's grey, in stops once the section's
//! `strength` has scaled it. A color reads the bands' weights as a
//! filter passes light: the less saturated it is, the wider the
//! stretch of hue it reads them over ([`stretch`]), so the grey of skin,
//! whose hue wanders a few degrees from pore to pore, does not take
//! the steep edge of a band as blotches (issue 369). The hue and
//! saturation it reads come from a wide mean of the picture about the
//! pixel ([`WIDE_STEP`]), so its noise does not either. The chroma goes
//! to nothing, so nothing that *scales* chroma downstream of this can
//! bring the color back. The point curves and the grading wheels still can,
//! by adding, which is what toning a black and white is.

use serde::{Deserialize, Serialize};

use crate::mixer::{BANDS, CENTERS, confidence};

/// Stops of gain on a band's grey at a weight of one and a strength
/// of one. The color mixer's luminance slider is the same stop per
/// unit, so at a strength of one the two read alike; past it this
/// section reaches further, which is what [`STRENGTH_MAX`] is for.
pub const RANGE: f32 = 1.0;

/// How wide a stretch of hue a color reads the weights over: degrees
/// either side of its hue, times its saturation, Oklab chroma over
/// Oklab lightness ([`stretch`]). A saturated color's light is a narrow
/// band of the spectrum and a filter passes it by the filter's value at
/// its hue; a pale one's is broad, and the filter passes it by its mean
/// over much of the circle. The saturation, not the chroma, so the
/// stretch is the same at any exposure, in shade, and under the
/// vignette: Oklab's L, a, and b all scale with the cube root of a
/// gain. sRGB's red, at a saturation of 0.41, reads 4 degrees either
/// side of its hue, near enough the band's own weight, and skin, at
/// 0.07, reads 22: a weight on the red band alone darkens skin evenly,
/// rather than by how far each pore's hue sits from the orange band's
/// center, where the red band's weight runs out, and a weight on the
/// orange band keeps most of its hold on skin. On a portrait's chest
/// under the red band at -0.6 the gain's blotches are 0.005 stops,
/// against 0.007 with no stretch and 0.019 before either.
pub const BREADTH: f32 = 1.6;

/// The least stretch, in degrees either side: a saturated color's,
/// short of which the weights' mean is the weight at the hue, and the
/// difference of two integrals that [`mean_weight`] takes would be lost
/// to rounding.
pub const STRETCH_MIN: f32 = 1.0;

/// The step between the taps of the wide mean the weight reads its hue
/// and saturation from, in pixels of the full-size develop, out to
/// [`WIDE_REACH`] either side. A tap is the mean of two pixels by two,
/// and the taps lie edge to edge, so every pixel of the square is read:
/// single pixels four apart, as it first was, were shared with the
/// pixel four along and not with the one beside, and the noise left in
/// the mean repeated every four pixels, a weave over a pale blue under
/// the Red filter, plain to see on X-Trans (issue 1258).
pub const WIDE_STEP: f32 = 2.0;

/// How far the wide mean reaches either side of the pixel, in pixels of
/// the full-size develop, the pixel's own counted in: a 19-pixel
/// square. The mixer's own 5x5 mean (`mixer::MEAN_RADIUS`) is too small
/// for this: a demosaiced picture's chroma noise is blotchy at ten
/// pixels and more, and under a weight it became blotches of grey.
pub const WIDE_REACH: f32 = 10.0;

/// The distance in Oklab a and b from the pixel's 5x5 mean, over the
/// pixel's own lightness, at which a tap of the wide mean counts for
/// e^-1/2: a tap across a color edge counts for nearly nothing, so the
/// weight stays sharp at the edge, and one within the noise counts
/// nearly whole. Over the lightness, so a dark edge is kept as a light
/// one is, and the mean is the same at any exposure. A bright neutral
/// sets the edge's narrowest stop: a white cloud, at 0.95, against a
/// blue sky 0.082 away counted the sky's taps half at 0.07, and the
/// Red filter darkened the cloud four pixels in from it; at 0.04 they
/// count a tenth and the rim is two pixels, the 5x5 mean's. On a
/// portrait's skin the blotches are as they were, on a dim frame's a
/// tenth more.
pub const WIDE_SIGMA: f32 = 0.04;

/// The least lightness the wide mean's distance is measured over: a
/// black pixel's taps count only where their a and b are its mean's,
/// and none is a NaN.
pub const WIDE_LIGHT_FLOOR: f32 = 1e-4;

/// The pixels apart the wide mean's taps are in a picture `scale` of
/// its pixels to one of the full-size develop: [`WIDE_STEP`] scaled,
/// to a whole pixel and at least two, a tap's own width, so a reduced
/// picture's taps never lie over each other. Rounded at a quarter
/// rather than a half, so the reduced sizes the viewport holds a
/// picture at (a half, a quarter, an eighth) never land on the tie,
/// where the CPU and the shader could round apart. The shader's
/// `bw_wide_step` is the same.
pub fn wide_step(scale: f32) -> i32 {
    ((WIDE_STEP * scale + 0.25).floor() as i32).max(2)
}

/// The wide mean's taps either side of the pixel, [`wide_step`] apart,
/// at that scale: as many as reach all of [`WIDE_REACH`] of the full
/// size's pixels, and at least two, so a reduced picture's window is no
/// narrower in the scene and its weight no noisier. Rounded up from a
/// hundredth over, so a whole number of taps never lands on the tie.
/// The shader's `bw_wide_taps` is the same.
pub fn wide_taps(scale: f32) -> i32 {
    let step = wide_step(scale) as f32;
    ((WIDE_REACH * scale / step - 0.01).ceil() as i32).max(2)
}

/// The first pixel of each tap along a side, from the pixel the mean is
/// about: the near taps both take that pixel in, and the rest lie
/// outward from them, the same either way, so a picture turned or
/// mirrored has the mean it had.
pub fn wide_offsets(scale: f32) -> Vec<i32> {
    let step = wide_step(scale);
    let right = (0..wide_taps(scale)).map(|i| i * step);
    right.flat_map(|at| [-1 - at, at]).collect()
}

/// Degrees either side of its hue a color of this Oklab `chroma` and
/// `lightness` reads the weights over: [`BREADTH`] over its saturation,
/// at least [`STRETCH_MIN`] and at most the whole circle, where the
/// mean is the bands' weights each weighed by the span of hue it
/// shares. No chroma, or a NaN chroma, is the whole circle; a lightness
/// of nothing or below, or a NaN, the least stretch; as the shader's
/// `bw_stretch` has it.
pub fn stretch(chroma: f32, lightness: f32) -> f32 {
    let r = if chroma > 0.0 {
        BREADTH * lightness / chroma
    } else {
        180.0
    };
    if r.is_nan() || r <= STRETCH_MIN {
        STRETCH_MIN
    } else if r > 180.0 {
        180.0
    } else {
        r
    }
}

/// The mean over `[hue - stretch, hue + stretch]` of the weights `w`, each
/// at its band's center and straight between them as the mixer shares
/// its bands: the integral of that broken line over the stretch, over
/// its width. Piecewise quadratic in the hue, so its slope is
/// continuous, and never steeper than the line's own. The shader's
/// `bw_weight` is the same arithmetic.
pub fn mean_weight(w: &[f32; BANDS], hue_degrees: f32, stretch: f32) -> f32 {
    (integral(w, hue_degrees + stretch) - integral(w, hue_degrees - stretch)) / (2.0 * stretch)
}

/// The integral of the broken line through `w` from the red band's
/// center to `hue`, round the circle as many times as it goes.
fn integral(w: &[f32; BANDS], hue: f32) -> f32 {
    let x = hue - CENTERS[0];
    let turns = (x / 360.0).floor();
    let mut rest = x - 360.0 * turns;
    let (mut total, mut part) = (0.0, 0.0);
    for k in 0..BANDS {
        let next = if k + 1 < BANDS {
            CENTERS[k + 1]
        } else {
            CENTERS[0] + 360.0
        };
        let span = next - CENTERS[k];
        let (a, b) = (w[k], w[(k + 1) % BANDS]);
        let area = 0.5 * span * (a + b);
        total += area;
        if rest >= span {
            part += area;
            rest -= span;
        } else if rest >= 0.0 {
            part += rest * a + 0.5 * rest * rest * (b - a) / span;
            rest = -1.0;
        }
    }
    turns * total + part
}

/// The most [`BlackWhite::strength`] reaches. One is the tables as
/// they are written, where the Red filter's deepest cut is a single
/// stop; three puts that cut where a Wratten 25 red puts a blue sky
/// against a panchromatic rendering.
pub const STRENGTH_MAX: f32 = 3.0;

/// A missing `strength` is a full one: what every sidecar and preset
/// written before the field meant.
fn full_strength() -> f32 {
    1.0
}

/// The classic contrast filters, as a set of band weights each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    None,
    Red,
    Orange,
    Yellow,
    Green,
    Blue,
}

impl Filter {
    pub const ALL: [Filter; 6] = [
        Filter::None,
        Filter::Red,
        Filter::Orange,
        Filter::Yellow,
        Filter::Green,
        Filter::Blue,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Filter::None => "None",
            Filter::Red => "Red",
            Filter::Orange => "Orange",
            Filter::Yellow => "Yellow",
            Filter::Green => "Green",
            Filter::Blue => "Blue",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|f| f.name() == name)
    }

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|&f| f == self).expect("a filter")
    }

    /// The band weights, in the mixer's band order: red, orange,
    /// yellow, green, aqua, blue, purple, magenta. A filter passes
    /// its own color and holds back the rest, so a red filter
    /// lightens skin and darkens a blue sky, a green one lightens
    /// foliage, and so on.
    pub fn weights(self) -> [f32; BANDS] {
        match self {
            Filter::None => [0.0; BANDS],
            Filter::Red => [0.8, 0.6, 0.3, -0.4, -0.8, -1.0, -0.6, 0.2],
            Filter::Orange => [0.6, 0.7, 0.4, -0.2, -0.6, -0.8, -0.4, 0.1],
            Filter::Yellow => [0.3, 0.4, 0.5, 0.1, -0.3, -0.5, -0.3, 0.0],
            Filter::Green => [-0.5, -0.2, 0.3, 0.7, 0.3, -0.3, -0.4, -0.5],
            Filter::Blue => [-0.7, -0.5, -0.3, 0.1, 0.6, 0.8, 0.5, 0.0],
        }
    }
}

/// The black and white conversion: off by default, so a picture is
/// in color until it is asked not to be.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BlackWhite {
    /// The section's switch.
    pub enabled: bool,
    /// A gain on each hue band's grey, -1 to 1, in the mixer's band
    /// order.
    pub weights: [f32; BANDS],
    /// How much of those weights acts, zero to [`STRENGTH_MAX`]: one
    /// scalar on the summed gain, so a filter keeps its shape and
    /// only its depth changes, and [`Self::filter`] still names it.
    #[serde(default = "full_strength")]
    pub strength: f32,
}

impl Default for BlackWhite {
    fn default() -> Self {
        Self::OFF
    }
}

impl BlackWhite {
    /// The section off, its weights flat: the picture in color.
    pub const OFF: Self = Self {
        enabled: false,
        weights: [0.0; BANDS],
        strength: 1.0,
    };

    pub fn is_off(&self) -> bool {
        !self.enabled
    }

    /// What acts: this conversion, or [`Self::OFF`] with the switch
    /// off, as `Light::effective` and `Mixer::effective` do it.
    pub fn effective(&self) -> BlackWhite {
        if self.enabled { *self } else { Self::OFF }
    }

    /// The filter whose weights these are, if one's exactly.
    pub fn filter(&self) -> Option<Filter> {
        Filter::ALL
            .into_iter()
            .find(|f| f.weights() == self.weights)
    }

    pub fn with_filter(filter: Filter, enabled: bool) -> Self {
        Self {
            enabled,
            weights: filter.weights(),
            strength: 1.0,
        }
    }

    /// The gain on the grey of a color of this hue, Oklab chroma, and
    /// Oklab lightness, in stops: the weights' mean over the stretch of
    /// hue its saturation reads ([`stretch`], [`mean_weight`]), faded
    /// by the mixer's confidence in the chroma so a near-neutral pixel
    /// keeps the grey it had (`mixer::confidence`), scaled by
    /// `strength`. The confidence is of the chroma, not the saturation:
    /// it holds the noise of the darks, whose saturation is any.
    pub fn stops(&self, hue_degrees: f32, chroma: f32, lightness: f32) -> f32 {
        let w = mean_weight(&self.weights, hue_degrees, stretch(chroma, lightness));
        confidence(chroma) * w * RANGE * self.strength
    }

    /// The scale on Oklab's lightness for that gain: the band's gain
    /// in linear light through the cube root, as the mixer's
    /// luminance slider does it.
    pub fn light(&self, hue_degrees: f32, chroma: f32, lightness: f32) -> f32 {
        2f32.powf(self.stops(hue_degrees, chroma, lightness) / 3.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mixer::Band;

    #[test]
    fn the_default_is_off_and_flat() {
        let bw = BlackWhite::default();
        assert!(bw.is_off());
        assert_eq!(
            BlackWhite::with_filter(Filter::Red, false).effective(),
            BlackWhite::OFF
        );
        assert_eq!(bw.weights, [0.0; BANDS]);
        assert_eq!(bw.filter(), Some(Filter::None));
        assert_eq!(bw.light(30.0, 1.0, 0.6), 1.0);
    }

    #[test]
    fn a_red_filter_lifts_red_and_skin_and_drops_the_sky() {
        let bw = BlackWhite::with_filter(Filter::Red, true);
        let red = bw.stops(Band::Red.center(), 1.0, 0.6);
        let skin = bw.stops(Band::Orange.center(), 1.0, 0.6);
        let sky = bw.stops(Band::Blue.center(), 1.0, 0.6);
        assert!(red > 0.5 && skin > 0.5, "{red} {skin}");
        assert!(sky < -0.5, "{sky}");
        // And the other way round under a blue one.
        let blue = BlackWhite::with_filter(Filter::Blue, true);
        assert!(blue.stops(Band::Red.center(), 1.0, 0.6) < 0.0);
        assert!(blue.stops(Band::Blue.center(), 1.0, 0.6) > 0.0);
    }

    #[test]
    fn a_saturated_color_reads_its_bands_and_no_further() {
        let mut bw = BlackWhite {
            enabled: true,
            ..BlackWhite::OFF
        };
        bw.weights[Band::Green.index()] = 1.0;
        // Saturated, the stretch is the least, a degree either side:
        // the band's own weight, less the corner's rounding.
        assert_eq!(stretch(1.0, 0.6), STRETCH_MIN);
        let green = bw.stops(Band::Green.center(), 1.0, 0.6);
        assert!((green - RANGE).abs() < 0.03, "{green}");
        let halfway = (Band::Green.center() + Band::Aqua.center()) / 2.0;
        assert!((bw.stops(halfway, 1.0, 0.6) - RANGE / 2.0).abs() < 1e-4);
        assert_eq!(bw.stops(Band::Blue.center(), 1.0, 0.6), 0.0);
        // Confidence fades the whole thing out toward grey.
        assert_eq!(bw.stops(Band::Green.center(), 0.0, 0.6), 0.0);
        let c = crate::mixer::CHROMA_FULL / 2.0;
        let want = 0.5 * mean_weight(&bw.weights, Band::Green.center(), stretch(c, 0.6));
        assert!((bw.stops(Band::Green.center(), c, 0.6) - want).abs() < 1e-5);
    }

    #[test]
    fn a_pale_color_reads_the_weights_over_a_wide_stretch() {
        // The red band alone, as issue 369 had it, and skin's
        // saturation: the weight's slope in the hue, a stop over the
        // degrees it spans, is what made each pore's few degrees a
        // blotch. The broken line through the bands falls a stop in 35
        // degrees between the red and orange centers; read over skin's
        // stretch it falls a quarter slower and darkens more of the
        // skin.
        let mut bw = BlackWhite {
            enabled: true,
            ..BlackWhite::OFF
        };
        bw.weights[Band::Red.index()] = -1.0;
        let (skin, l) = (0.05, 0.7);
        assert!((stretch(skin, l) - 22.4).abs() < 1e-3);
        let slope = |h: f32| (bw.stops(h + 0.5, skin, l) - bw.stops(h - 0.5, skin, l)).abs();
        for h in [40.0, 45.0, 50.0, 55.0, 60.0] {
            assert!(slope(h) < 0.8 / 35.0, "{h}: {}", slope(h));
        }
        let at = bw.stops(55.0, skin, l);
        assert!(at < -0.2, "{at}");
        // Saturated, the same hue reads the broken line.
        let line = -(60.0 - 55.0) / 35.0;
        assert!((bw.stops(55.0, 0.3, 0.6) - line).abs() < 0.02);
    }

    #[test]
    fn a_color_reads_the_same_weight_at_any_exposure() {
        // Oklab's L, a, and b scale alike with the cube root of a gain,
        // so a color two stops down or up reads the stretch it reads at
        // nothing: skin under the orange band, and a red under the red.
        let mut bw = BlackWhite {
            enabled: true,
            ..BlackWhite::OFF
        };
        bw.weights[Band::Orange.index()] = -1.0;
        bw.weights[Band::Red.index()] = -1.0;
        for (hue, chroma, l) in [(57.0, 0.07, 0.7), (29.0, 0.26, 0.63), (45.0, 0.12, 0.2)] {
            let at = bw.stops(hue, chroma, l);
            for ev in [-2.0f32, 2.0] {
                let k = 2f32.powf(ev / 3.0);
                // Above the confidence's ramp at every exposure here.
                assert!(chroma * k > crate::mixer::CHROMA_FULL);
                let moved = bw.stops(hue, chroma * k, l * k);
                assert!((moved - at).abs() < 1e-5, "{hue} {ev}: {at} {moved}");
            }
        }
    }

    #[test]
    fn the_wide_mean_reads_every_pixel_of_its_square() {
        // At full size and the sizes the viewport holds a picture at:
        // each pixel out to the last tap once, the pixel itself twice,
        // so no grid is left for the noise to repeat on (issue 1258).
        for (scale, reach) in [(1.0, 9), (0.5, 5), (1.0 / 3.0, 3), (0.25, 3), (0.125, 3)] {
            let mut read: Vec<i32> = wide_offsets(scale)
                .into_iter()
                .flat_map(|at| [at, at + 1])
                .collect();
            read.sort_unstable();
            let mut want: Vec<i32> = (-reach..=reach).chain([0]).collect();
            want.sort_unstable();
            assert_eq!(read, want, "{scale}");
        }
        // A doubled export's taps spread with it, no more of them.
        assert_eq!((wide_step(2.0), wide_taps(2.0)), (4, 5));
    }

    #[test]
    fn the_stretch_holds_at_its_ends() {
        assert_eq!(stretch(0.0, 0.5), 180.0);
        assert_eq!(stretch(1e-30, 0.5), 180.0);
        assert_eq!(stretch(f32::INFINITY, 0.5), STRETCH_MIN);
        assert_eq!(stretch(0.1, 0.0), STRETCH_MIN);
        assert_eq!(stretch(0.1, -0.3), STRETCH_MIN);
        assert_eq!(stretch(f32::NAN, 0.5), 180.0);
        assert_eq!(stretch(0.1, f32::NAN), STRETCH_MIN);
        // The whole circle is the bands' weights, each weighed by the
        // span of hue it shares: half the arc to each neighbor.
        let w = [0.9, -1.0, 0.4, 1.0, -0.7, 0.0, -1.0, 0.6];
        let spans: Vec<f32> = (0..BANDS)
            .map(|k| {
                let before = (CENTERS[k] - CENTERS[(k + BANDS - 1) % BANDS]).rem_euclid(360.0);
                let after = (CENTERS[(k + 1) % BANDS] - CENTERS[k]).rem_euclid(360.0);
                (before + after) / 2.0
            })
            .collect();
        let want = (0..BANDS).map(|k| w[k] * spans[k]).sum::<f32>() / 360.0;
        for h in [0.0, 77.0, 300.0] {
            assert!((mean_weight(&w, h, 180.0) - want).abs() < 1e-5);
        }
    }

    #[test]
    fn the_weight_is_smooth_round_the_circle_at_every_saturation() {
        let bw = BlackWhite {
            enabled: true,
            weights: [0.9, -1.0, 0.4, 1.0, -0.7, 0.0, -1.0, 0.6],
            strength: STRENGTH_MAX,
        };
        for chroma in [0.005, 0.02, 0.05, 0.1, 0.3, 1.0] {
            // No step anywhere, through the wrap too, and no slope past
            // the broken line's steepest, 2 * 3 stops over 35 degrees.
            let mut last = bw.stops(-0.125, chroma, 0.6);
            for i in 0..=2880 {
                let h = i as f32 * 0.125;
                let s = bw.stops(h, chroma, 0.6);
                assert!((s - last).abs() < 0.125 * 6.0 / 35.0 + 1e-4, "{chroma} {h}");
                last = s;
            }
        }
        // Even weights are an even gain at every hue, whatever the
        // stretch.
        let even = BlackWhite {
            enabled: true,
            weights: [0.5; BANDS],
            strength: 1.0,
        };
        for chroma in [0.01, 0.05, 0.3] {
            for h in [0.0, 17.0, 99.0, 200.0, 359.0] {
                let want = confidence(chroma) * 0.5;
                assert!(
                    (even.stops(h, chroma, 0.6) - want).abs() < 1e-4,
                    "{chroma} {h}"
                );
            }
        }
    }

    #[test]
    fn every_filter_round_trips_by_name_and_is_recognized() {
        for f in Filter::ALL {
            assert_eq!(Filter::from_name(f.name()), Some(f));
            assert_eq!(BlackWhite::with_filter(f, true).filter(), Some(f));
            assert_eq!(Filter::ALL[f.index()], f);
        }
        let custom = BlackWhite {
            enabled: true,
            weights: [0.11; BANDS],
            strength: 1.0,
        };
        assert_eq!(custom.filter(), None);
    }

    #[test]
    fn the_strength_scales_the_gain_and_leaves_the_filter_named() {
        let one = BlackWhite::with_filter(Filter::Red, true);
        let two = BlackWhite {
            strength: 2.0,
            ..one
        };
        let none = BlackWhite {
            strength: 0.0,
            ..one
        };
        for h in [0.0, 45.0, 120.0, 200.0, 264.0, 330.0] {
            let want = 2.0 * one.stops(h, 1.0, 0.6);
            assert!((two.stops(h, 1.0, 0.6) - want).abs() < 1e-6, "{h}");
            assert_eq!(none.stops(h, 1.0, 0.6), 0.0);
        }
        // The Red filter's deepest cut, one stop as the tables are
        // written, is two at a strength of two and three at three, on
        // a saturated blue.
        assert!((two.stops(Band::Blue.center(), 1.0, 0.6) + 2.0).abs() < 0.03);
        let deepest = BlackWhite {
            strength: STRENGTH_MAX,
            ..one
        };
        assert!((deepest.stops(Band::Blue.center(), 1.0, 0.6) + 3.0).abs() < 0.045);
        // The shape is the filter's still, whatever the strength, so
        // the panel names it and a hand-moved band still reads custom.
        assert_eq!(two.filter(), Some(Filter::Red));
        assert_eq!(none.filter(), Some(Filter::Red));
        assert_eq!(BlackWhite::OFF.strength, 1.0);
        assert_eq!(BlackWhite::default().strength, 1.0);
    }

    #[test]
    fn a_sidecar_from_before_the_strength_reads_at_one() {
        // What §16's rule asks of a new field: the old JSON still
        // means what it meant, so no `VERSION` moved for this.
        let old = r#"{"enabled":true,"weights":[0.8,0.6,0.3,-0.4,-0.8,-1.0,-0.6,0.2]}"#;
        let bw: BlackWhite = serde_json::from_str(old).expect("an old sidecar's section");
        assert_eq!(bw.strength, 1.0);
        assert_eq!(bw, BlackWhite::with_filter(Filter::Red, true));
        // And the round trip, strength and all.
        let mine = BlackWhite {
            strength: 2.35,
            ..BlackWhite::with_filter(Filter::Green, true)
        };
        let json = serde_json::to_string(&mine).expect("serializes");
        assert!(json.contains("strength"), "{json}");
        assert_eq!(
            serde_json::from_str::<BlackWhite>(&json).expect("round trips"),
            mine
        );
    }
}
