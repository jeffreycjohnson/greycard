//! The GPU lens blur against its CPU reference
//! (`greycard_core::develop::lens_blur`, §873), and the depth's
//! upsample against `depth_edge`'s.
//!
//! The twin runs the reference's sums over the same texels in the same
//! order, so the two part only by a device's fused multiply-adds, its
//! division (WGSL lets it be off by 2.5 ULP), its `exp` and `log`, and
//! the foreground estimate's start (its means summed in a tree). The
//! picture is held to [`MEAN_OF_PEAK`], [`P999_OF_PEAK`], and
//! [`MOST_OF_PEAK`] of its peak, the pixels the reference returns as
//! they were within [`kept_bound`], and Amount 0 to the bit. On
//! lavapipe the measured differences sit far inside them; each test
//! prints what it saw (`--nocapture`).
//!
//! Without a GPU adapter each test says so and returns; it does not
//! pass in silence. (`cargo test` shows the line with `--nocapture`.)

mod common;

use common::{Rng, Sweep};
use greycard_core::develop::depth_edge::{self, EdgeParams};
use greycard_core::develop::lens_blur::{self as op, Blur, Focus};
use greycard_core::image::WorkingImage;
use greycard_gpu::{Context, LensBlurDepth};

// The picture's bounds against the reference's, as fractions of its
// peak (about 3 with the scenes' glints): about ten times the worst
// over every case measured on an RTX 5070 Ti on 2026-12-12 (mean
// 2.2e-8, 99.9th percentile 3.5e-6, largest 6.5e-5 of the peak; the
// tests print theirs). Lavapipe, whose arithmetic is the CPU's,
// measures all but nothing.

/// The mean absolute difference.
const MEAN_OF_PEAK: f64 = 2e-7;
/// The 99.9th percentile of the absolute difference.
const P999_OF_PEAK: f32 = 5e-5;
/// The largest absolute difference: the 0.1% past the percentile are
/// not to be arbitrarily wrong.
const MOST_OF_PEAK: f32 = 1e-3;

/// How far the GPU may put a sample the reference returns as it was.
/// In focus with nothing in front the op returns the pixel itself, on
/// both: 1e-5 of the value (1e-3 at least) leaves room for a circle of
/// confusion a device puts a few ULP off where the alpha leaves 1. Seen through the background
/// (alpha `a` under 1) the op returns `me + (1 - a) (blurred - bg)`, and
/// the reference keeps the pixel only where `blurred - bg` cancels to 0.
/// Both are the background's level, not the pixel's: next to a 1e30
/// sample held to the ceiling, `bg` is in the thousands, where one ULP
/// of `blurred` is 1.2e-4. So a second term, `8 eps (1 - a) |bg|`: a
/// Radeon RX 7800 XT measured one ULP, 0.6 eps of `bg`, at a pixel of
/// 0.018 by a `bg` of 1651 (issue 601), and the bilinears and the
/// layers laid over each round `blurred` once or twice more. Where `bg`
/// is the picture's level (a few at most) the term is under 3e-6
/// absolute; under a pixel the reference keeps on purpose it is 0.
fn kept_bound(value: f32, alpha: f32, back_part: f32, bg: f32) -> f32 {
    let seen = if alpha < 1.0 && back_part > 0.0 {
        (1.0 - alpha) * bg.abs()
    } else {
        0.0
    };
    1e-5 * value.abs().max(1e-3) + 8.0 * f32::EPSILON * seen
}

