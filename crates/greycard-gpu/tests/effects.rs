//! The GPU effects against their CPU reference, half by half. The
//! block sums are the reference's but where a device fuses a multiply
//! and an add in a pixel's source, so they are held to a few ulps of
//! the sum of their pixels' magnitudes; the blur between is the
//! reference's own code; the apply reads the same grids at the same
//! taps, so the picture is held to the reference's within a bound of a
//! few ulps of the largest value the pixel sums.
//!
//! Without a GPU adapter each test says so and returns; it does not
//! pass in silence. (`cargo test` shows the line with `--nocapture`.)

mod common;

use common::{Rng, Sweep};
use greycard_core::develop::effects::{
    self as reference, Bloom, Diffusion, EffectsOptions, Halation, Plan, effects, halation_tint,
};
use greycard_core::image::WorkingImage;
use greycard_gpu::{Context, wgpu};

fn context() -> Option<Context> {
    match Context::own() {
        Ok(c) => Some(c),
        Err(e) => {
            require_gpu(&format!("the GPU effects have nothing to run on ({e})"));
            eprintln!("SKIPPED: the GPU effects have nothing to run on ({e})");
            println!("SKIPPED: the GPU effects have nothing to run on ({e})");
            None
        }
    }
}

/// Under CI the skip is a failure: the runner installs a software
/// adapter so that these tests run, and a run that finds none has
/// lost it, not earned a pass.
fn require_gpu(why: &str) {
    assert!(
        std::env::var_os("GREYCARD_REQUIRE_GPU").is_none_or(|v| v.is_empty()),
        "{why} and GREYCARD_REQUIRE_GPU is set"
    );
}

/// A scene with lights: a textured ground from `rng`, a pale wall,
/// lamps past the clip, glints, and a negative channel or two, as a
/// wide-gamut color can leave.
fn scene(w: usize, h: usize, seed: u64) -> WorkingImage {
    let mut r = Rng::new(seed, 11);
    let mut image = WorkingImage::new(w, h);
    for px in image.data.as_chunks_mut::<3>().0 {
        let t = r.range(0.0, 0.3);
        *px = [t * r.range(0.8, 1.2), t, t * r.range(0.6, 1.1)];
        if r.chance(0.002) {
            px[2] = -0.01;
        }
    }
    let lights = 3 + r.below(5);
    for _ in 0..lights {
        let n = 1 + r.below((w.min(h) / 12).max(1));
        let (x0, y0) = (
            r.below(w.saturating_sub(n).max(1)),
            r.below(h.saturating_sub(n).max(1)),
        );
        let v = r.range(0.8, 30.0);
        let c = [
            v * r.range(0.7, 1.0),
            v * r.range(0.7, 1.0),
            v * r.range(0.5, 1.0),
        ];
        for y in y0..(y0 + n).min(h) {
            for x in x0..(x0 + n).min(w) {
                image.data[(y * w + x) * 3..][..3].copy_from_slice(&c);
            }
        }
    }
    image
}

fn all(gain: f32) -> EffectsOptions {
    EffectsOptions {
        bloom: Some(Bloom {
            amount: 0.7,
            radius: 0.004,
            threshold: 1.0,
        }),
        halation: Some(Halation {
            amount: 0.6,
            radius: 0.005,
            threshold: 0.7,
            tint: halation_tint(35.0),
        }),
        diffusion: Some(Diffusion {
            amount: 0.3,
            radius: 0.012,
        }),
        gain,
    }
}

/// Each part's block sums on the GPU against the reference's: within
/// what a fused multiply and add in each pixel's source, and the
/// order, could move them.
fn check_sums(ctx: &Context, what: &str, image: &WorkingImage, options: &EffectsOptions) {
    let (w, h) = (image.width, image.height);
    let plan = Plan::new(options, (w, h), w.max(h));
    let uploaded = ctx.upload(image).expect("uploads");
    let all = ctx.effects_sums(&uploaded, &plan).expect("sums");
    assert_eq!(all.len(), plan.parts.len());
    for (i, (part, gpu)) in plan.parts.iter().zip(all).enumerate() {
        let cpu = reference::block_sums(image, &plan, part);
        assert_eq!(gpu.len(), cpu.len(), "{what}: part {i}'s grid");
        let magnitude: f32 = image.data.iter().map(|v| v.abs()).fold(0.0, f32::max);
        let cell = (part.factor * part.factor) as f32;
        let reach = 8.0 * cell * f32::EPSILON * magnitude.max(1.0);
        for (k, (g, c)) in gpu.iter().zip(&cpu).enumerate() {
            assert!(
                (g - c).abs() <= reach,
                "{what}: part {i} ({:?}) sum {k} is {g:e} on the GPU, {c:e} on the CPU, past {reach:e}",
                part.kind
            );
        }
    }
}

