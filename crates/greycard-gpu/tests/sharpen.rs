//! The GPU sharpen against its CPU reference, on the same pictures.
//!
//! Without a GPU adapter each test says so and returns; it does not
//! pass in silence. (`cargo test` shows the line with `--nocapture`.)

mod common;

use common::{Rng, Sweep};
use greycard_core::develop::sharpen::{
    self as reference, Radius, SharpenOptions, SharpenStats, Threshold, sharpen_with_mask,
};
use greycard_core::image::WorkingImage;
use greycard_gpu::{Batching, Context, SUBMIT_BUDGET};

fn context() -> Option<Context> {
    match Context::own() {
        Ok(c) => Some(c),
        Err(e) => {
            require_gpu(&format!("the GPU sharpen has nothing to run on ({e})"));
            eprintln!("SKIPPED: the GPU sharpen has nothing to run on ({e})");
            println!("SKIPPED: the GPU sharpen has nothing to run on ({e})");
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

/// A picture with detail in every tile: bars, spots and a color
/// cast, blurred by `sigma`, with a clipped patch and a flat corner.
fn textured(w: usize, h: usize, sigma: f32) -> WorkingImage {
    let mut lum = vec![0f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let bars = if (x / 7 + y / 5) % 2 == 0 { 0.55 } else { 0.08 };
            let spot = if (x * x + y * y) % 97 < 11 { 0.3 } else { 0.0 };
            let flat = if x >= w - 40 && y >= h - 40 {
                0.2
            } else {
                bars + spot
            };
            let hot = if (x / 60) % 5 == 2 && (y / 60) % 4 == 1 {
                3.0
            } else {
                0.0
            };
            lum[y * w + x] = flat + hot;
        }
    }
    blur(&mut lum, w, h, sigma);
    let mut image = WorkingImage::new(w, h);
    let (pixels, _) = image.data.as_chunks_mut::<3>();
    for (i, px) in pixels.iter_mut().enumerate() {
        let (x, y) = (i % w, i / w);
        let v = lum[i];
        let tint = 0.8 + 0.4 * (x as f32 / w as f32);
        px[0] = v * tint;
        px[1] = v;
        px[2] = v * (1.6 - tint) * (0.5 + 0.5 * (y as f32 / h as f32));
    }
    image
}

/// A plain Gaussian blur, for making the pictures.
fn blur(data: &mut [f32], w: usize, h: usize, sigma: f32) {
    let r = (3.0 * sigma).ceil() as isize;
    let k: Vec<f32> = (-r..=r)
        .map(|i| (-(i * i) as f32 / (2.0 * sigma * sigma)).exp())
        .collect();
    let sum: f32 = k.iter().sum();
    let tmp: Vec<f32> = (0..w * h)
        .map(|i| {
            let (x, y) = ((i % w) as isize, i / w);
            k.iter()
                .enumerate()
                .map(|(j, kv)| {
                    kv * data[y * w + (x + j as isize - r).clamp(0, w as isize - 1) as usize]
                })
                .sum::<f32>()
                / sum
        })
        .collect();
    for (i, d) in data.iter_mut().enumerate() {
        let (x, y) = (i % w, (i / w) as isize);
        *d = k
            .iter()
            .enumerate()
            .map(|(j, kv)| kv * tmp[(y + j as isize - r).clamp(0, h as isize - 1) as usize * w + x])
            .sum::<f32>()
            / sum;
    }
}

/// How far two pictures are apart: the largest and the mean absolute
/// difference, and the largest relative to the reference's value.
struct Apart {
    max: f32,
    mean: f64,
    relative: f32,
}

fn apart(reference: &[f32], other: &[f32]) -> Apart {
    apart_from(reference, reference, other)
}

/// With the early stop off, where the deconvolution darkens a pixel
/// to under this share of its input, the pixel is measured against
/// this share of its input instead. (Nothing ships without the early
/// stop, so the shipped path keeps the plain measure.) Without it,
/// fifty iterations take a pure blue
/// beside bright primaries from 2.66 to 0.0016; its luminance is then
/// a small difference of its neighbors' bright ones and carries their
/// rounding, about 1e-7 of the input, which is 1.6e-4 of the output.
/// The reference itself moves by 1.3e-4 of such an output when its
/// input moves by an ulp.
const DARKENED: f32 = 0.01;

/// [`apart`], relative to the larger of the reference's value and
/// [`DARKENED`] of the input's.
fn apart_from(input: &[f32], reference: &[f32], other: &[f32]) -> Apart {
    assert_eq!(reference.len(), other.len());
    let mut max = 0f32;
    let mut relative = 0f32;
    let mut sum = 0f64;
    for ((&a, &b), &i) in reference.iter().zip(other).zip(input) {
        let d = (a - b).abs();
        max = max.max(d);
        relative = relative.max(d / a.abs().max(DARKENED * i.abs()).max(1e-3));
        sum += f64::from(d);
    }
    Apart {
        max,
        mean: sum / reference.len() as f64,
        relative,
    }
}

/// Run both paths on `image` and compare the pictures, the masks and
/// the stats; the tolerance is `tolerance` relative to the reference
/// value at each pixel (or, with the early stop off, to [`DARKENED`]
/// of the input's, if more).
/// The GPU's sums run in another order and its compiler may fuse a
/// multiply and an add, so the two are not bit-identical; twenty
/// multiplicative iterations amplify that to the order of 1e-5. The
/// mask where it is steep is [`check_steep_mask`]'s.
fn check(
    ctx: &Context,
    what: &str,
    image: &WorkingImage,
    options: &SharpenOptions,
    measured: Option<f32>,
    clip_level: f32,
    tolerance: f32,
) -> (SharpenStats, SharpenStats) {
    check_guided(
        ctx, what, image, None, options, measured, clip_level, tolerance,
    )
}

/// [`check`], the sharpen reading what is flat from `guide` when
/// there is one, on both paths.
// The picture, its guide, the op's inputs, and the tolerance.
#[allow(clippy::too_many_arguments)]
fn check_guided(
    ctx: &Context,
    what: &str,
    image: &WorkingImage,
    guide: Option<&WorkingImage>,
    options: &SharpenOptions,
    measured: Option<f32>,
    clip_level: f32,
    tolerance: f32,
) -> (SharpenStats, SharpenStats) {
    let mut cpu = image.clone();
    let (cpu_stats, cpu_mask) = sharpen_with_mask(&mut cpu, guide, options, measured, clip_level);
    let mut gpu = image.clone();
    let (gpu_stats, gpu_mask) = match guide {
        Some(g) => ctx
            .sharpen_image_guided(&mut gpu, g, options, measured, clip_level, true)
            .map(|(stats, mask, _)| (stats, mask)),
        None => ctx.sharpen_image(&mut gpu, options, measured, clip_level),
    }
    .expect("the GPU sharpen runs");
    let picture = if options.stop_early {
        apart(&cpu.data, &gpu.data)
    } else {
        apart_from(&image.data, &cpu.data, &gpu.data)
    };
    let mask = apart(&cpu_mask, &gpu_mask);
    println!(
        "{what}: picture max {:.3e} (relative {:.3e}) mean {:.3e}; mask max {:.3e} mean {:.3e}; \
         stats cpu {cpu_stats:?} gpu {gpu_stats:?}",
        picture.max, picture.relative, picture.mean, mask.max, mask.mean
    );
    assert!(
        picture.relative <= tolerance,
        "{what}: the pictures are {:.3e} apart relative, over {tolerance:.1e}",
        picture.relative
    );
    if mask.max > tolerance {
        check_steep_mask(
            what,
            (image, guide, options, measured, clip_level),
            cpu_stats.threshold,
            (&cpu_mask, &gpu_mask),
            tolerance,
        );
    }
    assert_eq!(cpu_stats.radius, gpu_stats.radius);
    assert_eq!(cpu_stats.iterations, gpu_stats.iterations);
    assert!(
        (cpu_stats.threshold - gpu_stats.threshold).abs() < 1e-6,
        "{what}: thresholds {} and {}",
        cpu_stats.threshold,
        gpu_stats.threshold
    );
    assert!(
        (cpu_stats.blend_mean - gpu_stats.blend_mean).abs() <= tolerance,
        "{what}: blend means {} and {}",
        cpu_stats.blend_mean,
        gpu_stats.blend_mean
    );
    assert!(
        (cpu_stats.clipped - gpu_stats.clipped).abs() <= 1e-6,
        "{what}: clipped {} and {}",
        cpu_stats.clipped,
        gpu_stats.clipped
    );
    (cpu_stats, gpu_stats)
}

/// How far apart the local contrast the blend mask reads can be on the
/// two paths, in the contrast's own units, with room. The GPU's L* is
/// a power and a Newton step where the reference's is `cbrt`, and its
/// luminance may be a fused sum: the two agree to a few ulps of L*,
/// about 3e-5 at most near 100. The contrast is a sixteenth of the
/// root of four squared differences of L*, so it moves by a quarter of
/// that, 7.5e-6. The blend reads the contrast only as its ratio to
/// the threshold, so moving the threshold by this moves the sigmoid
/// as moving a pixel's contrast by this times that ratio: it covers
/// the rounding wherever the contrast is over 0.375 of the threshold,
/// and under that the sigmoid is flat to 5e-4 a unit of its argument.
const CONTRAST_ROUNDING: f32 = 2e-5;

/// Of the mask's pixels, the share that may lie past the plain
/// tolerance and inside the bracket. Seeds 1 to 10 of the random
/// sweep, on NVIDIA, RADV and lavapipe, reach 0.3%; a broad break
/// cannot pass as steepness.
const STEEP_SHARE: f64 = 0.01;

/// The blend mask where the plain tolerance is not met. The mask is
/// a steep sigmoid of the local contrast, half at the threshold and
/// sloped there at eight over it, and the contrast is a difference of
/// neighboring L*: in a nearly flat patch at a small threshold one
/// ulp of the picture moves the reference's own mask by more than the
/// tolerance (2e-4 at a threshold of 0.016, 7e-4 at 0.001, measured
/// with each sample moved by an ulp of either sign). So each pixel is
/// held instead to the reference's masks at the threshold moved by
/// [`CONTRAST_ROUNDING`] either way (down to half of itself at most),
/// within the tolerance; the GPU
/// value must lie inside that range, so a NaN or a black there still
/// fails, and the pixels that needed it are capped at
/// [`STEEP_SHARE`]. The run is the picture, the options, the measured
/// radius, and the clip level the sharpen was given.
fn check_steep_mask(
    what: &str,
    (image, guide, options, measured, clip_level): (
        &WorkingImage,
        Option<&WorkingImage>,
        &SharpenOptions,
        Option<f32>,
        f32,
    ),
    threshold: f32,
    (cpu, gpu): (&[f32], &[f32]),
    tolerance: f32,
) {
    assert!(
        threshold > 0.0,
        "{what}: the masks are {:.3e} apart with no threshold, where the mask is the clip mask",
        apart(cpu, gpu).max
    );
    let at = |t: f32| {
        let moved = SharpenOptions {
            contrast: Threshold::Fixed(t),
            ..*options
        };
        sharpen_with_mask(&mut image.clone(), guide, &moved, measured, clip_level).1
    };
    // Under twice the rounding the threshold would move by more than
    // half of itself, which is no longer its rounding; it stops there.
    let (lower, upper) = (
        at(threshold + CONTRAST_ROUNDING),
        at((threshold - CONTRAST_ROUNDING).max(0.5 * threshold)),
    );
    let mut steep = 0usize;
    let mut outside = 0usize;
    let mut widest = 0f32;
    let mut worst = 0f32;
    for i in 0..cpu.len() {
        let lo = cpu[i].min(lower[i]).min(upper[i]);
        let hi = cpu[i].max(lower[i]).max(upper[i]);
        let g = gpu[i];
        widest = widest.max(hi - lo);
        if (g - cpu[i]).abs() > tolerance {
            steep += 1;
        }
        let past = (lo - g).max(g - hi);
        if past.is_nan() || past > tolerance {
            outside += 1;
            worst = worst.max(if past.is_nan() { f32::INFINITY } else { past });
        }
    }
    let share = steep as f64 / cpu.len() as f64;
    println!(
        "{what}: the mask is steep at threshold {threshold}: {steep} pixels ({:.3}%) past the \
         tolerance, the widest bracket {widest:.3e}, {outside} outside it",
        100.0 * share
    );
    assert!(
        outside == 0,
        "{what}: {outside} mask pixels lie outside the reference's bracket at threshold \
         {threshold} +- {CONTRAST_ROUNDING:.0e}, the worst by {worst:.3e}"
    );
    assert!(
        share <= STEEP_SHARE,
        "{what}: {:.3}% of the mask needed the bracket, over {:.1}%",
        100.0 * share,
        100.0 * STEEP_SHARE
    );
}

const TOLERANCE: f32 = 1e-4;

/// The sharpen reading what is flat from a guide is the reference's,
/// at an automatic threshold and a fixed one, in the viewport's form
/// and the export's; and the threshold is the guide's own.
#[test]
fn a_guided_sharpen_matches_the_reference() {
    let Some(ctx) = context() else {
        return;
    };
    // The picture with its grain lifted, as Texture lifts it, and the
    // picture before as the guide: a noisy flat field the automatic
    // threshold reads, and detail.
    let guide = drawn_picture(Scene::Busy, 7, 431, 317);
    let mut image = guide.clone();
    let mut rng = Rng::new(11, 0);
    for v in &mut image.data {
        *v *= 1.0 + 0.05 * (rng.unit() - 0.5);
    }
    for contrast in [Threshold::Auto, Threshold::Fixed(0.3)] {
        let options = SharpenOptions {
            contrast,
            ..Default::default()
        };
        let (cpu, gpu) = check_guided(
            &ctx,
            "guided",
            &image,
            Some(&guide),
            &options,
            Some(0.8),
            2.0,
            TOLERANCE,
        );
        // What is flat is the guide's, on both paths.
        let (plain, _) = sharpen_with_mask(&mut guide.clone(), None, &options, Some(0.8), 2.0);
        assert_eq!(cpu.threshold, plain.threshold);
        assert_eq!(gpu.threshold, plain.threshold);
        // And not the picture's: a guide ignored would fail here.
        if contrast == Threshold::Auto {
            let (own, _) = sharpen_with_mask(&mut image.clone(), None, &options, Some(0.8), 2.0);
            assert_ne!(
                own.threshold, plain.threshold,
                "the grain moves the picture's own"
            );
        }
    }
    // The export's path, in full floats with the delta: the guide on
    // the device as the picture is.
    let options = SharpenOptions::default();
    let mut cpu = image.clone();
    let (cpu_stats, _, cpu_delta) =
        reference::sharpen_with_delta(&mut cpu, Some(&guide), &options, Some(0.8), 2.0);
    let (uploaded, guided) = (ctx.upload(&image).unwrap(), ctx.upload(&guide).unwrap());
    let (out, stats, delta) = ctx
        .sharpen_to_image(
            &uploaded,
            Some(&guided),
            &options,
            Some(0.8),
            2.0,
            true,
            true,
        )
        .expect("the GPU sharpen runs");
    let gpu = ctx.download(&out.expect("sharpened")).unwrap();
    assert!(apart(&cpu.data, &gpu.data).relative <= TOLERANCE);
    assert!(apart(&cpu_delta, &delta.expect("the delta")).max <= TOLERANCE);
    assert_eq!(cpu_stats.threshold, stats.threshold);
    // A guide of another size is refused, not read past its edge.
    let small = ctx.upload(&WorkingImage::new(40, 30)).unwrap();
    assert!(
        ctx.sharpen_to_image(&uploaded, Some(&small), &options, None, 2.0, true, false)
            .is_err()
    );
}

/// A merge with headroom, its samples a stop and a half and more under
/// its reference frame's: the device reads its levels at the exposed
/// scale as the reference does (the threshold's and the blend's L*,
/// the pedestal, and the early stop's floor), plain, guided, and with
/// the delta, and the scale moves what both make.
#[test]
fn a_merge_with_headroom_matches_the_reference() {
    let Some(ctx) = context() else {
        return;
    };
    let stops = 1.55f32;
    let e = stops.exp2();
    let guide = {
        let mut g = drawn_picture(Scene::Busy, 5, 431, 317);
        g.data.iter_mut().for_each(|v| *v /= e);
        g
    };
    let mut image = guide.clone();
    let mut rng = Rng::new(13, 0);
    for v in &mut image.data {
        *v *= 1.0 + 0.05 * (rng.unit() - 0.5);
    }
    for contrast in [Threshold::Auto, Threshold::Fixed(0.3)] {
        let plain = SharpenOptions {
            contrast,
            ..Default::default()
        };
        let options = plain.at_headroom(stops);
        let (cpu, _) = check(
            &ctx,
            "headroom",
            &image,
            &options,
            Some(0.8),
            2.0,
            TOLERANCE,
        );
        let (own, _) = sharpen_with_mask(&mut image.clone(), None, &plain, Some(0.8), 2.0);
        assert_ne!(
            (cpu.threshold, cpu.blend_mean),
            (own.threshold, own.blend_mean),
            "the scale moves the sharpen"
        );
        check_guided(
            &ctx,
            "headroom, guided",
            &image,
            Some(&guide),
            &options,
            Some(0.8),
            2.0,
            TOLERANCE,
        );
        let mut cpu = image.clone();
        let (_, _, cpu_delta) =
            reference::sharpen_with_delta(&mut cpu, None, &options, Some(0.8), 2.0);
        let mut gpu = image.clone();
        let (_, _, gpu_delta) = ctx
            .sharpen_image_with_delta(&mut gpu, &options, Some(0.8), 2.0, true)
            .expect("the GPU sharpen runs");
        let worst = cpu_delta
            .iter()
            .zip(&gpu_delta)
            .map(|(a, b)| (a - b).abs())
            .fold(0f32, f32::max);
        assert!(worst <= TOLERANCE, "{worst:.3e} stops apart");
    }
}

/// A camera merge's fixed radius, in the sensor's pixels, runs on the
/// device at the width and the reach the reference runs it at, hand-held
/// (1.574) and on a tripod (2, the widest kernel the tiles hold), small
/// and at the panel's widest, past [`reference::MAX_RADIUS`] in the
/// picture's pixels; and Auto,
/// measured in the picture's own, takes none of the scale.
#[test]
fn a_merges_radius_matches_the_reference() {
    let Some(ctx) = context() else {
        return;
    };
    let image = textured(431, 317, 1.6);
    for scale in [1.574f32, 2.0] {
        for r in [0.6, reference::MAX_RADIUS] {
            let options = SharpenOptions {
                radius: Radius::Fixed(r),
                contrast: Threshold::Fixed(0.02),
                ..Default::default()
            }
            .at_pixels_per_site(scale);
            let what = format!("merge at {scale}, radius {r}");
            let (cpu, _) = check(&ctx, &what, &image, &options, None, 2.0, TOLERANCE);
            assert_eq!(cpu.radius, r * scale);
        }
    }
    let auto = SharpenOptions::default().at_pixels_per_site(1.574);
    let (cpu, _) = check(
        &ctx,
        "merge, auto",
        &image,
        &auto,
        Some(0.8),
        2.0,
        TOLERANCE,
    );
    assert_eq!(cpu.radius, 0.8);
}

/// A synthetic picture, tiles partly off its edge, a fixed radius and
/// threshold, and a clipped patch the mask must leave alone.
#[test]
fn a_synthetic_picture_matches_the_reference() {
    let Some(ctx) = context() else {
        return;
    };
    let image = textured(523, 389, 1.0);
    let options = SharpenOptions {
        radius: Radius::Fixed(1.0),
        iterations: 20,
        contrast: Threshold::Fixed(0.02),
        stop_early: true,
        part: None,
        level_scale: 1.0,
        pixels_per_site: 1.0,
    };
    let (cpu, _) = check(&ctx, "fixed", &image, &options, None, 2.0, TOLERANCE);
    assert!(cpu.clipped > 0.0 && cpu.blend_mean > 0.1, "{cpu:?}");
    // A wider point spread takes the widest kernel and border.
    let wide = SharpenOptions {
        radius: Radius::Fixed(1.8),
        iterations: 30,
        ..options
    };
    check(&ctx, "wide", &image, &wide, None, 2.0, TOLERANCE);
    // Without the early stop every block goes the distance.
    let steady = SharpenOptions {
        stop_early: false,
        iterations: 12,
        ..options
    };
    check(&ctx, "no early stop", &image, &steady, None, 2.0, TOLERANCE);
    // The panel's old top and its new one, RawTherapee's.
    for t in [0.5, 2.0] {
        let high = SharpenOptions {
            contrast: Threshold::Fixed(t),
            ..options
        };
        check(
            &ctx,
            &format!("threshold {t}"),
            &image,
            &high,
            None,
            2.0,
            TOLERANCE,
        );
    }
    // The measured radius, and a threshold of zero: the clip mask is
    // the blend.
    let measured = SharpenOptions {
        radius: Radius::Auto,
        contrast: Threshold::Fixed(0.0),
        ..options
    };
    check(
        &ctx,
        "measured, no threshold",
        &image,
        &measured,
        Some(0.6),
        2.0,
        TOLERANCE,
    );
}

/// The sharpen's delta on the GPU is the reference's: with the
/// picture sharpened and with it left as it was, which is then the
/// picture to the bit. The delta is a log of the two luminances whose
/// ratio the picture is scaled by, so it is held to the pictures'
/// tolerance in stops.
#[test]
fn the_delta_matches_the_reference_sharpened_or_not() {
    let Some(ctx) = context() else {
        return;
    };
    let image = textured(523, 389, 1.0);
    let options = SharpenOptions {
        radius: Radius::Fixed(1.0),
        iterations: 20,
        contrast: Threshold::Fixed(0.02),
        stop_early: true,
        part: None,
        level_scale: 1.0,
        pixels_per_site: 1.0,
    };
    for apply in [true, false] {
        let mut cpu = image.clone();
        let (cpu_stats, _, cpu_delta) = if apply {
            reference::sharpen_with_delta(&mut cpu, None, &options, None, 2.0)
        } else {
            reference::sharpen_delta(&cpu, None, &options, None, 2.0)
        };
        let mut gpu = image.clone();
        let (gpu_stats, _, gpu_delta) = ctx
            .sharpen_image_with_delta(&mut gpu, &options, None, 2.0, apply)
            .expect("the GPU sharpen runs");
        let worst = cpu_delta
            .iter()
            .zip(&gpu_delta)
            .map(|(a, b)| (a - b).abs())
            .fold(0f32, f32::max);
        let most = cpu_delta.iter().fold(0f32, |m, d| m.max(d.abs()));
        println!("apply {apply}: the delta at most {most:.3} stops, {worst:.3e} apart");
        assert_eq!(cpu_delta.len(), gpu_delta.len());
        assert!(most > 0.1, "the sharpen did something: {most}");
        assert!(worst <= TOLERANCE, "apply {apply}: {worst:.3e} stops apart");
        assert_eq!(cpu_stats.threshold, gpu_stats.threshold);
        if apply {
            assert!(apart(&cpu.data, &gpu.data).relative <= TOLERANCE);
        } else {
            assert_eq!(gpu, image, "left as it was");
            assert_eq!(cpu, image);
        }
    }
}

/// The sharpen an export runs: a picture on the device into a new one
/// in full floats, read back, with the delta beside it or not, and no
/// new picture without `apply`, the delta alone. It is the reference's to
/// the tolerance the sharpen's other tests hold, and the same floats
/// as [`Context::sharpen_image`] gives, which reads its own texture.
#[test]
fn the_full_float_picture_is_the_reference_s() {
    let Some(ctx) = context() else {
        return;
    };
    let image = textured(523, 389, 1.0);
    let options = SharpenOptions {
        radius: Radius::Fixed(1.0),
        iterations: 20,
        contrast: Threshold::Auto,
        stop_early: true,
        part: None,
        level_scale: 1.0,
        pixels_per_site: 1.0,
    };
    let uploaded = ctx.upload(&image).expect("the upload");
    for (apply, with_delta) in [(true, false), (true, true), (false, true)] {
        let mut cpu = image.clone();
        let (cpu_stats, _, cpu_delta) = if apply {
            reference::sharpen_with_delta(&mut cpu, None, &options, Some(0.8), 2.0)
        } else {
            reference::sharpen_delta(&cpu, None, &options, Some(0.8), 2.0)
        };
        let (out, stats, delta) = ctx
            .sharpen_to_image(&uploaded, None, &options, Some(0.8), 2.0, apply, with_delta)
            .expect("the GPU sharpen runs");
        assert_eq!(out.is_some(), apply, "a new picture only when sharpened");
        let gpu = match &out {
            Some(out) => ctx.download(out).expect("the read back"),
            None => image.clone(),
        };
        let picture = apart(&cpu.data, &gpu.data);
        println!(
            "apply {apply}, delta {with_delta}: picture max {:.3e} (relative {:.3e})",
            picture.max, picture.relative
        );
        assert!(picture.relative <= TOLERANCE, "{:.3e}", picture.relative);
        assert_eq!(cpu_stats.radius, stats.radius);
        assert_eq!(cpu_stats.iterations, stats.iterations);
        assert!((cpu_stats.threshold - stats.threshold).abs() < 1e-6);
        if apply {
            let mut whole = image.clone();
            ctx.sharpen_image(&mut whole, &options, Some(0.8), 2.0)
                .expect("the GPU sharpen runs");
            assert!(whole.data == gpu.data, "one sharpen, read back either way");
        }
        match delta {
            Some(delta) => {
                let worst = cpu_delta
                    .iter()
                    .zip(&delta)
                    .map(|(a, b)| (a - b).abs())
                    .fold(0f32, f32::max);
                assert_eq!(delta.len(), cpu_delta.len());
                assert!(worst <= TOLERANCE, "the delta {worst:.3e} stops apart");
            }
            None => assert!(!with_delta),
        }
    }
}

/// The automatic threshold: found on the GPU's tile statistics from
/// the same flattest patch the reference finds, on noise at mid grey
/// and on a picture where the coarse pass finds nothing flat.
#[test]
fn the_automatic_threshold_is_the_references() {
    let Some(ctx) = context() else {
        return;
    };
    let (w, h) = (256, 192);
    let mut image = WorkingImage::new(w, h);
    let mut seed = 0x9E3779B9u32;
    let mut rand = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        (seed as f32 / u32::MAX as f32) - 0.5
    };
    for px in image.data.chunks_mut(3) {
        let v = 0.18 + 0.014 * rand();
        px.copy_from_slice(&[v, v, v]);
    }
    let (cpu, gpu) = check(
        &ctx,
        "noise",
        &image,
        &SharpenOptions::default(),
        None,
        10.0,
        TOLERANCE,
    );
    assert!(
        cpu.threshold > 0.0 && cpu.threshold == gpu.threshold,
        "{cpu:?} {gpu:?}"
    );
    // Texture everywhere but one flat corner, too small for the coarse
    // grid: the fine pass and the search around its best.
    let mut busy = textured(400, 300, 0.8);
    for y in 200..300 {
        for x in 250..400 {
            let i = (y * 400 + x) * 3;
            let v = 0.2 + 0.02 * rand();
            busy.data[i..i + 3].copy_from_slice(&[v, v, v]);
        }
    }
    let (cpu, gpu) = check(
        &ctx,
        "busy",
        &busy,
        &SharpenOptions::default(),
        None,
        10.0,
        TOLERANCE,
    );
    assert!(
        cpu.threshold > 0.0 && cpu.threshold == gpu.threshold,
        "{cpu:?} {gpu:?}"
    );
}

/// A high-ISO black beside an edge: every channel noise about zero,
/// the luminance under black at a quarter of the pixels, sharpened
/// everywhere. The pedestal the deconvolution runs on, the floor its
/// early stop reads and the scaling about the pedestal's negative are
/// the reference's, and no pixel in the black comes out a dot.
#[test]
fn a_noisy_black_matches_the_reference() {
    let Some(ctx) = context() else {
        return;
    };
    let (w, h) = (300, 200);
    let mut image = textured(w, h, 1.0);
    let mut seed = 0x2545_F491_u32;
    let mut rand = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        (seed as f32 / u32::MAX as f32) - 0.5
    };
    for (i, px) in image.data.chunks_mut(3).enumerate() {
        // The left two thirds taken down to black, the rest left lit.
        let dim = if i % w < 2 * w / 3 { 0.001 } else { 1.0 };
        for c in px.iter_mut() {
            *c = *c * dim + 0.006 * rand();
        }
    }
    let under = image
        .data
        .chunks(3)
        .filter(|px| {
            reference::LUMA[0] * px[0] + reference::LUMA[1] * px[1] + reference::LUMA[2] * px[2]
                < 0.0
        })
        .count();
    assert!(under > w * h / 6, "{under} pixels under black");
    for (what, options) in [
        (
            "noisy black, no threshold",
            SharpenOptions {
                contrast: Threshold::Fixed(0.0),
                ..Default::default()
            },
        ),
        (
            "noisy black, no early stop",
            SharpenOptions {
                contrast: Threshold::Fixed(0.0),
                radius: Radius::Fixed(1.2),
                iterations: 40,
                stop_early: false,
                part: None,
                level_scale: 1.0,
                pixels_per_site: 1.0,
            },
        ),
        (
            "noisy black, a threshold",
            SharpenOptions {
                contrast: Threshold::Fixed(0.05),
                ..Default::default()
            },
        ),
    ] {
        check(&ctx, what, &image, &options, Some(0.7), 2.0, TOLERANCE);
        let mut gpu = image.clone();
        ctx.sharpen_image(&mut gpu, &options, Some(0.7), 2.0)
            .expect("the GPU sharpen runs");
        let brightest = gpu
            .data
            .chunks(3)
            .enumerate()
            .filter(|(i, _)| i % w < 100)
            .map(|(_, px)| px[0].max(px[1]).max(px[2]))
            .fold(f32::MIN, f32::max);
        assert!(
            brightest < 0.05,
            "{what}: a dot of {brightest} in the black"
        );
    }
}

