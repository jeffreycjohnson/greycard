//! The spatial passes against upstream's own, from arrays made once in
//! the sandbox by `render_spatial_refs.py` (its docstring names every
//! file): halation alone on an impulse, an edge, and a lamp; halation
//! and the couplers' diffusion each alone in the pipeline; the grain's
//! mean, variance, and spectrum on flat greys at two pitches; the
//! unsharp mask; and a frame with every default effect on.
//!
//! The pack comes from `GREYCARD_FILM_DATA`, as in `real_pack.rs`; the
//! arrays from the directory `GREYCARD_FILM_SPATIAL_REFS` names. Neither
//! is in this repository. Ignored, and failing when run without
//! either.
//!
//! What can differ, and why. Upstream's blurs from 3 pixels up are a
//! recursion (Young and van Vliet) whose tail is far heavier than a
//! Gaussian's; ours take that recursion's own response as the kernel
//! (on a coarse grid for the wide ones), so away from the frame's
//! edges they agree to about 1e-3. At the edges the recursion has its
//! own rule (its backward pass starts from the lagged forward one) and
//! ours mirror, which on these small frames, whose blurs reach across
//! them, is most of what is left: each pass is also checked with
//! upstream's blur written out here, which our formulas then meet to
//! about 1e-6. The grain's random numbers are numpy's there and a
//! counter hash here, so only its statistics compare.

use std::path::{Path as FsPath, PathBuf};

use greycard_film::frame::{CouplerDiffusion, Halation, SpatialParams};
use greycard_film::spatial::{Blur, Plane, Rect};
use greycard_film::{DATA_ENV, Film, Model, Pack, Params};

const REFS_ENV: &str = "GREYCARD_FILM_SPATIAL_REFS";
const MAX_FILE: u64 = 64 << 20;
const PIXEL_UM: f64 = 5.0;
/// The block the every-effect frame is compared in, pixels a side.
const BLOCK: usize = 32;
const CASES: [(&str, &str, &str, bool); 3] = [
    (
        "portra400-endura",
        "kodak_portra_400",
        "kodak_portra_endura",
        false,
    ),
    (
        "gold200-crystal",
        "kodak_gold_200",
        "fujifilm_crystal_archive_typeii",
        false,
    ),
    (
        "velvia100-scanned",
        "fujifilm_velvia_100",
        "kodak_portra_endura",
        true,
    ),
];

fn refs() -> PathBuf {
    match std::env::var_os(REFS_ENV) {
        Some(d) => PathBuf::from(d),
        None => panic!("{REFS_ENV} names no directory; set it to the spatial renders' folder"),
    }
}

fn pack() -> Pack {
    match std::env::var_os(DATA_ENV) {
        Some(d) => Pack::open(&PathBuf::from(d)).unwrap(),
        None => panic!("{DATA_ENV} names no pack directory"),
    }
}

/// Each array's shape, as the script writes it.
fn shape_of(name: &str) -> Vec<usize> {
    let s: &[usize] = if name.starts_with("halation__") && name.ends_with("impulse.npy") {
        &[161, 161, 3]
    } else if name.starts_with("halation__") && name.ends_with("edge.npy") {
        &[96, 192, 3]
    } else if name.starts_with("halation__") || name.starts_with("pipe_halation__") {
        &[128, 128, 3]
    } else if name.starts_with("pipe_couplers__") {
        &[64, 256, 3]
    } else if name == "grain__levels.npy" {
        &[6]
    } else if name == "grain__freqs.npy" {
        &[24]
    } else if name.starts_with("grain__") {
        &[6, 3, 26]
    } else if name.starts_with("unsharp__") {
        &[48, 64, 3]
    } else if name.starts_with("all__") {
        &[192, 256, 3]
    } else {
        panic!("{name}: not an array the script writes")
    };
    s.to_vec()
}

