//! The film's per-pixel model on the GPU against its CPU reference,
//! greycard-film's `Model::render` on `Path::Folded`, over awkward
//! scene colors: a grey ramp from 12 stops under mid grey to 5 over,
//! saturated primaries and secondaries, near black, values far above
//! one, negative channels, a cube of colors, and NaN and infinities.
//!
//! The shader reads the reference's own tables, so the two differ only
//! by f32 against f64. They are held to [`TOLERANCE`] in the linear
//! output, and each case says how far apart they are beside how far
//! the tables themselves are from the exact sums over the same colors:
//! the error the tables already carry, which the GPU's must stay well
//! inside.
//!
//! The made pack's cases run wherever there is an adapter. The real
//! pack's are ignored and fail without `GREYCARD_FILM_DATA`, as
//! greycard-film's own tests on it do:
//!
//!     GREYCARD_FILM_DATA=<spektrafilm>/src/spektrafilm/data \
//!         cargo test -p greycard-gpu --test film -- --include-ignored --nocapture
//!
//! Without a GPU adapter each test says so and returns; it does not
//! pass in silence.

use std::path::PathBuf;

use greycard_core::image::WorkingImage;
use greycard_film::exposure::{GREYCARD_GREY_DISPLAY, GreyMatch, match_grey};
use greycard_film::{DATA_ENV, Model, Pack, Params, Path};
use greycard_gpu::Context;

/// The most the GPU's output may differ from the reference's, linear.
/// f32's rounding through the chain (a log, three curves, two tables,
/// and the exponents between) measures 3e-7 to 1.1e-6 on lavapipe (see
/// the cases' lines); this leaves a card's coarser `log2`, `exp2`, and
/// `pow` (WGSL allows a few ulps) room. The folded tables themselves
/// are 9e-4 to 2.9e-3 from the exact sums on the real pack at 33 points
/// an axis, so this is a fortieth of the error they already carry.
const TOLERANCE: f64 = 2e-5;

fn context() -> Option<Context> {
    match Context::own() {
        Ok(c) => Some(c),
        Err(e) => {
            assert!(
                std::env::var_os("GREYCARD_REQUIRE_GPU").is_none_or(|v| v.is_empty()),
                "the GPU film has nothing to run on ({e}) and GREYCARD_REQUIRE_GPU is set"
            );
            eprintln!("SKIPPED: the GPU film has nothing to run on ({e})");
            println!("SKIPPED: the GPU film has nothing to run on ({e})");
            None
        }
    }
}

/// The scene colors, linear in the model's input space.
fn inputs() -> Vec<[f32; 3]> {
    let mut v = Vec::new();
    // The grey ramp, half a stop a step.
    for s in -24..=10 {
        v.push([0.18 * 2f32.powf(s as f32 / 2.0); 3]);
    }
    // Primaries and secondaries at four levels.
    for level in [0.05f32, 0.18, 0.7, 2.0] {
        for c in [
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.0, 1.0, 1.0],
            [1.0, 0.0, 1.0],
            [1.0, 1.0, 0.0],
        ] {
            v.push(c.map(|x: f32| x * level));
        }
    }
    // Near black.
    for g in [0.0f32, 1e-7, 1e-5, 1e-4, 1e-3] {
        v.push([g; 3]);
        v.push([g * 2.0, g, g * 0.5]);
    }
    // Far above one.
    for g in [1.5f32, 4.0, 16.0, 64.0, 1e3, 1e6] {
        v.push([g; 3]);
        v.push([g, g * 0.25, g * 0.0625]);
    }
    // Negative channels, as a wide-gamut color leaves them.
    v.extend([
        [-0.05, 0.3, 0.1],
        [0.2, -0.02, 0.1],
        [0.1, 0.1, -0.2],
        [-0.1, -0.1, -0.1],
        [-1.0, 0.5, 0.5],
        [0.3, -0.3, 0.0],
        [2.0, -0.4, 0.1],
    ]);
    // What the model takes in as black or as its limit.
    v.extend([
        [f32::NAN, 0.5, 0.5],
        [f32::INFINITY, 0.2, 0.2],
        [f32::INFINITY; 3],
        [f32::NEG_INFINITY, 0.2, 0.2],
        [f32::MAX, 0.1, 0.1],
    ]);
    // A cube.
    let steps = [0.0f32, 0.01, 0.05, 0.18, 0.5, 1.0, 3.0];
    for r in steps {
        for g in steps {
            for b in steps {
                v.push([r, g, b]);
            }
        }
    }
    v
}