/// Blocks of exact black beside bright primaries, sharpened everywhere:
/// a black pixel's estimate rests on the pedestal, to within its
/// rounding, and the early stop's floor must sit clear of it, or the
/// two paths stop its block on different iterations by the rounding.
#[test]
fn a_black_at_rest_stops_where_the_reference_does() {
    let Some(ctx) = context() else {
        return;
    };
    let (w, h) = (260, 200);
    let mut image = WorkingImage::new(w, h);
    for (i, px) in image.data.chunks_mut(3).enumerate() {
        let (x, y) = (i % w, i / w);
        let color = match ((x / 9) % 4, (y / 13) % 3) {
            _ if x < 100 => [0.0, 0.0, 0.0],
            (0, _) | (_, 0) => [0.0, 0.0, 0.0],
            (1, 1) => [2.5, 0.0, 0.0],
            (2, _) => [0.0, 0.8, 0.8],
            _ => [0.0, 0.0, 1.7],
        };
        px.copy_from_slice(&color);
    }
    for (iterations, radius) in [(5, 0.59), (30, 0.4), (50, 1.0)] {
        let options = SharpenOptions {
            radius: Radius::Fixed(radius),
            iterations,
            contrast: Threshold::Fixed(0.0),
            stop_early: true,
            part: None,
            level_scale: 1.0,
            pixels_per_site: 1.0,
        };
        for clip in [0.98, 8.0] {
            check(
                &ctx,
                &format!("black at rest, {iterations} iterations at {radius}, clip {clip}"),
                &image,
                &options,
                None,
                clip,
                TOLERANCE,
            );
        }
    }
}

