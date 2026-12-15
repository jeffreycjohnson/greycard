//! Lens blur: a shallow depth of field drawn from the frame's depth,
//! by layered compositing by circle of confusion (the lens blur plan's
//! stage L2, the CPU reference a GPU twin is checked against).
//!
//! **Circle of confusion.** From the disparity `q` (1 at the near plane,
//! 0 at infinity, brought to full resolution by
//! [`depth_edge`](super::depth_edge)) and the focus `q_f`, a pixel's
//! defocus is `d = (q - q_f) / q_f`, its relative circle of confusion
//! `c = sign(d) hinge(|d|) / hinge(1)` ([`relative_coc`]), where `hinge`
//! is `max(0, |d| - range)` with its corner rounded so the blur leaves
//! the Focus range with no line, and the division keeps the deepest blur
//! behind (`c` = -1 at infinity) whatever the range; in front `c` is
//! clamped at 2. The disc's radius in pixels is `R |c|`, with `R` from
//! the Amount ([`radius`]). Everything that depends on the focus is in
//! `c`, everything that depends on the Amount in `R`.
//!
//! **Layers.** Twelve fixed bins of `c` ([`BINS`]): six behind, the
//! focus, five in front. Behind, a pixel is split linearly between its
//! two bins ([`share`]) and the background's layers, laid one over the
//! next, are divided by their alpha, so nothing from under two shares
//! shows through and no pixel spreads wider than its own mix of the two
//! discs. In front, where what shows through would be the subject, a
//! pixel is laid whole in the farther (smaller) bin and at its share `t`
//! in the nearer, over it ([`cover`]), which composites to the same
//! linear mix with nothing showing through. A slow change in depth makes
//! no band either side.
//!
//! **The in-focus layer and what is behind it.** The in-focus alpha
//! `a` is 1 from the background's last bin to the first front bin and
//! ramps to 0 across the background's last interval ([`parts`]). A
//! Subject matte handed in overrides the depth inside it: its share is
//! in focus, the rest is the background seen through its edge, and none
//! of it is front or back by the depth. (Thin things off the subject
//! that the 504 px depth cannot see, a petal or a twig, keep the depth's
//! answer: a known limit; a rule in the upsample preferring the nearer
//! depth where the picture matches it was tried and left the orchid's
//! petal tips as they were.) The background `B` behind each pixel is
//! estimated from `I = a F + (1 - a) B` ([`foreground`](super::foreground),
//! Germer et al. 2020), weighted by how much of the pixel is background,
//! and filled by push-pull where none of it is; the depth behind the
//! subject is filled the same way from the background alone. So the
//! subject's color never bleeds into the blurred background (no halo),
//! and a highlight just behind its edge stays behind it.
//!
//! **Compositing.** The background's bins, far to near, each its
//! premultiplied color and alpha blurred by a disc of its radius and
//! laid over the ones before; the result divided by its alpha. Then the
//! picture with its background part traded for the blurred one,
//! `M = I + (1 - a) (B_blurred - B)`: the picture itself where `a` is 1,
//! and where `a` is near 1 an error in the estimate counts by `1 - a`,
//! not by `a` as it would through `F`. Under the front, where nothing of
//! a pixel is background, `M` is what the front hides: the in-focus
//! picture filled in from beside it, over the blurred background. Then
//! the front bins, far to near, laid over `M`, so a near branch spills
//! over the subject as a real lens would, and its soft edge shows what
//! stands behind it.
//!
//! **Boost.** Before the blur, a light (a value within the top twentieth
//! of the clip) is raised up to four times, by the Boost, by how far out
//! of focus it is, and by how alone it is among other lights over half
//! `R` ([`boosted`]), so a lone blurred light stays a bright disc rather
//! than a grey one, and a row of candles is not pushed into one white
//! band. On scene-linear Rec.2020, after the highlight fill.
//!
//! **The disc.** Each layer is averaged down by `s = ceil(r / LOW)` in
//! blocks aligned to the frame ([`LOW_RADIUS`]), gathered by a fixed
//! round disc of radius `r / s` (each tap weighted by its cover of the
//! disc so the edge is anti-aliased; the taps wholly inside summed a row
//! at a time from running sums, [`DiscRows`], so the cost is linear in
//! the radius), the frame's edge mirrored, and brought back up
//! bilinearly. The rim is soft over about `2 s`. Round discs only.
//!
//! **Stages for a cache.** [`prepare`] makes everything the focus
//! decides: `c`, the filled background and its depth, and what the front
//! hides ([`Prepared`]; the alphas are derived from `c` and the matte);
//! it is global (the push-pull and the multi-level estimate read the
//! whole frame), linear in the pixels, and kept. [`blur`] makes the
//! layers from it at an Amount and a Boost, for any rectangle: a drag of
//! the Amount or the Boost runs only [`blur`]; a drag of the focus or its
//! range runs both.
//!
//! **Tiles.** [`blur`] of a rectangle reads the prepared planes only
//! within [`margin`] of it, and gives exactly, to the bit, the pixels
//! the whole frame would there: blocks are aligned to the frame, every
//! sum runs in the same order, and a bin with nothing in a window adds
//! exact zeros.
//!
//! **Memory.** [`Prepared`] holds 5.5 floats a pixel with a matte, 5
//! without, 22 MB a megapixel (the circle of confusion in floats; the
//! background's color and depth, what the front hides, and the matte in
//! half floats). [`prepare`] peaks near 10 floats a pixel of its own
//! (the foreground estimate's `F` and `B`, 6, and its level's alpha, with
//! the background's push-pull pyramid and its output beside them), plus
//! the caller's picture and depth. [`blur`] holds about 10 floats a pixel
//! of its rectangle (the accumulation, a layer brought up, Boost's crowd,
//! and each layer's reduced planes and running sums).
//!
//! **A GPU twin** reads the same tap lists ([`DiscRows`]), the same
//! bins, and the same block alignment; nothing loops on the data. It
//! should meet this reference within 1e-3 of the picture's peak on the
//! mean absolute difference and 2e-2 at the 99.9th percentile (half
//! floats in the layers, a different order of sums, and the hardware's
//! bilinear weights), the in-focus pixels (`a` = 1 and no front layer
//! over them) to 1e-5, and Amount 0 to the bit. The kept planes are half
//! floats here too, so a twin's background, its depth, and what the
//! front hides should meet them within one half-float step plus 1e-3 of
//! the value (relative: a half float steps by about 0.03 at 50), and its
//! foreground estimate within 2e-3 of the value on the mean.