fn context() -> Option<Context> {
    match Context::own() {
        Ok(c) => Some(c),
        Err(e) => {
            require_gpu(&format!("the GPU lens blur has nothing to run on ({e})"));
            eprintln!("SKIPPED: the GPU lens blur has nothing to run on ({e})");
            println!("SKIPPED: the GPU lens blur has nothing to run on ({e})");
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

/// A scene: a textured ground, a pale subject, lamps past the clip,
/// and glints.
fn scene(w: usize, h: usize, seed: u64) -> WorkingImage {
    let mut r = Rng::new(seed, 13);
    let mut image = WorkingImage::new(w, h);
    let (cx, cy, rad) = (w as f32 * 0.45, h as f32 * 0.5, w.min(h) as f32 * 0.3);
    for (i, px) in image.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        let (x, y) = ((i % w) as f32, (i / w) as f32);
        let t = r.range(0.02, 0.3);
        *px = if (x - cx).powi(2) + (y - cy).powi(2) < rad * rad {
            [0.6 + 0.1 * t, 0.4, 0.3 * t]
        } else {
            [t * r.range(0.8, 1.2), t, t * r.range(0.6, 1.1)]
        };
        if r.chance(0.003) {
            *px = [r.range(0.9, 3.0); 3];
        }
    }
    image
}

/// Its disparity: the subject at 0.6, a ground receding from 0.9 at the
/// bottom to 0.15 at the top, a near branch across a corner, sky in the
/// top tenth.
fn depth(w: usize, h: usize) -> Vec<f32> {
    let (cx, cy, rad) = (w as f32 * 0.45, h as f32 * 0.5, w.min(h) as f32 * 0.3);
    (0..w * h)
        .map(|i| {
            let (x, y) = ((i % w) as f32, (i / w) as f32);
            if (x - cx).powi(2) + (y - cy).powi(2) < rad * rad {
                0.6
            } else if x + y < w.min(h) as f32 * 0.2 {
                1.0
            } else if y < h as f32 * 0.1 {
                0.0
            } else {
                0.15 + 0.75 * y / h as f32
            }
        })
        .collect()
}

/// The GPU's picture against the reference's: the same samples not a
/// number (by their bits), the rest within the bounds of the module's
/// header; the picture's peak.
fn compare(
    ctx: &Context,
    what: &str,
    image: &WorkingImage,
    q: &[f32],
    focus: &Focus,
    blur: &Blur,
) -> f32 {
    let cpu = op::lens_blur(image, q, None, focus, blur);
    let gpu = ctx
        .lens_blur_image(image, q, focus, blur, None)
        .unwrap_or_else(|e| panic!("{what}: {e}"));
    assert_eq!((gpu.width, gpu.height), (cpu.width, cpu.height), "{what}");
    check(what, image, q, focus, &cpu, &gpu)
}

/// The GPU's picture against the reference's, `q` and `focus` the ones
/// both were made with (for the reference's planes, which
/// [`kept_bound`] reads).
fn check(
    what: &str,
    image: &WorkingImage,
    q: &[f32],
    focus: &Focus,
    cpu: &WorkingImage,
    gpu: &WorkingImage,
) -> f32 {
    let prepared = op::prepare(image, q, None, focus);
    let peak = cpu
        .data
        .iter()
        .filter(|v| v.abs() <= op::CEILING)
        .fold(0.0f32, |m, v| m.max(v.abs()))
        .max(1e-6);
    let mut diffs = Vec::with_capacity(cpu.data.len());
    let mut kept_worst = 0.0f32;
    for (i, (&a, &b)) in cpu.data.iter().zip(&gpu.data).enumerate() {
        if !a.is_finite() || !b.is_finite() {
            assert!(
                a.is_nan() && b.is_nan() || a == b,
                "{what}: sample {i} is {a} on the CPU and {b} on the GPU"
            );
            continue;
        }
        let d = (a - b).abs();
        diffs.push(d);
        // A sample the reference returns as it was.
        if a.to_bits() == image.data[i].to_bits() {
            let (alpha, _, back_part) = prepared.parts_at(i / 3);
            let bound = kept_bound(a, alpha, back_part, prepared.planes_at(i / 3).0[i % 3]);
            kept_worst = kept_worst.max(d / bound);
            assert!(
                d <= bound,
                "{what}: kept sample {i} is {a} on the CPU and {b} on the GPU (bound {bound:.2e})"
            );
        }
    }
    let mean = diffs.iter().map(|&d| d as f64).sum::<f64>() / diffs.len().max(1) as f64;
    diffs.sort_by(f32::total_cmp);
    let p999 = diffs
        .get(((diffs.len() as f64 * 0.999) as usize).min(diffs.len().saturating_sub(1)))
        .copied()
        .unwrap_or(0.0);
    let most = diffs.last().copied().unwrap_or(0.0);
    println!(
        "{what}: mean {:.2e}, 99.9th {:.2e}, most {most:.2e} of a peak {peak:.3} \
         ({:.1e}, {:.1e}, {:.1e} of it); kept samples within {kept_worst:.2} of their bound",
        mean,
        p999,
        mean / peak as f64,
        p999 / peak,
        most / peak,
    );
    assert!(
        mean <= MEAN_OF_PEAK * peak as f64,
        "{what}: mean difference {mean:.3e} of a peak {peak}"
    );
    assert!(
        p999 <= P999_OF_PEAK * peak,
        "{what}: 99.9th percentile {p999:.3e} of a peak {peak}"
    );
    assert!(
        most <= MOST_OF_PEAK * peak,
        "{what}: largest difference {most:.3e} of a peak {peak}"
    );
    peak
}

fn settings(w: usize, h: usize, amount: f32, boost: f32) -> (Focus, Blur) {
    (
        Focus {
            disparity: 0.6,
            range: 0.1,
        },
        Blur {
            radius: op::radius(amount, w, h),
            boost,
            clip: 1.0,
        },
    )
}

/// A scene at 300 by 200 with a subject, a receding ground, a near
/// branch, sky, and lamps, at Amount 100 with Boost.
#[test]
fn a_scene_matches_the_reference() {
    let Some(ctx) = context() else {
        return;
    };
    let (w, h) = (300, 200);
    let image = scene(w, h, 1);
    let q = depth(w, h);
    let (focus, blur) = settings(w, h, 100.0, 0.5);
    let peak = compare(&ctx, "scene", &image, &q, &focus, &blur);
    assert!(peak > 1.0);
    // Not a picture left as it was.
    let moved = op::lens_blur(&image, &q, None, &focus, &blur)
        .data
        .iter()
        .zip(&image.data)
        .filter(|(a, b)| (*a - *b).abs() > 1e-3)
        .count();
    assert!(moved > image.data.len() / 4, "{moved}");
}

#[derive(Debug)]
struct Drawn {
    width: usize,
    height: usize,
    seed: u64,
    amount: f32,
    boost: f32,
    clip: f32,
    focus: f32,
    range: f32,
    depth: u8,
}

fn draw(r: &mut Rng) -> Drawn {
    let thin = r.chance(0.15);
    let (width, height) = if thin {
        if r.chance(0.5) {
            (r.between(1, 3), r.between(1, 400))
        } else {
            (r.between(1, 400), r.between(1, 3))
        }
    } else {
        (r.between(1, 420), r.between(1, 300))
    };
    Drawn {
        width,
        height,
        seed: r.next(),
        amount: r.slider(0.0, 100.0),
        boost: r.slider(0.0, 1.0),
        clip: r.range(0.5, 4.0),
        focus: r.range(0.05, 1.0),
        range: r.slider(0.0, 0.6),
        depth: r.below(3) as u8,
    }
}

/// A disparity of the drawn kind: the scene's, a noise of steps, or a
/// smooth slope.
fn drawn_depth(d: &Drawn) -> Vec<f32> {
    let (w, h) = (d.width, d.height);
    match d.depth {
        0 => depth(w, h),
        1 => {
            let mut r = Rng::new(d.seed, 3);
            let cells: Vec<f32> = (0..64).map(|_| r.range(0.0, 1.0)).collect();
            (0..w * h)
                .map(|i| cells[((i % w) * 8 / w.max(1)) + 8 * ((i / w) * 8 / h.max(1))])
                .collect()
        }
        _ => (0..w * h)
            .map(|i| 0.05 + 0.95 * ((i % w) + (i / w)) as f32 / (w + h) as f32)
            .collect(),
    }
}

/// Random sizes (a pixel, a row or a column, sides off every multiple
/// of every step), scenes, depths, and settings, held to [`compare`].
#[test]
fn the_gpu_lens_blur_is_the_reference_over_random_settings() {
    let Some(ctx) = context() else {
        return;
    };
    let device = ctx.device().adapter_info().name;
    Sweep::from_env(24).run("lens blur", &device, draw, |what, d| {
        let image = scene(d.width, d.height, d.seed);
        let q = drawn_depth(d);
        let focus = Focus {
            disparity: d.focus,
            range: d.range,
        };
        let blur = Blur {
            radius: op::radius(d.amount, d.width, d.height),
            boost: d.boost,
            clip: d.clip,
        };
        compare(&ctx, what, &image, &q, &focus, &blur);
    });
}

/// A step in depth with the focus on its near side: the GPU's picture is
/// the reference's, and the in-focus side is the picture's own to the
/// bit, there as on the CPU.
#[test]
fn a_depth_step_matches_the_reference() {
    let Some(ctx) = context() else {
        return;
    };
    let (w, h) = (240, 120);
    let image = scene(w, h, 7);
    let q: Vec<f32> = (0..w * h)
        .map(|i| if i % w < 120 { 0.8 } else { 0.1 })
        .collect();
    let focus = Focus {
        disparity: 0.8,
        range: 0.05,
    };
    let blur = Blur {
        radius: op::radius(100.0, w, h),
        boost: 0.0,
        clip: 1.0,
    };
    compare(&ctx, "depth step", &image, &q, &focus, &blur);
    let gpu = ctx
        .lens_blur_image(&image, &q, &focus, &blur, None)
        .unwrap();
    for y in 0..h {
        for x in 0..100 {
            let i = (y * w + x) * 3;
            assert_eq!(
                gpu.data[i..i + 3]
                    .iter()
                    .map(|v| v.to_bits())
                    .collect::<Vec<_>>(),
                image.data[i..i + 3]
                    .iter()
                    .map(|v| v.to_bits())
                    .collect::<Vec<_>>(),
                "({x}, {y})"
            );
        }
    }
}

/// A lamp just behind an in-focus edge stays behind it on the GPU, as on
/// the CPU: the edge's in-focus side shows none of its light. In front
/// of the edge, its light spills over.
#[test]
fn a_light_behind_an_in_focus_edge_is_hidden_and_one_in_front_spills() {
    let Some(ctx) = context() else {
        return;
    };
    let (w, h) = (600, 100);
    let edge = 300;
    for front in [false, true] {
        let mut image = WorkingImage::new(w, h);
        for px in image.data.as_chunks_mut::<3>().0 {
            *px = [0.1, 0.1, 0.1];
        }
        let lamp = (edge + 3, 50);
        for y in lamp.1 - 1..=lamp.1 + 1 {
            for x in lamp.0 - 1..=lamp.0 + 1 {
                let i = (y * w + x) * 3;
                image.data[i..i + 3].copy_from_slice(&[8.0, 8.0, 8.0]);
            }
        }
        let lamp_q = if front { 1.0 } else { 0.1 };
        let q: Vec<f32> = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                if x.abs_diff(lamp.0) <= 1 && y.abs_diff(lamp.1) <= 1 {
                    lamp_q
                } else if x < edge {
                    0.5
                } else {
                    0.1
                }
            })
            .collect();
        let focus = Focus {
            disparity: 0.5,
            range: 0.05,
        };
        let blur = Blur {
            radius: op::radius(100.0, w, h),
            boost: 0.5,
            clip: 1.0,
        };
        let what = if front {
            "lamp in front"
        } else {
            "lamp behind"
        };
        compare(&ctx, what, &image, &q, &focus, &blur);
        let gpu = ctx
            .lens_blur_image(&image, &q, &focus, &blur, None)
            .unwrap();
        let near_edge = (gpu.data[(50 * w + edge - 2) * 3] - 0.1).abs();
        if front {
            assert!(near_edge > 1e-2, "{what}: {near_edge}");
        } else {
            assert!(near_edge < 1e-6, "{what}: {near_edge}");
        }
    }
}