/// How far apart the GPU's and the reference's outputs are, and how far
/// the reference's tables are from its exact sums, over [`inputs`]:
/// the worst channel of each.
struct Measured {
    gpu: f64,
    gpu_at: [f32; 3],
    tables: f64,
}

fn measure(ctx: &Context, model: &Model) -> Measured {
    let colors = inputs();
    let w = 64;
    let h = colors.len().div_ceil(w);
    let mut image = WorkingImage::new(w, h);
    for (px, c) in image.data.as_chunks_mut::<3>().0.iter_mut().zip(&colors) {
        *px = *c;
    }
    ctx.film_image(&mut image, model).unwrap();
    let mut m = Measured {
        gpu: 0.0,
        gpu_at: [0.0; 3],
        tables: 0.0,
    };
    for (px, c) in image.data.as_chunks::<3>().0.iter().zip(&colors) {
        let x = c.map(f64::from);
        let want = model.render(x, Path::Folded);
        let exact = model.render(x, Path::Exact);
        for k in 0..3 {
            let d = (px[k] as f64 - want[k]).abs();
            assert!(!d.is_nan(), "{c:?}: {px:?} against {want:?}");
            if d > m.gpu {
                m.gpu = d;
                m.gpu_at = *c;
            }
            m.tables = m.tables.max((want[k] - exact[k]).abs());
        }
    }
    m
}

fn check(ctx: &Context, name: &str, model: &Model) {
    let m = measure(ctx, model);
    println!(
        "{name}: GPU against the folded reference {:.2e} at {:?}; the tables against the exact sums {:.2e}",
        m.gpu, m.gpu_at, m.tables
    );
    assert!(
        m.gpu <= TOLERANCE,
        "{name}: {:.2e} at {:?}, over {TOLERANCE:.0e}",
        m.gpu,
        m.gpu_at
    );
}

#[test]
fn the_gpu_film_meets_the_reference_on_the_made_pack() {
    let Some(ctx) = context() else { return };
    // In color, so the chromaticity table is read the right way round.
    let pack = greycard_film::testing::synthetic_pack_in_color();
    for (name, film, p) in [
        ("default", "test_film", Params::new()),
        (
            "exposed and printed brighter",
            "test_film",
            Params {
                exposure_ev: 1.5,
                print_exposure: 1.7,
                ..Params::new()
            },
        ),
        (
            "without couplers",
            "test_film",
            Params {
                couplers: false,
                ..Params::new()
            },
        ),
        (
            "scanned",
            "test_film",
            Params {
                scan_film: true,
                ..Params::new()
            },
        ),
        ("upstream's, sRGB encoded", "test_film", Params::upstream()),
        (
            "17 points",
            "test_film",
            Params {
                table_size: 17,
                ..Params::new()
            },
        ),
        (
            "a slide, scanned",
            "test_slide",
            Params {
                scan_film: true,
                ..Params::new()
            },
        ),
    ] {
        let model = Model::new(&pack, film, "test_paper", &p).unwrap();
        check(&ctx, name, &model);
    }
}

#[test]
fn an_unfolded_model_is_declined() {
    let Some(ctx) = context() else { return };
    let pack = greycard_film::testing::synthetic_pack();
    let p = Params {
        fold_output: false,
        ..Params::new()
    };
    let model = Model::new(&pack, "test_film", "test_paper", &p).unwrap();
    assert!(matches!(
        ctx.film_tables(&model),
        Err(greycard_gpu::Error::Unsupported(_))
    ));
}

fn real_pack() -> Pack {
    match std::env::var_os(DATA_ENV) {
        Some(d) => Pack::open(&PathBuf::from(d)).unwrap(),
        None => panic!(
            "{DATA_ENV} names no pack directory; set it to spektrafilm's src/spektrafilm/data"
        ),
    }
}

/// A model with its print (or, scanned, its film) matched at mid grey
/// to greycard's display, as the editor will build it.
fn matched(pack: &Pack, film: &str, print: &str, params: &Params) -> Model {
    let fit = match_grey(
        pack,
        film,
        print,
        params,
        Path::Folded,
        GreyMatch {
            scene: 0.18,
            display: GREYCARD_GREY_DISPLAY,
        },
    )
    .unwrap();
    assert!(fit.reached, "{film} on {print}: {fit:?}");
    Model::new(pack, film, print, &fit.apply(params)).unwrap()
}

