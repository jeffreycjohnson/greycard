//! The profiled denoise on the GPU against its CPU reference, on the
//! same noisy pictures.
//!
//! Without a GPU adapter each test says so and returns; it does not
//! pass in silence. (`cargo test` shows the line with `--nocapture`.)

use greycard_core::develop::denoise::{DenoiseMethod, DenoiseOptions, Strength, denoise_profiled};
use greycard_core::develop::noise::NoiseModel;
use greycard_gpu::{Context, DenoiseTerms, Error};

fn context() -> Option<Context> {
    match Context::own() {
        Ok(c) => Some(c),
        Err(e) => {
            assert!(
                std::env::var_os("GREYCARD_REQUIRE_GPU").is_none_or(|v| v.is_empty()),
                "the GPU denoise has nothing to run on ({e}) and GREYCARD_REQUIRE_GPU is set"
            );
            eprintln!("SKIPPED: the GPU denoise has nothing to run on ({e})");
            println!("SKIPPED: the GPU denoise has nothing to run on ({e})");
            None
        }
    }
}

/// Shot and read noise of a high-ISO frame, a little more in blue.
fn model() -> NoiseModel {
    NoiseModel {
        a: [4e-4, 3e-4, 6e-4],
        b: [2e-5, 1.5e-5, 3e-5],
    }
}

/// A scene of gradients, hard edges, fine texture and a patch past one,
/// with the model's noise on it.
fn noisy(w: usize, h: usize, seed: u64) -> Vec<f32> {
    noisy_under(&model(), w, h, seed)
}

/// [`noisy`] with the noise of `m`.
fn noisy_under(m: &NoiseModel, w: usize, h: usize, seed: u64) -> Vec<f32> {
    let mut state = seed
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    let mut gauss = move || {
        let mut u = || {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((state >> 40) as f64 + 0.5) / (1u64 << 24) as f64
        };
        let (a, b) = (u(), u());
        ((-2.0 * a.ln()).sqrt() * (std::f64::consts::TAU * b).cos()) as f32
    };
    let mut out = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        for x in 0..w {
            let (fx, fy) = (x as f32 / w as f32, y as f32 / h as f32);
            let mut v = 0.05 + 0.4 * fx + 0.1 * (fy * 9.0).sin();
            if (x / 23 + y / 31) % 2 == 0 {
                v *= 0.5;
            }
            if x > w / 2 && y < h / 3 {
                v += 0.08 * ((x as f32 * 1.3).sin() * (y as f32 * 0.7).cos());
            }
            if x > 3 * w / 4 && y > 2 * h / 3 {
                v = 1.3;
            }
            for (c, tint) in [1.0f32, 0.9, 0.7].into_iter().enumerate() {
                let clean = (v * tint).max(0.0);
                let sigma = m.variance(c, clean).sqrt();
                out.push((clean + sigma * gauss()).max(0.0));
            }
        }
    }
    out
}

/// The largest difference, and the share of values past `step`.
fn apart(cpu: &[f32], gpu: &[f32], step: f32) -> (f32, f64) {
    assert_eq!(cpu.len(), gpu.len());
    let mut worst = 0f32;
    let mut over = 0usize;
    for (i, (&a, &b)) in cpu.iter().zip(gpu).enumerate() {
        assert!(b.is_finite(), "value {i}: {a} against {b}");
        let d = (a - b).abs();
        worst = worst.max(d);
        if d > step {
            over += 1;
        }
    }
    (worst, over as f64 / cpu.len() as f64)
}

fn options(method: DenoiseMethod) -> DenoiseOptions {
    DenoiseOptions {
        method,
        ..DenoiseOptions::default()
    }
}

/// Every method, on frames with partial tiles at the right and the
/// bottom and one of only three wavelet scales, is the reference's to
/// rounding: a weight's last bits can differ (the reference sums its
/// patches with running sums and its tiles' variances in double).
/// On an RX 9070 XT the largest difference is 4.4e-6; none may reach
/// 1e-4.
#[test]
fn the_denoise_matches_the_reference() {
    let Some(ctx) = context() else {
        return;
    };
    for (w, h) in [(333, 251), (640, 480), (90, 70)] {
        for method in DenoiseMethod::ALL {
            let input = noisy(w, h, (w * 7 + h) as u64);
            let mut cpu = input.clone();
            let mut gpu = input.clone();
            let o = options(method);
            let want = denoise_profiled(&mut cpu, w, h, &model(), &o).unwrap();
            let got = ctx
                .denoise_profiled(&mut gpu, w, h, &model(), &o, &DenoiseTerms::default())
                .unwrap();
            assert_eq!(want, got, "{w}x{h} {method:?}: the stats");
            let (worst, share) = apart(&cpu, &gpu, 1e-4);
            let (moved, _) = apart(&cpu, &input, 0.0);
            println!(
                "{w}x{h} {method:?}: largest {worst:e}, {:.2e} of the values past 1e-4; \
                 the denoise moved them up to {moved:.3}",
                share
            );
            assert!(
                moved > 0.01,
                "{w}x{h} {method:?}: the reference did something"
            );
            assert!(
                worst < 1e-4 && share == 0.0,
                "{w}x{h} {method:?}: largest {worst}, {share} past 1e-4"
            );
        }
    }
}