/// What the device rejects comes back as an error, not a panic: an
/// output texture the op cannot write to (no storage usage) fails the
/// bind group's validation, which the op's error scope catches. The
/// context is still usable afterwards.
#[test]
fn a_device_error_is_an_error_not_a_panic() {
    let Some(ctx) = context() else {
        return;
    };
    let image = textured(96, 64, 1.0);
    let uploaded = ctx.upload(&image).expect("uploads");
    let wrong = ctx
        .device()
        .create_texture(&greycard_gpu::wgpu::TextureDescriptor {
            label: Some("not writable by a shader"),
            size: greycard_gpu::wgpu::Extent3d {
                width: 96,
                height: 64,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: greycard_gpu::wgpu::TextureDimension::D2,
            format: greycard_gpu::wgpu::TextureFormat::Rgba16Float,
            usage: greycard_gpu::wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
    let options = SharpenOptions {
        radius: Radius::Fixed(1.0),
        contrast: Threshold::Fixed(0.02),
        ..Default::default()
    };
    let err = ctx
        .sharpen(&uploaded, None, &options, None, 2.0, &wrong)
        .expect_err("a texture without storage usage is refused");
    println!("caught: {err}");
    assert!(matches!(err, greycard_gpu::Error::Gpu { .. }), "{err}");
    // And the same op on a proper texture still runs.
    let right = ctx.viewport_texture(96, 64);
    ctx.sharpen(&uploaded, None, &options, None, 2.0, &right)
        .expect("the context works after a caught error");
}

/// A picture smaller than the coarse grid's tile and the fine grid's
/// margin: the threshold search around the fine grid's best is then
/// the largest of the three searches (441 entries), and the search's
/// buffer has to hold it. A 150x150 overran it once.
#[test]
fn a_small_picture_fits_the_threshold_search() {
    let Some(ctx) = context() else {
        return;
    };
    for (w, h) in [(150, 150), (64, 48), (41, 41)] {
        let image = textured(w, h, 0.8);
        let (cpu, gpu) = check(
            &ctx,
            &format!("{w}x{h}"),
            &image,
            &SharpenOptions::default(),
            None,
            2.0,
            TOLERANCE,
        );
        assert_eq!(cpu.threshold, gpu.threshold, "{w}x{h}");
    }
}

/// A region of a real frame, developed by the engine, under the
/// editor's defaults: the measured radius, the automatic threshold.
/// Wants `GREYCARD_SAMPLES`, a directory with `5M0A3976.CR3` in it.
#[test]
#[ignore]
fn a_real_frame_region_matches_the_reference() {
    let Some(dir) = std::env::var_os("GREYCARD_SAMPLES") else {
        println!("SKIPPED: GREYCARD_SAMPLES is not set");
        return;
    };
    let Some(ctx) = context() else {
        return;
    };
    let path = std::path::Path::new(&dir).join("5M0A3976.CR3");
    let frame = greycard_core::decode::decode_path(&path).expect("the sample decodes");
    let settings = greycard_core::develop::DevelopSettings::default();
    let developed = greycard_core::develop::develop(&frame, &settings).expect("develops");
    // A region from the middle, tall enough for a few bands of tiles.
    let (rw, rh) = (2048usize, 1536usize);
    let (x0, y0) = (
        (developed.image.width - rw) / 2,
        (developed.image.height - rh) / 2,
    );
    let mut region = WorkingImage::new(rw, rh);
    for y in 0..rh {
        let src = ((y0 + y) * developed.image.width + x0) * 3;
        region.data[y * rw * 3..(y + 1) * rw * 3]
            .copy_from_slice(&developed.image.data[src..src + rw * 3]);
    }
    let (cpu, gpu) = check(
        &ctx,
        "5M0A3976 region",
        &region,
        &SharpenOptions::default(),
        developed.sharpen_radius,
        developed.clip_level,
        TOLERANCE,
    );
    assert!(
        cpu.blend_mean > 0.0 && cpu.threshold == gpu.threshold,
        "{cpu:?} {gpu:?}"
    );
}

/// The kinds of picture the random sweep draws, each with its numbers
/// drawn from the case's own seed.
#[derive(Debug, Clone, Copy)]
enum Scene {
    /// Bars, spots, hot patches, grain and a color cast, blurred:
    /// [`textured`] with its numbers drawn.
    Textured,
    /// Noise about one grey, where the automatic threshold finds a
    /// flat tile, or none when the grey is out of the search's range.
    Noise,
    /// Textured, with a flat noisy patch somewhere in it for the fine
    /// search to find.
    Busy,
    /// Textured, but deep in the shadows: luminance near the factor's
    /// floor and L* under the tile search's range.
    Dark,
    /// Blocks of pure primaries, black and bright: a channel at zero,
    /// a luminance at zero.
    Saturated,
    /// A high-ISO black after the camera matrix: textured, from black
    /// to somewhere in the shadows or the midtones, with noise about
    /// zero in every channel on its own, so the luminance and the
    /// channels go under black, against the pedestal.
    Black,
}

/// A picture of `scene`'s kind, its numbers from `seed`.
fn drawn_picture(scene: Scene, seed: u64, w: usize, h: usize) -> WorkingImage {
    let mut r = Rng::new(seed, 0);
    let mut noise = Rng::new(seed, 1);
    let mut rand = move || noise.unit() - 0.5;
    let mut image = WorkingImage::new(w, h);
    match scene {
        Scene::Textured | Scene::Busy | Scene::Dark | Scene::Black => {
            let (across, down) = (r.between(2, 12), r.between(2, 10));
            let (dark, light) = (r.range(0.0, 0.3), r.range(0.2, 0.9));
            let modulus = r.between(17, 151);
            let spots = r.between(1, modulus / 4);
            let spot = r.range(0.0, 0.5);
            let (hot_across, hot_down) = (r.between(20, 90), r.between(20, 90));
            let hot = if r.chance(0.7) {
                r.range(1.0, 4.0)
            } else {
                0.0
            };
            let corner = r.between(0, 60);
            let flat = r.range(0.0, 0.5);
            let grain = r.range(0.0, 0.03);
            let sigma = r.range(0.5, 1.6);
            let cast = r.range(0.0, 0.6);
            let mut lum = vec![0f32; w * h];
            for y in 0..h {
                for x in 0..w {
                    let bars = if (x / across + y / down) % 2 == 0 {
                        light
                    } else {
                        dark
                    };
                    let spotted = if (x * x + y * y) % modulus < spots {
                        spot
                    } else {
                        0.0
                    };
                    let base = if x + corner >= w && y + corner >= h {
                        flat
                    } else {
                        bars + spotted
                    };
                    let patch = if (x / hot_across) % 5 == 2 && (y / hot_down) % 4 == 1 {
                        hot
                    } else {
                        0.0
                    };
                    lum[y * w + x] = (base + patch) * (1.0 + grain * rand());
                }
            }
            blur(&mut lum, w, h, sigma);
            if let Scene::Busy = scene {
                let (pw, ph) = (r.between(30, 200).min(w), r.between(30, 200).min(h));
                let (px, py) = (r.between(0, w - pw), r.between(0, h - ph));
                let (level, amount) = (r.range(0.03, 0.35), r.range(0.03, 0.15));
                for y in py..py + ph {
                    for x in px..px + pw {
                        lum[y * w + x] = level * (1.0 + amount * rand());
                    }
                }
            }
            let scale = match scene {
                Scene::Dark => r.range(1e-4, 0.01),
                Scene::Black => r.pick(&[0.0, 0.002, 0.02, 0.3]) * r.unit(),
                _ => 1.0,
            };
            // The black's noise, each channel's own: from a tenth of the
            // pedestal to ten times it, each way about zero.
            let speckle = if let Scene::Black = scene {
                reference::BLACK_PEDESTAL * r.pick(&[0.1f32, 1.0, 3.0, 10.0]) * r.range(0.5, 1.0)
            } else {
                0.0
            };
            let (pixels, _) = image.data.as_chunks_mut::<3>();
            for (i, px) in pixels.iter_mut().enumerate() {
                let (x, y) = (i % w, i / w);
                let v = lum[i] * scale;
                let tint = 1.0 - cast / 2.0 + cast * (x as f32 / w as f32);
                px[0] = v * tint;
                px[1] = v;
                px[2] = v * (2.0 - tint) * (0.5 + 0.5 * (y as f32 / h as f32));
                if speckle > 0.0 {
                    for c in px.iter_mut() {
                        *c += 2.0 * speckle * rand();
                    }
                }
            }
        }
        Scene::Noise => {
            // Mostly inside the tile search's L* range (about 0.007 to
            // 0.3), at a noise it can call flat or nearly (about 0.04
            // to 0.17 of the level, peak to peak, at mid grey; under
            // it a tile is suspiciously flat); now and then outside
            // either.
            let level = if r.chance(0.8) {
                r.range(0.02, 0.35)
            } else {
                r.pick(&[0.003, 0.7])
            };
            let amount = r.range(0.02, 0.2);
            let cast = [r.range(0.8, 1.2), 1.0, r.range(0.8, 1.2)];
            for px in image.data.chunks_mut(3) {
                let v = level * (1.0 + amount * rand());
                for c in 0..3 {
                    px[c] = v * cast[c];
                }
            }
        }
        Scene::Saturated => {
            let block = r.between(1, 24);
            let level = r.range(0.05, 3.0);
            let colors: [[f32; 3]; 7] = [
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [0.0, 0.0, 1.0],
                [0.0, 0.0, 0.0],
                [1.0, 1.0, 1.0],
                [0.0, 0.6, 0.6],
                [0.8, 0.0, 0.5],
            ];
            let across = w.div_ceil(block);
            let choice: Vec<usize> = (0..across * h.div_ceil(block))
                .map(|_| r.below(colors.len()))
                .collect();
            let (pixels, _) = image.data.as_chunks_mut::<3>();
            for (i, px) in pixels.iter_mut().enumerate() {
                let (x, y) = (i % w, i / w);
                let color = colors[choice[(y / block) * across + x / block]];
                for c in 0..3 {
                    px[c] = color[c] * level;
                }
            }
        }
    }
    image
}

/// One random case: the picture and every input the op reads.
#[derive(Debug)]
struct Drawn {
    width: usize,
    height: usize,
    scene: Scene,
    scene_seed: u64,
    options: SharpenOptions,
    measured: Option<f32>,
    clip_level: f32,
    /// The guide's scene and seed, a picture of the same size, when
    /// the sharpen reads what is flat from one.
    guide: Option<(Scene, u64)>,
}

/// A side for the sweep: mostly modest, sometimes tiny, sometimes on
/// either side of a block, the fine search's tile or the coarse one.
fn drawn_side(r: &mut Rng) -> usize {
    let u = r.unit();
    if u < 0.08 {
        r.between(1, 12)
    } else if u < 0.25 {
        r.pick(&[
            31, 32, 33, 39, 40, 41, 49, 50, 51, 79, 80, 81, 159, 160, 161,
        ])
    } else {
        r.between(13, 360)
    }
}

fn draw(r: &mut Rng) -> Drawn {
    // A tall picture now and then takes the wider tiles (`tile_for`).
    let (width, height) = match r.below(50) {
        0..=3 => {
            let h = if r.chance(0.3) {
                r.pick(&[1984, 1985])
            } else {
                r.between(1985, 2100)
            };
            (r.between(8, 64), h)
        }
        4 => {
            let tall = r.between(3969, 4100);
            (r.between(8, 32), r.pick(&[3968, 3969, tall]))
        }
        _ => (drawn_side(r), drawn_side(r)),
    };
    let scene = r.pick(&[
        Scene::Textured,
        Scene::Noise,
        Scene::Noise,
        Scene::Busy,
        Scene::Busy,
        Scene::Dark,
        Scene::Saturated,
        Scene::Black,
        Scene::Black,
    ]);
    let scene_seed = r.next();
    // The panel's ranges: radius 0.4 to 2, iterations 5 to 50, a
    // threshold of 0 to 2, each automatic or fixed. A fixed radius
    // sits on one of the kernel's width steps now and then, and the
    // iterations on the border's.
    let radius = if r.chance(0.5) {
        Radius::Auto
    } else if r.chance(0.15) {
        Radius::Fixed(r.pick(&[0.6f32, 0.84, 1.15, 1.5]) + r.pick(&[-1e-3f32, 0.0, 1e-3]))
    } else {
        Radius::Fixed(r.slider(reference::MIN_RADIUS, reference::MAX_RADIUS))
    };
    let measured = (!r.chance(0.3)).then(|| r.slider(0.3, 2.4));
    let iterations = if r.chance(0.1) {
        r.pick(&[30, 31])
    } else {
        r.whole(5, 50)
    };
    let contrast = if r.chance(0.5) {
        Threshold::Auto
    } else if r.chance(0.2) {
        Threshold::Fixed(r.range(0.0, 0.05))
    } else {
        Threshold::Fixed(r.slider(0.0, 2.0))
    };
    let stop_early = r.chance(0.8);
    // The clip level is the frame's ceiling's, at least 0.98.
    let clip_level = match r.below(10) {
        0 => f32::INFINITY,
        1 | 2 => 0.98,
        3 | 4 => 8.0,
        _ => r.range(0.98, 8.0),
    };
    // Drawn last, so the cases drawn before the guide came are drawn
    // as they were.
    let guide = r.chance(0.4).then(|| {
        (
            r.pick(&[Scene::Textured, Scene::Noise, Scene::Busy, Scene::Dark]),
            r.next(),
        )
    });
    Drawn {
        width,
        height,
        scene,
        scene_seed,
        options: SharpenOptions {
            radius,
            iterations,
            contrast,
            stop_early,
            part: None,
            level_scale: 1.0,
            pixels_per_site: 1.0,
        },
        measured,
        clip_level,
        guide,
    }
}

/// The GPU sharpen against the reference at random settings, on
/// random pictures: the radius, iterations and threshold over the
/// panel's ranges, ends and steps weighted, and the early stop on or
/// off, which goes beyond the editor, which always stops early; the
/// measured radius or none, the clip level, the picture's size and
/// kind. Held to the fixed tests' `check`.
#[test]
fn the_gpu_sharpen_is_the_reference_over_random_settings() {
    let Some(ctx) = context() else {
        return;
    };
    let device = ctx.device().adapter_info().name;
    Sweep::from_env(30).run("sharpen", &device, draw, |what, d| {
        let image = drawn_picture(d.scene, d.scene_seed, d.width, d.height);
        let guide = d
            .guide
            .map(|(scene, seed)| drawn_picture(scene, seed, d.width, d.height));
        check_guided(
            &ctx,
            what,
            &image,
            guide.as_ref(),
            &d.options,
            d.measured,
            d.clip_level,
            TOLERANCE,
        );
    });
}

/// The iterations split into submissions of one, of seven, paced, or
/// all in one give the same picture, mask, and stats to the bit: a
/// submission's boundary moves no dispatch and changes no state the
/// next reads. With the early stop and without, at an iteration count
/// that seven does not divide, and with the atlas made small enough
/// that the picture's tiles go in several batches, each with its own
/// uniform slot and its own count of blocks left, and a submission
/// paced or whole holding more than one.
#[test]
fn the_iterations_split_into_submissions_give_the_same_planes() {
    let Some(ctx) = context() else {
        return;
    };
    let image = textured(320, 240, 1.2);
    // One padded tile's bytes or less: a band of tiles a batch.
    ctx.set_sharpen_atlas_budget(4);
    for stop_early in [true, false] {
        let options = SharpenOptions {
            iterations: 30,
            stop_early,
            ..Default::default()
        };
        let mut runs = Vec::new();
        for batching in [
            Batching::Whole,
            Batching::Every(1),
            Batching::Every(7),
            Batching::Paced,
        ] {
            ctx.set_sharpen_batching(batching);
            let mut out = image.clone();
            let (stats, mask) = ctx
                .sharpen_image(&mut out, &options, Some(1.0), 2.0)
                .expect("sharpens");
            runs.push((batching, ctx.sharpen_submissions(), out, mask, stats));
        }
        ctx.set_sharpen_batching(Batching::Paced);
        // Every(1) is a submission an iteration a batch.
        let batches = runs[1].1 / 30;
        assert!(batches > 1, "{batches} batches of tiles");
        let bits = |v: &[f32]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
        let (_, whole_submits, whole, whole_mask, whole_stats) = &runs[0];
        assert_eq!(*whole_submits, 1);
        for (batching, submits, out, mask, stats) in &runs[1..] {
            assert_eq!(
                bits(&out.data),
                bits(&whole.data),
                "{batching:?}, early stop {stop_early}"
            );
            assert_eq!(bits(mask), bits(whole_mask), "{batching:?}");
            assert_eq!(
                format!("{stats:?}"),
                format!("{whole_stats:?}"),
                "{batching:?}"
            );
            match batching {
                Batching::Every(1) => assert_eq!(*submits, 30 * batches),
                Batching::Every(7) => assert_eq!(*submits, 5 * batches, "30 in sevens"),
                _ => {}
            }
        }
    }
    ctx.set_sharpen_atlas_budget(96 << 20);
}

/// Verifies the single-pass fused iteration against the CPU reference across
/// all standard kernel widths, early-stop settings, thresholds, and submission
/// batching modes (including splitting between an iteration and its delayed
/// `check_marked` pass).
#[test]
fn fused_iterations_match_reference_across_widths_and_batchings() {
    let Some(ctx) = context() else {
        return;
    };
    let image = textured(523, 389, 1.0);
    ctx.set_sharpen_atlas_budget(4);
    for (radius, iterations, stop_early, threshold, batching) in [
        (0.5, 20, true, 0.02, Batching::Paced),
        (0.7, 20, true, 0.0, Batching::Every(3)),
        (1.0, 12, false, 0.02, Batching::Every(1)),
        (1.0, 1, true, 0.02, Batching::Every(1)),
        (1.0, 2, true, 0.02, Batching::Every(1)),
        (1.3, 31, true, 0.02, Batching::Every(2)),
        (1.8, 20, true, 0.5, Batching::Whole),
    ] {
        let options = SharpenOptions {
            radius: Radius::Fixed(radius),
            iterations,
            contrast: Threshold::Fixed(threshold),
            stop_early,
            part: None,
            level_scale: 1.0,
            pixels_per_site: 1.0,
        };
        ctx.set_sharpen_batching(batching);
        let what = format!("radius {radius}, {iterations} iterations, {batching:?}");
        check(&ctx, &what, &image, &options, None, 2.0, TOLERANCE);
    }
    ctx.set_sharpen_batching(Batching::Paced);
    ctx.set_sharpen_atlas_budget(96 << 20);
    // Tiny dimensions exercise the `!soft` fallback (`< 5` pixels with
    // threshold > 0) and the exact `5x5` soft-mask boundary.
    let tiny_opts = SharpenOptions {
        radius: Radius::Fixed(0.8),
        iterations: 5,
        contrast: Threshold::Fixed(0.02),
        stop_early: true,
        part: None,
        level_scale: 1.0,
        pixels_per_site: 1.0,
    };
    for (w, h) in [(3, 4), (5, 5)] {
        let mut tiny = WorkingImage::new(w, h);
        for (i, px) in tiny.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let v = if i == 0 { 2.5 } else { 0.1 + 0.05 * i as f32 };
            *px = [v, v * 0.9, v * 0.8];
        }
        check(
            &ctx,
            &format!("tiny {w}x{h}"),
            &tiny,
            &tiny_opts,
            None,
            2.0,
            TOLERANCE,
        );
    }
}

/// A part of the picture on the device: the tiles it touches are the
/// device's whole-picture sharpen of them to the bit and the
/// reference's part to its tolerance, every other pixel the picture as
/// it was, and the stats the whole picture's; over several batches of
/// tiles, as a large frame takes them, at the editor's twenty
/// iterations and at the fewer a view far out asks for.
#[test]
fn a_part_is_the_whole_pictures_sharpen_of_its_tiles() {
    let Some(ctx) = context() else {
        return;
    };
    let (w, h) = (320, 240);
    let image = textured(w, h, 1.0);
    let tile = reference::tile_for(h);
    // One padded tile's bytes or less: a band of tiles a batch.
    ctx.set_sharpen_atlas_budget(4);
    let part = reference::Part {
        x0: 50,
        y0: 70,
        x1: 170,
        y1: 130,
    };
    let (cols, bands) = part.tiles(w, h, tile);
    assert!(cols.len() > 1 && bands.len() > 1, "{cols:?} {bands:?}");
    let k = reference::BLACK_PEDESTAL;
    for iterations in [20, 6] {
        let whole = SharpenOptions {
            iterations,
            ..Default::default()
        };
        let options = SharpenOptions {
            part: Some(part),
            ..whole
        };
        let mut full = image.clone();
        let (full_stats, full_mask) = ctx
            .sharpen_image(&mut full, &whole, Some(1.0), 2.0)
            .expect("sharpens");
        let mut partial = image.clone();
        let (stats, mask) = ctx
            .sharpen_image(&mut partial, &options, Some(1.0), 2.0)
            .expect("sharpens a part");
        assert_eq!(format!("{stats:?}"), format!("{full_stats:?}"));
        assert_eq!(mask, full_mask);
        let mut moved = 0;
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 3;
                let touched = cols.contains(&(x / tile)) && bands.contains(&(y / tile));
                for c in 0..3 {
                    let (got, was) = (partial.data[i + c], image.data[i + c]);
                    if touched {
                        assert_eq!(got.to_bits(), full.data[i + c].to_bits(), "{x},{y}");
                        moved += usize::from(got != was);
                    } else {
                        let left = (was + k) - k;
                        assert!((got - left).abs() <= 1e-6 * was.abs().max(1.0), "{x},{y}");
                    }
                }
            }
        }
        assert!(moved > 0, "the part was sharpened");
        check(
            &ctx,
            &format!("a part at {iterations} iterations"),
            &image,
            &options,
            Some(1.0),
            2.0,
            TOLERANCE,
        );
    }
    ctx.set_sharpen_atlas_budget(96 << 20);
}

