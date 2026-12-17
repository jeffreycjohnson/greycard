//! The GPU Markesteijn against its CPU reference, on the same mosaics:
//! the same to the bit.
//!
//! Without a GPU adapter each test says so and returns; it does not
//! pass in silence. (`cargo test` shows the line with `--nocapture`.)

use greycard_core::develop::xtrans::{Passes, demosaic_markesteijn};
use greycard_core::raw::CfaPattern;
use greycard_gpu::Context;

fn context() -> Option<Context> {
    match Context::own() {
        Ok(c) => Some(c),
        Err(e) => {
            assert!(
                std::env::var_os("GREYCARD_REQUIRE_GPU").is_none_or(|v| v.is_empty()),
                "the GPU Markesteijn has nothing to run on ({e}) and GREYCARD_REQUIRE_GPU is set"
            );
            eprintln!("SKIPPED: the GPU Markesteijn has nothing to run on ({e})");
            println!("SKIPPED: the GPU Markesteijn has nothing to run on ({e})");
            None
        }
    }
}

const BOTH: [Passes; 2] = [Passes::One, Passes::Three];

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }
}

/// A scene sampled through the pattern: `rgb(x, y)` in linear light,
/// green-normalized as the demosaic takes it.
fn mosaic(
    w: usize,
    h: usize,
    pattern: &CfaPattern,
    rgb: impl Fn(f32, f32) -> [f32; 3],
) -> Vec<f32> {
    (0..w * h)
        .map(|i| {
            let (y, x) = (i / w, i % w);
            rgb(x as f32, y as f32)[pattern.color_at(y, x).rgb_index().unwrap()]
        })
        .collect()
}

/// The scenes, by name: a smooth gradient, edges at every angle, a
/// noisy field, a zone plate (fine lines at every angle and
/// frequency), and a busy mosaic with a patch past 1.0, a chroma
/// checker and a few samples below zero.
fn scenes(w: usize, h: usize, pattern: &CfaPattern) -> Vec<(&'static str, Vec<f32>)> {
    let (wf, hf) = (w as f32, h as f32);
    let gradient = mosaic(w, h, pattern, |x, y| {
        [
            0.05 + 0.9 * x / wf,
            0.1 + 0.5 * y / hf,
            0.8 - 0.6 * (x + y) / (wf + hf),
        ]
    });
    let edges = mosaic(w, h, pattern, |x, y| {
        let a = (y - hf / 2.0).atan2(x - wf / 2.0);
        let k = ((a / std::f32::consts::PI * 8.0).floor() as i32).rem_euclid(2);
        if k == 0 {
            [0.8, 0.6, 0.3]
        } else {
            [0.1, 0.2, 0.35]
        }
    });
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    let noise: Vec<f32> = (0..w * h).map(|_| 0.05 + 0.9 * rng.next()).collect();
    let zone = mosaic(w, h, pattern, |x, y| {
        let (dx, dy) = (x - wf / 2.0, y - hf / 2.0);
        let r2 = dx * dx + dy * dy;
        let k = std::f32::consts::PI / wf.max(hf);
        let v = 0.5 + 0.4 * (k * r2).cos();
        [v * 0.9, v, v * 0.7]
    });
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let busy: Vec<f32> = (0..w * h)
        .map(|i| {
            let noise = rng.next();
            let (y, x) = (i / w, i % w);
            let c = pattern.color_at(y, x).rgb_index().unwrap() as f32;
            let fine = if (x + y) % 2 == 0 { 0.15 } else { -0.15 };
            let v = 0.35 + 0.2 * (x as f32 / 9.0).sin() + 0.05 * c + 0.1 * noise;
            let v = if x < w / 3 && y < h / 3 { v + fine } else { v };
            if (w / 2..w / 2 + 40).contains(&x) && (h / 2..h / 2 + 30).contains(&y) {
                1.3
            } else if noise < 0.01 {
                -0.02
            } else {
                v
            }
        })
        .collect();
    vec![
        ("gradient", gradient),
        ("edges", edges),
        ("noise", noise),
        ("zone plate", zone),
        ("busy", busy),
    ]
}

/// How two results differ, bit for bit (a zero of the other sign is
/// apart): the samples apart, the most, and where.
fn compare(cpu: &[f32], gpu: &[f32], w: usize) -> Option<String> {
    assert_eq!(cpu.len(), gpu.len());
    let apart: Vec<usize> = (0..cpu.len())
        .filter(|&i| cpu[i].to_bits() != gpu[i].to_bits())
        .collect();
    let &first = apart.first()?;
    let worst = apart
        .iter()
        .copied()
        .max_by(|&a, &b| (cpu[a] - gpu[a]).abs().total_cmp(&(cpu[b] - gpu[b]).abs()))
        .unwrap();
    let at = |i: usize| format!("({}, {}) channel {}", (i / 3) % w, (i / 3) / w, i % 3);
    Some(format!(
        "{} of {} samples apart, first at {} ({} against {}), most at {} ({} against {})",
        apart.len(),
        cpu.len(),
        at(first),
        gpu[first],
        cpu[first],
        at(worst),
        gpu[worst],
        cpu[worst]
    ))
}