use half::f16;
use rayon::prelude::*;

use super::foreground;
use crate::image::WorkingImage;
use crate::raw::Rect;

/// The bins of the relative circle of confusion, far to near: six
/// behind, the focus, five in front. Their radii are `R |c|`, spaced
/// about geometrically: two neighbors differ by 1.7 to 2.5 times
/// (2.5 for -0.04 and -0.1, 3 for 0.06 and 0.18). Behind the focus a
/// pixel is split linearly between its two, so its blur is a mix of the
/// two discs weighted toward its own; in front the nearer bin is laid at
/// its share over the farther, the smaller, whole ([`cover`]).
pub const BINS: [f32; 12] = [
    -1.0, -0.6, -0.36, -0.2, -0.1, -0.04, 0.0, 0.06, 0.18, 0.45, 1.0, 2.0,
];

/// The in-focus bin's place in [`BINS`].
pub const FOCUS_BIN: usize = 6;

/// `R` at Amount 100, as a fraction of the frame's long edge: about
/// 90 px at 6000.
pub const RADIUS_AT_100: f32 = 0.015;

/// The largest disc gathered at full taps; a larger one is gathered on
/// a picture taken down so it is at most this. At 16 a disc of 90 px has
/// a rim soft over 9 px, where 8 left 16; it costs about 1.5 times as
/// much (measured on a 24 MP night frame: 2.0 to 2.6 s against 1.3 to
/// 1.5 s at 8, 3.5 to 4.4 s at 24 for a 7 px rim).
pub const LOW_RADIUS: f32 = 16.0;

/// Where Boost starts, as a fraction of the clip: only what is at or
/// all but at the clip, a light rather than a bright surface.
pub const BOOST_KNEE: f32 = 0.95;

/// The most Boost raises a value by.
pub const BOOST_MOST: f32 = 4.0;

/// Boost judges how crowded the lights are over a disc this fraction of
/// `R`.
pub const BOOST_REACH: f32 = 0.5;

/// A light among others covering this share of that disc gets no Boost:
/// a candle's flame among others, a lit window, whose blur is bright
/// already and would only merge into white, where a lone light is raised
/// in full. A flame's core alone covers about a tenth of the disc at
/// Amount 100 on a 24 MP frame; a small lamp, a fiftieth.
pub const BOOST_CROWD: f32 = 0.08;

/// Where the focus is, on the disparity.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Focus {
    /// `q_f`, the disparity in focus, above 0.
    pub disparity: f32,
    /// Relative defocus `|q - q_f| / q_f` still in focus.
    pub range: f32,
}

/// How much blur and how bright its lights.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Blur {
    /// `R`, the disc's radius in pixels at a relative circle of
    /// confusion of 1 ([`radius`]).
    pub radius: f32,
    /// 0 to 1.
    pub boost: f32,
    /// The picture's clip level in the working space, where Boost is
    /// measured from.
    pub clip: f32,
}

impl Blur {
    /// These settings with a radius that is not a finite number, or is
    /// below 0, taken as 0 (no blur), one past the frame's long edge as
    /// that edge, and a Boost or a clip that is not a number as none.
    pub fn sane(&self, (w, h): (usize, usize)) -> Blur {
        let long = w.max(h) as f32;
        let finite = |v: f32| if v.is_finite() { v.max(0.0) } else { 0.0 };
        Blur {
            radius: finite(self.radius).min(long),
            boost: finite(self.boost).min(1.0),
            clip: finite(self.clip),
        }
    }
}

/// `R` for an Amount of 0 to 100 on a frame `width` by `height`.
pub fn radius(amount: f32, width: usize, height: usize) -> f32 {
    RADIUS_AT_100 * width.max(height) as f32 * amount.clamp(0.0, 100.0) / 100.0
}

/// The relative circle of confusion of a pixel at disparity `q`: below 0
/// behind the focus, above in front. A `q` that is not a number, or a
/// focus that is not a finite number, is in focus; an infinite `q` is
/// as near (or far) as the bins go; a range that is not a number is 0.
#[inline]
pub fn relative_coc(q: f32, focus: &Focus) -> f32 {
    let qf = focus.disparity;
    if q.is_nan() || !qf.is_finite() {
        return 0.0;
    }
    if q == f32::INFINITY {
        return BINS[BINS.len() - 1];
    }
    if q == f32::NEG_INFINITY {
        return BINS[0];
    }
    let qf = qf.max(1e-4);
    let range = if focus.range.is_finite() {
        focus.range.clamp(0.0, MAX_RANGE)
    } else {
        0.0
    };
    let d = (q - qf) / qf;
    let m = hinge(d.abs(), range) / hinge(1.0, range);
    (m.copysign(d)).clamp(BINS[0], BINS[BINS.len() - 1])
}

/// The widest Focus range, as a relative defocus.
pub const MAX_RANGE: f32 = 1.0;

/// `max(0, x - range)` with its corner rounded: 0 below `range / 2`,
/// `x - range` above `3 range / 2`, a parabola between that meets both
/// in value and slope, so the blur leaves the range with no line.
#[inline]
pub fn hinge(x: f32, range: f32) -> f32 {
    let h = 0.5 * range;
    if x <= range - h {
        0.0
    } else if x >= range + h {
        x - range
    } else {
        (x - range + h).powi(2) / (4.0 * h)
    }
}

/// The bin below `c` and the share of the one above it: `c` is split as
/// `1 - t` to bin `k` and `t` to bin `k + 1`.
#[inline]
pub fn split(c: f32) -> (usize, f32) {
    let c = c.clamp(BINS[0], BINS[BINS.len() - 1]);
    let mut k = 0;
    while k + 2 < BINS.len() && c > BINS[k + 1] {
        k += 1;
    }
    let t = ((c - BINS[k]) / (BINS[k + 1] - BINS[k])).clamp(0.0, 1.0);
    (k, t)
}

/// Bin `k`'s share of a pixel at `c`, linear between its two bins.
#[inline]
pub fn share(c: f32, k: usize) -> f32 {
    let (lo, t) = split(c);
    if k == lo {
        1.0 - t
    } else if k == lo + 1 {
        t
    } else {
        0.0
    }
}