/// Amount 0, or a frame so small no bin's disc reaches half a pixel, is
/// the picture to the bit, values that are not numbers and all: by the
/// whole op, which turns it away before the device, and by the apply
/// from planes made, which a caller holding planes reaches directly.
#[test]
fn amount_zero_is_the_picture_to_the_bit() {
    let Some(ctx) = context() else {
        return;
    };
    for (w, h, amount) in [(120usize, 80usize, 0.0f32), (16, 12, 100.0), (120, 80, 0.1)] {
        let mut image = scene(w, h, 3);
        image.data[5] = f32::NAN;
        image.data[7] = f32::NEG_INFINITY;
        let q = depth(w, h);
        let (focus, blur) = settings(w, h, amount, 0.5);
        assert!(
            op::BINS.iter().all(|b| blur.radius * b.abs() < 0.5),
            "{w}x{h} at {amount} blurs nothing"
        );
        let same = |out: &WorkingImage| {
            out.data
                .iter()
                .zip(&image.data)
                .all(|(a, b)| a.to_bits() == b.to_bits())
        };
        let whole = ctx
            .lens_blur_image(&image, &q, &focus, &blur, None)
            .unwrap();
        assert!(same(&whole), "{w}x{h} at {amount}");
        let uploaded = ctx.upload(&image).unwrap();
        let planes = ctx
            .lens_blur_prepare(&uploaded, &image, LensBlurDepth::Full(&q), &focus)
            .unwrap();
        for rows in [h, 5] {
            let applied = ctx
                .lens_blur_apply(&uploaded, &planes, &blur, rows)
                .unwrap();
            assert!(
                same(&applied),
                "{w}x{h} at {amount} from planes by {rows} rows"
            );
        }
    }
}