/// A little-endian f64 `.npy`, C order, of exactly the shape
/// [`shape_of`] gives: its shape and values. The file is capped, the
/// header parsed strictly, and every length checked, as `refs.rs` reads
/// its arrays.
fn npy(dir: &FsPath, name: &str) -> (Vec<usize>, Vec<f64>) {
    let shape = shape_of(name);
    let path = dir.join(name);
    let len = std::fs::metadata(&path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        .len();
    assert!(len <= MAX_FILE, "{name}: {len} bytes");
    let bytes = std::fs::read(&path).unwrap();
    let rest = bytes.strip_prefix(b"\x93NUMPY").expect("no .npy magic");
    let (hlen, start) = match rest.first() {
        Some(1) if rest.len() >= 4 => (u16::from_le_bytes([rest[2], rest[3]]) as usize, 4),
        Some(2 | 3) if rest.len() >= 6 => (
            u32::from_le_bytes([rest[2], rest[3], rest[4], rest[5]]) as usize,
            6,
        ),
        v => panic!("{name}: .npy version {v:?}"),
    };
    assert!(
        hlen <= 4096 && start + hlen <= rest.len(),
        "{name}: header length"
    );
    let header = std::str::from_utf8(&rest[start..start + hlen]).unwrap();
    let dims: Vec<String> = shape.iter().map(|d| d.to_string()).collect();
    let want_shape = format!(
        "'shape': ({}{})",
        dims.join(", "),
        if shape.len() == 1 { "," } else { "" }
    );
    assert!(
        header.contains("'descr': '<f8'")
            && header.contains("'fortran_order': False")
            && header.contains(&want_shape),
        "{name}: {header}"
    );
    let data = &rest[start + hlen..];
    let count: usize = shape.iter().product();
    assert_eq!(data.len(), count * 8, "{name}");
    let v = data
        .as_chunks::<8>()
        .0
        .iter()
        .map(|b| f64::from_le_bytes(*b))
        .collect();
    (shape, v)
}

/// An H x W x 3 array as three planes over the whole frame.
fn planes(shape: &[usize], v: &[f64]) -> [Plane; 3] {
    let (h, w) = (shape[0], shape[1]);
    std::array::from_fn(|c| Plane {
        rect: Rect::new(0, 0, w, h),
        data: (0..w * h).map(|i| v[i * 3 + c] as f32).collect(),
    })
}

fn film(pack: &Pack, case: (&str, &str, &str, bool), params: &Params, sp: SpatialParams) -> Film {
    let params = Params {
        scan_film: case.3,
        ..params.clone()
    };
    Film::new(pack, case.1, case.2, &params, &sp).unwrap()
}

/// Upstream's own settings for its pipeline renders: ProPhoto in,
/// linear sRGB out, the print exposure compensated.
fn upstream() -> Params {
    Params {
        output_encode: false,
        ..Params::upstream()
    }
}

/// A measured difference against its bound: printed, then held.
fn check(what: &str, measured: f64, bound: f64) {
    eprintln!("{what}: {measured:.3e} (bound {bound:.1e})");
    assert!(measured <= bound, "{what}: {measured:e} over {bound:e}");
}

#[test]
#[ignore = "needs GREYCARD_FILM_DATA and GREYCARD_FILM_SPATIAL_REFS"]
fn halation_alone_meets_upstreams() {
    let dir = refs();
    let pack = pack();
    let (mut worst, mut total, mut total_lamp) = (0.0f64, 0.0f64, 0.0f64);
    for case in CASES {
        let p = pack.profile(case.1).unwrap();
        let sp = SpatialParams {
            halation: Some(Halation::for_film(p)),
            ..SpatialParams::off(PIXEL_UM)
        };
        let f = film(&pack, case, &upstream(), sp);
        for input in ["impulse", "edge", "lamp"] {
            let (shape, raw) = npy(&dir, &format!("halation__input__{input}.npy"));
            let (_, want) = npy(&dir, &format!("halation__{}__{input}.npy", case.0));
            let (h, w) = (shape[0], shape[1]);
            let got = f.halation(&planes(&shape, &raw), w, h, Rect::new(0, 0, w, h), 4);
            for (c, plane) in got.iter().enumerate() {
                let (mut e, mut change, mut tg, mut tw) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
                for i in 0..w * h {
                    let (g, r, x) = (plane.data[i] as f64, want[i * 3 + c], raw[i * 3 + c]);
                    e = e.max((g - r).abs());
                    change = change.max((r - x).abs());
                    tg += g;
                    tw += r;
                }
                let rel = e / change.max(1e-30);
                let t = (tg - tw).abs() / tw.abs();
                eprintln!(
                    "  {} {input} channel {c}: {rel:.2e} of the largest change, totals {t:.2e} apart",
                    case.0
                );
                worst = worst.max(rel);
                if input == "lamp" {
                    total_lamp = total_lamp.max(t);
                } else {
                    total = total.max(t);
                }
            }
        }
    }
    // Pixel by pixel, within a few hundredths of a percent of what the
    // pass changes (2.3e-4 measured, at an edge): our kernels are
    // upstream's recursion's own response, on the coarse grid for the
    // bounces' sigmas.
    check("halation alone, worst over the largest change", worst, 3e-4);
    // An impulse and an edge keep upstream's totals; the lamp's glow
    // reaches the frame's edges, which upstream holds (its recursion's
    // start and end values) and we mirror, so its totals part by up to
    // a quarter percent (2.6e-3 measured, Gold 200).
    check("halation alone, totals apart (impulse, edge)", total, 1e-4);
    check(
        "halation alone, totals apart (lamp, edges reached)",
        total_lamp,
        3e-3,
    );
}

#[test]
#[ignore = "needs GREYCARD_FILM_DATA and GREYCARD_FILM_SPATIAL_REFS"]
fn halation_in_the_pipeline_meets_upstreams() {
    let dir = refs();
    let pack = pack();
    let (mut worst, mut theirs_worst) = (0.0f64, 0.0f64);
    for case in CASES {
        let p = pack.profile(case.1).unwrap();
        let sp = SpatialParams {
            halation: Some(Halation::for_film(p)),
            ..SpatialParams::off(PIXEL_UM)
        };
        let f = film(&pack, case, &upstream(), sp);
        let (shape, rgb) = npy(&dir, "pipe_halation__input.npy");
        let (_, want) = npy(&dir, &format!("pipe_halation__{}.npy", case.0));
        let le = log_e(f.model(), &shape, &rgb, |raw, w, h, r| {
            f.halation(raw, w, h, r, 4)
        });
        let e = max_diff(&le, &want);
        let hp = Halation::for_film(p);
        let theirs = log_e(f.model(), &shape, &rgb, |raw, w, h, _| {
            std::array::from_fn(|c| {
                let e: Vec<f64> = raw[c].data.iter().map(|v| *v as f64).collect();
                Plane {
                    rect: raw[c].rect,
                    data: upstream_halation(&e, w, h, &hp, c, PIXEL_UM)
                        .iter()
                        .map(|v| *v as f32)
                        .collect(),
                }
            })
        });
        let t = max_diff(&theirs, &want);
        eprintln!(
            "  {}: {e:.3e}; with upstream's blur written out, {t:.3e}",
            case.0
        );
        worst = worst.max(e);
        theirs_worst = theirs_worst.max(t);
    }
    // Our formulas with upstream's blurs: f32 between the steps.
    check(
        "halation in the pipeline, upstream's blur written out",
        theirs_worst,
        1e-6,
    );
    // The lamp's glow reaches the 128-pixel frame's edges, which
    // upstream's recursion treats its own way and we mirror: 8.2e-3
    // measured (Gold 200, the strongest glow).
    check("halation in the pipeline, film log exposure", worst, 9e-3);
}

#[test]
#[ignore = "needs GREYCARD_FILM_DATA and GREYCARD_FILM_SPATIAL_REFS"]
fn the_couplers_spread_in_the_pipeline_meets_upstreams() {
    let dir = refs();
    let pack = pack();
    let (mut w_le, mut w_d, mut w_theirs) = (0.0f64, 0.0f64, 0.0f64);
    let (mut w_mirror, mut w_stretch) = (0.0f64, 0.0f64);
    for case in CASES {
        let sp = SpatialParams {
            coupler_diffusion: Some(CouplerDiffusion::default()),
            ..SpatialParams::off(PIXEL_UM)
        };
        let f = film(&pack, case, &upstream(), sp);
        let m = f.model();
        let (shape, rgb) = npy(&dir, "pipe_couplers__input.npy");
        let (_, want_le) = npy(&dir, &format!("pipe_couplers__{}__log_e_film.npy", case.0));
        let (_, want_d) = npy(&dir, &format!("pipe_couplers__{}__cmy_film.npy", case.0));
        let (h, w) = (shape[0], shape[1]);
        let le = log_e(m, &shape, &rgb, |raw, _, _, r| {
            raw.clone().map(|p| p.crop(r))
        });
        w_le = w_le.max(max_diff(&le, &want_le));
        let d = f.develop(&le, w, h, Rect::new(0, 0, w, h), 4);
        w_d = w_d.max(max_diff(&d, &want_d));

        // The development again with upstream's own blur on the
        // correction, written out here: the chemistry is the port's.
        let corr: Vec<[f64; 3]> = (0..w * h)
            .map(|i| m.coupler_correction(std::array::from_fn(|c| le[c].data[i] as f64)))
            .collect();
        let mut spread = vec![[0.0f64; 3]; w * h];
        for c in 0..3 {
            let plane: Vec<f64> = corr.iter().map(|v| v[c]).collect();
            for (i, v) in couplers_blur(&plane, w, h, |p, s| upstream_blur(p, w, h, s))
                .iter()
                .enumerate()
            {
                spread[i][c] = *v;
            }
        }
        for i in 0..w * h {
            let dv = m.develop_corrected(std::array::from_fn(|c| le[c].data[i] as f64), spread[i]);
            for c in 0..3 {
                w_theirs = w_theirs.max((dv[c] - want_d[i * 3 + c]).abs());
            }
        }

        // Our blur against upstream's recursion run on the correction
        // mirrored out ten sigmas each way, its own edges moved off.
        let plane: Vec<f64> = corr.iter().map(|v| v[0]).collect();
        let p32 = Plane {
            rect: Rect::new(0, 0, w, h),
            data: plane.iter().map(|v| *v as f32).collect(),
        };
        for sigma in [20.0 / PIXEL_UM, 0.5360 * 40.0, 1.5236 * 40.0, 2.7684 * 40.0] {
            let ours = Blur::new(sigma).apply(&p32, w, h, p32.rect, 2);
            let pad = (10.0 * sigma) as usize;
            let (pw, ph) = (w + 2 * pad, h + 2 * pad);
            let refl = greycard_film::spatial::reflect;
            let padded: Vec<f64> = (0..pw * ph)
                .map(|i| {
                    let (x, y) = ((i % pw) as i64 - pad as i64, (i / pw) as i64 - pad as i64);
                    plane[refl(y, h) * w + refl(x, w)]
                })
                .collect();
            let up = upstream_blur(&padded, pw, ph, sigma);
            for y in 0..h {
                for x in 0..w {
                    let e = (ours.data[y * w + x] as f64 - up[(y + pad) * pw + x + pad]).abs();
                    if sigma <= greycard_film::spatial::RECURSION_MAX_SIGMA {
                        w_mirror = w_mirror.max(e);
                    } else {
                        w_stretch = w_stretch.max(e);
                    }
                }
            }
        }
    }
    check("couplers, film log exposure (no spatial pass)", w_le, 7e-7);
    check(
        "couplers, film density with upstream's blur written out",
        w_theirs,
        2e-6,
    );
    // Up to RECURSION_MAX_SIGMA we are upstream's recursion: against it,
    // its edges moved off, 2.5e-4 measured.
    check(
        "couplers, our blur against upstream's recursion, edges mirrored",
        w_mirror,
        5e-4,
    );
    // Past it we stretch the recursion's shape instead of following its
    // degeneration (a deliberate difference): the 61 and 111 pixel
    // Gaussians of the tail, 1.8e-2 measured in the correction.
    check(
        "couplers, the stretched blurs against upstream's recursion, edges mirrored",
        w_stretch,
        2e-2,
    );
    // The tail's sigmas (21 to 111 pixels at 5 µm) reach across the
    // 256 by 64 frame, whose edges upstream's recursion treats its own
    // way (neither held nor mirrored: its backward pass starts from the
    // lagged forward one) and we mirror, and past 24 pixels we stretch:
    // 8.9e-3 measured.
    check("couplers, film density", w_d, 9.5e-3);
}

/// Upstream's `apply_halation_um` written out on one channel's linear
/// exposure, every blur by [`upstream_blur`].
fn upstream_halation(e: &[f64], w: usize, h: usize, hp: &Halation, c: usize, px: f64) -> Vec<f64> {
    let s = hp.scatter_amount;
    let wt = hp.scatter_tail_weight[c];
    let sc = (hp.scatter_core_um[c] * hp.scatter_spatial_scale / px).max(1e-6);
    let lt = (hp.scatter_tail_um[c] * hp.scatter_spatial_scale / px).max(1e-6);
    let core = upstream_blur(e, w, h, sc);
    let mut tail = vec![0.0; w * h];
    for (a, r) in [(0.1633, 0.5360), (0.6496, 1.5236), (0.1870, 2.7684)] {
        for (t, b) in tail.iter_mut().zip(&upstream_blur(e, w, h, r * lt)) {
            *t += a * b;
        }
    }
    let e1: Vec<f64> = (0..w * h)
        .map(|i| (1.0 - s) * e[i] + s * ((1.0 - wt) * core[i] + wt * tail[i]))
        .collect();
    let a = hp.strength[c] * hp.halation_amount;
    if a <= 0.0 {
        return e1;
    }
    let n = hp.bounces as usize;
    let decay: Vec<f64> = (0..n).map(|k| hp.bounce_decay.powi(k as i32)).collect();
    let total: f64 = decay.iter().sum();
    let sigma = hp.first_sigma_um[c] * hp.halation_spatial_scale / px;
    let mut halo = vec![0.0; w * h];
    for (k, d) in decay.iter().enumerate() {
        let b = upstream_blur(&e1, w, h, (sigma * ((k + 1) as f64).sqrt()).max(1e-6));
        for (o, v) in halo.iter_mut().zip(&b) {
            *o += d / total * v;
        }
    }
    (0..w * h)
        .map(|i| {
            let v = e1[i] + a * halo[i];
            if hp.renormalize { v / (1.0 + a) } else { v }
        })
        .collect()
}

/// The couplers' spread of a correction plane: 0.94 of the 20 µm
/// Gaussian and 0.06 of the 200 µm exponential (three Gaussians), each
/// by `blur(plane, sigma)`, at [`PIXEL_UM`].
fn couplers_blur(
    plane: &[f64],
    w: usize,
    h: usize,
    blur: impl Fn(&[f64], f64) -> Vec<f64>,
) -> Vec<f64> {
    let g = blur(plane, 20.0 / PIXEL_UM);
    let mut t = vec![0.0; w * h];
    for (a, r) in [(0.1633, 0.5360), (0.6496, 1.5236), (0.1870, 2.7684)] {
        for (ti, bi) in t.iter_mut().zip(&blur(plane, r * 200.0 / PIXEL_UM)) {
            *ti += a * bi;
        }
    }
    g.iter().zip(&t).map(|(g, t)| 0.94 * g + 0.06 * t).collect()
}

/// The film's log exposure of a scene frame, a spatial pass between.
fn log_e(
    m: &Model,
    shape: &[usize],
    rgb: &[f64],
    pass: impl Fn(&[Plane; 3], usize, usize, Rect) -> [Plane; 3],
) -> [Plane; 3] {
    let (h, w) = (shape[0], shape[1]);
    let raw: Vec<f64> = rgb
        .as_chunks::<3>()
        .0
        .iter()
        .flat_map(|p| m.expose_raw(*p))
        .collect();
    let out = pass(&planes(shape, &raw), w, h, Rect::new(0, 0, w, h));
    out.map(|p| Plane {
        rect: p.rect,
        data: p
            .data
            .iter()
            .map(|v| ((*v as f64).max(0.0) + 1e-10).log10() as f32)
            .collect(),
    })
}

/// Upstream's `fast_gaussian_filter` on one plane, written out: under
/// 3 pixels the truncated kernel with mirrored edges, from there the
/// Young and van Vliet recursion along rows then columns, edges held.
fn upstream_blur(v: &[f64], w: usize, h: usize, sigma: f64) -> Vec<f64> {
    if sigma < 3.0 {
        let k = greycard_film::spatial::kernel(sigma);
        let r = (k.len() / 2) as i64;
        let refl = |i: i64, n: usize| greycard_film::spatial::reflect(i, n);
        let mut tmp = vec![0.0; w * h];
        for y in 0..h {
            for x in 0..w {
                tmp[y * w + x] = (0..k.len())
                    .map(|t| k[t] as f64 * v[refl(y as i64 + t as i64 - r, h) * w + x])
                    .sum();
            }
        }
        let mut out = vec![0.0; w * h];
        for y in 0..h {
            for x in 0..w {
                out[y * w + x] = (0..k.len())
                    .map(|t| k[t] as f64 * tmp[y * w + refl(x as i64 + t as i64 - r, w)])
                    .sum();
            }
        }
        return out;
    }
    let q = 0.98711 * sigma - 0.96330;
    let (q2, q3) = (q * q, q * q * q);
    let b0 = 1.57825 + 2.44413 * q + 1.4281 * q2 + 0.422205 * q3;
    let b1 = (2.44413 * q + 2.85619 * q2 + 1.26661 * q3) / b0;
    let b2 = -(1.4281 * q2 + 1.26661 * q3) / b0;
    let b3 = 0.422205 * q3 / b0;
    let bb = 1.0 - (b1 + b2 + b3);
    let line = |l: &mut [f64]| {
        let x0 = l[0];
        let (mut w1, mut w2, mut w3) = (x0, x0, x0);
        for x in l.iter_mut() {
            let wv = bb * *x + b1 * w1 + b2 * w2 + b3 * w3;
            *x = wv;
            (w3, w2, w1) = (w2, w1, wv);
        }
        let xn = l[l.len() - 1];
        let (mut y1, mut y2, mut y3) = (xn, xn, xn);
        for x in l.iter_mut().rev() {
            let yv = bb * *x + b1 * y1 + b2 * y2 + b3 * y3;
            *x = yv;
            (y3, y2, y1) = (y2, y1, yv);
        }
    };
    let mut out = v.to_vec();
    for row in out.chunks_mut(w) {
        line(row);
    }
    for x in 0..w {
        let mut col: Vec<f64> = (0..h).map(|y| out[y * w + x]).collect();
        line(&mut col);
        for y in 0..h {
            out[y * w + x] = col[y];
        }
    }
    out
}

fn max_diff(got: &[Plane; 3], want: &[f64]) -> f64 {
    let mut worst = 0.0f64;
    for c in 0..3 {
        for (i, g) in got[c].data.iter().enumerate() {
            let e = (*g as f64 - want[i * 3 + c]).abs();
            worst = worst.max(e);
        }
    }
    worst
}

/// An in-place radix-2 FFT of `re`, `im`, length a power of two.
fn fft(re: &mut [f64], im: &mut [f64]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = -2.0 * std::f64::consts::PI / len as f64;
        for start in (0..n).step_by(len) {
            for k in 0..len / 2 {
                let (s, c) = (ang * k as f64).sin_cos();
                let (a, b) = (start + k, start + k + len / 2);
                let tr = re[b] * c - im[b] * s;
                let ti = re[b] * s + im[b] * c;
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
            }
        }
        len <<= 1;
    }
}

