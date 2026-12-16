//! The GPU's X-Trans chromatic aberration correction against its CPU
//! reference, `greycard_core::develop::ca_xtrans`, on the same mosaics.
//!
//! Without a GPU adapter each test says so and returns; under CI with
//! `GREYCARD_REQUIRE_GPU` set that is a failure.

use greycard_core::develop::ca::{self as reference, CaOptions, CaStats, fit_votes, origins};
use greycard_core::develop::ca_xtrans::{self as xtrans, standin_votes};
use greycard_core::develop::noise::NoiseModel;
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

/// The stats' decisions equal, the largest shifts within 1e-4 px.
fn check_stats(what: &str, cpu: &CaStats, gpu: &CaStats) {
    assert_eq!(
        (cpu.corrected, cpu.blocks, cpu.order),
        (gpu.corrected, gpu.blocks, gpu.order),
        "{what}: the decisions"
    );
    for c in 0..2 {
        assert!(
            (cpu.max_shift[c] - gpu.max_shift[c]).abs() <= 1e-4,
            "{what}: max shift {cpu:?} {gpu:?}"
        );
    }
}

/// The mosaics within [`TOLERANCE`] but for [`STEP_SHARE`] of the
/// samples, the mean under [`MEAN_TOLERANCE`], and green untouched.
fn check_samples(what: &str, cpu: &[f32], gpu: &[f32], w: usize, p: &CfaPattern) {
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
        a.steps as f64 <= STEP_SHARE * cpu.len() as f64,
        "{what}: {} samples step",
        a.steps
    );
    assert!(a.mean <= MEAN_TOLERANCE, "{what}: mean {:.3e}", a.mean);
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
    check_stats(what, &cpu_stats, &gpu_stats);
    check_samples(what, &cpu, &gpu, w, p);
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
        check_stats(&what, &fit.stats, &stats);
        check_samples(&what, &cpu, &gpu, w, &p);
        // Not the samples' own correction: the fit is the other's.
        let (own, _) = xtrans::correct_ca(&samples, w, h, &p, &options).unwrap();
        assert_ne!(own, cpu, "{what}");
    }
}

/// `mosaic` with seeded Gaussian noise of `model`'s at each site's
/// color and level, kept at or above zero, as a raw's is.
fn noisy(mosaic: &[f32], w: usize, p: &CfaPattern, model: &NoiseModel, seed: u64) -> Vec<f32> {
    let mut state = seed;
    let mut uniform = move || {
        // SplitMix64, to (0, 1].
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^= z >> 31;
        ((z >> 11) as f64 + 1.0) / (1u64 << 53) as f64
    };
    mosaic
        .iter()
        .enumerate()
        .map(|(i, &v)| {
            let c = match p.color_at(i / w, i % w) {
                CfaColor::Red => 0,
                CfaColor::Blue => 2,
                _ => 1,
            };
            let gauss = (-2.0 * uniform().ln()).sqrt() * (std::f64::consts::TAU * uniform()).cos();
            (v + model.sigma(c, v) * gauss as f32).max(0.0)
        })
        .collect()
}

/// A noisy aberrated mosaic whose noise is known, the floor under the
/// guards taken from it on both paths (`fit_ca_knowing` and
/// `correct_ca_knowing`), as a develop hands it the prepare's. The
/// floor moves the reference's correction well past what the paths
/// may differ by, so a GPU that read no floor would fail here. The
/// tests above take the floor each path measures on a noiseless
/// mosaic; this one the known noise's, on noise.
#[test]
fn a_noisy_mosaic_with_its_floor_matches_the_reference() {
    let Some(ctx) = context() else {
        return;
    };
    // Green's sigma near 0.012 at mid grey, red's and blue's a little
    // more, as at a middling ISO.
    let model = NoiseModel {
        a: [3.0e-4, 2.5e-4, 3.5e-4],
        b: [4.0e-6, 3.0e-6, 5.0e-6],
    };
    let none = NoiseModel {
        a: [0.0; 3],
        b: [0.0; 3],
    };
    assert!(xtrans::Floor::of_noise(&model).a > 0.0);
    let (w, h) = (672, 448);
    let options = CaOptions::default();
    for (seed, (dx, dy)) in PHASES.into_iter().enumerate() {
        let p = CfaPattern::xtrans().shifted(dx, dy);
        let clean = aberrated(w, h, &p, 0.005, -0.004);
        let mosaic = noisy(&clean, w, &p, &model, 0x5eed + seed as u64);
        let what = format!("noisy at ({dx}, {dy})");
        let (cpu, fit) =
            xtrans::fit_ca_knowing(&mosaic, w, h, &p, &options, Some(&model)).expect("reference");
        let (gpu, stats) = ctx
            .correct_ca_knowing(&mosaic, None, w, h, &p, &options, Some(&model))
            .expect("the GPU correction runs");
        println!("{what}: stats cpu {:?} gpu {stats:?}", fit.stats);
        assert!(fit.stats.corrected, "{what}: {:?}", fit.stats);
        check_votes(&ctx, &what, &mosaic, (w, h), &p);
        check_stats(&what, &fit.stats, &stats);
        check_samples(&what, &cpu, &gpu, w, &p);

        // The floor matters here: the reference with none departs from
        // the reference with it by far more than the two paths may.
        let (bare, _) =
            xtrans::fit_ca_knowing(&mosaic, w, h, &p, &options, Some(&none)).expect("reference");
        let a = apart(&cpu, &bare);
        println!(
            "{what}: the floor moves {} of {} samples, mean {:.3e}",
            a.steps,
            cpu.len(),
            a.mean
        );
        assert!(
            a.steps as f64 > 20.0 * STEP_SHARE * cpu.len() as f64,
            "{what}: the floor moves only {} samples",
            a.steps
        );
        assert!(
            a.mean > 10.0 * MEAN_TOLERANCE,
            "{what}: mean {:.3e}",
            a.mean
        );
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