/// Samples that are not numbers, infinite, or negative, in the picture
/// and in the depth: the GPU's picture is the reference's, the samples
/// not a number the same ones.
#[test]
fn nan_infinite_and_negative_samples_match_the_reference() {
    let Some(ctx) = context() else {
        return;
    };
    let (w, h) = (160, 120);
    let mut image = scene(w, h, 5);
    let mut q = depth(w, h);
    let mut r = Rng::new(5, 1);
    let odd = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -0.5, -0.0, 1e30];
    for _ in 0..200 {
        let i = r.below(image.data.len());
        image.data[i] = r.pick(&odd);
        let j = r.below(q.len());
        q[j] = r.pick(&odd);
    }
    let focus = Focus {
        disparity: 0.6,
        range: 0.1,
    };
    for boost in [0.0, 0.8] {
        let blur = Blur {
            radius: op::radius(80.0, w, h),
            boost,
            clip: 1.0,
        };
        compare(
            &ctx,
            &format!("odd samples, boost {boost}"),
            &image,
            &q,
            &focus,
            &blur,
        );
    }
    // A focus or a range that is not a number, and settings past their
    // ends.
    for (focus, blur) in [
        (
            Focus {
                disparity: f32::NAN,
                range: 0.1,
            },
            Blur {
                radius: 5.0,
                boost: 0.5,
                clip: 1.0,
            },
        ),
        (
            Focus {
                disparity: 0.5,
                range: f32::NAN,
            },
            Blur {
                radius: f32::INFINITY,
                boost: 7.0,
                clip: f32::NAN,
            },
        ),
        (
            Focus {
                disparity: -1.0,
                range: 9.0,
            },
            Blur {
                radius: 3.0,
                boost: -1.0,
                clip: -1.0,
            },
        ),
    ] {
        compare(
            &ctx,
            &format!("{focus:?} {blur:?}"),
            &image,
            &q,
            &focus,
            &blur,
        );
    }
}

/// By strips of rows the GPU's picture is its whole picture to the bit,
/// at steps of 1, 2, and 3 and strips a multiple of none of them, with
/// Boost's crowd read across the strips' edges.
#[test]
fn by_strips_the_gpu_blur_is_its_whole_to_the_bit() {
    let Some(ctx) = context() else {
        return;
    };
    for (w, h, rows) in [(1200usize, 160usize, 37usize), (301, 203, 50), (90, 400, 1)] {
        let image = scene(w, h, 11);
        let q = depth(w, h);
        let (focus, blur) = settings(w, h, 100.0, 0.6);
        let whole = ctx
            .lens_blur_image(&image, &q, &focus, &blur, None)
            .unwrap();
        let strips = ctx
            .lens_blur_image(&image, &q, &focus, &blur, Some(rows))
            .unwrap();
        assert!(
            whole
                .data
                .iter()
                .zip(&strips.data)
                .all(|(a, b)| a.to_bits() == b.to_bits()),
            "{w}x{h} by {rows} rows"
        );
        if rows == 37 {
            check(
                "strips at 1200 wide",
                &image,
                &q,
                &focus,
                &op::lens_blur(&image, &q, None, &focus, &blur),
                &strips,
            );
        }
    }
}

/// Sides off every multiple of the layers' steps, and frames of one row,
/// one column, and one pixel.
#[test]
fn odd_sizes_and_single_rows_and_columns_match_the_reference() {
    let Some(ctx) = context() else {
        return;
    };
    for (w, h) in [
        (1201usize, 157usize),
        (1, 300),
        (300, 1),
        (1, 1),
        (2, 777),
        (641, 3),
    ] {
        let image = scene(w, h, 17);
        let q = depth(w, h);
        let (focus, blur) = settings(w, h, 100.0, 0.4);
        compare(&ctx, &format!("{w}x{h}"), &image, &q, &focus, &blur);
    }
}