/// The script's radial power spectrum and each bin's count of
/// frequencies.
fn radial_spectrum(field: &[f64], n: usize, pitch: f64, freqs: &[f64]) -> (Vec<f64>, Vec<usize>) {
    let mean = field.iter().sum::<f64>() / field.len() as f64;
    let mut re: Vec<f64> = field.iter().map(|v| v - mean).collect();
    let mut im = vec![0.0; re.len()];
    for row in 0..n {
        fft(
            &mut re[row * n..(row + 1) * n],
            &mut im[row * n..(row + 1) * n],
        );
    }
    for col in 0..n {
        let mut cr: Vec<f64> = (0..n).map(|r| re[r * n + col]).collect();
        let mut ci: Vec<f64> = (0..n).map(|r| im[r * n + col]).collect();
        fft(&mut cr, &mut ci);
        for r in 0..n {
            re[r * n + col] = cr[r];
            im[r * n + col] = ci[r];
        }
    }
    let k = |i: usize| {
        let i = if i < n.div_ceil(2) {
            i as f64
        } else {
            i as f64 - n as f64
        };
        i / (n as f64 * pitch)
    };
    let mut edges = vec![0.0];
    for w in freqs.windows(2) {
        edges.push((w[0] + w[1]) / 2.0);
    }
    edges.push(freqs[freqs.len() - 1] * 1.5);
    let (mut sum, mut count) = (vec![0.0; freqs.len()], vec![0usize; freqs.len()]);
    for a in 0..n {
        for b in 0..n {
            let r = k(a).hypot(k(b));
            if r <= 0.0 {
                continue;
            }
            if let Some(bin) = (0..freqs.len()).find(|&i| r >= edges[i] && r < edges[i + 1]) {
                let i = a * n + b;
                sum[bin] += (re[i] * re[i] + im[i] * im[i]) / field.len() as f64;
                count[bin] += 1;
            }
        }
    }
    let spec = sum
        .iter()
        .zip(&count)
        .map(|(s, c)| if *c > 0 { s / *c as f64 } else { f64::NAN })
        .collect();
    (spec, count)
}