/// The whole op on the GPU against the reference's, and how much the
/// op moved the picture, so a test can tell it did something.
fn compare(ctx: &Context, what: &str, image: &WorkingImage, options: &EffectsOptions) -> f32 {
    check_sums(ctx, what, image, options);
    let mut cpu = image.clone();
    effects(&mut cpu, options);
    let mut gpu = image.clone();
    ctx.effects_image(&mut gpu, options)
        .expect("the GPU effects run");
    let magnitude: f32 = image.data.iter().map(|v| v.abs()).fold(0.0, f32::max);
    let bound = 64.0 * f32::EPSILON * magnitude.max(1.0);
    let mut moved = 0f32;
    for (i, ((g, c), o)) in gpu.data.iter().zip(&cpu.data).zip(&image.data).enumerate() {
        assert!(
            (g - c).abs() <= bound,
            "{what}: sample {i} is {g} on the GPU, {c} on the CPU, past {bound:e}"
        );
        moved = moved.max((c - o).abs());
    }
    moved
}

#[test]
fn a_scene_with_lights_matches_the_reference() {
    let Some(ctx) = context() else {
        return;
    };
    // Factor one on the small picture's narrow radii, several on the
    // larger, neither side a multiple of any.
    for (w, h) in [(160, 120), (1201, 803)] {
        let image = scene(w, h, 1);
        for gain in [1.0, 0.5, 2.5] {
            let what = format!("{w}x{h} at a gain of {gain}");
            let moved = compare(&ctx, &what, &image, &all(gain));
            assert!(moved > 1e-2, "{what}: the op did nothing worth checking");
        }
    }
}

/// Each effect alone, so a part's offsets into the grids and the taps
/// are checked at the first place as well as after the others.
#[test]
fn each_effect_alone_matches_the_reference() {
    let Some(ctx) = context() else {
        return;
    };
    let image = scene(500, 333, 2);
    let a = all(1.0);
    for (name, options) in [
        (
            "bloom",
            EffectsOptions {
                halation: None,
                diffusion: None,
                ..a
            },
        ),
        (
            "halation",
            EffectsOptions {
                bloom: None,
                diffusion: None,
                ..a
            },
        ),
        (
            "diffusion",
            EffectsOptions {
                bloom: None,
                halation: None,
                ..a
            },
        ),
    ] {
        let moved = compare(&ctx, name, &image, &options);
        assert!(moved > 1e-3, "{name}: the op did nothing worth checking");
    }
}