/// Steps a real frame takes: long strips at Amount 100, whose discs
/// are gathered on grids taken down by 6 to 22, as a 24 to 100 MP frame
/// gathers them (the random sweep and the scenes above reach 3 at most).
/// So short in height (or narrow) that the taken-down grid is a few
/// texels, under the disc's reach, so the edge's mirror wraps it several
/// times. By
/// strips too, Boost's crowd across their edges.
#[test]
fn real_size_steps_match_the_reference() {
    let Some(ctx) = context() else {
        return;
    };
    for (w, h, rows) in [
        (5400usize, 64usize, Some(13usize)),
        (5400, 16, None),
        (11700, 24, Some(7)),
        (16, 5400, Some(1000)),
    ] {
        let image = scene(w, h, 23);
        let q = depth(w, h);
        let (focus, blur) = settings(w, h, 100.0, 0.5);
        let front = op::step_of(blur.radius * op::BINS[op::BINS.len() - 1]);
        let back = op::step_of(blur.radius * op::BINS[0].abs());
        let reach = (blur.radius * op::BINS[op::BINS.len() - 1] / front as f32 + 0.5) as usize;
        let short = w.min(h).div_ceil(front);
        println!(
            "{w}x{h}: steps {front} in front, {back} behind; front grid {short} across, reach {reach}"
        );
        assert!(front >= 11 && back >= 6, "{w}x{h}: steps {front}, {back}");
        assert!(short < reach, "{w}x{h}: the mirror wraps");
        let what = format!("{w}x{h} at steps {front} and {back}");
        let cpu = op::lens_blur(&image, &q, None, &focus, &blur);
        let whole = ctx
            .lens_blur_image(&image, &q, &focus, &blur, None)
            .unwrap_or_else(|e| panic!("{what}: {e}"));
        check(&what, &image, &q, &focus, &cpu, &whole);
        if let Some(rows) = rows {
            let strips = ctx
                .lens_blur_image(&image, &q, &focus, &blur, Some(rows))
                .unwrap_or_else(|e| panic!("{what}: {e}"));
            assert!(
                whole
                    .data
                    .iter()
                    .zip(&strips.data)
                    .all(|(a, b)| a.to_bits() == b.to_bits()),
                "{what} by {rows} rows"
            );
        }
    }
}

/// A frame so wide its row sums would pass the device's side is turned
/// away before anything is made for it (no scope is entered, so the
/// test's out-of-memory seam fails nothing); the widest it takes blurs
/// to the reference's picture.
#[test]
fn a_frame_too_wide_for_its_row_sums_is_refused_before_the_prepare() {
    let Some(ctx) = context() else {
        return;
    };
    let max = ctx.device().limits().max_texture_dimension_2d as usize;
    let h = 2;
    let (focus, _) = settings(max, h, 100.0, 0.5);
    ctx.fail_memory_from(Some(1));
    for w in [max - 40, max] {
        let image = scene(w, h, 29);
        let q = depth(w, h);
        let (_, blur) = settings(w, h, 100.0, 0.5);
        let refused = ctx.lens_blur_image(&image, &q, &focus, &blur, None);
        assert!(
            matches!(refused, Err(greycard_gpu::Error::Unsupported(_))),
            "{w} wide: {refused:?}"
        );
        assert!(ctx.lens_blur_fits(w, h).is_err(), "{w} wide");
    }
    assert_eq!(ctx.memory_failures(), 0, "nothing was made");
    ctx.fail_memory_from(None);
    // The widest taken: an unreduced disc's sums reach its side.
    let mut w = max - 40;
    while ctx.lens_blur_fits(w, h).is_err() {
        w -= 1;
    }
    let image = scene(w, h, 29);
    let q = depth(w, h);
    let (_, blur) = settings(w, h, 100.0, 0.5);
    compare(
        &ctx,
        &format!("{w} wide of {max}"),
        &image,
        &q,
        &focus,
        &blur,
    );
}