#[test]
#[ignore = "needs GREYCARD_FILM_DATA and GREYCARD_FILM_SPATIAL_REFS"]
fn the_grains_statistics_meet_upstreams() {
    let dir = refs();
    let pack = pack();
    let (_, levels) = npy(&dir, "grain__levels.npy");
    let (_, freqs) = npy(&dir, "grain__freqs.npy");
    let n = 256;
    let (mut all_mean, mut all_var, mut all_z, mut all_bias) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
    for case in CASES {
        for pitch in [4.0, 8.0] {
            let (shape, want) = npy(&dir, &format!("grain__{}__{pitch}__stats.npy", case.0));
            let stride = shape[2];
            let sp = SpatialParams {
                grain: Some(Default::default()),
                seed: 1,
                ..SpatialParams::off(pitch)
            };
            let f = film(&pack, case, &upstream(), sp);
            let (mut worst_mean, mut worst_var, mut worst_z) = (0.0f64, 0.0f64, 0.0f64);
            let mut ratio_sum = vec![0.0f64; freqs.len()];
            let fields = (levels.len() * 3) as f64;
            for (li, level) in levels.iter().enumerate() {
                let rgb = vec![*level; n * n * 3];
                let le = log_e(f.model(), &[n, n, 3], &rgb, |raw, _, _, r| {
                    raw.clone().map(|p| p.crop(r))
                });
                let d = f.develop(&le, n, n, Rect::new(0, 0, n, n), 4);
                for (c, plane) in d.iter().enumerate() {
                    let field: Vec<f64> = plane.data.iter().map(|v| *v as f64).collect();
                    let mean = field.iter().sum::<f64>() / field.len() as f64;
                    let var = field.iter().map(|v| (v - mean).powi(2)).sum::<f64>()
                        / (field.len() - 1) as f64;
                    let base = (li * 3 + c) * stride;
                    let (wm, wv) = (want[base], want[base + 1]);
                    // Each bin is one picture's estimate, ours and
                    // theirs: their ratio spreads by sqrt(2 / count), so a
                    // bin is judged in those units, z.
                    let (spec, count) = radial_spectrum(&field, n, pitch, &freqs);
                    let mut z_worst = 0.0f64;
                    for (b, s) in spec.iter().enumerate() {
                        let w = want[base + 2 + b];
                        if s.is_finite() && w.is_finite() && w > 0.0 && count[b] > 0 {
                            ratio_sum[b] += s / w / fields;
                            let z = (s / w - 1.0) / (2.0 / count[b] as f64).sqrt();
                            z_worst = z_worst.max(z.abs());
                        }
                    }
                    let (em, ev) = ((mean - wm).abs(), (var / wv - 1.0).abs());
                    worst_mean = worst_mean.max(em);
                    worst_var = worst_var.max(ev);
                    worst_z = worst_z.max(z_worst);
                }
            }
            // Each bin's ratio averaged over the levels and channels:
            // a systematic difference in the spectrum's shape.
            let bias = ratio_sum
                .iter()
                .filter(|v| v.is_finite())
                .map(|v| (v - 1.0).abs())
                .fold(0.0, f64::max);
            eprintln!(
                "  {} {pitch} µm: worst mean {worst_mean:.2e}, variance {:.2}%, spectrum bin z {worst_z:.2}, bin bias {:.1}%",
                case.0,
                100.0 * worst_var,
                100.0 * bias
            );
            all_mean = all_mean.max(worst_mean);
            all_var = all_var.max(worst_var);
            all_z = all_z.max(worst_z);
            all_bias = all_bias.max(bias);
        }
    }
    // Two pictures' grain from different random numbers: their means
    // (density), variances, and spectra part by chance alone. Upstream
    // reuses its seeds at every grey, so its pictures are not
    // independent of one another and the extremes are a little wider
    // than independent estimates would give.
    check("grain, mean density", all_mean, 6e-3);
    check("grain, variance (share)", all_var, 0.07);
    check("grain, spectrum's worst bin (z)", all_z, 7.0);
    check(
        "grain, spectrum's worst bin averaged over greys (share)",
        all_bias,
        0.25,
    );
}