/// NaN, infinite, and negative samples, against the reference: WGSL
/// leaves min and max with a NaN to the implementation, so the shader
/// holds a sample on its bits as the reference does. A sample the
/// reference leaves NaN or infinite is so on the GPU; every other is
/// held as [`compare`] holds them, against the largest held value.
#[test]
fn nan_infinite_and_negative_samples_match_the_reference() {
    let Some(ctx) = context() else {
        return;
    };
    let (w, h) = (301, 203);
    let mut image = scene(w, h, 4);
    let bad = [
        (40, 30, [f32::NAN, 0.5, 0.5]),
        (41, 30, [f32::NAN; 3]),
        (150, 100, [f32::INFINITY; 3]),
        (151, 100, [f32::INFINITY, f32::NAN, 2.0]),
        (220, 150, [-0.5, -3.0, -0.01]),
        (221, 150, [f32::NEG_INFINITY, 1.0, 1.0]),
        (10, 190, [3.0e38, f32::MAX, 1.0e30]),
    ];
    for &(x, y, px) in &bad {
        image.data[(y * w + x) * 3..][..3].copy_from_slice(&px);
    }
    let magnitude = image
        .data
        .iter()
        .map(|&v| reference::held(v))
        .fold(0f32, f32::max);
    for gain in [1.0, 16.0] {
        let options = all(gain);
        let plan = Plan::new(&options, (w, h), w);
        let uploaded = ctx.upload(&image).expect("uploads");
        let sums = ctx.effects_sums(&uploaded, &plan).expect("sums");
        for (i, (part, gpu)) in plan.parts.iter().zip(sums).enumerate() {
            let cpu = reference::block_sums(&image, &plan, part);
            let cell = (part.factor * part.factor) as f32;
            let reach = 8.0 * cell * f32::EPSILON * magnitude;
            for (k, (g, c)) in gpu.iter().zip(&cpu).enumerate() {
                assert!(
                    c.is_finite() && (g - c).abs() <= reach,
                    "gain {gain}: part {i} sum {k} is {g:e} on the GPU, {c:e} on the CPU"
                );
            }
        }
        let mut cpu = image.clone();
        effects(&mut cpu, &options);
        let mut gpu = image.clone();
        ctx.effects_image(&mut gpu, &options)
            .expect("the GPU effects run");
        let bound = 64.0 * f32::EPSILON * magnitude;
        for (i, (g, c)) in gpu.data.iter().zip(&cpu.data).enumerate() {
            let same = if c.is_nan() {
                g.is_nan()
            } else if c.is_infinite() {
                g == c
            } else {
                (g - c).abs() <= bound
            };
            assert!(
                same,
                "gain {gain}: sample {i} is {g} on the GPU, {c} on the CPU, past {bound:e}"
            );
        }
    }
}

#[test]
fn no_amount_is_the_identity() {
    let Some(ctx) = context() else {
        return;
    };
    let image = scene(96, 64, 3);
    let mut gpu = image.clone();
    let mut off = all(1.0);
    off.bloom.as_mut().unwrap().amount = 0.0;
    off.halation.as_mut().unwrap().amount = 0.0;
    off.diffusion.as_mut().unwrap().amount = 0.0;
    ctx.effects_image(&mut gpu, &off).expect("runs");
    assert_eq!(gpu.data, image.data);
}

