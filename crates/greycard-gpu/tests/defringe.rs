//! The GPU defringe against its CPU reference, on the same pictures.
//!
//! Without a GPU adapter each test says so and returns; it does not
//! pass in silence. (`cargo test` shows the line with `--nocapture`.)

use greycard_core::develop::defringe::{DefringeOptions, HueWindow, defringe, unmoved};
use greycard_core::image::WorkingImage;
use greycard_gpu::{Context, SUBMIT_BUDGET};

fn context() -> Option<Context> {
    match Context::own() {
        Ok(c) => Some(c),
        Err(e) => {
            assert!(
                std::env::var_os("GREYCARD_REQUIRE_GPU").is_none_or(|v| v.is_empty()),
                "the GPU defringe has nothing to run on ({e}) and GREYCARD_REQUIRE_GPU is set"
            );
            eprintln!("SKIPPED: the GPU defringe has nothing to run on ({e})");
            println!("SKIPPED: the GPU defringe has nothing to run on ({e})");
            None
        }
    }
}

/// A grey gradient with dark bars on it, each edge fringed: purple on
/// the left of a bar, green on its right, as an axial aberration puts
/// them; a red patch that is color and not a fringe; and a little
/// noise, so the frame's mean deviation is not a few edges alone.
fn scene(w: usize, h: usize) -> WorkingImage {
    let mut image = WorkingImage::new(w, h);
    let mut state = 0x6772_6579u64;
    let mut noise = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        ((state >> 40) as f32 / (1u64 << 24) as f32 - 0.5) * 0.01
    };
    for y in 0..h {
        for x in 0..w {
            let u = x as f32 / w as f32;
            let grey = 0.3 + 0.5 * u;
            let in_bar = (x / 24) % 3 == 1 && (y / 40) % 2 == 0;
            let edge_left = (x % 72) >= 21 && (x % 72) < 24;
            let edge_right = (x % 72) >= 48 && (x % 72) < 51;
            let mut px = if in_bar { [0.03; 3] } else { [grey; 3] };
            if (y / 40) % 2 == 0 && edge_left {
                px = [0.45, 0.12, 0.6];
            }
            if (y / 40) % 2 == 0 && edge_right {
                px = [0.25, 0.5, 0.08];
            }
            if x > w * 2 / 3 && y > h * 2 / 3 && x < w * 2 / 3 + 30 && y < h * 2 / 3 + 30 {
                px = [0.7, 0.05, 0.05];
            }
            let k = (y * w + x) * 3;
            for c in 0..3 {
                image.data[k + c] = (px[c] + noise()).max(0.0);
            }
        }
    }
    image
}

/// How far a channel may be from the reference's and still be the
/// same: the cube roots, divisions and atan2 are the device's, a few
/// units in the last place, and a fused multiply and add moves a sum
/// of up to 441 weighted taps by a few more.
const TOLERANCE: f32 = 2e-5;

/// The share of the pixels that may be further apart: the threshold
/// and the windows' edges are cuts, and a pixel within rounding of
/// one is on either side of it.
const FLIPS: f64 = 2e-3;

fn close(a: f32, b: f32, rel: f32) -> bool {
    (a - b).abs() <= rel * a.abs().max(b.abs()).max(1e-12)
}