#[test]
#[ignore = "needs GREYCARD_FILM_SPATIAL_REFS"]
fn the_unsharp_mask_is_upstreams() {
    let dir = refs();
    let (shape, input) = npy(&dir, "unsharp__input.npy");
    let (_, want) = npy(&dir, "unsharp__output.npy");
    let (h, w) = (shape[0], shape[1]);
    let p = planes(&shape, &input);
    let blur = Blur::new(0.7);
    let mut worst = 0.0f64;
    for c in 0..3 {
        let b = blur.apply(&p[c], w, h, p[c].rect, 2);
        for i in 0..w * h {
            let v = p[c].data[i] as f64;
            let got = v + 0.7 * (v - b.data[i] as f64);
            worst = worst.max((got - want[i * 3 + c]).abs());
        }
    }
    // The same truncated kernel, f32 against f64.
    check("unsharp mask", worst, 2.5e-7);
}

/// The worst difference of block means, `BLOCK` pixels a side, between
/// two RGB frames, leaving out `margin` pixels at the sides.
fn block_worst(got: &[f32], want: &[f64], w: usize, h: usize, margin: usize) -> f64 {
    let b = BLOCK;
    let mut worst = 0.0f64;
    for by in margin / b..(h - margin) / b {
        for bx in margin / b..(w - margin) / b {
            for c in 0..3 {
                let (mut g, mut r) = (0.0, 0.0);
                for y in by * b..(by + 1) * b {
                    for x in bx * b..(bx + 1) * b {
                        g += got[(y * w + x) * 3 + c] as f64;
                        r += want[(y * w + x) * 3 + c];
                    }
                }
                worst = worst.max(((g - r) / (b * b) as f64).abs());
            }
        }
    }
    worst
}