/// A texture's texels, rows packed, `bytes` a texel.
fn read_texture(ctx: &Context, texture: &wgpu::Texture, bytes: u32) -> Vec<u8> {
    let (w, h) = (texture.width(), texture.height());
    let row = (w * bytes).div_ceil(256) * 256;
    let staging = ctx.device().create_buffer(&wgpu::BufferDescriptor {
        label: Some("read back"),
        size: u64::from(row * h),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = ctx.device().create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &staging,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(h),
            },
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
    ctx.queue().submit(Some(encoder.finish()));
    let slice = staging.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    ctx.device()
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("the device polls");
    rx.recv().expect("the map callback comes").expect("maps");
    let data = slice.get_mapped_range().expect("the mapped range");
    let mut out = Vec::with_capacity((w * h * bytes) as usize);
    for y in 0..h as usize {
        out.extend_from_slice(&data[y * row as usize..][..(w * bytes) as usize]);
    }
    out
}

/// The viewport's texture holds the full-float result rounded to the
/// nearest half float, its alpha zero.
#[test]
fn the_viewport_texture_holds_the_picture_with_alpha_zero() {
    let Some(ctx) = context() else {
        return;
    };
    let image = scene(300, 200, 4);
    let options = all(1.0);
    let uploaded = ctx.upload(&image).expect("uploads");
    let full = ctx.effects(&uploaded, &options).expect("runs");
    let full = ctx.download(&full).expect("reads back");
    let out = ctx.viewport_texture(300, 200).expect("a viewport texture");
    ctx.effects_to_viewport(&uploaded, &options, &out)
        .expect("runs");
    let halves = read_texture(&ctx, &out, 8);
    for (i, px) in halves.as_chunks::<8>().0.iter().enumerate() {
        let h: [f32; 4] = std::array::from_fn(|c| {
            half::f16::from_bits(u16::from_le_bytes([px[c * 2], px[c * 2 + 1]])).to_f32()
        });
        for (&half, &f) in h.iter().zip(&full.data[i * 3..][..3]) {
            assert_eq!(
                half.to_bits(),
                half::f16::from_f32(f).to_f32().to_bits(),
                "pixel {i}: {half} against {f}"
            );
        }
        assert_eq!(h[3], 0.0, "pixel {i}'s alpha");
    }
    // A texture of another size is declined before anything runs.
    let small = ctx.viewport_texture(10, 10).expect("a viewport texture");
    assert!(
        ctx.effects_to_viewport(&uploaded, &options, &small)
            .is_err()
    );
}

/// The effects' dispatches cut into bands of one row of workgroups,
/// each its own submission, give the sums and the picture of the
/// dispatches left whole to the bit.
#[test]
fn banded_dispatches_are_the_whole_to_the_bit() {
    let Some(ctx) = context() else {
        return;
    };
    // Tall enough that every part's grid has more than one row of
    // workgroups.
    let (w, h) = (900, 1400);
    let image = scene(w, h, 12);
    let options = all(1.0);
    let plan = Plan::new(&options, (w, h), w.max(h));
    assert!(
        plan.parts.iter().all(|p| p.grid.1 > 16),
        "{:?}",
        plan.parts.iter().map(|p| p.grid).collect::<Vec<_>>()
    );
    let uploaded = ctx.upload(&image).expect("uploads");
    let run = |rows: u32| {
        ctx.effects_rows_a_submission(Some(rows));
        let _ = ctx.take_effects_run();
        let sums = ctx.effects_sums(&uploaded, &plan).expect("sums");
        let out = ctx.effects(&uploaded, &options).expect("runs");
        let out = ctx.download(&out).expect("reads back");
        ctx.effects_rows_a_submission(None);
        (sums, out, ctx.take_effects_run().submits)
    };
    let (whole_sums, whole, whole_submits) = run(u32::MAX);
    let (sums, banded, submits) = run(1);
    assert!(submits > whole_submits, "{submits} against {whole_submits}");
    for (i, (a, b)) in sums.iter().zip(&whole_sums).enumerate() {
        let bits = |v: &[f32]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
        assert_eq!(bits(a), bits(b), "part {i}'s sums");
    }
    assert!(
        banded
            .data
            .iter()
            .zip(&whole.data)
            .all(|(a, b)| a.to_bits() == b.to_bits()),
        "the picture"
    );
}

/// A large frame (8000 by 6000): the paced submissions, none waited
/// for longer than [`PACED_LONGEST`]. Slow on lavapipe: `cargo test -p
/// greycard-gpu --test effects a_large_frame -- --ignored --nocapture`.
#[test]
#[ignore]
fn a_large_frame_is_paced() {
    let Some(ctx) = context() else {
        return;
    };
    let image = scene(8000, 6000, 9);
    let uploaded = ctx.upload(&image).expect("uploads");
    let options = all(1.0);
    for round in 0..2 {
        let t = std::time::Instant::now();
        let out = ctx.effects(&uploaded, &options).expect("runs");
        let _ = ctx.download(&out).expect("reads back");
        let run = ctx.take_effects_run();
        println!(
            "8000x6000 on {}: round {round} in {:.1} s, {} submissions, the longest {:.0} ms",
            ctx.name(),
            t.elapsed().as_secs_f64(),
            run.submits,
            run.longest.as_secs_f64() * 1e3
        );
        assert!(run.submits > 1, "{run:?}");
        assert!(run.longest <= PACED_LONGEST, "{run:?}");
    }
    // For the record, each dispatch whole, alone in its submission.
    ctx.effects_rows_a_submission(Some(u32::MAX));
    let out = ctx.effects(&uploaded, &options).expect("runs");
    let _ = ctx.download(&out).expect("reads back");
    ctx.effects_rows_a_submission(None);
    println!(
        "each dispatch whole: the longest {:.0} ms",
        ctx.take_effects_run().longest.as_secs_f64() * 1e3
    );
}

/// What pacing costs a fast card: a 6000 by 4000 frame, four times in
/// one context with pacing as shipped (its rates start cold) and four
/// in a fresh one with every dispatch whole, each run's wall time (with
/// the read back), submissions, and waits printed. Run on the card:
/// `cargo test --release -p greycard-gpu --test effects pacing_cost --
/// --ignored --nocapture`.
#[test]
#[ignore]
fn pacing_cost() {
    let image = scene(6000, 4000, 9);
    let options = all(1.0);
    for (mode, forced) in [("paced", None), ("whole", Some(u32::MAX))] {
        let Some(ctx) = context() else {
            return;
        };
        ctx.effects_rows_a_submission(forced);
        let uploaded = ctx.upload(&image).expect("uploads");
        ctx.device()
            .poll(greycard_gpu::wgpu::PollType::wait_indefinitely())
            .expect("the upload lands");
        let _ = ctx.take_effects_run();
        for round in 0..4 {
            let t = std::time::Instant::now();
            let out = ctx.effects(&uploaded, &options).expect("runs");
            let _ = ctx.download(&out).expect("reads back");
            let run = ctx.take_effects_run();
            println!(
                "{} {mode} run {round}: {:.0} ms, {} submissions, {} waits, the longest {:.0} ms",
                ctx.name(),
                t.elapsed().as_secs_f64() * 1e3,
                run.submits,
                run.waits,
                run.longest.as_secs_f64() * 1e3
            );
        }
    }
}

/// The longest a paced submission may be waited for in the large
/// frame's test: eight times [`greycard_gpu::SUBMIT_BUDGET`], room for
/// a machine whose load changes between a submission measured and the
/// next.
const PACED_LONGEST: std::time::Duration = std::time::Duration::from_secs(2);

#[derive(Debug)]
struct Drawn {
    width: usize,
    height: usize,
    seed: u64,
    options: EffectsOptions,
}

fn draw(r: &mut Rng) -> Drawn {
    let pick = |r: &mut Rng| r.chance(0.7);
    let mut options = EffectsOptions {
        bloom: pick(r).then(|| Bloom {
            amount: r.range(0.05, 1.0),
            radius: r.range(0.001, 0.02),
            threshold: r.range(0.0625, 4.0),
        }),
        halation: pick(r).then(|| Halation {
            amount: r.range(0.05, 1.0),
            radius: r.range(0.001, 0.02),
            threshold: r.range(0.0625, 4.0),
            tint: halation_tint(r.range(0.0, 360.0)),
        }),
        diffusion: pick(r).then(|| Diffusion {
            amount: r.range(0.02, 0.6),
            radius: r.range(0.005, 0.08),
        }),
        gain: 2f32.powf(r.range(-2.0, 3.0)),
    };
    if options.is_identity() {
        options.diffusion = Some(Diffusion {
            amount: 0.2,
            radius: 0.01,
        });
    }
    Drawn {
        width: r.between(1, 900),
        height: r.between(1, 700),
        seed: r.next(),
        options,
    }
}

/// Random sizes (a pixel, thin strips, sides off every multiple),
/// scenes, and settings, held to [`compare`].
#[test]
fn the_gpu_effects_are_the_reference_over_random_settings() {
    let Some(ctx) = context() else {
        return;
    };
    let device = ctx.device().adapter_info().name;
    Sweep::from_env(30).run("effects", &device, draw, |what, d| {
        let image = scene(d.width, d.height, d.seed);
        compare(&ctx, what, &image, &d.options);
    });
}

/// A slider's move on a 45 MP frame already on the device: the effects
/// run again from the upload, each stage timed. Run by hand, in
/// release: `cargo test --release -p greycard-gpu --test effects
/// timing -- --ignored --nocapture`. On lavapipe a functional check, not
/// a measure of a card.
#[test]
#[ignore]
fn timing() {
    let Some(ctx) = context() else {
        return;
    };
    let image = scene(8192, 5464, 9);
    let uploaded = ctx.upload(&image).expect("uploads");
    let options = all(1.0);
    for run in 0..3 {
        let t = std::time::Instant::now();
        let out = ctx.effects(&uploaded, &options).expect("runs");
        // The read back of one row waits for the apply.
        let _ = ctx.download(&out).expect("reads back");
        println!(
            "run {run}: {:.0} ms with a read back of the whole picture",
            t.elapsed().as_secs_f64() * 1e3
        );
    }
}
