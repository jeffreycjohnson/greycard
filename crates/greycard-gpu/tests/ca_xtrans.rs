//! The GPU's X-Trans chromatic aberration correction against its CPU
//! reference, `greycard_core::develop::ca_xtrans`, on the same mosaics.
//!
//! Without a GPU adapter each test says so and returns; under CI with
//! `GREYCARD_REQUIRE_GPU` set that is a failure.

use greycard_core::develop::ca::{self as reference, CaOptions, CaStats, fit_votes, origins};
use greycard_core::develop::ca_xtrans::{self as xtrans, edges, standin_votes};
use greycard_core::raw::{CfaColor, CfaPattern};
use greycard_gpu::{Context, wgpu};

fn context() -> Option<Context> {
    match Context::own() {
        Ok(c) => Some(c),
        Err(e) => {
            let why = format!("the GPU X-Trans CA correction has nothing to run on ({e})");
            require_gpu(&why);
            eprintln!("SKIPPED: {why}");
            println!("SKIPPED: {why}");
            None
        }
    }
}

fn require_gpu(why: &str) {
    assert!(
        std::env::var_os("GREYCARD_REQUIRE_GPU").is_none_or(|v| v.is_empty()),
        "{why} and GREYCARD_REQUIRE_GPU is set"
    );
}

/// A smooth texture with plenty of edges in 0.2..0.8, as the Bayer
/// test's, with a clipped patch and a dark corner for the guards.
fn texture(width: usize, height: usize) -> Vec<f32> {
    (0..width * height)
        .map(|i| {
            let (x, y) = (i % width, i / width);
            let (fx, fy) = (x as f32, y as f32);
            let v = (fx * 0.11).sin() * (fy * 0.07).cos()
                + (fx * 0.031 + fy * 0.052).sin()
                + ((fx * 0.9 + fy * 0.37) * 0.23).sin() * 0.5
                + ((fx - fy) * 0.017).cos() * 0.7;
            let v = 0.5 + 0.3 * v / 3.2;
            if (x / 90) % 4 == 1 && (y / 70) % 3 == 1 {
                1.0
            } else if x < 30 && y < 30 {
                v * 1e-6
            } else {
                v
            }
        })
        .collect()
}

fn sample(img: &[f32], width: usize, height: usize, x: f32, y: f32) -> f32 {
    let x = x.clamp(0.0, (width - 1) as f32);
    let y = y.clamp(0.0, (height - 1) as f32);
    let (x0, y0) = (x.floor() as usize, y.floor() as usize);
    let (x1, y1) = ((x0 + 1).min(width - 1), (y0 + 1).min(height - 1));
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let p = |xx: usize, yy: usize| img[yy * width + xx];
    (1.0 - fy) * ((1.0 - fx) * p(x0, y0) + fx * p(x1, y0))
        + fy * ((1.0 - fx) * p(x0, y1) + fx * p(x1, y1))
}

/// The texture mosaicked on `pattern` with lateral CA: red magnified
/// about the center by `1 + red`, blue by `1 + blue`.
fn aberrated(width: usize, height: usize, pattern: &CfaPattern, red: f32, blue: f32) -> Vec<f32> {
    let tex = texture(width, height);
    let (cx, cy) = ((width - 1) as f32 / 2.0, (height - 1) as f32 / 2.0);
    (0..width * height)
        .map(|i| {
            let (x, y) = (i % width, i / width);
            let scale = match pattern.color_at(y, x) {
                CfaColor::Red => 1.0 + red,
                CfaColor::Blue => 1.0 + blue,
                _ => 1.0,
            };
            let sx = cx + (x as f32 - cx) / scale;
            let sy = cy + (y as f32 - cy) / scale;
            sample(&tex, width, height, sx, sy)
        })
        .collect()
}

/// Three phases of the pattern, as the reference's tests take them.
const PHASES: [(usize, usize); 3] = [(0, 0), (2, 2), (5, 1)];

/// The sizes: the tile grid's last column and row cut short by varying
/// amounts, and widths and heights the 3x3 cells do not divide.
const SIZES: [(usize, usize); 3] = [(400, 320), (523, 389), (672, 448)];