/// The viewport's sharpen gives way after a submission of its
/// iterations when asked, and says so; the next run, never asked, is
/// the picture of a run that was never stopped, to the bit.
#[test]
fn the_viewports_sharpen_gives_way_when_asked() {
    let Some(ctx) = context() else {
        return;
    };
    let (w, h) = (320, 240);
    let image = textured(w, h, 1.2);
    ctx.set_sharpen_atlas_budget(4);
    ctx.set_sharpen_batching(Batching::Every(1));
    let uploaded = ctx.upload(&image).expect("uploads");
    let options = SharpenOptions::default();
    let out = ctx.viewport_texture(w as u32, h as u32);
    let asked = std::cell::Cell::new(0);
    let err = ctx
        .sharpen_or_give_way(
            &uploaded,
            None,
            &options,
            Some(1.0),
            2.0,
            &out,
            (false, true),
            (SUBMIT_BUDGET, &|| {
                asked.set(asked.get() + 1);
                asked.get() == 3
            }),
        )
        .expect_err("gives way");
    assert!(matches!(err, greycard_gpu::Error::GaveWay), "{err}");
    assert_eq!(
        asked.get(),
        3,
        "asked after each submission until it stopped"
    );
    assert!(!ctx.is_lost());
    let (stats, delta) = ctx
        .sharpen_or_give_way(
            &uploaded,
            None,
            &options,
            Some(1.0),
            2.0,
            &out,
            (true, true),
            (SUBMIT_BUDGET, &|| false),
        )
        .expect("sharpens");
    let fresh = ctx.viewport_texture(w as u32, h as u32);
    let (plain, plain_delta) = ctx
        .sharpen_with_delta(&uploaded, None, &options, Some(1.0), 2.0, &fresh, true)
        .expect("sharpens");
    assert_eq!(format!("{stats:?}"), format!("{plain:?}"));
    assert_eq!(delta, Some(plain_delta));
    let rows = |t| ctx.read_viewport_rows(t, 0, h as u32).expect("reads");
    assert_eq!(rows(&out), rows(&fresh));
    ctx.set_sharpen_batching(Batching::Paced);
    ctx.set_sharpen_atlas_budget(96 << 20);
}

