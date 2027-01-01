//! The lens correction a camera writes into its raw as tables: a
//! Fujifilm RAF's distortion, lateral aberration, and vignetting, each
//! at a few radii from the center to the corner.
//!
//! What the numbers mean is read off the files and checked against the
//! camera's own JPEG (`docs/notes/fujifilm-lens-tables.md`). A radius of
//! one is the corner of the whole picture. The distortion is how much
//! further out the light landed, in percent, at each radius: of the
//! picture as the camera frames it, corrected and scaled to leave no
//! edge empty, or on a Bayer body of the raw. The aberration is how
//! much further out red and blue landed than green, as a fraction, and
//! the vignetting the light left, in percent.

use std::ops::RangeInclusive;

use crate::develop::lens::{
    ChromaticAberration, Distortion, LensCorrection, TABLE_POINTS, Table, Vignetting, table_at,
};

/// The most radii a table is read for: the files have 9 to 11, and a
/// count well past that is a damaged tag.
const MAX_RADII: usize = 64;

/// Where the distortion's radius of one is, in half diagonals of the
/// picture: measured against the camera's JPEG on an X-T20 and an
/// X-T50, 1.00 to 1.04 over five lenses, and not explained by anything
/// in the file.
const DISTORTION_CORNER: f32 = 1.02;

/// What a lens can do at any radius, in the files' units: past these a
/// tag is damaged. The distortion and the vignetting are percents, the
/// aberration a fraction.
const DISTORTION: RangeInclusive<f32> = -50.0..=50.0;
const ABERRATION: RangeInclusive<f32> = -0.05..=0.05;
const VIGNETTING: RangeInclusive<f32> = 1.0..=200.0;

/// A file's own lens correction, for the frame it is in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LensTables {
    /// The distorted radius over the corrected one, less one.
    pub(crate) distortion: Table,
    /// Its radii are the raw's, where the light landed, and not the
    /// framed picture's.
    pub(crate) by_raw_radius: bool,
    /// `[v, c, b]` of [`ChromaticAberration`], radii in half diagonals.
    pub(crate) red: [f64; 3],
    pub(crate) blue: [f64; 3],
    /// The light left, one at the center.
    pub(crate) vignetting: Table,
}

impl LensTables {
    /// A RAF's `GeometricDistortionParams`, `ChromaticAberrationParams`,
    /// and `VignettingParams`, each a scale, the radii, then a value for
    /// each radius (the aberration's red, then its blue). None when any
    /// of them is not that, or says what no lens does, and when none of
    /// them does anything (a manual lens's).
    pub fn fujifilm(distortion: &[f32], aberration: &[f32], vignetting: &[f32]) -> Option<Self> {
        let [distortion] = columns(distortion, 0.0, DISTORTION)?;
        let [red, blue] = columns(aberration, 0.0, ABERRATION)?;
        let [vignetting] = columns(vignetting, 100.0, VIGNETTING)?;
        let still = |t: &Table, v: f32| t.iter().all(|x| *x == v);
        if [&distortion, &red, &blue].iter().all(|t| still(t, 0.0)) && still(&vignetting, 100.0) {
            return None;
        }
        Some(Self {
            distortion: distortion.map(|v| v / 100.0),
            by_raw_radius: false,
            red: aberration_fit(&red),
            blue: aberration_fit(&blue),
            vignetting: vignetting.map(|v| v / 100.0),
        })
    }

    /// The same tables with the distortion's radii the raw's, as a
    /// Bayer body (an X-T100, a GFX 100S II) applies them.
    pub fn by_raw_radius(self) -> Self {
        Self {
            by_raw_radius: true,
            ..self
        }
    }

    /// The tables themselves where they are in the ranges
    /// [`Self::fujifilm`] holds a RAF's to, for ones read back from a
    /// merge's tag, which has their values at our radii and no radii of
    /// its own. None otherwise, and when none of them does anything.
    pub(crate) fn sane(self) -> Option<Self> {
        let within = |t: &Table, range: RangeInclusive<f32>| {
            let range = range.start() / 100.0..=range.end() / 100.0;
            t.iter().all(|v| range.contains(v))
        };
        let still = self.distortion == [0.0; TABLE_POINTS]
            && self.vignetting == [1.0; TABLE_POINTS]
            && [self.red, self.blue].iter().all(|k| *k == [1.0, 0.0, 0.0]);
        (!still
            && within(&self.distortion, DISTORTION)
            && within(&self.vignetting, VIGNETTING)
            && aberration_is_sane(&self.red)
            && aberration_is_sane(&self.blue))
        .then_some(self)
    }