/// Bin `k`'s alpha for a pixel at `c` in the compositing: the farther of
/// its two bins, laid first, covers the pixel whole, and the nearer is
/// laid over it at its share. So the two composite to `1 - t` of the one
/// and `t` of the other with nothing showing through, where linear
/// shares laid one over the other would leave `t (1 - t)` of whatever is
/// under both: a band in the middle of every bin on a slow slope.
#[inline]
pub fn cover(c: f32, k: usize) -> f32 {
    let (lo, t) = split(c);
    if k == lo {
        1.0
    } else if k == lo + 1 {
        t
    } else {
        0.0
    }
}

/// The last bin of the background's chain: a background nearer than
/// this is laid in it whole, and the in-focus alpha makes the rest of
/// the way to sharp.
pub const NEAREST_BACK: usize = FOCUS_BIN - 1;

/// What lies in the focus range, by disparity, under a matte: the
/// matte-weighted median and 10th and 90th percentiles of `q` where the
/// matte is at least a half. For a caller choosing the focus and its
/// range from a subject. `None` where the matte holds nothing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spread {
    pub median: f32,
    pub low: f32,
    pub high: f32,
}

/// The [`Spread`] of `q` under `matte`.
///
/// # Panics
///
/// If the two are not the same length.
pub fn matte_spread(q: &[f32], matte: &[f32]) -> Option<Spread> {
    assert_eq!(q.len(), matte.len(), "one matte value a disparity");
    let mut inside: Vec<f32> = q
        .iter()
        .zip(matte)
        .filter(|(v, m)| v.is_finite() && **m >= 0.5)
        .map(|(v, _)| *v)
        .collect();
    if inside.is_empty() {
        return None;
    }
    inside.sort_by(f32::total_cmp);
    let at = |p: f32| inside[((inside.len() - 1) as f32 * p).round() as usize];
    Some(Spread {
        median: at(0.5),
        low: at(0.1),
        high: at(0.9),
    })
}