#[test]
#[ignore = "needs GREYCARD_FILM_DATA and GREYCARD_FILM_SPATIAL_REFS"]
fn a_frame_with_every_effect_meets_upstreams_on_average() {
    let dir = refs();
    let pack = pack();
    let (shape, rgb) = npy(&dir, "all__input.npy");
    let (h, w) = (shape[0], shape[1]);
    let img = greycard_film::Image {
        w,
        h,
        data: rgb.iter().map(|v| *v as f32).collect(),
    };
    let (mut worst, mut theirs_ratio) = (0.0f64, 0.0f64);
    for case in CASES {
        let p = pack.profile(case.1).unwrap();
        let sp = SpatialParams::for_film(p, PIXEL_UM, 7);
        let f = film(&pack, case, &upstream(), sp);
        assert!(!f.model().encodes());
        let out = f.render(&img, greycard_film::Path::Exact, 4);
        let (_, want) = npy(&dir, &format!("all__{}__rgb_out_linear.npy", case.0));
        let e = block_worst(&out.data, &want, w, h, 0);
        // The halation's and the couplers' blurs replaced by upstream's
        // own written out (its recursion's edges), everything else ours.
        let theirs = with_upstreams_wide_blurs(&pack, case, &img);
        let t = block_worst(&theirs, &want, w, h, 0);
        // The grain's own spread at this size: our frame against
        // itself with three other seeds, the worst of them.
        let mut floor = 0.0f64;
        for seed in [8, 9, 10] {
            let other = film(
                &pack,
                case,
                &upstream(),
                SpatialParams::for_film(p, PIXEL_UM, seed),
            )
            .render(&img, greycard_film::Path::Exact, 4);
            let wide: Vec<f64> = other.data.iter().map(|v| *v as f64).collect();
            floor = floor.max(block_worst(&out.data, &wide, w, h, 0));
        }
        theirs_ratio = theirs_ratio.max(t / floor);
        eprintln!(
            "  {}: {BLOCK}-pixel block means {e:.3e}; with upstream's wide blurs, {t:.3e}; ours against ours with other seeds, up to {floor:.3e}",
            case.0
        );
        worst = worst.max(e);
    }
    // With upstream's own blurs for the halation and the couplers' wide
    // tail, the rest of the frame (the grain, glare, and unsharp mask,
    // by our passes) meets upstream about as closely as our frame meets
    // itself with other seeds: the grain's own spread in the blocks.
    check(
        "every effect with upstream's wide blurs, over the grain's spread",
        theirs_ratio,
        1.25,
    );
    // As is: the couplers' 200 µm tail (sigmas of 21 to 111 pixels at
    // 5 µm) and the halation span the 256-pixel frame, whose edges
    // upstream's recursion treats its own way and we mirror; in a 24 MP
    // frame that is a band of some 300 pixels along each edge. 1.7e-2
    // measured, the grain's own spread in it.
    check("every effect, block means", worst, 2e-2);
}