/// The kept planes against the reference's: the circle of confusion
/// within 1e-6, the background, its depth, and what the front hides
/// within one half-float step and the bounds below.
#[test]
fn the_kept_planes_are_the_references() {
    let Some(ctx) = context() else {
        return;
    };
    for (w, h, seed) in [(300usize, 200usize, 1u64), (77, 301, 2), (5, 3, 3)] {
        let image = scene(w, h, seed);
        let q = depth(w, h);
        let focus = Focus {
            disparity: 0.6,
            range: 0.1,
        };
        let prepared = op::prepare(&image, &q, None, &focus);
        let uploaded = ctx.upload(&image).unwrap();
        let planes = ctx
            .lens_blur_prepare(&uploaded, &image, LensBlurDepth::Full(&q), &focus)
            .unwrap();
        let (bg, under, coc) = ctx.lens_blur_planes(&planes).unwrap();
        let half_step = |v: f32| {
            let h = half::f16::from_f32(v.abs());
            half::f16::from_bits(h.to_bits() + 1).to_f32() - h.to_f32()
        };
        // The picture's level, which the background's bound is read
        // against.
        let peak = image
            .data
            .iter()
            .filter(|v| v.is_finite())
            .fold(0.0f32, |m, v| m.max(v.abs()));
        let (mut worst_bg, mut worst_rest, mut worst_coc) = (0.0f32, 0.0f32, 0.0f32);
        for i in 0..w * h {
            // The circle of confusion is `(q - q_f) / q_f` through the
            // hinge (`|d| - range` past its corner) over the hinge at 1:
            // two divisions WGSL lets be off by 2.5 ULP each, and two
            // subtractions that cancel near the focus and at the
            // hinge's corner, where one ULP of an operand is many of the
            // result. So an absolute term for the cancellation, 3e-7,
            // and five ULP of the value for the divisions: an RTX 5070
            // Ti measured 1.19e-7 at worst (at 77x301, 2026-12-12), and
            // lavapipe's is the CPU's to the bit.
            let d = (coc[i] - prepared.coc[i]).abs();
            worst_coc = worst_coc.max(d);
            assert!(
                d <= 3e-7 + 5.0 * f32::EPSILON * prepared.coc[i].abs(),
                "{w}x{h}: coc at {i}, {} against {} ({d:.1e})",
                coc[i],
                prepared.coc[i]
            );
            let (b, bc, u) = prepared.planes_at(i);
            let ours = [
                bg[i][0],
                bg[i][1],
                bg[i][2],
                bg[i][3],
                under[i][0],
                under[i][1],
                under[i][2],
                under[i][3],
            ];
            let theirs = [b[0], b[1], b[2], bc, u[0], u[1], u[2], u[3]];
            for (k, (a, t)) in ours.iter().zip(&theirs).enumerate() {
                let d = (a - t).abs();
                if k < 3 {
                    worst_bg = worst_bg.max(d);
                } else {
                    worst_rest = worst_rest.max(d);
                }
                // The background's color is the foreground estimate's B,
                // a 2 by 2 solve whose determinant `D (a0^2 + a1^2) +
                // D^2` (D the four neighbors' weights, 4e-5 on a flat
                // alpha) cancels `a0^2 a1^2` to about 2e-5 where the
                // alpha is a half: a condition of `a0^2 a1^2 / det`, up
                // to 3125 there. Each rounding a fused multiply-add
                // skips (the diagonal's two sums, the determinant's
                // product, the right sides' neighbor sums) moves F and B
                // by up to 3125 * 2^-24 = 1.9e-4 of the solve's scale
                // `|F| + |B|`, and some five of them 1e-3 of it at
                // worst, which
                // at a half is `|B| + 2 |I|` (both clamped non-negative,
                // `I = (F + B) / 2`); off a half the condition falls
                // faster than F grows. The fills carry B from other
                // pixels, as averages of non-negative values, so the
                // error a pixel holds is a share of its sources'
                // levels, not its own: next to a dark pixel a bright
                // one's. The fills reach across the frame (the
                // pyramid's top is one texel), so the level is the
                // picture's peak, not a neighborhood's. An RTX 5070 Ti
                // measured 1.22e-4 at worst at a peak near 3
                // (2026-12-12), far inside that derivation's worst, so
                // the factor is 2e-4, about ten times the card's (1.2e-3
                // at a peak of 3): a solve gone wrong on a dark pixel
                // does not pass. The rest are the picture and the circle
                // of confusion averaged through the pyramid: the card
                // measured 2.44e-4, one half-float step at a quarter,
                // which a stored half may flip by at any value; past
                // that step, 2e-4 of the value.
                let bound = if k < 3 {
                    half_step(*t) + 2e-4 * (t.abs() + 2.0 * peak)
                } else {
                    half_step(*t) + 2e-4 * t.abs()
                };
                assert!(d <= bound, "{w}x{h}: plane {k} at {i}: {a} against {t}");
            }
        }
        println!(
            "{w}x{h}: the background within {worst_bg:.2e} of a picture's peak {peak:.3}, its \
             depth and what the front hides within {worst_rest:.2e}, the circle of confusion \
             within {worst_coc:.2e}"
        );
    }
}

/// The depth's upsample on the device against `depth_edge`'s, which
/// differ only by the device's `exp` and `log`: within 2e-5 of the
/// disparity's range of 1. WGSL lets `log` be off by 2^-21 absolute
/// and `exp` by 3 + 2|x| ULP, and the range weight
/// `exp(-r2 / (2 * 0.12^2))` multiplies an error in a guide's log luma
/// by about 35 before it reaches a tap's weight: about 1.7e-5 on a card
/// that uses the whole allowance. An RTX 5070 Ti measured 3.6e-6 at
/// most (2026-12-12), lavapipe, whose `exp` and `log` are nearly the
/// CPU's, a few 1e-6; the bound is over the derived worst, about five
/// times the card's.
#[test]
fn the_upsample_is_the_references() {
    let Some(ctx) = context() else {
        return;
    };
    for (w, h, qw, qh, seed) in [
        (360usize, 240usize, 30usize, 20usize, 1u64),
        (101, 67, 13, 9, 2),
        (1, 50, 1, 7, 3),
        (64, 1, 9, 1, 4),
    ] {
        let mut image = scene(w, h, seed);
        image.data[0] = f32::NAN;
        let mut r = Rng::new(seed, 9);
        let mut q: Vec<f32> = (0..qw * qh).map(|_| r.range(0.0, 1.0)).collect();
        q[0] = f32::NAN;
        let p = EdgeParams::default();
        let cpu = depth_edge::disparity(&q, (qw, qh), &image, &p).unwrap();
        let gpu = ctx.depth_upsample(&image, &q, (qw, qh), &p).unwrap();
        let worst = cpu
            .iter()
            .zip(&gpu)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        println!("{w}x{h} from {qw}x{qh}: within {worst:.2e}");
        assert!(worst <= 2e-5, "{w}x{h}: {worst}");
    }
}

/// The whole op from the model's low-resolution depth, upsampled on
/// the device, against the reference's upsample and blur.
#[test]
fn from_the_models_depth_the_blur_matches_the_reference() {
    let Some(ctx) = context() else {
        return;
    };
    let (w, h, qw, qh) = (360usize, 240usize, 45usize, 30usize);
    let image = scene(w, h, 21);
    let low: Vec<f32> = (0..qw * qh)
        .map(|i| {
            let (x, y) = ((i % qw) * w / qw, (i / qw) * h / qh);
            depth(w, h)[y * w + x]
        })
        .collect();
    let p = EdgeParams::default();
    let q = depth_edge::disparity(&low, (qw, qh), &image, &p).unwrap();
    let (focus, blur) = settings(w, h, 90.0, 0.5);
    let cpu = op::lens_blur(&image, &q, None, &focus, &blur);
    let gpu = ctx
        .lens_blur_of(
            &image,
            LensBlurDepth::Low {
                q: &low,
                size: (qw, qh),
                params: p,
            },
            &focus,
            &blur,
            None,
        )
        .unwrap();
    check("from the model's depth", &image, &q, &focus, &cpu, &gpu);
}