fn check(ctx: &Context, what: &str, image: &WorkingImage, options: &DefringeOptions) {
    let mut cpu = image.clone();
    let cpu_stats = defringe(&mut cpu, options);
    let (gpu, gpu_stats) = ctx.defringe(image, options).expect("the GPU defringe");
    assert_eq!((gpu.width, gpu.height), (cpu.width, cpu.height));
    let n = cpu.width * cpu.height;
    let mut apart = 0usize;
    let mut worst = 0f32;
    for (c, g) in cpu.data.chunks(3).zip(gpu.data.chunks(3)) {
        let d = c
            .iter()
            .zip(g)
            .map(|(a, b)| (a - b).abs())
            .fold(0f32, f32::max);
        assert!(!d.is_nan(), "{what}: a NaN");
        if d > TOLERANCE {
            apart += 1;
        } else {
            worst = worst.max(d);
        }
    }
    println!(
        "{what}: {apart} of {n} pixels past {TOLERANCE:e}, worst of the rest {worst:.2e}; \
         moved {:.4} cpu {:.4} gpu",
        cpu_stats.fraction, gpu_stats.fraction
    );
    assert!(
        (apart as f64) <= FLIPS * n as f64,
        "{what}: {apart} of {n} pixels apart"
    );
    assert_eq!(gpu_stats.radius, cpu_stats.radius, "{what}: radius");
    assert_eq!(gpu_stats.window, cpu_stats.window, "{what}: window");
    assert!(
        close(gpu_stats.mean_deviation, cpu_stats.mean_deviation, 1e-4),
        "{what}: mean {gpu_stats:?} {cpu_stats:?}"
    );
    assert!(
        close(gpu_stats.threshold, cpu_stats.threshold, 1e-4),
        "{what}: threshold {gpu_stats:?} {cpu_stats:?}"
    );
    let share = FLIPS as f32;
    assert!(
        (gpu_stats.fraction - cpu_stats.fraction).abs() <= share,
        "{what}: fraction {gpu_stats:?} {cpu_stats:?}"
    );
    assert!(
        (gpu_stats.over_threshold - cpu_stats.over_threshold).abs() <= share,
        "{what}: over {gpu_stats:?} {cpu_stats:?}"
    );
    assert!(
        close(gpu_stats.chroma_before, cpu_stats.chroma_before, 1e-2),
        "{what}: before {gpu_stats:?} {cpu_stats:?}"
    );
    assert!(
        close(gpu_stats.chroma_after, cpu_stats.chroma_after, 1e-2),
        "{what}: after {gpu_stats:?} {cpu_stats:?}"
    );
}

/// The defaults, and a picture that is no whole number of tiles.
#[test]
fn the_defaults_agree_with_the_reference() {
    let Some(ctx) = context() else { return };
    let image = scene(301, 203);
    let options = DefringeOptions::default();
    let mut cpu = image.clone();
    let stats = defringe(&mut cpu, &options);
    assert!(
        stats.fraction > 0.01,
        "the scene has fringes to move: {stats:?}"
    );
    check(&ctx, "defaults", &image, &options);
}

/// Every radius's blur and window, from the narrowest to the widest
/// the tile holds.
#[test]
fn every_radius_agrees() {
    let Some(ctx) = context() else { return };
    let image = scene(257, 190);
    for radius in [0.5, 1.0, 2.0, 3.3, 5.0] {
        let options = DefringeOptions {
            radius,
            ..Default::default()
        };
        check(&ctx, &format!("radius {radius}"), &image, &options);
    }
}

/// The windows' other settings: every hue, a window at part of its
/// amount (the mix), one shut, and a threshold of zero.
#[test]
fn the_windows_and_the_threshold_agree() {
    let Some(ctx) = context() else { return };
    let image = scene(240, 176);
    let cases = [
        (
            "every hue",
            DefringeOptions {
                purple: HueWindow::ALL_HUES,
                green: HueWindow::NONE,
                ..Default::default()
            },
        ),
        (
            "half the purple, no green",
            DefringeOptions {
                purple: HueWindow {
                    amount: 0.5,
                    ..DefringeOptions::default().purple
                },
                green: HueWindow::NONE,
                ..Default::default()
            },
        ),
        (
            "threshold zero",
            DefringeOptions {
                threshold: 0.0,
                ..Default::default()
            },
        ),
        (
            "threshold high",
            DefringeOptions {
                threshold: 60.0,
                ..Default::default()
            },
        ),
    ];
    for (what, options) in cases {
        check(&ctx, what, &image, &options);
    }
}