/// A sharpen nobody waits on, under a budget no batch of the atlas
/// fits: batches of a tile and submissions of an iteration, many more
/// of them, its whole-picture passes in bands of rows, and the picture,
/// the delta, and the stats of the default's to the bit;
/// and what it measured never paces a run under the default.
#[test]
fn a_short_budget_splits_the_batches_and_not_the_picture() {
    let Some(ctx) = context() else {
        return;
    };
    let (w, h) = (160, 120);
    let image = textured(w, h, 1.2);
    let uploaded = ctx.upload(&image).expect("uploads");
    let options = SharpenOptions::default();
    let run = |budget| {
        let out = ctx.viewport_texture(w as u32, h as u32);
        let (stats, delta) = ctx
            .sharpen_or_give_way(
                &uploaded,
                None,
                &options,
                Some(1.0),
                2.0,
                &out,
                (true, true),
                (budget, &|| false),
            )
            .expect("sharpens");
        let rows = ctx.read_viewport_rows(&out, 0, h as u32).expect("reads");
        (
            format!("{stats:?} {delta:?}"),
            rows,
            ctx.sharpen_submissions(),
        )
    };
    // Twice, so the rate the budget is read at is measured.
    run(SUBMIT_BUDGET);
    let (stats, rows, submits) = run(SUBMIT_BUDGET);
    let pace = ctx.sharpen_pace();
    assert!(pace.0.is_some(), "a rate measured");
    let (short_stats, short_rows, short_submits) = run(std::time::Duration::from_nanos(1));
    // The next run under the default is paced as if the short one never
    // ran: its batches are the atlas's and its first submission sized
    // from the default's last.
    assert_eq!(ctx.sharpen_pace(), pace, "the background's pace not kept");
    assert_eq!(short_stats, stats);
    assert!(short_rows == rows, "the picture is the default's");
    let tile = greycard_core::develop::sharpen::tile_for(h);
    let tiles = w.div_ceil(tile) * h.div_ceil(tile);
    assert!(
        short_submits as usize >= tiles * options.iterations,
        "{short_submits} submissions under the short budget, {submits} under the default"
    );
    assert!(short_submits > submits);
}