/// The lens blur's dispatches cut into bands of one row of workgroups,
/// each its own submission, give the planes and the picture of the
/// dispatches left whole to the bit: from the model's depth (the
/// upsample) with Boost's crowd, whole and by strips.
#[test]
fn banded_dispatches_are_the_whole_to_the_bit() {
    let Some(ctx) = context() else {
        return;
    };
    let (w, h, qw, qh) = (301usize, 203usize, 43usize, 29usize);
    let image = scene(w, h, 23);
    let low: Vec<f32> = (0..qw * qh)
        .map(|i| {
            let (x, y) = ((i % qw) * w / qw, (i / qw) * h / qh);
            depth(w, h)[y * w + x]
        })
        .collect();
    let (focus, blur) = settings(w, h, 100.0, 0.6);
    let depth = || LensBlurDepth::Low {
        q: &low,
        size: (qw, qh),
        params: EdgeParams::default(),
    };
    let run = |rows: u32, strips: Option<usize>| {
        ctx.lens_blur_rows_a_submission(Some(rows));
        let _ = ctx.take_lens_blur_run();
        let uploaded = ctx.upload(&image).unwrap();
        let planes = ctx
            .lens_blur_prepare(&uploaded, &image, depth(), &focus)
            .unwrap();
        let kept = ctx.lens_blur_planes(&planes).unwrap();
        let out = ctx
            .lens_blur_apply(&uploaded, &planes, &blur, strips.unwrap_or(h))
            .unwrap();
        ctx.lens_blur_rows_a_submission(None);
        (kept, out, ctx.take_lens_blur_run().submits)
    };
    let bits = |v: &[f32]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
    let flat = |v: &[[f32; 4]]| v.iter().flatten().map(|x| x.to_bits()).collect::<Vec<_>>();
    let (whole_planes, whole, whole_submits) = run(u32::MAX, None);
    for strips in [None, Some(50)] {
        let (planes, banded, submits) = run(1, strips);
        assert!(
            submits > whole_submits,
            "{submits} submissions banded, {whole_submits} whole"
        );
        assert_eq!(flat(&planes.0), flat(&whole_planes.0), "the background");
        assert_eq!(flat(&planes.1), flat(&whole_planes.1), "under the front");
        assert_eq!(
            bits(&planes.2),
            bits(&whole_planes.2),
            "the circle of confusion"
        );
        assert_eq!(
            bits(&banded.data),
            bits(&whole.data),
            "by strips {strips:?}"
        );
    }
}

/// A large frame (8000 by 6000) as the engine runs it, from a 504 px
/// depth, by its 12 MP strips: the paced submissions, none waited for
/// longer than [`PACED_LONGEST`], where a dispatch over the whole frame
/// runs for seconds on lavapipe. Slow on lavapipe (minutes): `cargo
/// test -p greycard-gpu --test lens_blur a_large_frame -- --ignored
/// --nocapture`.
#[test]
#[ignore]
fn a_large_frame_is_paced() {
    let Some(ctx) = context() else {
        return;
    };
    let (w, h) = (8000usize, 6000usize);
    let image = scene(w, h, 9);
    let (qw, qh) = (504, 504 * h / w);
    let low: Vec<f32> = (0..qw * qh)
        .map(|i| {
            let (x, y) = ((i % qw) as f32 / qw as f32, (i / qw) as f32 / qh as f32);
            if (x - 0.45).powi(2) + (y - 0.5).powi(2) < 0.04 {
                0.6
            } else {
                0.15 + 0.75 * y
            }
        })
        .collect();
    let (focus, blur) = settings(w, h, 100.0, 0.25);
    let uploaded = ctx.upload(&image).expect("uploads");
    for round in 0..2 {
        let t = std::time::Instant::now();
        let planes = ctx
            .lens_blur_prepare(
                &uploaded,
                &image,
                LensBlurDepth::Low {
                    q: &low,
                    size: (qw, qh),
                    params: EdgeParams::default(),
                },
                &focus,
            )
            .expect("prepares");
        let _ = ctx
            .lens_blur_apply(&uploaded, &planes, &blur, 12_000_000 / w)
            .expect("blurs");
        let run = ctx.take_lens_blur_run();
        println!(
            "{} on {}: round {round} in {:.1} s, {} submissions, the longest {:.0} ms",
            format_args!("{w}x{h}"),
            ctx.name(),
            t.elapsed().as_secs_f64(),
            run.submits,
            run.longest.as_secs_f64() * 1e3
        );
        assert!(run.submits > 1, "{run:?}");
        assert!(run.longest <= PACED_LONGEST, "{run:?}");
    }
    // For the record, each dispatch whole, alone in its submission.
    ctx.lens_blur_rows_a_submission(Some(u32::MAX));
    let planes = ctx
        .lens_blur_prepare(
            &uploaded,
            &image,
            LensBlurDepth::Low {
                q: &low,
                size: (qw, qh),
                params: EdgeParams::default(),
            },
            &focus,
        )
        .expect("prepares");
    let _ = ctx
        .lens_blur_apply(&uploaded, &planes, &blur, 12_000_000 / w)
        .expect("blurs");
    ctx.lens_blur_rows_a_submission(None);
    println!(
        "each dispatch whole: the longest {:.0} ms",
        ctx.take_lens_blur_run().longest.as_secs_f64() * 1e3
    );
}