#[test]
#[ignore = "needs GREYCARD_FILM_DATA"]
fn the_gpu_film_meets_the_reference_on_the_real_pack() {
    let Some(ctx) = context() else { return };
    let pack = real_pack();
    let scanned = Params {
        scan_film: true,
        ..Params::new()
    };
    for (name, film, print, params) in [
        (
            "Pro 400H on Portra Endura",
            "fujifilm_pro_400h",
            "kodak_portra_endura",
            Params::new(),
        ),
        (
            "Pro 400H on Portra Endura, +1 EV, print 0.8, 65 points",
            "fujifilm_pro_400h",
            "kodak_portra_endura",
            Params {
                exposure_ev: 1.0,
                print_exposure: 0.8,
                table_size: 65,
                ..Params::new()
            },
        ),
        (
            "Gold 200 on Crystal Archive",
            "kodak_gold_200",
            "fujifilm_crystal_archive_typeii",
            Params::new(),
        ),
        (
            "Portra 400 on Portra Endura, upstream's sRGB encoded",
            "kodak_portra_400",
            "kodak_portra_endura",
            Params::upstream(),
        ),
        ("Velvia 100, scanned", "fujifilm_velvia_100", "", scanned),
    ] {
        let model = matched(&pack, film, print, &params);
        check(&ctx, name, &model);
    }
}

fn bits(v: &[f32]) -> Vec<u32> {
    v.iter().map(|x| x.to_bits()).collect()
}

/// A picture of every input color, its dispatch cut into bands of one
/// row of workgroups, each its own submission, is the dispatch left
/// whole to the bit.
#[test]
fn banded_dispatches_are_the_whole_to_the_bit() {
    let Some(ctx) = context() else { return };
    let pack = greycard_film::testing::synthetic_pack_in_color();
    let model = Model::new(&pack, "test_film", "test_paper", &Params::new()).unwrap();
    let colors = inputs();
    let (w, h) = (61, 150);
    let mut image = WorkingImage::new(w, h);
    for (i, px) in image.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        *px = colors[i % colors.len()];
    }
    let run = |rows: u32| {
        ctx.film_rows_a_submission(Some(rows));
        let _ = ctx.take_film_run();
        let mut out = image.clone();
        ctx.film_image(&mut out, &model).unwrap();
        ctx.film_rows_a_submission(None);
        (out, ctx.take_film_run().submits)
    };
    let (whole, whole_submits) = run(u32::MAX);
    let (banded, submits) = run(1);
    assert!(submits > whole_submits, "{submits} against {whole_submits}");
    assert_eq!(bits(&banded.data), bits(&whole.data));
}

/// What pacing costs a fast card: a 6000 by 4000 frame, four times in
/// one context with pacing as shipped (its rates start cold) and four
/// in a fresh one with every dispatch whole, each run's wall time (with
/// the read back), submissions, and waits printed. Run on the
/// card: `cargo test --release -p greycard-gpu --test film pacing_cost
/// -- --ignored --nocapture`.
#[test]
#[ignore]
fn pacing_cost() {
    let pack = greycard_film::testing::synthetic_pack_in_color();
    let model = Model::new(&pack, "test_film", "test_paper", &Params::new()).unwrap();
    let colors = inputs();
    let (w, h) = (6000, 4000);
    let mut image = WorkingImage::new(w, h);
    for (i, px) in image.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        *px = colors[i % colors.len()];
    }
    for (mode, forced) in [("paced", None), ("whole", Some(u32::MAX))] {
        let Some(ctx) = context() else {
            return;
        };
        ctx.film_rows_a_submission(forced);
        let uploaded = ctx.upload(&image).expect("uploads");
        ctx.device()
            .poll(greycard_gpu::wgpu::PollType::wait_indefinitely())
            .expect("the upload lands");
        let _ = ctx.take_film_run();
        for round in 0..4 {
            let t = std::time::Instant::now();
            let tables = ctx.film_tables(&model).expect("tables");
            let out = ctx.film(&uploaded, &tables).expect("runs");
            let _ = ctx.download(&out).expect("reads back");
            let run = ctx.take_film_run();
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