/// A fixed strength and no chroma boost go through as the reference
/// takes them, to 1e-5 (3.6e-6 on lavapipe); a strength of nothing
/// leaves the picture as it was.
#[test]
fn the_options_reach_the_device() {
    let Some(ctx) = context() else {
        return;
    };
    let (w, h) = (300, 200);
    let input = noisy(w, h, 5);
    for o in [
        DenoiseOptions {
            strength: Strength::Fixed(2.5),
            chroma: 1.0,
            ..options(DenoiseMethod::Wavelets)
        },
        DenoiseOptions {
            hybrid_from: 0,
            ..DenoiseOptions::default()
        },
    ] {
        let mut cpu = input.clone();
        let mut gpu = input.clone();
        denoise_profiled(&mut cpu, w, h, &model(), &o).unwrap();
        ctx.denoise_profiled(&mut gpu, w, h, &model(), &o, &DenoiseTerms::default())
            .unwrap();
        let (worst, share) = apart(&cpu, &gpu, 1e-4);
        assert!(worst < 1e-5 && share == 0.0, "{o:?}: {worst}, {share}");
    }
    let mut gpu = input.clone();
    let off = DenoiseOptions {
        strength: Strength::Fixed(0.0),
        ..options(DenoiseMethod::Wavelets)
    };
    ctx.denoise_profiled(&mut gpu, w, h, &model(), &off, &DenoiseTerms::default())
        .unwrap();
    assert!(gpu == input);
}

/// The run cut into bands of rows, the means' and the wavelets', as a
/// large frame is cut within its bytes, is the whole frame's run to the
/// bit: every value a band keeps is worked from the frame's rows alone.
#[test]
fn the_bands_are_the_whole_frame_s() {
    let Some(ctx) = context() else {
        return;
    };
    let (w, h) = (333, 251);
    let input = noisy(w, h, 11);
    for method in DenoiseMethod::ALL {
        let o = options(method);
        let run = |rows: Option<u32>| {
            ctx.limit_denoise_bands(rows);
            let mut gpu = input.clone();
            ctx.denoise_profiled(&mut gpu, w, h, &model(), &o, &DenoiseTerms::default())
                .unwrap();
            gpu
        };
        let whole = run(None);
        for rows in [16, 48, 100] {
            assert!(run(Some(rows)) == whole, "{method:?} in bands of {rows}");
        }
        ctx.limit_denoise_bands(None);
    }
}

/// The card is asked for the run's bytes before anything is made: a
/// card without them leaves the picture as it was, for the CPU.
#[test]
fn a_card_without_the_room_is_asked_first() {
    let Some(ctx) = context() else {
        return;
    };
    let (w, h) = (300, 200);
    let input = noisy(w, h, 7);
    let asked = std::cell::Cell::new(0u64);
    let short = |need: u64| {
        asked.set(need);
        Some("short, as the test has it".to_string())
    };
    let mut gpu = input.clone();
    let got = ctx.denoise_profiled(
        &mut gpu,
        w,
        h,
        &model(),
        &DenoiseOptions::default(),
        &DenoiseTerms {
            room: &short,
            ..DenoiseTerms::default()
        },
    );
    assert!(matches!(got, Err(Error::Unsupported(_))), "{got:?}");
    assert!(gpu == input);
    // A frame this small is one band: its picture, the band's two
    // pictures and its sums, and the staging.
    let px = (w * h) as u64;
    let asked = asked.get() - (96 << 20);
    assert!(asked >= 4 * 12 * px && asked < 5 * 12 * px, "{asked}");
}