/// Under a short budget the sharpen asks whether to give way between
/// the bands of its whole-picture passes too, before any iteration: a
/// yes at the first ask stops it there, and a run never stopped asks
/// more often than its iterations' submissions alone would.
#[test]
fn a_sharpen_gives_way_between_its_bands() {
    let Some(ctx) = context() else {
        return;
    };
    let (w, h) = (160, 120);
    let image = textured(w, h, 1.2);
    let uploaded = ctx.upload(&image).expect("uploads");
    let options = SharpenOptions::default();
    let short = std::time::Duration::from_nanos(1);
    let out = ctx.viewport_texture(w as u32, h as u32);
    let run = |budget, give_way: &dyn Fn() -> bool| {
        ctx.sharpen_or_give_way(
            &uploaded,
            None,
            &options,
            Some(1.0),
            2.0,
            &out,
            (false, true),
            (budget, give_way),
        )
    };
    // A rate measured, for the bands to be sized from.
    run(SUBMIT_BUDGET, &|| false).expect("sharpens");
    let asked = std::cell::Cell::new(0);
    let err = run(short, &|| {
        asked.set(asked.get() + 1);
        true
    })
    .expect_err("gives way");
    assert!(matches!(err, greycard_gpu::Error::GaveWay), "{err}");
    assert_eq!(asked.get(), 1, "at the first band");
    assert!(!ctx.is_lost());
    asked.set(0);
    run(short, &|| {
        asked.set(asked.get() + 1);
        false
    })
    .expect("sharpens");
    let iterations = ctx.sharpen_submissions() as usize;
    assert!(
        asked.get() > iterations,
        "{} asks, {iterations} submissions",
        asked.get()
    );
}

