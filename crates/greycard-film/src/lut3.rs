//! A 3D table of three channels with monotone cubic Hermite (PCHIP)
//! interpolation: slopes per axis limited so a monotone line stays
//! monotone, the cube's result clamped to its cell's corners. The
//! baked enlarger and scanner, over the film's and the print's CMY
//! density.
//!
//! Ported from spektrafilm (https://github.com/andreavolpato/spektrafilm),
//! `src/spektrafilm/utils/fast_interp_lut.py` (`_fill_monotone_slopes_1d`,
//! `_prepare_lut_pchip_3d_impl`, `_hermite_value`,
//! `_pchip_interp_lut_at_3d_prepared`) and `utils/lut.py`
//! (`_create_lut_3d`, `compute_with_lut`), copyright 2026 Andrea
//! Volpato, GPL-3.0-or-later as the project's CITATION.cff states it.

use crate::upsample::base_fraction;

/// A function of three inputs sampled on `n` points per axis between
/// `min` and `max`, with its slopes and cell bounds.
#[derive(Debug, Clone)]
pub(crate) struct Lut3 {
    n: usize,
    min: [f64; 3],
    max: [f64; 3],
    values: Vec<[f64; 3]>,
    slope: [Vec<[f64; 3]>; 3],
    cell_min: Vec<[f64; 3]>,
    cell_max: Vec<[f64; 3]>,
}

impl Lut3 {
    /// Sample `f` on an `n`-point grid per axis, the first axis slowest.
    pub(crate) fn new(
        n: usize,
        min: [f64; 3],
        max: [f64; 3],
        f: impl Fn([f64; 3]) -> [f64; 3],
    ) -> Self {
        assert!(n >= 2, "a table needs two points an axis");
        let at = |a: usize, i: usize| min[a] + (max[a] - min[a]) * i as f64 / (n - 1) as f64;
        let mut values = Vec::with_capacity(n * n * n);
        for i in 0..n {
            for j in 0..n {
                for k in 0..n {
                    values.push(f([at(0, i), at(1, j), at(2, k)]));
                }
            }
        }
        let idx = |i: usize, j: usize, k: usize| (i * n + j) * n + k;
        let mut slope = [
            vec![[0.0; 3]; n * n * n],
            vec![[0.0; 3]; n * n * n],
            vec![[0.0; 3]; n * n * n],
        ];
        let mut line = vec![0.0; n];
        let mut out = vec![0.0; n];
        for (axis, s) in slope.iter_mut().enumerate() {
            for u in 0..n {
                for v in 0..n {
                    for c in 0..3 {
                        let pos = |t: usize| match axis {
                            0 => idx(t, u, v),
                            1 => idx(u, t, v),
                            _ => idx(u, v, t),
                        };
                        for (t, l) in line.iter_mut().enumerate() {
                            *l = values[pos(t)][c];
                        }
                        monotone_slopes(&line, &mut out);
                        for (t, o) in out.iter().enumerate() {
                            s[pos(t)][c] = *o;
                        }
                    }
                }
            }
        }
        let cells = (n - 1) * (n - 1) * (n - 1);
        let mut cell_min = vec![[0.0; 3]; cells];
        let mut cell_max = vec![[0.0; 3]; cells];
        for i in 0..n - 1 {
            for j in 0..n - 1 {
                for k in 0..n - 1 {
                    let ci = (i * (n - 1) + j) * (n - 1) + k;
                    for c in 0..3 {
                        let mut lo = values[idx(i, j, k)][c];
                        let mut hi = lo;
                        for d in 0..8 {
                            let v = values[idx(i + (d >> 2), j + ((d >> 1) & 1), k + (d & 1))][c];
                            if v < lo {
                                lo = v;
                            } else if v > hi {
                                hi = v;
                            }
                        }
                        cell_min[ci][c] = lo;
                        cell_max[ci][c] = hi;
                    }
                }
            }
        }
        Self {
            n,
            min,
            max,
            values,
            slope,
            cell_min,
            cell_max,
        }
    }

    /// The table laid out for a twin elsewhere.
    pub(crate) fn baked(&self) -> crate::baked::Table3 {
        crate::baked::Table3 {
            n: self.n,
            min: self.min,
            max: self.max,
            values: self.values.clone(),
            slopes: self.slope.clone(),
            cell_min: self.cell_min.clone(),
            cell_max: self.cell_max.clone(),
        }
    }

    pub(crate) fn size(&self) -> usize {
        self.n
    }

    /// The least and the most of each input the table spans.
    pub(crate) fn bounds(&self) -> ([f64; 3], [f64; 3]) {
        (self.min, self.max)
    }