/// What pacing costs a fast card: a 6000 by 4000 frame as the engine
/// runs it, four times in one context with pacing as shipped (its
/// rates start cold) and four in a fresh one with every dispatch whole,
/// each run's wall time, submissions, and waits printed. Run on the
/// card: `cargo test --release -p greycard-gpu --test lens_blur
/// pacing_cost -- --ignored --nocapture`.
#[test]
#[ignore]
fn pacing_cost() {
    let (w, h) = (6000usize, 4000usize);
    let image = scene(w, h, 9);
    let (qw, qh) = (504, 504 * h / w);
    let low: Vec<f32> = (0..qw * qh)
        .map(|i| {
            let (x, y) = ((i % qw) as f32 / qw as f32, (i / qw) as f32 / qh as f32);
            if (x - 0.45).powi(2) + (y - 0.5).powi(2) < 0.04 {
                0.6
            } else {
                0.15 + 0.75 * y
            }
        })
        .collect();
    let (focus, blur) = settings(w, h, 100.0, 0.25);
    for (mode, forced) in [("paced", None), ("whole", Some(u32::MAX))] {
        let Some(ctx) = context() else {
            return;
        };
        ctx.lens_blur_rows_a_submission(forced);
        let uploaded = ctx.upload(&image).expect("uploads");
        ctx.device()
            .poll(greycard_gpu::wgpu::PollType::wait_indefinitely())
            .expect("the upload lands");
        let _ = ctx.take_lens_blur_run();
        for round in 0..4 {
            let t = std::time::Instant::now();
            let planes = ctx
                .lens_blur_prepare(
                    &uploaded,
                    &image,
                    LensBlurDepth::Low {
                        q: &low,
                        size: (qw, qh),
                        params: EdgeParams::default(),
                    },
                    &focus,
                )
                .expect("prepares");
            let _ = ctx
                .lens_blur_apply(&uploaded, &planes, &blur, 12_000_000 / w)
                .expect("blurs");
            let run = ctx.take_lens_blur_run();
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
/// frames' tests: eight times [`greycard_gpu::SUBMIT_BUDGET`], room for
/// a machine whose load changes between a submission measured and the
/// next, where a whole dispatch of the frame takes seconds on lavapipe.
const PACED_LONGEST: std::time::Duration = std::time::Duration::from_secs(2);

/// The stage's time on whatever device the environment gives, at 24,
/// 45, and 100 MP (`GREYCARD_LENS_BLUR_MP=24,45` picks some): the
/// prepare (the upsample from a 504 px depth included) and the blur at
/// two Amounts, each with its read back. Run by hand, in release:
/// `cargo test --release -p greycard-gpu --test lens_blur timing -- --ignored --nocapture`.
/// On lavapipe a functional check, not a measure of a card.
#[test]
#[ignore]
fn timing() {
    let Some(ctx) = context() else {
        return;
    };
    println!("on {}", ctx.name());
    let wanted = std::env::var("GREYCARD_LENS_BLUR_MP").unwrap_or_else(|_| "24,45,100".into());
    let sizes = [
        (24, (6000usize, 4000usize)),
        (45, (8256, 5504)),
        (100, (11648, 8736)),
    ];
    for (_, (w, h)) in sizes
        .into_iter()
        .filter(|(mp, _)| wanted.split(',').any(|v| v.trim() == mp.to_string()))
    {
        let image = scene(w, h, 9);
        let (qw, qh) = (504, 504 * h / w);
        let low: Vec<f32> = (0..qw * qh)
            .map(|i| {
                let (x, y) = ((i % qw) as f32 / qw as f32, (i / qw) as f32 / qh as f32);
                if (x - 0.45).powi(2) + (y - 0.5).powi(2) < 0.04 {
                    0.6
                } else {
                    0.15 + 0.75 * y
                }
            })
            .collect();
        let focus = Focus {
            disparity: 0.6,
            range: 0.1,
        };
        // The one part kept on the CPU: the guide's footprint means.
        let t = std::time::Instant::now();
        let _ = depth_edge::footprint_means(&image, qw, qh);
        println!(
            "{} MP: the guide's footprint means on the CPU {:.0} ms",
            w * h / 1_000_000,
            t.elapsed().as_secs_f64() * 1e3
        );
        let t = std::time::Instant::now();
        let uploaded = ctx.upload(&image).expect("uploads");
        let upload = t.elapsed().as_secs_f64();
        // Strips of 12 MP past 12 MP, as the engine's stage takes them.
        let rows = (12_000_000 / w).min(h);
        for run in 0..2 {
            let t = std::time::Instant::now();
            let planes = ctx
                .lens_blur_prepare(
                    &uploaded,
                    &image,
                    LensBlurDepth::Low {
                        q: &low,
                        size: (qw, qh),
                        params: EdgeParams::default(),
                    },
                    &focus,
                )
                .expect("prepares");
            let _ = ctx.lens_blur_planes(&planes).map(|p| p.2.len());
            let prepare = t.elapsed().as_secs_f64();
            for amount in [50.0, 100.0] {
                let blur = Blur {
                    radius: op::radius(amount, w, h),
                    boost: 0.25,
                    clip: 1.0,
                };
                let t = std::time::Instant::now();
                let _ = ctx
                    .lens_blur_apply(&uploaded, &planes, &blur, rows)
                    .expect("blurs");
                println!(
                    "{} MP run {run}: upload {:.0} ms, prepare {:.0} ms (with a read back of its planes), \
                     blur at {amount} {:.0} ms with the read back, {} planes MB kept",
                    w * h / 1_000_000,
                    upload * 1e3,
                    prepare * 1e3,
                    t.elapsed().as_secs_f64() * 1e3,
                    planes.bytes() / 1_000_000
                );
            }
        }
    }
}