/// Off a discrete GPU the working set is kept through an interaction
/// and let go at rest: made once for runs in a row, a run that gave way
/// among them, the picture each time the kept set's to the bit, and
/// nothing held once the picture rests. On a discrete GPU it stays at
/// rest too.
#[test]
fn a_working_set_is_kept_through_runs_and_let_go_at_rest() {
    let Some(ctx) = context() else {
        return;
    };
    let (w, h) = (160, 120);
    let image = textured(w, h, 1.2);
    let uploaded = ctx.upload(&image).expect("uploads");
    let options = SharpenOptions::default();
    let watch = ctx.sharpen_watch();
    let run = |give_way: &dyn Fn() -> bool| {
        let out = ctx.viewport_texture(w as u32, h as u32);
        let done = ctx.sharpen_or_give_way(
            &uploaded,
            None,
            &options,
            Some(1.0),
            2.0,
            &out,
            (false, true),
            (SUBMIT_BUDGET, give_way),
        );
        done.map(|(stats, _)| {
            let rows = ctx.read_viewport_rows(&out, 0, h as u32).expect("reads");
            (format!("{stats:?}"), rows)
        })
    };
    ctx.keep_sharpen_planes(true);
    let kept = run(&|| false).expect("sharpens");
    let made = watch.sets_made();
    ctx.at_rest();
    assert!(watch.bytes() > 0, "a discrete GPU's stays at rest");
    assert_eq!(ctx.kept_sizes().sharpen, Some((w as u32, h as u32)));
    ctx.keep_sharpen_planes(false);
    assert_eq!(watch.bytes(), 0, "turning it off lets it go");
    let first = run(&|| false).expect("sharpens");
    assert!(first == kept, "the picture is the kept set's");
    assert_eq!(watch.sets_made(), made + 1);
    let held = watch.bytes();
    assert_eq!(held, ctx.kept_bytes().sharpen);
    assert!(held > 0, "kept through the interaction");
    ctx.set_sharpen_batching(Batching::Every(1));
    assert!(matches!(run(&|| true), Err(greycard_gpu::Error::GaveWay)));
    ctx.set_sharpen_batching(Batching::Paced);
    let again = run(&|| false).expect("sharpens");
    assert!(again == kept);
    assert_eq!(watch.sets_made(), made + 1, "one set for the interaction");
    assert_eq!(watch.bytes(), held);
    ctx.at_rest();
    assert_eq!(watch.bytes(), 0, "nothing held at rest");
    assert_eq!(ctx.kept_bytes().sharpen, 0);
}