/// The bands meet without a seam: drawn sixteen rows at a time, each
/// band's planes made again with the window's reach around it, the
/// picture is the one drawn whole, to the bit, and so are the stats; at
/// the default, and at the widest window with every pixel past the
/// threshold, on a picture that is no whole number of tiles.
#[test]
fn the_bands_meet_without_a_seam() {
    let Some(ctx) = context() else { return };
    let widest = DefringeOptions {
        radius: 5.0,
        threshold: 0.0,
        ..Default::default()
    };
    for (image, options) in [
        (scene(200, 150), DefringeOptions::default()),
        (scene(203, 157), widest),
    ] {
        let (whole, whole_stats) = ctx.defringe(&image, &options).expect("whole");
        let (banded, banded_stats, _) = ctx
            .defringe_run(&image, &options, Some(16), (SUBMIT_BUDGET, &|| false))
            .expect("banded");
        assert_eq!(whole_stats, banded_stats);
        assert!(
            whole.data == banded.data,
            "the banded run differs from the whole one"
        );
    }
}

/// Split into a submission a row of tiles, as a budget of nothing
/// splits it, the run is the one split as the default's budget has it,
/// to the bit, and so are the stats: a submission draws its rows of a
/// band and sums its tiles' stats wherever the rows before it were
/// drawn. At the widest window with every pixel past the threshold,
/// the costliest a pixel can be.
#[test]
fn the_submissions_meet_without_a_seam() {
    let Some(ctx) = context() else { return };
    let options = DefringeOptions {
        radius: 5.0,
        threshold: 0.0,
        ..Default::default()
    };
    let image = scene(203, 157);
    let (paced, paced_stats, paced_run) = ctx
        .defringe_run(&image, &options, None, (SUBMIT_BUDGET, &|| false))
        .expect("paced");
    let (split, split_stats, split_run) = ctx
        .defringe_run(
            &image,
            &options,
            None,
            (std::time::Duration::ZERO, &|| false),
        )
        .expect("split");
    // The first pass, the band's planes, and the apply, a submission a
    // row of tiles each.
    let tiles = 157usize.div_ceil(16) as u32;
    assert!(
        split_run.submits >= 3 * tiles,
        "{} submissions against {} at the default",
        split_run.submits,
        paced_run.submits
    );
    assert_eq!(paced_stats, split_stats);
    assert!(paced.data == split.data, "the split run differs");
}

/// What a run holds on the device past its input is a band's, whatever
/// the frame's height: twice the rows at the same bands adds only the
/// workgroups' sums, five floats a tile of 256 pixels, and the bands'
/// uniforms, under half a byte a pixel, where planes of the frame would
/// add 8.
#[test]
fn a_run_holds_its_input_and_a_band() {
    let Some(ctx) = context() else { return };
    let options = DefringeOptions {
        radius: 5.0,
        ..Default::default()
    };
    let past_input = |h: usize| {
        let image = scene(320, h);
        let (_, _, run) = ctx
            .defringe_run(&image, &options, Some(64), (SUBMIT_BUDGET, &|| false))
            .expect("a run");
        run.held - 12 * (320 * h) as u64
    };
    let (short, tall) = (past_input(800), past_input(1600));
    let per = (tall - short) as f64 / (320.0 * 800.0);
    assert!(
        per < 0.5,
        "{short} bytes, then {tall}: {per:.2} a pixel more"
    );
}

/// With both windows shut, or a picture too small for the window, the
/// picture comes back as it went and the stats say nothing moved, as
/// the reference's do.
#[test]
fn nothing_to_do_leaves_the_picture() {
    let Some(ctx) = context() else { return };
    let image = scene(64, 48);
    let shut = DefringeOptions {
        purple: HueWindow::NONE,
        green: HueWindow::NONE,
        ..Default::default()
    };
    let (out, stats) = ctx.defringe(&image, &shut).expect("shut");
    assert!(out.data == image.data);
    assert_eq!(stats, unmoved(&shut));

    let tiny = scene(8, 8);
    let (out, stats) = ctx
        .defringe(&tiny, &DefringeOptions::default())
        .expect("tiny");
    assert!(out.data == tiny.data);
    assert_eq!(stats, unmoved(&DefringeOptions::default()));
}