/// A sample over this relative difference (to the reference's sample,
/// floored at [`FLOOR`]) has taken the other side of one of the
/// resample's guards: a step, counted, not a rounding. The Bayer port
/// measures a few 1e-5 at worst for rounding after two passes.
const TOLERANCE: f32 = 1e-4;
const FLOOR: f32 = 1e-5;
/// The share of the samples that may step. The two paths' fits differ
/// by their votes' rounding (1e-5 px here), and a guard sits at some
/// sample near every threshold: measured 0 or 1 of 128,000 to 301,000
/// on an RTX 5070 Ti, under a twelfth of this.
const STEP_SHARE: f64 = 1e-4;
/// The mean difference over the mosaic, steps and all: measured 1e-9
/// to 4e-9 without the color-shift avoidance and 1.8e-7 to 2.3e-7 with
/// it, whose factors are quotients the GPU rounds otherwise.
const MEAN_TOLERANCE: f64 = 1e-6;
/// The votes' shifts, in pixels, between the paths: the Bayer port's
/// bound, its measure being the one that runs here.
const VOTE_TOLERANCE: f32 = 1e-3;

/// How far the two paths' corrections may part: the share of the
/// samples that may step, the mean difference, and the largest shifts'.
struct Bounds {
    step_share: f64,
    mean: f64,
    shift: f32,
}

/// A lens fitted to the votes, whose two paths part by their rounding.
const VOTES: Bounds = Bounds {
    step_share: STEP_SHARE,
    mean: MEAN_TOLERANCE,
    shift: 1e-4,
};

/// A lens fitted to the edges, whose two paths part by the few edges
/// that read otherwise ([`EDGE_SHARE`]): the lens by up to 1.5e-3 px of
/// two pixels, which on the rings' steep edges moves most samples there
/// by more than a ten-thousandth of themselves: a share of steps that
/// says little here, and the mean is the bound that holds the paths
/// together. Measured on an RX 9070 XT: 0.27% to 1.3% of the samples,
/// the mean 1.4e-6 to 2.4e-6.
const EDGES: Bounds = Bounds {
    step_share: 0.03,
    mean: 5e-6,
    shift: LENS_TOLERANCE,
};

struct Apart {
    max: f32,
    relative: f32,
    mean: f64,
    steps: usize,
}

fn apart(reference: &[f32], other: &[f32]) -> Apart {
    assert_eq!(reference.len(), other.len());
    let (mut max, mut relative, mut sum, mut steps) = (0f32, 0f32, 0f64, 0);
    for (&a, &b) in reference.iter().zip(other) {
        let d = (a - b).abs();
        let r = d / a.abs().max(FLOOR);
        max = max.max(d);
        relative = relative.max(r);
        sum += f64::from(d);
        if r > TOLERANCE {
            steps += 1;
        }
    }
    Apart {
        max,
        relative,
        mean: sum / reference.len() as f64,
        steps,
    }
}

/// The first pass's votes, tile by tile, and the tiles that vote.
fn check_votes(ctx: &Context, what: &str, mosaic: &[f32], (w, h): (usize, usize), p: &CfaPattern) {
    let cpu = standin_votes(mosaic, w, h, p).expect("the reference measures");
    let gpu = ctx.ca_votes(mosaic, w, h, p).expect("the GPU measures");
    assert_eq!(cpu.len(), gpu.len(), "{what}: the tile grids");
    let (mut shift, mut weight) = (0f32, 0f32);
    for (i, (a, b)) in cpu.iter().zip(&gpu).enumerate() {
        for c in 0..2 {
            for dir in 0..2 {
                let (sa, sb) = (a.shift[c][dir], b.shift[c][dir]);
                if sa == 17.0 || sb == 17.0 {
                    assert_eq!(sa, sb, "{what}: tile {i} voted on one path only");
                } else {
                    shift = shift.max((sa - sb).abs());
                }
            }
        }
        weight = weight.max((a.weight - b.weight).abs() / a.weight.abs().max(FLOOR));
    }
    let (down, across) = (origins(h).len(), origins(w).len());
    let fit = |v: &[_]| {
        fit_votes(v, down, across)
            .ok()
            .map(|f| (f.blocks, f.gate_margin))
    };
    let (fa, fb) = (fit(&cpu), fit(&gpu));
    println!(
        "{what} votes: {} tiles, shifts within {shift:.3e} px, weights within {weight:.3e}; \
         blocks and gate margin cpu {fa:?} gpu {fb:?}",
        cpu.len()
    );
    assert!(
        shift <= VOTE_TOLERANCE,
        "{what}: votes {shift:.3e} px apart"
    );
    match (fa, fb) {
        (Some((ba, ma)), Some((bb, mb))) => {
            assert_eq!(ba, bb, "{what}: the voting tiles");
            assert!(
                (ma - mb).abs() <= 0.1 * ma,
                "{what}: gate margins {ma} {mb}"
            );
        }
        (a, b) => assert_eq!(a.is_some(), b.is_some(), "{what}: one path fitted"),
    }
}