/// How far into Boost's knee a value is, 0 to 1: 0 under
/// [`BOOST_KNEE`] of `clip`, 1 at the clip, smooth between.
#[inline]
pub fn knee(rgb: [f32; 3], clip: f32) -> f32 {
    if clip <= 0.0 {
        return 0.0;
    }
    let top = rgb[0].max(rgb[1]).max(rgb[2]);
    let t = ((top - BOOST_KNEE * clip) / ((1.0 - BOOST_KNEE) * clip)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// `rgb` raised by Boost: a light ([`knee`]) is multiplied by up to
/// [`BOOST_MOST`], by `boost`, by how far out of focus it is (fully from
/// half the deepest blur), and by how alone it is: `crowd` is the share
/// of a disc of [`BOOST_REACH`] `R` around it that is lights, and at
/// [`BOOST_CROWD`] or more there is no Boost.
#[inline]
pub fn boosted(rgb: [f32; 3], c: f32, boost: f32, clip: f32, crowd: f32) -> [f32; 3] {
    if boost <= 0.0 {
        return rgb;
    }
    let far = (2.0 * c.abs()).min(1.0);
    let alone = (1.0 - crowd / BOOST_CROWD).clamp(0.0, 1.0);
    let g = 1.0 + (BOOST_MOST - 1.0) * boost.min(1.0) * knee(rgb, clip) * far * alone;
    rgb.map(|v| v * g)
}

/// A matte under this counts as an edge: the depth's front fades to
/// nothing across it, so a matte's soft border meets the front with no
/// line.
pub const MATTE_EDGE: f32 = 0.1;

/// The in-focus alpha the depth alone gives at `c`: 1 from the
/// background's last bin to the first front bin, ramping to 0 across
/// the background's last interval.
#[inline]
fn depth_alpha(c: f32) -> f32 {
    if c < 0.0 {
        share(c, FOCUS_BIN)
    } else if c < BINS[FOCUS_BIN + 1] {
        1.0
    } else {
        0.0
    }
}

/// A pixel's parts at `c` under a matte `m`: its in-focus alpha, how much
/// of it the front layers take, and how much of it is background. Inside
/// the matte the depth says nothing: the matte's share is in focus and
/// the rest is the background seen through its edge, neither front nor
/// back by the depth.
#[inline]
pub fn parts(c: f32, m: f32) -> (f32, f32, f32) {
    let a = depth_alpha(c).max(m);
    let f = if c > 0.0 {
        (1.0 - m / MATTE_EDGE).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let b = if c > 0.0 {
        (1.0 - a) * (1.0 - f)
    } else {
        1.0 - a
    };
    (a, f, b)
}

/// What the focus decides, for a window of the frame (all of it from
/// [`prepare`], a part from [`Prepared::window`]): the relative circle of
/// confusion in floats, the rest in half floats. About 5.5 floats a pixel
/// with a matte, 5 without.
#[derive(Debug, Clone, PartialEq)]
pub struct Prepared {
    frame: (usize, usize),
    window: Rect,
    /// The relative circle of confusion.
    pub coc: Vec<f32>,
    /// The Subject matte, if one was handed in.
    matte: Option<Vec<f16>>,
    /// The background's color: what was estimated behind each pixel,
    /// weighted by how much of the pixel is background, and filled from
    /// around where none of it is.
    bg: Vec<[f16; 3]>,
    /// The background's relative circle of confusion, filled likewise,
    /// never in front.
    bg_coc: Vec<f16>,
    /// Under the front: the in-focus picture premultiplied by its alpha,
    /// and that alpha, filled from everything not in front.
    under: Vec<[f16; 4]>,
}

impl Prepared {
    /// The frame's size.
    pub fn frame(&self) -> (usize, usize) {
        self.frame
    }

    /// The rectangle of the frame these planes hold.
    pub fn rect(&self) -> Rect {
        self.window
    }

    /// The bytes these planes hold, a pixel.
    pub fn bytes_per_pixel(&self) -> usize {
        4 + 6 + 2 + 8 + if self.matte.is_some() { 2 } else { 0 }
    }

    /// The matte at pixel `i` of the window, 0 without one.
    #[inline]
    fn matte_at(&self, i: usize) -> f32 {
        self.matte.as_ref().map_or(0.0, |m| m[i].to_f32())
    }

    /// The parts ([`parts`]) of pixel `i` of the window.
    #[inline]
    pub fn parts_at(&self, i: usize) -> (f32, f32, f32) {
        parts(self.coc[i], self.matte_at(i))
    }

    /// The in-focus alpha of pixel `i` of the window.
    pub fn alpha(&self, i: usize) -> f32 {
        self.parts_at(i).0
    }

    /// The kept planes at pixel `i` of the window: the background's
    /// color, its circle of confusion, and what the front hides. For a
    /// twin's tests.
    #[doc(hidden)]
    pub fn planes_at(&self, i: usize) -> ([f32; 3], f32, [f32; 4]) {
        (self.bg_at(i), self.bg_coc_at(i), self.under_at(i))
    }

    #[inline]
    fn bg_at(&self, i: usize) -> [f32; 3] {
        self.bg[i].map(f16::to_f32)
    }

    #[inline]
    fn bg_coc_at(&self, i: usize) -> f32 {
        self.bg_coc[i].to_f32()
    }

    #[inline]
    fn under_at(&self, i: usize) -> [f32; 4] {
        self.under[i].map(f16::to_f32)
    }

    /// The planes within `rect` (of the frame, inside this window).
    ///
    /// # Panics
    ///
    /// If `rect` is not inside this window.
    pub fn window(&self, rect: Rect) -> Prepared {
        let me = self.window;
        assert!(
            rect.x >= me.x
                && rect.y >= me.y
                && rect.x + rect.width <= me.x + me.width
                && rect.y + rect.height <= me.y + me.height,
            "the window is inside the planes'"
        );
        fn cut<T: Copy>(v: &[T], me: Rect, rect: Rect) -> Vec<T> {
            let mut out = Vec::with_capacity(rect.width * rect.height);
            for y in rect.y..rect.y + rect.height {
                let row = (y - me.y) * me.width + rect.x - me.x;
                out.extend_from_slice(&v[row..row + rect.width]);
            }
            out
        }
        Prepared {
            frame: self.frame,
            window: rect,
            coc: cut(&self.coc, me, rect),
            matte: self.matte.as_ref().map(|m| cut(m, me, rect)),
            bg: cut(&self.bg, me, rect),
            bg_coc: cut(&self.bg_coc, me, rect),
            under: cut(&self.under, me, rect),
        }
    }
}

/// The largest value the blur works with: under a half float's largest,
/// 65504, so a kept plane never holds an infinity, and far above any
/// light a scene-linear picture holds (its clip is near 1 to 4).
pub const CEILING: f32 = 65000.0;

/// `v` as a half float, held to `[-CEILING, CEILING]`, a value that is
/// not a number as 0.
#[inline]
fn half(v: f32) -> f16 {
    f16::from_f32(if v.is_finite() {
        v.clamp(-CEILING, CEILING)
    } else {
        0.0
    })
}

/// A pixel of `image` that is a number everywhere, from 0 to
/// [`CEILING`].
#[inline]
fn pixel(image: &WorkingImage, i: usize) -> [f32; 3] {
    let c = |v: f32| {
        if v.is_finite() {
            v.clamp(0.0, CEILING)
        } else {
            0.0
        }
    };
    [
        c(image.data[3 * i]),
        c(image.data[3 * i + 1]),
        c(image.data[3 * i + 2]),
    ]
}

/// What the focus decides for `image` (scene-linear Rec.2020) with its
/// full-resolution disparity `q` ([`depth_edge::disparity`](super::depth_edge::disparity))
/// and, where the caller has one and the focus is on the subject, the
/// Subject matte `matte` (0 to 1 a pixel; never fetched here).
///
/// # Panics
///
/// If `q` or `matte` is not one value a pixel.
pub fn prepare(image: &WorkingImage, q: &[f32], matte: Option<&[f32]>, focus: &Focus) -> Prepared {
    let (w, h) = (image.width, image.height);
    let n = w * h;
    assert_eq!(q.len(), n, "one disparity a pixel");
    if let Some(m) = matte {
        assert_eq!(m.len(), n, "one matte value a pixel");
    }
    let coc: Vec<f32> = q.par_iter().map(|&v| relative_coc(v, focus)).collect();
    let matte: Option<Vec<f16>> = matte.map(|m| {
        m.par_iter()
            .map(|&v| {
                half(if v.is_finite() {
                    v.clamp(0.0, 1.0)
                } else {
                    0.0
                })
            })
            .collect()
    });
    let m_at = |i: usize| matte.as_ref().map_or(0.0, |m| m[i].to_f32());
    let parts_at = |i: usize| parts(coc[i], m_at(i));
    let estimate = foreground::estimate(image, |i| parts_at(i).0, &foreground::Options::default());
    // The background behind a pixel: the picture's own where none of it
    // is in focus, the estimate's where some is.
    let behind_color = |i: usize| {
        if parts_at(i).0 <= 0.0 {
            pixel(image, i)
        } else {
            estimate.bg(i)
        }
    };
    // A frame with no background at all takes the in-focus picture's,
    // so it still has one.
    let none = (0..n).into_par_iter().all(|i| parts_at(i).2 <= 0.0);
    let half3 = |v: [f32; 3]| v.map(half);
    let bg = push_pull(
        w,
        h,
        |i| {
            if none {
                pixel(image, i)
            } else {
                behind_color(i)
            }
        },
        |i| if none { parts_at(i).0 } else { parts_at(i).2 },
        half3,
    );
    // The estimate is the background's alone: let go before the planes
    // after it are made.
    drop(estimate);
    // The background's depth, from the background alone: not from a
    // matte's edge, whose depth is the subject's.
    let bg_coc = push_pull(
        w,
        h,
        |i| [coc[i]],
        |i| {
            let (a, _, b) = parts_at(i);
            if none {
                a
            } else {
                b * (1.0 - m_at(i) / MATTE_EDGE).clamp(0.0, 1.0)
            }
        },
        |v: [f32; 1]| half(v[0].clamp(BINS[0], 0.0)),
    );
    // What the front hides: the in-focus picture premultiplied by its
    // alpha, from everything not in front, so a blurred front object's
    // soft edge shows the subject or the wall it stands before, and the
    // blurred background where that is what is behind it.
    let under = push_pull(
        w,
        h,
        |i| {
            let p = pixel(image, i);
            let a = parts_at(i).0;
            [a * p[0], a * p[1], a * p[2], a]
        },
        |i| 1.0 - parts_at(i).1,
        |v: [f32; 4]| v.map(half),
    );
    Prepared {
        frame: (w, h),
        window: Rect {
            x: 0,
            y: 0,
            width: w,
            height: h,
        },
        coc,
        matte,
        bg,
        bg_coc,
        under,
    }
}

/// The values `value` gives, with what `weight` (0 to 1) leaves unknown
/// filled from around it, by push-pull (Steven J. Gortler, Radek
/// Grzeszczuk, Richard Szeliski, and Michael F. Cohen, "The Lumigraph",
/// SIGGRAPH 1996): a pyramid of premultiplied values and their weights,
/// each level the sum of four, its weight held to 1; then from the top
/// down, each level its own value where it is known and the coarser
/// level's, bilinearly, where it is not. A pixel of weight 1 keeps its
/// value; a frame with no weight anywhere is all 0. The full-resolution
/// level is never held: it is read from `value` and `weight` and each
/// result handed to `out` as it is made, so only the pyramid from half
/// resolution up is kept, a third of a value a pixel.
pub fn push_pull<const N: usize, T: Send>(
    w: usize,
    h: usize,
    value: impl Fn(usize) -> [f32; N] + Sync,
    weight: impl Fn(usize) -> f32 + Sync,
    out: impl Fn([f32; N]) -> T + Sync,
) -> Vec<T> {
    if w == 0 || h == 0 {
        return Vec::new();
    }
    let weight = |i: usize| {
        let v = weight(i);
        if v.is_finite() {
            v.clamp(0.0, 1.0)
        } else {
            0.0
        }
    };
    let premultiplied =
        |i: usize, a: f32| value(i).map(|c| if c.is_finite() { c * a } else { 0.0 });
    // Level 1 from the frame, then up.
    let mut levels: Vec<Level<N>> = Vec::new();
    let (mut lw, mut lh) = (w, h);
    while lw > 1 || lh > 1 {
        let (cw, ch) = (lw.div_ceil(2), lh.div_ceil(2));
        let mut cp = vec![[0.0f32; N]; cw * ch];
        let mut ca = vec![0.0f32; cw * ch];
        let below = levels.last();
        cp.par_chunks_mut(cw)
            .zip(ca.par_chunks_mut(cw))
            .enumerate()
            .for_each(|(y, (prow, arow))| {
                for x in 0..cw {
                    let (mut sp, mut sa) = ([0.0f32; N], 0.0f32);
                    for yy in 2 * y..(2 * y + 2).min(lh) {
                        for xx in 2 * x..(2 * x + 2).min(lw) {
                            let j = yy * lw + xx;
                            let (p, a) = match below {
                                Some((_, _, p, a)) => (p[j], a[j]),
                                None => {
                                    let a = weight(j);
                                    (premultiplied(j, a), a)
                                }
                            };
                            for c in 0..N {
                                sp[c] += p[c];
                            }
                            sa += a;
                        }
                    }
                    let held = sa.min(1.0);
                    let k = if sa > 0.0 { held / sa } else { 0.0 };
                    prow[x] = sp.map(|v| v * k);
                    arow[x] = held;
                }
            });
        levels.push((cw, ch, cp, ca));
        (lw, lh) = (cw, ch);
    }
    // From the top down to level 1, then the frame.
    let mut filled: Vec<[f32; N]> = match levels.last() {
        Some((_, _, p, a)) if a[0] > 0.0 => vec![p[0].map(|v| v / a[0])],
        _ => vec![[0.0; N]],
    };
    let (mut fw, mut fh) = (1usize, 1usize);
    let pull = |fw: usize, fh: usize, filled: &[[f32; N]], x: usize, y: usize| {
        let v = ((y as f32 + 0.5) / 2.0 - 0.5).clamp(0.0, (fh - 1) as f32);
        let (y0, ty) = (v as usize, v - (v as usize) as f32);
        let y1 = (y0 + 1).min(fh - 1);
        let u = ((x as f32 + 0.5) / 2.0 - 0.5).clamp(0.0, (fw - 1) as f32);
        let (x0, tx) = (u as usize, u - (u as usize) as f32);
        let x1 = (x0 + 1).min(fw - 1);
        let mut o = [0.0f32; N];
        for c in 0..N {
            let top = filled[y0 * fw + x0][c] * (1.0 - tx) + filled[y0 * fw + x1][c] * tx;
            let bot = filled[y1 * fw + x0][c] * (1.0 - tx) + filled[y1 * fw + x1][c] * tx;
            o[c] = top * (1.0 - ty) + bot * ty;
        }
        o
    };
    for (lw, lh, p, a) in levels.iter().rev().skip(1) {
        let (lw, lh) = (*lw, *lh);
        let mut next = vec![[0.0f32; N]; lw * lh];
        next.par_chunks_mut(lw).enumerate().for_each(|(y, row)| {
            for (x, o) in row.iter_mut().enumerate() {
                let j = y * lw + x;
                let coarse = pull(fw, fh, &filled, x, y);
                for c in 0..N {
                    o[c] = p[j][c] + (1.0 - a[j]) * coarse[c];
                }
            }
        });
        filled = next;
        (fw, fh) = (lw, lh);
    }
    let mut result = Vec::with_capacity(w * h);
    (0..w * h)
        .into_par_iter()
        .map(|i| {
            let a = weight(i);
            let p = premultiplied(i, a);
            let coarse = pull(fw, fh, &filled, i % w, i / w);
            let mut o = [0.0f32; N];
            for c in 0..N {
                o[c] = p[c] + (1.0 - a) * coarse[c];
            }
            out(o)
        })
        .collect_into_vec(&mut result);
    result
}

/// A push-pull level: its size, premultiplied values, and weights.
type Level<const N: usize> = (usize, usize, Vec<[f32; N]>, Vec<f32>);

/// The row sums a disc's gather reads run in blocks of this many
/// texels of the frame's own, so a sum does not depend on where a window
/// starts.
pub const SPAN_BLOCK: usize = 32;

/// One row of a disc's taps: those wholly inside as one span, those on
/// the rim one by one.
#[derive(Debug, Clone, PartialEq)]
pub struct DiscRow {
    pub dy: i32,
    /// The span `-full..=full`, weight 1, if the row has one.
    pub full: Option<i32>,
    /// The rim's taps, `(dx, weight)`, weights under 1.
    pub rim: Vec<(i32, f32)>,
}

/// The fixed taps of a round disc of radius `r` (in the pixels it is
/// gathered on, at most [`LOW_RADIUS`]) by rows: every offset within
/// `r + 0.5`, weighted by how much of it the disc covers (1 inside,
/// falling to 0 over the pixel across the rim), the weights scaled to sum
/// to 1; the taps wholly inside a row summed as one span, so the gather
/// takes time linear in the radius.
#[derive(Debug, Clone, PartialEq)]
pub struct DiscRows {
    pub reach: i32,
    pub rows: Vec<DiscRow>,
    /// One over the sum of the weights.
    pub scale: f32,
}

impl DiscRows {
    pub fn of(r: f32) -> Self {
        let reach = (r + 0.5).floor() as i32;
        let mut total = 0.0f32;
        let mut rows = Vec::new();
        for dy in -reach..=reach {
            let mut full = None;
            let mut rim = Vec::new();
            for dx in -reach..=reach {
                let d = ((dx * dx + dy * dy) as f32).sqrt();
                let cover = (r + 0.5 - d).clamp(0.0, 1.0);
                if cover >= 1.0 {
                    full = Some(full.map_or(dx.abs(), |f: i32| f.max(dx.abs())));
                } else if cover > 0.0 {
                    rim.push((dx, cover));
                }
                total += cover;
            }
            // Full taps are a span about 0: the disc is convex.
            if let Some(f) = full {
                rim.retain(|&(dx, _)| dx.abs() > f);
            }
            rows.push(DiscRow { dy, full, rim });
        }
        Self {
            reach,
            rows,
            scale: 1.0 / total,
        }
    }
}

/// A layer of radius `r` pixels is gathered on a picture taken down by
/// this.
#[inline]
pub fn step_of(r: f32) -> usize {
    ((r / LOW_RADIUS).ceil() as usize).max(1)
}

/// The unit of [`up_tap`]'s weight at step `s`: `1 / 2s`, rounded once
/// here, so the GPU, which may round a division 2.5 ULP off, multiplies
/// by the same bits.
#[inline]
pub fn up_unit(s: usize) -> f32 {
    1.0 / (2 * s) as f32
}

/// Where the bilinear brought up by `s` reads pixel `t` of the frame, on
/// a grid of `n` texels: the texel at or before `(t + 0.5) / s - 0.5`
/// and the next one's weight, held to the grid's ends. The index is
/// found in integers and the weight is `(2t + 1 - s) mod 2s` units of
/// [`up_unit`], a correctly rounded product, so every device and every
/// window of rows finds the same texel and the same weight: a float
/// division a device rounds just under a whole number would read the
/// texel before, outside a strip's window.
#[inline]
pub fn up_tap(t: usize, s: usize, n: usize) -> (usize, f32) {
    let k = 2 * t as i64 + 1 - s as i64;
    if k < 0 {
        return (0, 0.0);
    }
    let two_s = 2 * s as i64;
    let i = (k / two_s) as usize;
    if i + 1 >= n {
        return (n.saturating_sub(1), 0.0);
    }
    (i, (k % two_s) as f32 * up_unit(s))
}

/// How far past a rectangle [`blur`] reads the prepared planes, in
/// pixels, at `R` = `radius`.
pub fn margin(radius: f32) -> usize {
    let layers = BINS
        .iter()
        .map(|b| layer_margin(radius * b.abs()))
        .max()
        .unwrap_or(0);
    // Boost's measure of how crowded the lights are is read for every
    // pixel a layer reads.
    layers + layer_margin(BOOST_REACH * radius)
}

/// How far past a rectangle one disc of `r` pixels reads its layer.
pub fn layer_margin(r: f32) -> usize {
    if r < 0.5 {
        return 0;
    }
    let s = step_of(r);
    let reach = (r / s as f32 + 0.5).floor() as usize;
    (reach + 2 + SPAN_BLOCK) * s
}

/// `t` mirrored into `0..n`, the edge pixel repeated (`-1` is `0`).
#[inline]
fn mirror(t: i64, n: usize) -> usize {
    let n = n as i64;
    let period = 2 * n;
    let mut t = t.rem_euclid(period);
    if t >= n {
        t = period - 1 - t;
    }
    t as usize
}

/// A layer, premultiplied color and alpha at a pixel of the frame,
/// blurred by a disc of `r` pixels, at the pixels of `out`: averaged
/// down by [`step_of`] in blocks aligned to the frame, gathered by
/// [`DiscRows`] with the frame's edge mirrored, brought up
/// bilinearly. `layer` is asked only within [`margin`] of `out`.
fn disc_layer(
    layer: &(dyn Fn(usize, usize) -> [f32; 4] + Sync),
    r: f32,
    out: Rect,
    frame: (usize, usize),
) -> Vec<[f32; 4]> {
    let (fw, fh) = frame;
    if r < 0.5 {
        let mut v = vec![[0.0f32; 4]; out.width * out.height];
        v.par_chunks_mut(out.width.max(1))
            .enumerate()
            .for_each(|(y, row)| {
                for (x, o) in row.iter_mut().enumerate() {
                    *o = layer(out.x + x, out.y + y);
                }
            });
        return v;
    }
    let s = step_of(r);
    let rl = r / s as f32;
    let disc = DiscRows::of(rl);
    let reach = disc.reach as i64;
    let (lw, lh) = (fw.div_ceil(s), fh.div_ceil(s));
    // The blurred texels the bilinear reads for `out`.
    let low_of = |x: usize, n: usize| up_tap(x, s, n).0;
    let (bx0, bx1) = (
        low_of(out.x, lw),
        (low_of(out.x + out.width - 1, lw) + 1).min(lw - 1),
    );
    let (by0, by1) = (
        low_of(out.y, lh),
        (low_of(out.y + out.height - 1, lh) + 1).min(lh - 1),
    );
    // The columns the row sums run over, whole blocks of the frame's
    // own, mirrored past its edge; the rows the gather reads.
    let b = SPAN_BLOCK as i64;
    let ax0 = (bx0 as i64 - reach).div_euclid(b) * b;
    let ax1 = ((bx1 as i64 + reach).div_euclid(b) + 1) * b - 1;
    let range = |from: i64, to: i64, n: usize| {
        (from..=to)
            .map(|t| mirror(t, n))
            .fold((n, 0), |(lo, hi), t| (lo.min(t), hi.max(t)))
    };
    let (gx0, gx1) = range(ax0, ax1, lw);
    let (gy0, gy1) = range(by0 as i64 - reach, by1 as i64 + reach, lh);
    let gw = gx1 - gx0 + 1;
    let gh = gy1 - gy0 + 1;
    let mut low = vec![[0.0f32; 4]; gw * gh];
    low.par_chunks_mut(gw).enumerate().for_each(|(j, row)| {
        let ty = gy0 + j;
        for (i, o) in row.iter_mut().enumerate() {
            let tx = gx0 + i;
            let mut sum = [0.0f32; 4];
            let mut count = 0u32;
            for y in ty * s..((ty + 1) * s).min(fh) {
                for x in tx * s..((tx + 1) * s).min(fw) {
                    let v = layer(x, y);
                    for c in 0..4 {
                        sum[c] += v[c];
                    }
                    count += 1;
                }
            }
            let k = 1.0 / count.max(1) as f32;
            *o = sum.map(|v| v * k);
        }
    });
    // Each row's running sums from the start of each block: a span's sum
    // is the same whatever window asks for it.
    let aw = (ax1 - ax0 + 1) as usize;
    let mut sums = vec![[0.0f32; 4]; gh * aw];
    sums.par_chunks_mut(aw).enumerate().for_each(|(j, row)| {
        let mut run = [0.0f32; 4];
        for (i, o) in row.iter_mut().enumerate() {
            if i as i64 % b == 0 {
                run = [0.0; 4];
            }
            let v = low[j * gw + mirror(ax0 + i as i64, lw) - gx0];
            for c in 0..4 {
                run[c] += v[c];
            }
            *o = run;
        }
    });
    let span = |row: &[[f32; 4]], from: i64, to: i64| {
        let mut total = [0.0f32; 4];
        let mut a = from;
        while a <= to {
            let end = ((a.div_euclid(b) + 1) * b - 1).min(to);
            let hi = row[(end - ax0) as usize];
            let lo = if a.rem_euclid(b) == 0 {
                [0.0; 4]
            } else {
                row[(a - 1 - ax0) as usize]
            };
            for c in 0..4 {
                total[c] += hi[c] - lo[c];
            }
            a = end + 1;
        }
        total
    };
    let bw = bx1 - bx0 + 1;
    let bh = by1 - by0 + 1;
    let mut blurred = vec![[0.0f32; 4]; bw * bh];
    blurred
        .par_chunks_mut(bw)
        .enumerate()
        .for_each(|(j, out_row)| {
            let ty = (by0 + j) as i64;
            for (i, o) in out_row.iter_mut().enumerate() {
                let tx = (bx0 + i) as i64;
                let mut sum = [0.0f32; 4];
                for row in &disc.rows {
                    let gy = mirror(ty + row.dy as i64, lh) - gy0;
                    if let Some(f) = row.full {
                        let v = span(&sums[gy * aw..(gy + 1) * aw], tx - f as i64, tx + f as i64);
                        for c in 0..4 {
                            sum[c] += v[c];
                        }
                    }
                    for &(dx, wt) in &row.rim {
                        let v = low[gy * gw + mirror(tx + dx as i64, lw) - gx0];
                        for c in 0..4 {
                            sum[c] += wt * v[c];
                        }
                    }
                }
                *o = sum.map(|v| v * disc.scale);
            }
        });
    let mut up = vec![[0.0f32; 4]; out.width * out.height];
    up.par_chunks_mut(out.width)
        .enumerate()
        .for_each(|(j, row)| {
            let y = out.y + j;
            let (y0, ty) = up_tap(y, s, lh);
            let y1 = (y0 + 1).min(lh - 1);
            for (i, o) in row.iter_mut().enumerate() {
                let x = out.x + i;
                let (x0, tx) = up_tap(x, s, lw);
                let x1 = (x0 + 1).min(lw - 1);
                let at = |xx: usize, yy: usize| blurred[(yy - by0) * bw + (xx - bx0)];
                let (a, b, c, d) = (at(x0, y0), at(x1, y0), at(x0, y1), at(x1, y1));
                for k in 0..4 {
                    let top = a[k] * (1.0 - tx) + b[k] * tx;
                    let bot = c[k] * (1.0 - tx) + d[k] * tx;
                    o[k] = top * (1.0 - ty) + bot * ty;
                }
            }
        });
    up
}

/// `over` laid over `under`, premultiplied, in place.
fn lay_over(under: &mut [[f32; 4]], over: &[[f32; 4]]) {
    under.par_iter_mut().zip(over).for_each(|(u, o)| {
        let k = 1.0 - o[3];
        for c in 0..4 {
            u[c] = o[c] + k * u[c];
        }
    });
}

/// The lens blur of the pixels of `out` (a rectangle of the frame) from
/// `image` and `prepared`, which hold the same window of the frame;
/// that window must hold `out` grown by [`margin`] (cut at the frame's
/// edge). Every bin's radius under half a pixel (Amount 0) gives the
/// picture itself, to the bit.
///
/// # Panics
///
/// If `image` is not the planes' window, or the window does not hold
/// what `out` reads.
pub fn blur(image: &WorkingImage, prepared: &Prepared, params: &Blur, out: Rect) -> WorkingImage {
    let params = &params.sane(prepared.frame);
    let win = prepared.window;
    let (fw, fh) = prepared.frame;
    assert_eq!(
        (image.width, image.height),
        (win.width, win.height),
        "the picture is the planes' window"
    );
    let m = margin(params.radius);
    let (nx0, ny0) = (out.x.saturating_sub(m), out.y.saturating_sub(m));
    let (nx1, ny1) = (
        (out.x + out.width + m).min(fw),
        (out.y + out.height + m).min(fh),
    );
    assert!(
        nx0 >= win.x && ny0 >= win.y && nx1 <= win.x + win.width && ny1 <= win.y + win.height,
        "the window holds the rectangle and its margin"
    );
    let mut result = WorkingImage::new(out.width, out.height);
    if out.width == 0 || out.height == 0 {
        return result;
    }
    let local = |x: usize, y: usize| (y - win.y) * win.width + (x - win.x);
    if BINS.iter().all(|b| params.radius * b.abs() < 0.5) {
        for y in 0..out.height {
            let i = local(out.x, out.y + y) * 3;
            result.data[y * out.width * 3..(y + 1) * out.width * 3]
                .copy_from_slice(&image.data[i..i + out.width * 3]);
        }
        return result;
    }
    let (boost, clip) = (params.boost, params.clip);
    // Whether a bin has anything where the layers read for `out` (its
    // margin, cut at the frame's edge): an empty one adds nothing, and
    // is skipped. Read there alone, a strip of a frame whose planes are
    // all held ([`blur_strips`]) costs no scan of the rest.
    let back = |i: usize| prepared.bg_coc_at(i).min(BINS[NEAREST_BACK]);
    let has = |k: usize,
               weight: &(dyn Fn(f32, usize) -> f32 + Sync),
               coc: &(dyn Fn(usize) -> f32 + Sync),
               scale: &(dyn Fn(usize) -> f32 + Sync)| {
        (ny0..ny1).into_par_iter().any(|y| {
            (nx0..nx1).any(|x| {
                let i = local(x, y);
                weight(coc(i), k) * scale(i) > 0.0
            })
        })
    };
    // How crowded the lights are, for Boost, at every pixel a layer
    // reads: the share of a disc around each that is lights, as the
    // layers see them (the background's color behind the focus, the
    // picture's in front).
    let grow = m - layer_margin(BOOST_REACH * params.radius);
    let (rx0, ry0) = (out.x.saturating_sub(grow), out.y.saturating_sub(grow));
    let reads = Rect {
        x: rx0,
        y: ry0,
        width: (out.x + out.width + grow).min(fw) - rx0,
        height: (out.y + out.height + grow).min(fh) - ry0,
    };
    let crowd: Vec<f32> = if boost > 0.0 {
        let lights = |x: usize, y: usize| {
            let i = local(x, y);
            let color = if prepared.coc[i] > 0.0 {
                pixel(image, i)
            } else {
                prepared.bg_at(i)
            };
            let k = knee(color, clip);
            [k, 0.0, 0.0, 1.0]
        };
        disc_layer(&lights, BOOST_REACH * params.radius, reads, prepared.frame)
            .iter()
            .map(|v| v[0])
            .collect()
    } else {
        Vec::new()
    };
    let crowd_at = |x: usize, y: usize| {
        if crowd.is_empty() {
            0.0
        } else {
            crowd[(y - reads.y) * reads.width + (x - reads.x)]
        }
    };
    // The background, far to near, over nothing, each pixel split
    // linearly between its two bins: the result is divided by its alpha,
    // so what shows through between two shares is the background itself,
    // and a pixel's blur is never wider than its farther bin's share of
    // it.
    let mut acc = vec![[0.0f32; 4]; out.width * out.height];
    for (k, bin) in BINS.iter().enumerate().take(NEAREST_BACK + 1) {
        if !has(k, &share, &back, &|_| 1.0) {
            continue;
        }
        let layer = |x: usize, y: usize| {
            let i = local(x, y);
            let c = back(i);
            let wt = share(c, k);
            let v = boosted(prepared.bg_at(i), c, boost, clip, crowd_at(x, y));
            [wt * v[0], wt * v[1], wt * v[2], wt]
        };
        let l = disc_layer(&layer, params.radius * bin.abs(), out, prepared.frame);
        lay_over(&mut acc, &l);
    }
    // The subject over the background: the picture, with what of it is
    // background, `(1 - a) B`, traded for the blurred background. Under
    // the front, where nothing of the pixel is background, what the
    // front hides: the in-focus picture filled in, over the blurred
    // background.
    acc.par_chunks_mut(out.width)
        .enumerate()
        .for_each(|(j, row)| {
            for (i, o) in row.iter_mut().enumerate() {
                let p = local(out.x + i, out.y + j);
                let (a, _, b) = prepared.parts_at(p);
                let bg = prepared.bg_at(p);
                let blurred = if o[3] > 1e-6 {
                    [o[0] / o[3], o[1] / o[3], o[2] / o[3]]
                } else {
                    bg
                };
                let me = [
                    image.data[3 * p],
                    image.data[3 * p + 1],
                    image.data[3 * p + 2],
                ];
                *o = if a >= 1.0 {
                    [me[0], me[1], me[2], 1.0]
                } else if b > 0.0 {
                    let k = 1.0 - a;
                    let v = [0, 1, 2].map(|c| (me[c] + k * (blurred[c] - bg[c])).max(0.0));
                    [v[0], v[1], v[2], 1.0]
                } else {
                    let u = prepared.under_at(p);
                    let v = [0, 1, 2].map(|c| u[c] + (1.0 - u[3]) * blurred[c]);
                    [v[0], v[1], v[2], 1.0]
                };
            }
        });
    // The front, far to near, over the subject, less what the matte
    // keeps sharp.
    let coc = |i: usize| prepared.coc[i];
    let front = |i: usize| prepared.parts_at(i).1;
    for (k, bin) in BINS.iter().enumerate().skip(FOCUS_BIN + 1) {
        if !has(k, &cover, &coc, &front) {
            continue;
        }
        let layer = |x: usize, y: usize| {
            let i = local(x, y);
            let c = prepared.coc[i];
            let wt = cover(c, k) * front(i);
            let v = boosted(pixel(image, i), c, boost, clip, crowd_at(x, y));
            [wt * v[0], wt * v[1], wt * v[2], wt]
        };
        let l = disc_layer(&layer, params.radius * bin.abs(), out, prepared.frame);
        lay_over(&mut acc, &l);
    }
    result
        .data
        .par_chunks_mut(3)
        .zip(&acc)
        .for_each(|(o, a)| o.copy_from_slice(&a[..3]));
    result
}

/// The lens blur of the whole frame from `image` and `prepared`, which
/// hold all of it, by strips `rows` high, each blurred through its margin
/// ([`blur`]): the blur's own working planes are held for one strip at a
/// time, not the frame. The whole's blur to the bit.
///
/// # Panics
///
/// If `prepared` does not hold the whole frame, or `image` is not it.
pub fn blur_strips(
    image: &WorkingImage,
    prepared: &Prepared,
    params: &Blur,
    rows: usize,
) -> WorkingImage {
    let (fw, fh) = prepared.frame;
    assert_eq!(
        prepared.window,
        Rect {
            x: 0,
            y: 0,
            width: fw,
            height: fh,
        },
        "the planes hold the whole frame"
    );
    let rows = rows.max(1);
    let mut result = WorkingImage::new(fw, fh);
    for y in (0..fh).step_by(rows) {
        let out = Rect {
            x: 0,
            y,
            width: fw,
            height: rows.min(fh - y),
        };
        let strip = blur(image, prepared, params, out);
        result.data[y * fw * 3..(y + out.height) * fw * 3].copy_from_slice(&strip.data);
    }
    result
}

/// The lens blur of the whole of `image`: [`prepare`] and [`blur`].
///
/// # Panics
///
/// If `q` or `matte` is not one value a pixel.
pub fn lens_blur(
    image: &WorkingImage,
    q: &[f32],
    matte: Option<&[f32]>,
    focus: &Focus,
    params: &Blur,
) -> WorkingImage {
    let all = Rect {
        x: 0,
        y: 0,
        width: image.width,
        height: image.height,
    };
    let params = &params.sane((image.width, image.height));
    if BINS.iter().all(|b| params.radius * b.abs() < 0.5) {
        return image.clone();
    }
    let prepared = prepare(image, q, matte, focus);
    blur(image, &prepared, params, all)
}

#[cfg(test)]
mod tests;