/// A device lost under the context (destroyed here, as a driver's
/// reset loses it) is an error and not a panic: the wait wgpu panics in
/// is caught, the context says it is lost, and every op after says so
/// without asking anything of the device.
#[test]
fn a_lost_device_is_an_error_not_a_panic() {
    let Some(ctx) = context() else {
        return;
    };
    let image = textured(96, 64, 1.0);
    let uploaded = ctx.upload(&image).expect("uploads");
    let out = ctx.viewport_texture(96, 64);
    ctx.sharpen(
        &uploaded,
        None,
        &SharpenOptions::default(),
        Some(1.0),
        2.0,
        &out,
    )
    .expect("sharpens before the loss");
    ctx.device().destroy();
    let err = ctx
        .sharpen(
            &uploaded,
            None,
            &SharpenOptions::default(),
            Some(1.0),
            2.0,
            &out,
        )
        .expect_err("a lost device fails the op");
    println!("after the loss: {err}");
    assert!(matches!(err, greycard_gpu::Error::Lost(_)), "{err}");
    assert!(ctx.is_lost());
    let again = ctx.upload(&image).err().expect("and the next op too");
    assert!(matches!(again, greycard_gpu::Error::Lost(_)), "{again}");
}

/// How long the capture sharpen takes on the device, whole, at 24 and
/// 45 MP: an ordinary frame's (Auto at a measured 0.8, factor 1), and
/// a tripod merge's at the panel's widest (factor 2, the widest kernel
/// and border). The upload and the read back are in each run; the first
/// run, which makes the working set, is reported apart. For comparing
/// two builds on one card:
/// `cargo test --release -p greycard-gpu --test sharpen sharpen_timing -- --ignored --nocapture`.
#[test]
#[ignore]
fn sharpen_timing() {
    let Some(ctx) = context() else {
        return;
    };
    let ordinary = SharpenOptions::default();
    let tripod = SharpenOptions {
        radius: Radius::Fixed(reference::MAX_RADIUS),
        ..Default::default()
    }
    .at_pixels_per_site(2.0);
    for (w, h) in [(6000usize, 4000usize), (8192, 5464)] {
        let image = textured(w, h, 1.2);
        for (what, options) in [("factor 1", &ordinary), ("factor 2.0", &tripod)] {
            let run = || {
                let mut picture = image.clone();
                let t = std::time::Instant::now();
                ctx.sharpen_image(&mut picture, options, Some(0.8), 2.0)
                    .expect("the GPU sharpen runs");
                t.elapsed().as_secs_f64() * 1000.0
            };
            let cold = run();
            let mut warm: Vec<f64> = (0..5).map(|_| run()).collect();
            warm.sort_by(f64::total_cmp);
            println!(
                "sharpen {} MP {what}: first {cold:.1} ms, median of 5 {:.1} ms",
                w * h / 1_000_000,
                warm[2]
            );
        }
    }
}