    /// The function at a point, the point clamped to the table (an
    /// infinity to its edge); NaN in any coordinate gives NaN. An axis
    /// with no span (its least not under its most) reads its first
    /// point.
    pub(crate) fn eval(&self, x: [f64; 3]) -> [f64; 3] {
        if x.iter().any(|v| v.is_nan()) {
            return [f64::NAN; 3];
        }
        let n = self.n;
        let scale = (n - 1) as f64;
        let coord = |a: usize| {
            let span = self.max[a] - self.min[a];
            if span > 0.0 && span.is_finite() {
                (x[a] - self.min[a]) / span * scale
            } else {
                0.0
            }
        };
        let (i, tr) = base_fraction(coord(0), n);
        let (j, tg) = base_fraction(coord(1), n);
        let (k, tb) = base_fraction(coord(2), n);
        let idx = |i: usize, j: usize, k: usize| (i * n + j) * n + k;
        let ci = (i * (n - 1) + j) * (n - 1) + k;
        let (lut, sx, sy, sz) = (&self.values, &self.slope[0], &self.slope[1], &self.slope[2]);
        std::array::from_fn(|c| {
            let hx = |j: usize, k: usize| {
                hermite(
                    lut[idx(i, j, k)][c],
                    lut[idx(i + 1, j, k)][c],
                    sx[idx(i, j, k)][c],
                    sx[idx(i + 1, j, k)][c],
                    tr,
                )
            };
            let v000 = hx(j, k);
            let v010 = hx(j + 1, k);
            let v001 = hx(j, k + 1);
            let v011 = hx(j + 1, k + 1);
            let my = |j: usize, k: usize| lerp(sy[idx(i, j, k)][c], sy[idx(i + 1, j, k)][c], tr);
            let vz0 = hermite(v000, v010, my(j, k), my(j + 1, k), tg);
            let vz1 = hermite(v001, v011, my(j, k + 1), my(j + 1, k + 1), tg);
            let mz = |k: usize| {
                lerp(
                    lerp(sz[idx(i, j, k)][c], sz[idx(i + 1, j, k)][c], tr),
                    lerp(sz[idx(i, j + 1, k)][c], sz[idx(i + 1, j + 1, k)][c], tr),
                    tg,
                )
            };
            let v = hermite(vz0, vz1, mz(k), mz(k + 1), tb);
            // max and min, not clamp, so bounds a NaN node left NaN
            // never panic.
            v.max(self.cell_min[ci][c]).min(self.cell_max[ci][c])
        })
    }
}

fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + t * (b - a)
}

fn hermite(y0: f64, y1: f64, m0: f64, m1: f64, t: f64) -> f64 {
    let t2 = t * t;
    let t3 = t2 * t;
    (2.0 * t3 - 3.0 * t2 + 1.0) * y0
        + (t3 - 2.0 * t2 + t) * m0
        + (-2.0 * t3 + 3.0 * t2) * y1
        + (t3 - t2) * m1
}

/// Monotone slopes on a uniform line: the harmonic mean of the two
/// segments inside, zero at an extremum, and the three-point ends
/// limited as PCHIP limits them.
fn monotone_slopes(v: &[f64], out: &mut [f64]) {
    let n = v.len();
    if n == 1 {
        out[0] = 0.0;
        return;
    }
    let d: Vec<f64> = v.windows(2).map(|w| w[1] - w[0]).collect();
    if n == 2 {
        out[0] = d[0];
        out[1] = d[0];
        return;
    }
    let end = |d0: f64, d1: f64| {
        let e = 0.5 * (3.0 * d0 - d1);
        if e * d0 <= 0.0 {
            0.0
        } else if d0 * d1 < 0.0 && e.abs() > (3.0 * d0).abs() {
            3.0 * d0
        } else {
            e
        }
    };
    out[0] = end(d[0], d[1]);
    for i in 1..n - 1 {
        let (a, b) = (d[i - 1], d[i]);
        out[i] = if a == 0.0 || b == 0.0 || a * b <= 0.0 {
            0.0
        } else {
            2.0 * a * b / (a + b)
        };
    }
    out[n - 1] = end(d[n - 2], d[n - 3]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_meets_its_samples_and_keeps_linear_functions() {
        let f = |x: [f64; 3]| [x[0] + 2.0 * x[1], x[2] - x[0], 3.0 * x[1]];
        let t = Lut3::new(5, [-0.5, 0.0, 0.0], [1.5, 2.0, 1.0], f);
        // A linear function's slopes are its segments, so it is exact.
        for x in [
            [0.1, 0.3, 0.9],
            [1.5, 2.0, 1.0],
            [-0.5, 0.0, 0.0],
            [0.77, 1.21, 0.5],
        ] {
            let got = t.eval(x);
            let want = f(x);
            for c in 0..3 {
                assert!((got[c] - want[c]).abs() < 1e-12, "{x:?}: {got:?} {want:?}");
            }
        }
        // Outside, the point is clamped.
        assert_eq!(t.eval([9.0, 9.0, 9.0]), f([1.5, 2.0, 1.0]));
    }

    #[test]
    fn a_monotone_function_stays_monotone_and_within_its_cells() {
        // A steep step along each axis, sampled coarsely.
        let f = |x: [f64; 3]| {
            let s = |v: f64| 1.0 / (1.0 + (-12.0 * (v - 0.5)).exp());
            [s(x[0]), s(x[1]) * s(x[2]), (s(x[0]) + s(x[2])) * 0.5]
        };
        let t = Lut3::new(9, [0.0; 3], [1.0; 3], f);
        let mut last = [f64::NEG_INFINITY; 3];
        for i in 0..=400 {
            let v = i as f64 / 400.0;
            let got = t.eval([v, v, v]);
            for c in 0..3 {
                assert!(got[c] >= last[c] - 1e-15, "{v}: {got:?}");
                assert!((got[c] - f([v, v, v])[c]).abs() < 0.02);
            }
            last = got;
        }
    }

    #[test]
    fn the_slopes_follow_pchip() {
        let mut out = [0.0; 4];
        monotone_slopes(&[0.0, 1.0, 3.0, 3.0], &mut out);
        // Inside: harmonic means; at a flat neighbor, zero.
        assert!((out[1] - 2.0 * 1.0 * 2.0 / 3.0).abs() < 1e-15);
        assert_eq!(out[2], 0.0);
        // The left end: (3 * 1 - 2) / 2.
        assert!((out[0] - 0.5).abs() < 1e-15);
        // The right end: (3 * 0 - 2) / 2 has the wrong sign: zero.
        assert_eq!(out[3], 0.0);
    }
}