/// The stats' decisions equal, the largest shifts within `shift` px.
fn check_stats(what: &str, cpu: &CaStats, gpu: &CaStats, shift: f32) {
    assert_eq!(
        (cpu.corrected, cpu.blocks, cpu.order),
        (gpu.corrected, gpu.blocks, gpu.order),
        "{what}: the decisions"
    );
    for c in 0..2 {
        assert!(
            (cpu.max_shift[c] - gpu.max_shift[c]).abs() <= shift,
            "{what}: max shift {cpu:?} {gpu:?}"
        );
    }
}

/// The mosaics within [`TOLERANCE`] but for [`STEP_SHARE`] of the
/// samples, the mean under [`MEAN_TOLERANCE`], and green untouched.
fn check_samples(what: &str, cpu: &[f32], gpu: &[f32], w: usize, p: &CfaPattern, bounds: &Bounds) {
    let a = apart(cpu, gpu);
    println!(
        "{what}: max {:.3e} (relative {:.3e}) mean {:.3e}, {} of {} samples step",
        a.max,
        a.relative,
        a.mean,
        a.steps,
        cpu.len()
    );
    assert!(
        a.steps as f64 <= bounds.step_share * cpu.len() as f64,
        "{what}: {} samples step",
        a.steps
    );
    assert!(a.mean <= bounds.mean, "{what}: mean {:.3e}", a.mean);
    for (i, (a, b)) in cpu.iter().zip(gpu).enumerate() {
        if p.color_at(i / w, i % w) == CfaColor::Green {
            assert_eq!(a.to_bits(), b.to_bits(), "{what}: green at {i}");
        }
    }
}

fn check(
    ctx: &Context,
    what: &str,
    mosaic: &[f32],
    (w, h): (usize, usize),
    p: &CfaPattern,
    options: &CaOptions,
) -> CaStats {
    let (cpu, cpu_stats) = reference::correct_ca(mosaic, w, h, p, options).expect("the reference");
    let (gpu, gpu_stats) = ctx
        .correct_ca(mosaic, w, h, p, options)
        .expect("the GPU correction runs");
    println!("{what}: stats cpu {cpu_stats:?} gpu {gpu_stats:?}");
    check_votes(ctx, what, mosaic, (w, h), p);
    // The lens fitted to the edges where there are enough, else to
    // the votes, whose two paths part by less.
    let fitted_to_edges = edges::edges(&edges::measure(mosaic, w, h, p)).len() >= edges::MIN_EDGES;
    let bounds = if fitted_to_edges { &EDGES } else { &VOTES };
    check_stats(what, &cpu_stats, &gpu_stats, bounds.shift);
    check_samples(what, &cpu, &gpu, w, p, bounds);
    cpu_stats
}

/// Radial aberration at three phases and three sizes, with the
/// reference's default options: two passes and the color-shift
/// avoidance.
#[test]
fn an_aberrated_mosaic_matches_the_reference() {
    let Some(ctx) = context() else {
        return;
    };
    for (w, h) in SIZES {
        for (dx, dy) in PHASES {
            let p = CfaPattern::xtrans().shifted(dx, dy);
            let mosaic = aberrated(w, h, &p, 0.005, -0.004);
            let what = format!("{w}x{h} at ({dx}, {dy})");
            let stats = check(&ctx, &what, &mosaic, (w, h), &p, &CaOptions::default());
            assert!(
                stats.corrected && stats.max_shift[0] > 0.4,
                "{what}: {stats:?}"
            );
        }
    }
}