/// Frames with little or no noise, as a DNG denoised before it came
/// here: green's noise at mid grey from 1e-2 down to 1e-4, alone (red
/// and blue as noisy as the model's) and with the others as clean.
/// Each is the reference's to the bound the noisy ones are held to, or,
/// where the reference's running sums round past what the device can
/// follow, the CPU's, the picture left as it was. The cleanest are the
/// CPU's, and a frame a little cleaner than the noisy is the device's.
#[test]
fn a_clean_frame_is_the_reference_s() {
    let Some(ctx) = context() else {
        return;
    };
    let (w, h) = (333, 251);
    let noisy_green = model().variance(1, 0.18);
    let mut declined = Vec::new();
    for sigma in [1e-2f32, 3e-3, 1e-3, 5e-4, 3e-4, 1e-4] {
        let k = sigma * sigma / noisy_green;
        let m = model();
        let alone = NoiseModel {
            a: [m.a[0], m.a[1] * k, m.a[2]],
            b: [m.b[0], m.b[1] * k, m.b[2]],
        };
        let all = NoiseModel {
            a: m.a.map(|a| a * k),
            b: m.b.map(|b| b * k),
        };
        for (which, m) in [("green alone", alone), ("every channel", all)] {
            for method in DenoiseMethod::ALL {
                let input = noisy_under(&m, w, h, 3);
                let mut cpu = input.clone();
                let mut gpu = input.clone();
                let o = options(method);
                denoise_profiled(&mut cpu, w, h, &m, &o).unwrap();
                match ctx.denoise_profiled(&mut gpu, w, h, &m, &o, &DenoiseTerms::default()) {
                    Err(Error::Unsupported(why)) => {
                        assert!(gpu == input, "{which} at {sigma:e} {method:?}");
                        println!("{which} clean at {sigma:e}, {method:?}: the CPU's ({why})");
                        declined.push((which, sigma, method));
                    }
                    got => {
                        got.unwrap();
                        let (worst, share) = apart(&cpu, &gpu, 1e-4);
                        println!("{which} clean at {sigma:e}, {method:?}: largest {worst:e}");
                        assert!(
                            worst < 1e-4 && share == 0.0,
                            "{which} at {sigma:e} {method:?}: largest {worst}, {share} past 1e-4"
                        );
                    }
                }
            }
        }
    }
    for which in ["green alone", "every channel"] {
        assert!(
            declined.contains(&(which, 1e-4, DenoiseMethod::Hybrid)),
            "{which}"
        );
    }
    assert!(!declined.iter().any(|&(_, sigma, _)| sigma >= 3e-3));
    assert!(
        !declined
            .iter()
            .any(|&(_, _, method)| method == DenoiseMethod::Wavelets)
    );
}

/// The passes cut into submissions of a few rows each, as a slow device
/// or a short budget cuts them, are the run in as few as the budget
/// holds to the bit, under the full budget and the background's.
#[test]
fn the_submissions_are_the_whole_run_s() {
    let Some(ctx) = context() else {
        return;
    };
    let (w, h) = (161, 203);
    let input = noisy(w, h, 11);
    for method in DenoiseMethod::ALL {
        let o = options(method);
        let run = |rows: Option<u32>, budget| {
            ctx.denoise_rows_a_submission(rows);
            let mut gpu = input.clone();
            let terms = DenoiseTerms {
                budget,
                ..DenoiseTerms::default()
            };
            ctx.denoise_profiled(&mut gpu, w, h, &model(), &o, &terms)
                .unwrap();
            (gpu, ctx.denoise_submissions())
        };
        let (whole, paced) = run(None, greycard_gpu::SUBMIT_BUDGET);
        for rows in [8, 16, 40] {
            for budget in [greycard_gpu::SUBMIT_BUDGET, greycard_gpu::BACKGROUND_BUDGET] {
                let (got, submits) = run(Some(rows), budget);
                assert!(got == whole, "{method:?}, {rows} rows a submission");
                assert!(submits > paced, "{method:?}: {submits} against {paced}");
            }
        }
        let (got, _) = run(None, greycard_gpu::BACKGROUND_BUDGET);
        assert!(got == whole, "{method:?} in the background");
    }
    ctx.denoise_rows_a_submission(None);
}

/// Means the shader's tile does not hold are refused before the picture
/// is touched, for the CPU to run.
#[test]
fn a_window_past_the_tile_is_the_cpu_s() {
    let Some(ctx) = context() else {
        return;
    };
    let (w, h) = (120, 100);
    let input = noisy(w, h, 9);
    let mut gpu = input.clone();
    let mut o = DenoiseOptions::default();
    o.nlm.search_radius = 10;
    assert!(matches!(
        ctx.denoise_profiled(&mut gpu, w, h, &model(), &o, &DenoiseTerms::default()),
        Err(Error::Unsupported(_))
    ));
    assert!(gpu == input);
}