/// [`a_frame_with_every_effect_meets_upstreams_on_average`]'s frame with
/// the grain, glare, and unsharp mask by our passes but the halation's
/// and the couplers' blurs by upstream's own: rendered pass by pass.
fn with_upstreams_wide_blurs(
    pack: &Pack,
    case: (&str, &str, &str, bool),
    img: &greycard_film::Image,
) -> Vec<f32> {
    let p = pack.profile(case.1).unwrap();
    let all = SpatialParams::for_film(p, PIXEL_UM, 7);
    let (w, h) = (img.w, img.h);
    let full = Rect::new(0, 0, w, h);
    let f = film(pack, case, &upstream(), all.clone());
    let m = f.model();
    let raw: Vec<f64> = img
        .data
        .as_chunks::<3>()
        .0
        .iter()
        .flat_map(|q| m.expose_raw(q.map(f64::from)))
        .collect();
    let hp = all.halation.unwrap();
    let raw: [Plane; 3] = std::array::from_fn(|c| {
        let e: Vec<f64> = (0..w * h).map(|i| raw[i * 3 + c]).collect();
        Plane {
            rect: full,
            data: upstream_halation(&e, w, h, &hp, c, PIXEL_UM)
                .iter()
                .map(|v| *v as f32)
                .collect(),
        }
    });
    let le: [Plane; 3] = raw.map(|p| Plane {
        rect: p.rect,
        data: p
            .data
            .iter()
            .map(|v| ((*v as f64).max(0.0) + 1e-10).log10() as f32)
            .collect(),
    });
    let corr: Vec<[f64; 3]> = (0..w * h)
        .map(|i| m.coupler_correction(std::array::from_fn(|c| le[c].data[i] as f64)))
        .collect();
    let mut spread = vec![[0.0f64; 3]; w * h];
    for c in 0..3 {
        let plane: Vec<f64> = corr.iter().map(|v| v[c]).collect();
        for (i, v) in couplers_blur(&plane, w, h, |q, s| upstream_blur(q, w, h, s))
            .iter()
            .enumerate()
        {
            spread[i][c] = *v;
        }
    }
    let density: [Plane; 3] = std::array::from_fn(|c| Plane {
        rect: full,
        data: (0..w * h)
            .map(|i| {
                m.develop_corrected(std::array::from_fn(|k| le[k].data[i] as f64), spread[i])[c]
                    as f32
            })
            .collect(),
    });
    let density = f.grain(&density, w, h, full, 4);
    let rgb = f.scan(&density, w, h, full, greycard_film::Path::Exact, 4);
    (0..w * h * 3).map(|i| rgb[i % 3].data[i / 3]).collect()
}