/// One pass, three, and the avoidance off; an unaberrated mosaic; a
/// flat one no tile votes on, handed back as it came; and one under
/// the smallest side, untouched.
#[test]
fn the_options_and_degenerate_cases_match_the_reference() {
    let Some(ctx) = context() else {
        return;
    };
    let (w, h) = (523, 389);
    let p = CfaPattern::xtrans().shifted(1, 4);
    let mosaic = aberrated(w, h, &p, -0.004, 0.005);
    for options in [
        CaOptions {
            iterations: 1,
            avoid_color_shift: true,
        },
        CaOptions {
            iterations: 3,
            avoid_color_shift: true,
        },
        CaOptions {
            iterations: 2,
            avoid_color_shift: false,
        },
    ] {
        check(&ctx, &format!("{options:?}"), &mosaic, (w, h), &p, &options);
    }
    // The reference's own reading of it is its tests' (this texture's
    // clipped patch moves it); here it is the two paths agreeing.
    let clean = aberrated(w, h, &p, 0.0, 0.0);
    check(
        &ctx,
        "unaberrated",
        &clean,
        (w, h),
        &p,
        &CaOptions::default(),
    );

    let flat = vec![0.4f32; w * h];
    let (cpu, cpu_stats) = reference::correct_ca(&flat, w, h, &p, &CaOptions::default()).unwrap();
    let (gpu, gpu_stats) = ctx
        .correct_ca(&flat, w, h, &p, &CaOptions::default())
        .expect("runs");
    assert_eq!(cpu_stats, gpu_stats);
    assert!(!gpu_stats.corrected);
    assert_eq!(cpu, gpu);

    let small = texture(300, 200);
    let (out, stats) = ctx
        .correct_ca(&small, 300, 200, &p, &CaOptions::default())
        .expect("runs");
    assert_eq!(out, small);
    assert!(!stats.corrected);
    assert!(
        ctx.correct_ca(&small, 300, 201, &p, &CaOptions::default())
            .is_err()
    );
}

/// Rings round the center, step edges 20 sites apart, mosaicked on
/// `pattern` with red magnified by `1 + red` and blue by `1 + blue`:
/// edges enough all round for the lens to be fitted to them.
fn rings(width: usize, height: usize, pattern: &CfaPattern, red: f64, blue: f64) -> Vec<f32> {
    let (cx, cy) = ((width - 1) as f64 / 2.0, (height - 1) as f64 / 2.0);
    (0..width * height)
        .map(|i| {
            let (x, y) = ((i % width) as f64, (i / width) as f64);
            let scale = match pattern.color_at(i / width, i % width) {
                CfaColor::Red => 1.0 + red,
                CfaColor::Blue => 1.0 + blue,
                _ => 1.0,
            };
            // The rings' center a fraction of a site off the frame's, so that
            // no two candidates of a cell mirror each other: their
            // strengths would tie, and each path's rounding pick either.
            let (ux, uy) = (cx + (x - cx) / scale, cy + (y - cy) / scale);
            let d = (ux - cx - 0.37).hypot(uy - cy + 0.21);
            (0.45 + 0.3 * (6.0 * (d * std::f64::consts::TAU / 40.0).sin()).tanh()) as f32
        })
        .collect()
}

/// The share of cells whose edges may differ between the paths. The
/// GPU sums each candidate's tensor in single precision and the
/// reference keeps running sums in double, so their normals part by a
/// rounding: a cell's two strongest candidates that close pick either,
/// and a site that close to a bin's boundary falls in either bin,
/// which moves that color's position by a few hundredths. Measured
/// 1 of the 816 cells on an RX 9070 XT, the positions read alike
/// within 2e-5 on the rings and 7e-4 on the softer texture.
const EDGE_SHARE: f64 = 0.015;
/// The positions read where both paths read an edge alike, in sites.
const POSITION_TOLERANCE: f32 = 1e-3;
/// The lens fitted to each path's edges, its largest shift, in pixels:
/// an edge in or out moves the robust fit (its misses' median scale
/// and the weights it sets), by 1.5e-3 px measured for one edge of
/// 636.
const LENS_TOLERANCE: f32 = 5e-3;