/// Each raw in `GREYCARD_SAMPLES` (or only `GREYCARD_FRAME` in it),
/// prepared with its noise measured and demosaicked as the develop does,
/// through the default denoise: the device's answer is the reference's
/// to a part in ten thousand of the frame's largest value.
#[test]
#[ignore]
fn the_real_frames_match_the_reference() {
    let Some(ctx) = context() else {
        return;
    };
    let Some(dir) = std::env::var_os("GREYCARD_SAMPLES") else {
        println!("SKIPPED: GREYCARD_SAMPLES is not set");
        return;
    };
    let only = std::env::var("GREYCARD_FRAME").ok();
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .expect("read GREYCARD_SAMPLES")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| greycard_core::decode::is_raw_path(p))
        .filter(|p| {
            only.as_deref()
                .is_none_or(|o| p.file_name().is_some_and(|n| n == o))
        })
        .collect();
    files.sort();
    for path in files {
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let Ok(frame) = greycard_core::decode::decode_path(&path) else {
            println!("{name}: passed over, it does not decode");
            continue;
        };
        let settings = greycard_core::develop::DevelopSettings {
            denoise: None,
            ..Default::default()
        };
        let prepared = greycard_core::develop::prepare(&frame, &settings, true).expect("prepares");
        let Some(model) = prepared.noise_model() else {
            println!("{name}: passed over, no noise measured");
            continue;
        };
        if prepared.monochrome {
            println!("{name}: passed over, monochrome");
            continue;
        }
        let (rgb, _, _) =
            greycard_core::develop::demosaic_prepared(&prepared, &settings).expect("demosaics");
        let (w, h) = (prepared.width, prepared.height);
        let o = DenoiseOptions::default();
        let mut cpu = rgb.clone();
        let started = std::time::Instant::now();
        denoise_profiled(&mut cpu, w, h, &model, &o).unwrap();
        let cpu_s = started.elapsed().as_secs_f64();
        let mut gpu = rgb;
        let started = std::time::Instant::now();
        match ctx.denoise_profiled(&mut gpu, w, h, &model, &o, &DenoiseTerms::default()) {
            Err(Error::Unsupported(why)) => {
                println!("{name} {w}x{h}: the CPU's ({why})");
                continue;
            }
            got => {
                got.unwrap();
            }
        }
        let gpu_s = started.elapsed().as_secs_f64();
        let scale = cpu.iter().copied().fold(0f32, f32::max).max(1e-6);
        let (worst, share) = apart(&cpu, &gpu, 1e-4 * scale);
        println!(
            "{name} {w}x{h}: largest {worst:e} (scale {scale:.3}), {share:.2e} past 1e-4 of it; \
             the CPU {cpu_s:.2} s, the GPU {gpu_s:.2} s"
        );
        assert!(worst <= 1e-4 * scale, "{name}: {worst}");
    }
}

/// Asked between its submissions, a run gives way where the caller
/// says, as the sharpen does: [`Error::GaveWay`], after as many asks as
/// it took, and the picture as it was. A run never asked to runs whole.
#[test]
fn a_run_gives_way_between_its_submissions() {
    let Some(ctx) = context() else {
        return;
    };
    let (w, h) = (161, 203);
    let input = noisy(w, h, 11);
    for method in DenoiseMethod::ALL {
        let o = options(method);
        // Small submissions, so a run has several to give way between.
        ctx.denoise_rows_a_submission(Some(16));
        let asks = std::cell::Cell::new(0);
        let at_third = || {
            asks.set(asks.get() + 1);
            asks.get() == 3
        };
        let mut gpu = input.clone();
        let terms = DenoiseTerms {
            give_way: &at_third,
            ..DenoiseTerms::default()
        };
        match ctx.denoise_profiled(&mut gpu, w, h, &model(), &o, &terms) {
            Err(Error::GaveWay) => {}
            other => panic!("{method:?}: expected a give-way, got {other:?}"),
        }
        assert_eq!(asks.get(), 3, "{method:?}");
        assert!(gpu == input, "{method:?}: the picture was touched");
        ctx.denoise_profiled(&mut gpu, w, h, &model(), &o, &DenoiseTerms::default())
            .expect("a whole run");
        assert!(ctx.denoise_submissions() > 3, "{method:?}");
    }
    ctx.denoise_rows_a_submission(None);
}