/// A flat grey: the blur's rounding leaves each side a deviation of a
/// few units in the last place, which the two need not round alike,
/// but whatever either moves stays grey.
#[test]
fn a_flat_grey_stays_grey() {
    let Some(ctx) = context() else { return };
    let mut flat = WorkingImage::new(40, 40);
    flat.data.fill(0.4);
    let (out, _) = ctx
        .defringe(&flat, &DefringeOptions::default())
        .expect("flat");
    let worst = out
        .data
        .iter()
        .map(|v| (v - 0.4).abs())
        .fold(0f32, f32::max);
    assert!(worst <= TOLERANCE, "{worst}");
}

/// A merge's radius is in the sensor's pixels (§796): at the default
/// it runs at 1.574 or 2 times the picture's pixels and agrees with
/// the reference, as does the widest that still fits the tile.
#[test]
fn a_merge_s_radius_agrees() {
    let Some(ctx) = context() else { return };
    let image = scene(257, 190);
    for (radius, scale) in [(2.0, 1.574), (2.0, 2.0), (3.17, 1.574), (2.5, 2.0)] {
        let options = DefringeOptions {
            radius,
            ..Default::default()
        }
        .at_pixels_per_site(scale);
        check(
            &ctx,
            &format!("radius {radius} at {scale} pixels a photosite"),
            &image,
            &options,
        );
    }
}

/// A merge's widest radius reaches past the shader's tile: the GPU
/// declines it as unsupported, before anything is sent up, and the
/// walk runs the reference.
#[test]
fn a_merge_s_widest_radius_is_declined() {
    let Some(ctx) = context() else { return };
    let image = scene(257, 190);
    let options = DefringeOptions {
        radius: greycard_core::develop::defringe::MAX_RADIUS,
        ..Default::default()
    }
    .at_pixels_per_site(1.574);
    match ctx.defringe(&image, &options) {
        Err(greycard_gpu::Error::Unsupported(_)) => {}
        other => panic!("expected unsupported, got {:?}", other.map(|(_, s)| s)),
    }
}

/// The pipelines are built on the first run that needs them, not with
/// the context: a context is made without them, a run with nothing to
/// do builds none, and the first run builds them. It prints what the
/// first run costs past the second, the build's time.
#[test]
fn the_pipelines_are_built_on_first_use() {
    let Some(ctx) = context() else { return };
    assert!(!ctx.defringe_built(), "built with the context");
    let image = scene(64, 48);
    let shut = DefringeOptions {
        purple: HueWindow::NONE,
        green: HueWindow::NONE,
        ..Default::default()
    };
    ctx.defringe(&image, &shut).expect("shut");
    assert!(!ctx.defringe_built(), "built for a run with nothing to do");
    let options = DefringeOptions::default();
    let first = std::time::Instant::now();
    ctx.defringe(&image, &options).expect("the first run");
    let first = first.elapsed();
    assert!(ctx.defringe_built());
    let second = std::time::Instant::now();
    ctx.defringe(&image, &options).expect("the second run");
    println!(
        "the first run {:.1} ms, the second {:.1} ms",
        first.as_secs_f64() * 1e3,
        second.elapsed().as_secs_f64() * 1e3
    );
}