/// Each cell's edge, the reference's and the GPU's: the same site and
/// normal, and each color's position within [`POSITION_TOLERANCE`],
/// but for [`EDGE_SHARE`] of the cells; the edges that read cleanly as
/// many within that share; and the lens fitted to each path's within
/// [`LENS_TOLERANCE`].
fn check_edges(ctx: &Context, what: &str, mosaic: &[f32], (w, h): (usize, usize), p: &CfaPattern) {
    let cpu = edges::measure(mosaic, w, h, p);
    let gpu = ctx.ca_edges(mosaic, w, h, p).expect("the GPU measures");
    assert_eq!(cpu.len(), gpu.len(), "{what}: the cells");
    let (mut differ, mut position, mut worst, mut found) = (0usize, 0f32, 0f32, 0usize);
    for (a, b) in cpu.iter().zip(&gpu) {
        let (Some(a), Some(b)) = (a, b) else {
            differ += usize::from(a.is_some() != b.is_some());
            continue;
        };
        found += 1;
        let same_normal = (0..2).all(|k| (a.at.normal[k] - b.at.normal[k]).abs() < 1e-4);
        if (a.at.y, a.at.x, a.at.out) != (b.at.y, b.at.x, b.at.out) || !same_normal {
            differ += 1;
            continue;
        }
        let mut alike = true;
        for (pa, pb) in a.profiles.iter().zip(&b.profiles) {
            match (pa, pb) {
                (Some(pa), Some(pb)) => {
                    let d = (pa.position - pb.position).abs();
                    worst = worst.max(d);
                    if d > POSITION_TOLERANCE {
                        alike = false;
                    } else {
                        position = position.max(d);
                    }
                }
                (None, None) => {}
                _ => alike = false,
            }
        }
        differ += usize::from(!alike);
    }
    let (ea, eb) = (edges::edges(&cpu), edges::edges(&gpu));
    println!(
        "{what} edges: {found} cells on both paths, {differ} differ (at worst {worst:.3e} px), \
         the rest within {position:.3e}; {} and {} read cleanly",
        ea.len(),
        eb.len()
    );
    assert!(found > 0, "{what}: no edges");
    let share = EDGE_SHARE * cpu.len() as f64;
    assert!(differ as f64 <= share, "{what}: {differ} cells differ");
    assert!(
        position <= POSITION_TOLERANCE,
        "{what}: positions {position:.3e} apart"
    );
    assert!(
        (ea.len() as f64 - eb.len() as f64).abs() <= share,
        "{what}: {} and {} edges",
        ea.len(),
        eb.len()
    );
    let votes = standin_votes(mosaic, w, h, p).expect("the reference measures");
    let (fa, fb) = (
        xtrans::fit_votes(&votes, &ea, w, h),
        xtrans::fit_votes(&votes, &eb, w, h),
    );
    if let (Ok(fa), Ok(fb)) = (fa, fb) {
        for c in 0..2 {
            assert!(
                (fa.max_shift[c] - fb.max_shift[c]).abs() <= LENS_TOLERANCE,
                "{what}: the lens {:?} {:?}",
                fa.max_shift,
                fb.max_shift
            );
        }
    }
}

/// The edges on rings, aberrated and not, and on the texture, at three
/// phases.
#[test]
fn the_edges_match_the_reference() {
    let Some(ctx) = context() else {
        return;
    };
    let (w, h) = (800, 560);
    for (dx, dy) in PHASES {
        let p = CfaPattern::xtrans().shifted(dx, dy);
        for (name, mosaic) in [
            ("rings", rings(w, h, &p, 0.004, -0.003)),
            ("unaberrated rings", rings(w, h, &p, 0.0, 0.0)),
            ("texture", aberrated(w, h, &p, 0.005, -0.004)),
        ] {
            let what = format!("{name} at ({dx}, {dy})");
            check_edges(&ctx, &what, &mosaic, (w, h), &p);
        }
    }
}

/// A correction fitted to the edges, at three phases: the rings give
/// edges enough, and the two paths' corrections agree as the votes'
/// do.
#[test]
fn a_correction_fitted_to_edges_matches_the_reference() {
    let Some(ctx) = context() else {
        return;
    };
    let (w, h) = (800, 560);
    for (dx, dy) in PHASES {
        let p = CfaPattern::xtrans().shifted(dx, dy);
        let mosaic = rings(w, h, &p, 0.004, -0.003);
        assert!(
            edges::edges(&edges::measure(&mosaic, w, h, &p)).len() >= edges::MIN_EDGES,
            "the rings give edges enough"
        );
        let what = format!("rings at ({dx}, {dy})");
        let stats = check(&ctx, &what, &mosaic, (w, h), &p, &CaOptions::default());
        assert!(stats.corrected, "{what}: {stats:?}");
    }
}