    /// Whether they straighten the picture: false for a lens that gives
    /// the camera no distortion, which only a profile can correct.
    pub fn correct_distortion(&self) -> bool {
        self.distortion != [0.0; TABLE_POINTS]
    }

    /// The distortion by the corrected radius, and the corrected radius
    /// its last point is at, in half diagonals of the picture.
    fn corrected(&self, w: f32, h: f32) -> (Table, f32) {
        if !self.by_raw_radius {
            return (self.distortion, DISTORTION_CORNER / self.framing(w, h));
        }
        // The light at the raw's corner came from here.
        let corner = 1.0 / (1.0 + self.distortion[TABLE_POINTS - 1]);
        let at = std::array::from_fn(|i| {
            let r = i as f32 / (TABLE_POINTS - 1) as f32 * corner;
            // The table is read where the light landed, which it says:
            // it changes slowly enough to settle in a few steps.
            (0..16).fold(0.0f32, |d, _| {
                table_at(&self.distortion, r * (1.0 + d).max(0.0))
            })
        });
        (at, corner)
    }

    /// The magnification the camera frames a picture `w` by `h` at,
    /// which the distortion's radii are in: the least with no edge
    /// empty, so the most the table moves any point of the edge out.
    fn framing(&self, w: f32, h: f32) -> f32 {
        let corner = 1.0 / DISTORTION_CORNER;
        let side = corner * w.min(h) / w.hypot(h).max(1.0);
        (0..=64)
            .map(|i| 1.0 + table_at(&self.distortion, side + (corner - side) * i as f32 / 64.0))
            .fold(f32::MIN, f32::max)
    }

    /// `base`, a profile's correction or none's, with the file's tables
    /// in place of its models, for a picture `width` by `height`. A
    /// table that does nothing leaves the base's: a lens that gives the
    /// camera no data has zeros there (a third party's distortion), and
    /// a profile may know better.
    pub fn over(&self, base: LensCorrection, width: usize, height: usize) -> LensCorrection {
        let (w, h) = (width as f32, height as f32);
        // The corner's radius in the units the base's models are in.
        let reach = w.hypot(h) / w.min(h).max(1.0) * base.radius_scale;
        let mut out = base;
        let (at, corner) = self.corrected(w, h);
        let distortion = Distortion::Table {
            at,
            reach: reach * corner,
        };
        if !distortion.is_identity() {
            out.distortion = Some(distortion);
        }
        let r = f64::from(reach);
        let scaled = |[v, c, b]: [f64; 3]| [v as f32, (c / r) as f32, (b / r / r) as f32];
        let aberration = ChromaticAberration {
            red: scaled(self.red),
            blue: scaled(self.blue),
        };
        if !aberration.is_identity() {
            out.chromatic_aberration = Some(aberration);
        }
        let vignetting = Vignetting {
            table: Some(self.vignetting),
            ..Default::default()
        };
        if !vignetting.is_identity() {
            out.vignetting = Some(vignetting);
            out.vignetting_scale = 1.0;
        }
        out
    }
}

/// The `N` columns of a tag, each at a [`Table`]'s radii; `center` is
/// the value at the center where the tag starts further out. Between
/// its radii a tag is read as straight in the radius squared, which the
/// X-T50's are evenly spaced in.
fn columns<const N: usize>(
    tag: &[f32],
    center: f32,
    sane: RangeInclusive<f32>,
) -> Option<[Table; N]> {
    let (scale, mut rest) = tag.split_first()?;
    let n = rest.len() / (N + 1);
    // The X-T50 ends its aberration with the scale again.
    if rest.len() == n * (N + 1) + 1 && rest.last() == Some(scale) {
        rest = &rest[..n * (N + 1)];
    }
    if !(2..=MAX_RADII).contains(&n) || n * (N + 1) != rest.len() {
        return None;
    }
    let (radii, values) = rest.split_at(n);
    let rising = radii.windows(2).all(|r| r[0] < r[1]);
    let whole = radii[0] >= 0.0 && (0.5..=2.0).contains(&radii[n - 1]);
    if !rising || !whole || !values.iter().all(|v| sane.contains(v)) {
        return None;
    }
    Some(std::array::from_fn(|k| {
        let column = &values[k * n..(k + 1) * n];
        std::array::from_fn(|i| {
            let r = i as f32 / (TABLE_POINTS - 1) as f32;
            let next = radii.partition_point(|&knot| knot < r);
            if next == n {
                return column[n - 1];
            }
            let (r1, v1) = (radii[next], column[next]);
            if r1 == r {
                return v1;
            }
            let (r0, v0) = match next {
                0 => (0.0, center),
                _ => (radii[next - 1], column[next - 1]),
            };
            v0 + (v1 - v0) * (r * r - r0 * r0) / (r1 * r1 - r0 * r0)
        })
    }))
}