#[test]
fn synthetic_mosaics_match_the_reference_to_the_bit() {
    let Some(ctx) = context() else {
        return;
    };
    // Sizes that cut the last row and column of tiles short, one tile's
    // worth, the smallest the tiles take, and one too small for them.
    let mut failures = Vec::new();
    for (w, h) in [
        (300usize, 270usize),
        (420, 333),
        (114, 117),
        (32, 32),
        (40, 33),
        (31, 40),
    ] {
        for (dx, dy) in [(0, 0), (2, 5), (4, 1), (5, 3)] {
            let pattern = CfaPattern::xtrans().shifted(dx, dy);
            for (scene, samples) in scenes(w, h, &pattern) {
                for passes in BOTH {
                    let cpu = demosaic_markesteijn(&samples, w, h, &pattern, passes).unwrap();
                    let gpu = ctx
                        .demosaic_markesteijn(&samples, w, h, &pattern, passes)
                        .unwrap();
                    if let Some(why) = compare(&cpu, &gpu, w) {
                        failures.push(format!("{w}x{h} at {dx},{dy} {scene} {passes:?}: {why}"));
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Every one of the 36 phases, on a frame of four tiles.
#[test]
fn every_phase_matches_the_reference_to_the_bit() {
    let Some(ctx) = context() else {
        return;
    };
    let (w, h) = (190, 170);
    let mut failures = Vec::new();
    for dy in 0..6 {
        for dx in 0..6 {
            let pattern = CfaPattern::xtrans().shifted(dx, dy);
            let (_, samples) = scenes(w, h, &pattern).swap_remove(4);
            for passes in BOTH {
                let cpu = demosaic_markesteijn(&samples, w, h, &pattern, passes).unwrap();
                let gpu = ctx
                    .demosaic_markesteijn(&samples, w, h, &pattern, passes)
                    .unwrap();
                if let Some(why) = compare(&cpu, &gpu, w) {
                    failures.push(format!("{dx},{dy} {passes:?}: {why}"));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A row of tiles split across batches meets without a seam, the last
/// batch holding fewer tiles than the buffers are made for.
#[test]
fn the_batches_meet_without_a_seam() {
    let Some(ctx) = context() else {
        return;
    };
    let (w, h) = (420, 240);
    let pattern = CfaPattern::xtrans().shifted(1, 4);
    for (scene, samples) in scenes(w, h, &pattern) {
        for passes in BOTH {
            let whole = ctx
                .demosaic_markesteijn(&samples, w, h, &pattern, passes)
                .unwrap();
            for tiles in [1, 3] {
                let batched = ctx
                    .demosaic_markesteijn_in_batches(&samples, w, h, &pattern, passes, Some(tiles))
                    .unwrap();
                assert!(
                    compare(&whole, &batched, w).is_none(),
                    "{scene} {passes:?}: batches of {tiles} tiles: {}",
                    compare(&whole, &batched, w).unwrap()
                );
            }
        }
    }
}

/// A frame the size of a camera's comes out the same on every run. The
/// mosaic goes up a strip at a time between the tiles that read it, and
/// on an Apple GPU a strip ending partway through a block of the texture
/// left garbage in it on about one run in six. The runs are held to the
/// first, not to the reference, which is slow at this size in a debug
/// build; the small frames above are held to that.
#[test]
#[cfg_attr(
    not(target_os = "macos"),
    ignore = "twenty 40 MP frames, slow on a software GPU, for what only Apple's has shown"
)]
fn a_cameras_frame_is_the_same_on_every_run() {
    let Some(ctx) = context() else {
        return;
    };
    let (w, h) = (7728, 5152);
    let pattern = CfaPattern::xtrans();
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    let noise: Vec<f32> = (0..w * h).map(|_| 0.05 + 0.9 * rng.next()).collect();
    let run = || {
        ctx.demosaic_markesteijn(&noise, w, h, &pattern, Passes::One)
            .unwrap()
    };
    let first = run();
    for k in 1..20 {
        let again = run();
        // The bytes first: `compare` takes a second a frame in a debug
        // build.
        if bytemuck::cast_slice::<f32, u8>(&first) != bytemuck::cast_slice::<f32, u8>(&again) {
            let why = compare(&first, &again, w).unwrap();
            panic!("run {k} against the first: {why}");
        }
    }
}

#[test]
fn a_pattern_that_is_not_x_trans_is_declined() {
    let Some(ctx) = context() else {
        return;
    };
    let err = ctx
        .demosaic_markesteijn(&[0.5; 64 * 64], 64, 64, &CfaPattern::rggb(), Passes::Three)
        .unwrap_err();
    assert!(matches!(err, greycard_gpu::Error::Unsupported(_)), "{err}");
}

/// The two on a frame the size of a 26 MP X-Trans sensor's, timed:
/// `cargo test --release -p greycard-gpu --test xtrans -- --ignored
/// --nocapture`.
#[test]
#[ignore]
fn a_full_frame_matches_and_is_timed() {
    let Some(ctx) = context() else {
        return;
    };
    let (w, h) = (6240, 4160);
    let pattern = CfaPattern::xtrans();
    let (_, samples) = scenes(w, h, &pattern).swap_remove(4);
    for passes in BOTH {
        // Once to build the pipelines.
        ctx.demosaic_markesteijn(&samples, w, h, &pattern, passes)
            .unwrap();
        let started = std::time::Instant::now();
        let gpu = ctx
            .demosaic_markesteijn(&samples, w, h, &pattern, passes)
            .unwrap();
        let on_gpu = started.elapsed();
        let started = std::time::Instant::now();
        let cpu = demosaic_markesteijn(&samples, w, h, &pattern, passes).unwrap();
        let on_cpu = started.elapsed();
        println!(
            "{w}x{h} {passes:?} on {}: GPU {:.0} ms, CPU {:.0} ms",
            ctx.name(),
            on_gpu.as_secs_f64() * 1e3,
            on_cpu.as_secs_f64() * 1e3
        );
        if let Some(why) = compare(&cpu, &gpu, w) {
            panic!("{passes:?}: {why}");
        }
    }
}