/// A frame with headroom: the fit made on the mosaic cut under its
/// brightest and applied to its own, against the reference's `fit_ca`
/// and `apply_ca`.
#[test]
fn a_correction_measured_on_another_mosaic_matches_the_reference() {
    let Some(ctx) = context() else {
        return;
    };
    let (w, h) = (672, 448);
    for (dx, dy) in PHASES {
        let p = CfaPattern::xtrans().shifted(dx, dy);
        let samples: Vec<f32> = aberrated(w, h, &p, 0.005, -0.004)
            .iter()
            .map(|v| v * 1.15)
            .collect();
        let measured: Vec<f32> = samples.iter().map(|v| v.min(0.9)).collect();
        let what = format!("measured at ({dx}, {dy})");
        let options = CaOptions::default();
        let (_, fit) = xtrans::fit_ca(&measured, w, h, &p, &options).unwrap();
        let cpu = xtrans::apply_ca(&samples, w, h, &p, &fit).unwrap();
        let (gpu, stats) = ctx
            .correct_ca_measured_on(&samples, &measured, w, h, &p, &options)
            .expect("the GPU correction runs");
        println!("{what}: stats cpu {:?} gpu {stats:?}", fit.stats);
        assert!(fit.stats.corrected, "{what}");
        check_stats(&what, &fit.stats, &stats, VOTES.shift);
        check_samples(&what, &cpu, &gpu, w, &p, &VOTES);
        // Not the samples' own correction: the fit is the other's.
        let (own, _) = xtrans::correct_ca(&samples, w, h, &p, &options).unwrap();
        assert_ne!(own, cpu, "{what}");
    }
}

/// A picture the device's textures cannot hold is refused before any
/// GPU work, as `Unsupported`, which the worker falls back from.
#[test]
fn a_picture_too_wide_for_the_device_is_refused() {
    let adapter = pollster::block_on(greycard_gpu::instance().request_adapter(
        &wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        },
    ));
    let Ok(adapter) = adapter else {
        require_gpu("the X-Trans CA limits test has no adapter");
        println!("SKIPPED: no adapter");
        return;
    };
    let Ok((device, queue)) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("ca x-trans test"),
        required_limits: wgpu::Limits {
            max_texture_dimension_2d: 512,
            ..wgpu::Limits::default()
        },
        ..Default::default()
    })) else {
        require_gpu("the X-Trans CA limits test got no device");
        return;
    };
    let ctx = Context::from_device(&device, &queue).expect("a context");
    let p = CfaPattern::xtrans();
    let mosaic = aberrated(500, 300, &p, 0.005, -0.004);
    let err = ctx
        .correct_ca(&mosaic, 500, 300, &p, &CaOptions::default())
        .expect_err("the padded green plane is wider than the device's textures");
    assert!(matches!(err, greycard_gpu::Error::Unsupported(_)), "{err}");
}

/// The pipelines are built on the first run that needs them, not with
/// the context: a context is made without them, a Bayer run and a
/// mosaic too small to correct build none, and the first X-Trans run
/// builds them.
#[test]
fn the_pipelines_are_built_on_first_use() {
    let Some(ctx) = context() else { return };
    assert!(!ctx.ca_xtrans_built(), "built with the context");
    let options = CaOptions::default();
    let bayer = CfaPattern::rggb();
    let mosaic = aberrated(400, 320, &bayer, 0.001, -0.001);
    ctx.correct_ca(&mosaic, 400, 320, &bayer, &options)
        .expect("a Bayer run");
    assert!(!ctx.ca_xtrans_built(), "built for a Bayer run");
    let p = CfaPattern::xtrans();
    let small = aberrated(100, 100, &p, 0.001, -0.001);
    ctx.correct_ca(&small, 100, 100, &p, &options)
        .expect("a mosaic too small");
    assert!(!ctx.ca_xtrans_built(), "built for a mosaic left alone");
    let mosaic = aberrated(400, 320, &p, 0.001, -0.001);
    ctx.correct_ca(&mosaic, 400, 320, &p, &options)
        .expect("the first run");
    assert!(ctx.ca_xtrans_built());
}