/// A frame flat above and fringed below: the apply's cost is the
/// pixels it replaces, each reading its whole window, so a rate learned
/// on the flat rows says nothing of the fringed ones, and a submission
/// sized by it alone ran several times past the budget. Sized by the
/// replaced pixels the planes' pass counts, the longest submission
/// stays within twice the budget, in the best of three runs since
/// lavapipe shares the CPU with the other tests (sized by pixels alone
/// it was 3.2 to 4.5 times, on lavapipe at rest). A CI runner's clock
/// is not ours to hold to that (one measured 2.6 times with the fix
/// in), so there the times are printed and only the runs are checked.
#[test]
fn a_fringed_band_after_a_flat_one_stays_near_the_budget() {
    let Some(ctx) = context() else { return };
    // Below, grey with purple and green flecks a few pixels across, so
    // most of it is past the threshold and in a window.
    let (w, h) = (1536, 1024);
    let mut image = WorkingImage::new(w, h);
    let mut state = 0x6672_696eu64;
    let mut fleck = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 40) as f32 / (1u64 << 24) as f32
    };
    for y in 0..h {
        for x in 0..w {
            let k = (y * w + x) * 3;
            let px = if y < h * 3 / 4 {
                [0.4; 3]
            } else if (x / 3 + y / 3) % 2 == 0 {
                let t = 0.1 + 0.2 * fleck();
                [0.4 + t, 0.4 - t, 0.4 + t]
            } else {
                let t = 0.1 + 0.2 * fleck();
                [0.4 - t, 0.4 + t, 0.4 - t]
            };
            image.data[k..k + 3].copy_from_slice(&px);
        }
    }
    let options = DefringeOptions {
        radius: 5.0,
        ..Default::default()
    };
    let budget = std::time::Duration::from_millis(30);
    let best = (0..3)
        .map(|_| {
            let (_, stats, run) = ctx
                .defringe_run(&image, &options, None, (budget, &|| false))
                .expect("a run");
            println!(
                "moved {:.3}, {} submissions, the longest {:.1} ms",
                stats.fraction,
                run.submits,
                run.longest.as_secs_f64() * 1e3
            );
            assert!(
                stats.fraction > 0.02,
                "the fringed rows have pixels to move"
            );
            run.longest
        })
        .min()
        .unwrap();
    if std::env::var_os("CI").is_none_or(|v| v.is_empty()) {
        assert!(
            best <= 2 * budget,
            "the longest submission, at best {best:?}, against a budget of {budget:?}"
        );
    }
}

/// Asked between its submissions, a run gives way where the caller
/// says, as the sharpen does: [`greycard_gpu::Error::GaveWay`], after
/// as many asks as it took. A run never asked to runs whole.
#[test]
fn a_run_gives_way_between_its_submissions() {
    let Some(ctx) = context() else { return };
    let image = scene(203, 157);
    let options = DefringeOptions::default();
    let asks = std::cell::Cell::new(0);
    let at_third = || {
        asks.set(asks.get() + 1);
        asks.get() == 3
    };
    match ctx.defringe_run(
        &image,
        &options,
        None,
        (std::time::Duration::ZERO, &at_third),
    ) {
        Err(greycard_gpu::Error::GaveWay) => {}
        other => panic!("expected a give-way, got {:?}", other.map(|(_, s, _)| s)),
    }
    assert_eq!(asks.get(), 3);
    let (_, _, run) = ctx
        .defringe_run(
            &image,
            &options,
            None,
            (std::time::Duration::ZERO, &|| false),
        )
        .expect("a whole run");
    assert!(run.submits > 3);
}

/// Pipelines the device will not build (two uniform buffers in a stage
/// where it takes one, a limit no other op meets) are a device error
/// the first run, for the caller to say once, and a decline after, so
/// the caller does not take each run for a fault of the device.
#[test]
fn pipelines_that_will_not_build_decline_after_the_first_run() {
    let Some(adapter) = pollster::block_on(
        greycard_gpu::instance()
            .request_adapter(&greycard_gpu::wgpu::RequestAdapterOptions::default()),
    )
    .ok() else {
        context();
        return;
    };
    let (device, queue) = pollster::block_on(adapter.request_device(
        &greycard_gpu::wgpu::DeviceDescriptor {
            label: Some("defringe build test"),
            required_limits: greycard_gpu::wgpu::Limits {
                max_uniform_buffers_per_shader_stage: 1,
                ..Default::default()
            },
            ..Default::default()
        },
    ))
    .expect("a device");
    let ctx = Context::from_device(&device, &queue).expect("a context, the defringe aside");
    let image = scene(64, 48);
    let options = DefringeOptions::default();
    match ctx.defringe(&image, &options) {
        Err(greycard_gpu::Error::Gpu { .. }) => {}
        other => panic!("the first run: {:?}", other.map(|(_, s)| s)),
    }
    for _ in 0..2 {
        match ctx.defringe(&image, &options) {
            Err(greycard_gpu::Error::Unsupported(why)) => assert!(why.contains("before"), "{why}"),
            other => panic!("a run after: {:?}", other.map(|(_, s)| s)),
        }
    }
    let up = ctx.upload(&image).expect("the device still works");
    assert_eq!(ctx.download(&up).expect("and reads back").data, image.data);
}