/// The aberration model nearest a table, by least squares on how far
/// it moves the light: the tables' own steps are a few hundredths of a
/// pixel, under what the model leaves.
fn aberration_fit(table: &Table) -> [f64; 3] {
    let mut m = [[0f64; 4]; 3];
    for (i, &v) in table.iter().enumerate() {
        let r = i as f64 / (TABLE_POINTS - 1) as f64;
        let row = [r, r * r, r * r * r];
        for (j, line) in m.iter_mut().enumerate() {
            for (k, cell) in line[..3].iter_mut().enumerate() {
                *cell += row[j] * row[k];
            }
            line[3] += row[j] * r * f64::from(v);
        }
    }
    // Positive definite whatever the values, the radii being fixed, so
    // no pivoting.
    for i in 0..3 {
        let pivot = m[i];
        for (j, line) in m.iter_mut().enumerate() {
            if j != i {
                let f = line[i] / pivot[i];
                for (cell, p) in line.iter_mut().zip(pivot) {
                    *cell -= f * p;
                }
            }
        }
    }
    let k: [f64; 3] = std::array::from_fn(|i| m[i][3] / m[i][i]);
    [1.0 + k[0], k[1], k[2]]
}

/// Whether an aberration's model may be the fit of a table in range. A
/// fit passes its table's values between radii, so no one radius
/// tells; by least squares it moves the light no further, over all the
/// radii, than a table at the range's end does.
fn aberration_is_sane([v, c, b]: &[f64; 3]) -> bool {
    let radii = || (0..TABLE_POINTS).map(|i| i as f64 / (TABLE_POINTS - 1) as f64);
    let moved: f64 = radii()
        .map(|r| (r * (v - 1.0 + c * r + b * r * r)).powi(2))
        .sum();
    let most: f64 = radii()
        .map(|r| (r * f64::from(*ABERRATION.end())).powi(2))
        .sum();
    // The fit's own rounding.
    moved <= most * (1.0 + 1e-9)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tag as an X-T20 writes one: the scale, the radii, the values.
    fn tag(from: usize, values: &[f32]) -> Vec<f32> {
        let mut out = vec![327.7];
        out.extend((from..=10).map(|i| i as f32 / 10.0));
        out.extend(values);
        out
    }

    /// The XF18-55mm at 18 mm.
    const BARREL: [f32; 11] = [
        0.0, -0.1, -0.286, -0.639, -1.242, -2.06, -2.966, -3.934, -4.922, -5.827, -6.542,
    ];
    const RED: [f32; 10] = [
        47e-6, 93e-6, 133e-6, 166e-6, 183e-6, 182e-6, 185e-6, 115e-6, 17e-6, -91e-6,
    ];
    const BLUE: [f32; 10] = [
        61e-6, 109e-6, 128e-6, 106e-6, 61e-6, 32e-6, 28e-6, 101e-6, 227e-6, 366e-6,
    ];
    const LIGHT: [f32; 11] = [
        100.0, 96.84, 93.48, 89.71, 85.32, 80.39, 75.18, 69.78, 64.62, 59.42, 54.5,
    ];

    fn tables(distortion: &[f32]) -> LensTables {
        LensTables::fujifilm(
            &tag(0, distortion),
            &tag(1, &[RED, BLUE].concat()),
            &tag(0, &LIGHT),
        )
        .expect("the tables")
    }

    /// At each radius of the tables the correction reads the light where
    /// they say, whichever way up the picture is and whatever units the
    /// base's models are in.
    #[test]
    fn the_correction_is_the_tables_at_their_radii() {
        for (w, h, radius_scale) in [(6000, 4000, 1.0), (4000, 6000, 1.0), (6000, 4000, 0.7)] {
            let base = LensCorrection {
                radius_scale,
                vignetting_scale: 1.3,
                ..Default::default()
            };
            let c = tables(&BARREL).over(base, w, h);
            let (w, h) = (w as f32, h as f32);
            let half = w.hypot(h) / 2.0;
            // The camera's framing, measured at 0.9752, is the
            // engine's own: the barrel's long edge on the sensor's.
            let scale = c.scale_for(w, h);
            assert!((scale - 0.9753).abs() < 5e-4, "{scale}");
            for i in 0..=10 {
                let at = |r: f32| (w / 2.0 * (1.0 + r), h / 2.0 * (1.0 + r));
                let out = |(x, y): (f32, f32)| (x - w / 2.0).hypot(y - h / 2.0);
                let r = i as f32 / 10.0;
                let (x, y) = at(r * DISTORTION_CORNER);
                let green = out(c.source_of(1, x, y, w, h, scale));
                let want = r * DISTORTION_CORNER * half * (1.0 + BARREL[i] / 100.0) / scale;
                assert!((green - want).abs() < 0.05, "{r}: {green} for {want}");
                let (x, y) = at(r);
                if i > 0 {
                    // The fit is of a table a pixel deep.
                    let ca = c.chromatic_aberration.expect("the aberration");
                    let unit = half / (w.min(h) / 2.0) * radius_scale;
                    for (channel, table) in [(0, RED), (2, BLUE)] {
                        let moved = (ca.shifted(channel, r * unit, 0.0).0 / unit - r) * half;
                        let want = r * half * table[i - 1];
                        assert!((moved - want).abs() < 0.15, "{r}: {moved} for {want}");
                    }
                }
                let gain = c.gain_at(x, y, w, h);
                assert!((gain * LIGHT[i] / 100.0 - 1.0).abs() < 1e-4, "{r}: {gain}");
            }
        }
    }

    /// By the raw's radius, the light is as far out as the table says
    /// for where it landed, from the center to the corner.
    #[test]
    fn a_bayer_bodys_radii_are_the_raws() {
        let tele = [
            0.0, 0.114, 0.249, 0.427, 0.667, 0.976, 1.352, 1.818, 2.378, 3.043, 3.837,
        ];
        for (table, framed) in [(BARREL, 0.9746), (tele, 1.0384)] {
            let (w, h) = (6000.0, 4000.0);
            let c = tables(&table)
                .by_raw_radius()
                .over(LensCorrection::default(), 6000, 4000);
            let scale = c.scale_for(w, h);
            assert!((scale - framed).abs() < 5e-4, "{scale} for {framed}");
            for (i, percent) in table.iter().enumerate() {
                let raw = i as f32 / 10.0;
                let r = raw / (1.0 + percent / 100.0);
                let (x, y) = (w / 2.0 * (1.0 + r), h / 2.0 * (1.0 + r));
                let (a, b) = c.source_of(1, x, y, w, h, 1.0);
                let landed = (a - w / 2.0).hypot(b - h / 2.0) / (w.hypot(h) / 2.0);
                // A pixel is 28e-5.
                assert!((landed - raw).abs() < 5e-5, "{landed} for {raw}");
            }
        }
    }

    /// Any table in range settles, each point of it at either end of the
    /// range: where the light landed is never short of the center.
    #[test]
    fn every_table_in_range_settles() {
        for ends in 0..1u32 << TABLE_POINTS {
            let distortion: [f32; TABLE_POINTS] =
                std::array::from_fn(|i| if ends >> i & 1 == 0 { -50.0 } else { 50.0 });
            let (at, corner) = tables(&distortion)
                .by_raw_radius()
                .corrected(6000.0, 4000.0);
            assert!(
                corner.is_finite() && at.iter().all(|d| d.abs() < 3.0),
                "{distortion:?}: {at:?} to {corner}"
            );
        }
    }

    /// A table of zeros is a lens that told the camera nothing: the
    /// profile's model stays.
    #[test]
    fn a_table_of_zeros_leaves_the_profiles_model() {
        let base = LensCorrection {
            distortion: Some(Distortion::Poly3 { k1: 0.02 }),
            vignetting: Some(Vignetting {
                k: [-0.4, 0.0, 0.0],
                ..Default::default()
            }),
            vignetting_scale: 1.3,
            ..Default::default()
        };
        let c = tables(&[0.0; 11]).over(base, 6000, 4000);
        assert_eq!(c.distortion, base.distortion);
        assert!(c.vignetting.is_some_and(|v| v.table.is_some()));
        assert_eq!(c.vignetting_scale, 1.0);
        let none = tables(&[0.0; 11]).over(LensCorrection::default(), 6000, 4000);
        assert_eq!(none.distortion, None);
    }

    /// Fewer radii, not evenly placed, are read between.
    #[test]
    fn other_radii_are_read_between() {
        // Four times the radius squared, held past the last radius.
        let [t] = columns::<1>(&[1.0, 0.25, 0.5, 0.95, 0.25, 1.0, 3.61], 0.0, -9.0..=9.0).unwrap();
        for (i, want) in [
            (0, 0.0),
            (1, 0.04),
            (3, 0.36),
            (5, 1.0),
            (8, 2.56),
            (10, 3.61),
        ] {
            assert!((t[i] - want).abs() < 1e-5, "{i}: {} for {want}", t[i]);
        }
    }

    /// An X-T50 has nine radii, the last past the corner, and the scale
    /// again after the aberration (the XF18-55mm at 18 mm).
    #[test]
    fn nine_radii_and_a_scale_at_the_end_are_read() {
        let tag = |values: &[f32]| -> Vec<f32> {
            let radii = [502, 710, 870, 1004, 1123, 1230, 1328, 1420, 1506];
            let radii = radii.map(|r| r as f32 / 1420.0);
            [&[4643.0 / 9.0][..], &radii[..], values].concat()
        };
        let distortion = tag(&[
            -0.928, -2.061, -3.087, -4.004, -4.835, -5.538, -6.104, -6.544, -6.984,
        ]);
        let mut aberration = tag(&[
            5e-4, 5e-4, 4e-4, 3e-4, 2e-4, 2e-4, 1e-4, 0.0, 0.0, 2e-4, 3e-4, 4e-4, 5e-4, 6e-4, 8e-4,
            9e-4, 1e-3, 1e-3,
        ]);
        let vignetting = tag(&[88.2, 82.4, 77.7, 73.4, 68.6, 61.6, 54.1, 47.1, 47.1]);
        aberration.push(aberration[0]);
        let t = LensTables::fujifilm(&distortion, &aberration, &vignetting).expect("the tables");
        assert!((t.distortion[10] + 0.06544).abs() < 1e-6);
        assert!((t.vignetting[10] - 0.471).abs() < 1e-6);
        assert!((t.distortion[5] + 0.0206).abs() < 1e-4);
        // Anything else left over is damage.
        *aberration.last_mut().unwrap() = 0.0;
        assert_eq!(
            LensTables::fujifilm(&distortion, &aberration, &vignetting),
            None
        );
        // A manual lens's tables do nothing, and are none.
        let none = (tag(&[0.0; 9]), tag(&[0.0; 18]), tag(&[100.0; 9]));
        assert_eq!(LensTables::fujifilm(&none.0, &none.1, &none.2), None);
    }

    /// Tables at the ends of a RAF's ranges are still sane once fit and
    /// scaled, so a merge's tag reads back whatever a RAF gave.
    #[test]
    fn tables_a_raf_may_give_are_sane() {
        for turn in 1..=10 {
            // The sign turns every few radii, which a fit follows least.
            let end = |i: usize| {
                if (i / turn).is_multiple_of(2) {
                    1.0
                } else {
                    -1.0
                }
            };
            let distortion: Vec<f32> = (0..11).map(|i| 50.0 * end(i)).collect();
            let aberration: Vec<f32> = (0..20).map(|i| 0.05 * end(i % 10)).collect();
            let light: Vec<f32> = (0..11)
                .map(|i| if end(i) > 0.0 { 200.0 } else { 1.0 })
                .collect();
            let t =
                LensTables::fujifilm(&tag(0, &distortion), &tag(1, &aberration), &tag(0, &light))
                    .expect("the tables");
            assert_eq!(t.sane(), Some(t), "{turn}");
        }
    }

    #[test]
    fn a_damaged_tag_gives_no_tables() {
        let ok = (
            tag(0, &BARREL),
            tag(1, &[RED, BLUE].concat()),
            tag(0, &LIGHT),
        );
        assert!(LensTables::fujifilm(&ok.0, &ok.1, &ok.2).is_some());
        let changed = |at: usize, v: f32| {
            let mut d = ok.0.clone();
            d[at] = v;
            d
        };
        for bad in [
            Vec::new(),
            vec![1.0],
            ok.0[..22].to_vec(),
            changed(5, 0.1),
            changed(5, f32::NAN),
            changed(11, 9.0),
            changed(20, f32::NAN),
            changed(20, 400.0),
        ] {
            assert_eq!(LensTables::fujifilm(&bad, &ok.1, &ok.2), None, "{bad:?}");
        }
        assert_eq!(
            LensTables::fujifilm(&ok.0, &ok.1, &tag(0, &[0.0; 11])),
            None
        );
    }
}
