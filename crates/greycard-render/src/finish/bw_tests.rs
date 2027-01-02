//! The black and white on skin (issue 369): a weight on the red band
//! lowered darkened skin in blotches, each pore's grey set by where its
//! hue and its chroma noise fell on the steep side of the band.

use super::*;
use greycard_edit::Edit;

/// A field of skin, `n` pixels square: Oklab lightness 0.7, chroma
/// 0.05 at a hue of 50 degrees, between the red and orange bands'
/// centers, its hue wandering four degrees in blotches twenty pixels
/// across, as skin's does, and chroma noise of 0.012 a channel,
/// smoothed over 5x5 so it is blotchy too, as a demosaiced and
/// denoised picture's is.
fn skin(n: usize) -> WorkingImage {
    skin_of(n, 0.05)
}

/// [`skin`] at another chroma.
fn skin_of(n: usize, chroma: f32) -> WorkingImage {
    let hash = |x: usize, y: usize, c: usize| {
        let mut z = (x as u64) << 32 | (y as u64) << 8 | c as u64;
        z = (z ^ (z >> 33)).wrapping_mul(0xFF51_AFD7_ED55_8CCD);
        z = (z ^ (z >> 33)).wrapping_mul(0xC4CE_B9FE_1A85_EC53);
        ((z ^ (z >> 33)) >> 40) as f32 / (1u64 << 24) as f32 - 0.5
    };
    let noise = |x: usize, y: usize, c: usize| {
        let mut s = 0.0;
        for dy in 0..5 {
            for dx in 0..5 {
                s += hash(x + dx, y + dy, c);
            }
        }
        s / 25.0 * 0.012 / 0.058
    };
    let mut data = Vec::with_capacity(n * n * 3);
    for y in 0..n {
        for x in 0..n {
            let (u, v) = (x as f32 / 20.0, y as f32 / 20.0);
            let hue = (50.0 + 4.0 * (u * 2.1).sin() * (v * 1.7 + 0.3).cos()).to_radians();
            let a = chroma * hue.cos() + noise(x, y, 0);
            let b = chroma * hue.sin() + noise(x, y, 1);
            data.extend(OKLAB.with(|ok| ok.to_rgb([0.7, a, b])));
        }
    }
    WorkingImage {
        width: n,
        height: n,
        data,
    }
}

/// The picture through the finish in black and white under `weights`,
/// each pixel's linear luminance out.
fn mono(image: &WorkingImage, weights: [f32; BANDS]) -> Vec<f32> {
    mono_at(image, 1.0, weights)
}

/// [`mono`] of a picture `reach` of its pixels to one of the full size.
fn mono_at(image: &WorkingImage, reach: f32, weights: [f32; BANDS]) -> Vec<f32> {
    let edit = Edit {
        bw: BlackWhite {
            enabled: true,
            weights,
            strength: 1.0,
        },
        ..Edit::default()
    };
    let global = Baked::global(&edit, Source::SCENE);
    let n = image.width as f32;
    let out = finish_reaching(
        image,
        reach,
        None,
        &global,
        &[],
        |x, y| ((x as f32 + 0.5) / n, (y as f32 + 0.5) / n),
        |_, _| (0.0, None),
        None,
        None,
        None,
        &crate::export::Space::Srgb.matrix(),
        |v| v,
    );
    out.as_chunks::<3>()
        .0
        .iter()
        .map(|px| decode(px[1]))
        .collect()
}

/// The picture at one over `k` of its size, each pixel the mean of `k`
/// by `k`.
fn reduced(image: &WorkingImage, k: usize) -> WorkingImage {
    let (width, height) = (image.width / k, image.height / k);
    let mut data = Vec::with_capacity(width * height * 3);
    for y in 0..height {
        for x in 0..width {
            let mut sum = [0.0f32; 3];
            for i in 0..k * k {
                let px = image.pixel(x * k + i % k, y * k + i / k);
                for c in 0..3 {
                    sum[c] += px[c] / (k * k) as f32;
                }
            }
            data.extend(sum);
        }
    }
    WorkingImage {
        width,
        height,
        data,
    }
}

/// How far the gain `weights` put on each pixel strays from its mean, in
/// stops, `pad` in from the edges, of the picture at one over `k`.
fn stray(image: &WorkingImage, k: usize, weights: [f32; BANDS]) -> f32 {
    let small = reduced(image, k);
    let reach = 1.0 / k as f32;
    let plain = mono_at(&small, reach, [0.0; BANDS]);
    let under = mono_at(&small, reach, weights);
    let (n, pad) = (small.width, 24usize.div_ceil(k).max(5));
    let gains: Vec<f32> = (pad..n - pad)
        .flat_map(|y| (pad..n - pad).map(move |x| y * n + x))
        .map(|i| (under[i] / plain[i]).log2())
        .collect();
    let mean = gains.iter().sum::<f32>() / gains.len() as f32;
    (gains.iter().map(|g| (g - mean) * (g - mean)).sum::<f32>() / gains.len() as f32).sqrt()
}

/// A picture held reduced, or exported small, has its weight no noisier
/// than at full size: the wide mean's window is no narrower in the
/// scene there.
#[test]
fn the_weight_is_no_noisier_in_a_reduced_picture() {
    let mut lowered = [0.0; BANDS];
    lowered[0] = -0.6;
    let red = greycard_edit::bw::Filter::Red.weights();
    for (name, image, weights) in [
        ("pale blue", pale_blue(192), red),
        ("skin", skin(192), lowered),
    ] {
        let full = stray(&image, 1, weights);
        let small = [2, 3, 4, 8].map(|k| (k, stray(&image, k, weights)));
        eprintln!("{name}: {full:.4} at full size, {small:.4?}");
        for (k, at) in small {
            assert!(at < 1.1 * full, "{name}, 1/{k}: {at} against {full}");
        }
    }
}

#[test]
fn a_weight_on_the_red_band_darkens_skin_evenly() {
    let n = 96;
    let image = skin(n);
    let plain = mono(&image, [0.0; BANDS]);
    let mut red = [0.0; BANDS];
    red[0] = -0.6;
    let under = mono(&image, red);
    // The gain the weight put on each pixel, in stops, away from the
    // edges, which the means read clamped.
    let mut gains = Vec::new();
    for y in 12..n - 12 {
        for x in 12..n - 12 {
            let i = y * n + x;
            gains.push((under[i] / plain[i]).log2());
        }
    }
    let mean = gains.iter().sum::<f32>() / gains.len() as f32;
    let spread =
        (gains.iter().map(|g| (g - mean) * (g - mean)).sum::<f32>() / gains.len() as f32).sqrt();
    // The skin darkened, and by much the same everywhere: 0.12 stops
    // give or take 0.034. Before the weight was read over a stretch of
    // hue from the wide mean, 0.11 give or take 0.089.
    assert!(mean < -0.09, "{mean}");
    assert!(spread < 0.045, "{spread} of {mean}");
    assert!(spread < 0.3 * -mean, "{spread} of {mean}");
}

/// A white cloud against a blue sky under the Red filter: the cloud
/// keeps its own grey to within two pixels of the sky, and the sky its
/// own. The sky is 0.082 from the cloud in Oklab a and b: at a
/// `WIDE_SIGMA` of 0.07 the cloud's mean counted the sky's taps half,
/// and the sky's darkening reached four pixels into the cloud.
#[test]
fn a_white_cloud_against_blue_sky_keeps_its_rim_to_two_pixels() {
    keeps_its_rim(1, 0);
}

/// And so in a reduced picture, in its own pixels, where the edge falls
/// between two of them and where it falls inside one.
#[test]
fn a_white_cloud_keeps_its_rim_in_a_reduced_picture() {
    for k in [2, 3, 4, 8] {
        for inside in [0, k / 2] {
            keeps_its_rim(k, inside);
        }
    }
}

/// The cloud's rim in the picture at one over `k`, its edge `inside`
/// full-size pixels into one of the reduced.
fn keeps_its_rim(k: usize, inside: usize) {
    let (w, h) = (64usize, 24usize);
    let cloud = [0.95, 0.0, 0.0];
    let sky = [0.7, -0.02, -0.0795];
    let (cloud_px, sky_px) = OKLAB.with(|ok| (ok.to_rgb(cloud), ok.to_rgb(sky)));
    let mut data = Vec::with_capacity(w * h * k * k * 3);
    for _ in 0..h * k {
        for x in 0..w * k {
            let in_cloud = x < w / 2 * k + inside;
            data.extend(if in_cloud { cloud_px } else { sky_px });
        }
    }
    let image = reduced(
        &WorkingImage {
            width: w * k,
            height: h * k,
            data,
        },
        k,
    );
    let reach = 1.0 / k as f32;
    let plain = mono_at(&image, reach, [0.0; BANDS]);
    let red = mono_at(&image, reach, greycard_edit::bw::Filter::Red.weights());
    let row = h / 2;
    let gain = |x: usize| (red[row * w + x] / plain[row * w + x]).log2();
    // Each side's own, well inside it. The sky's first whole pixel is
    // past the one the edge is in.
    let (cloud_own, sky_own) = (gain(6), gain(w - 7));
    let first = w / 2 + usize::from(inside > 0);
    let rim: Vec<(f32, f32)> = (1..=6)
        .map(|d| (gain(w / 2 - d) - cloud_own, gain(first - 1 + d) - sky_own))
        .collect();
    eprintln!("1/{k}, {inside} inside: {rim:+.3?}");
    for (d, (c, s)) in rim.iter().enumerate().skip(2) {
        assert!(
            c.abs() < 0.05,
            "1/{k}: the cloud {} px from the sky: {rim:+.3?}",
            d + 1
        );
        assert!(
            s.abs() < 0.05,
            "1/{k}: the sky {} px from the cloud: {rim:+.3?}",
            d + 1
        );
    }
}

#[test]
fn the_wide_mean_takes_out_the_noise_and_keeps_the_edges() {
    // On skin: the hue the 5x5 mean reads wanders with the noise; the
    // wide one's, far less.
    let n = 96;
    let image = skin(n);
    let local = local_ab(&image);
    let wide = wide_lab_at(&image, &local, 1.0);
    let spread = |hues: Vec<f32>| {
        let mean = hues.iter().sum::<f32>() / hues.len() as f32;
        (hues.iter().map(|h| (h - mean) * (h - mean)).sum::<f32>() / hues.len() as f32).sqrt()
    };
    let inside = || (12..n - 12).flat_map(|y| (12..n - 12).map(move |x| y * n + x));
    let near = spread(inside().map(|i| local[i][1].atan2(local[i][0])).collect());
    let far = spread(inside().map(|i| wide[i][2].atan2(wide[i][1])).collect());
    assert!(far < 0.6 * near, "{far} {near}");
    // Skin against a blue shirt, the edge down the middle: a pixel
    // three to the skin's side reads skin, though a third of its taps
    // are past the edge, and one two to the shirt's side, the shirt.
    // And the same at four stops down, the distance being over the
    // lightness: a dark edge is kept as a light one is.
    for ev in [0.0f32, -4.0] {
        let k = 2f32.powf(ev / 3.0);
        let (w, h) = (24usize, 12usize);
        let skin_lab = [0.7 * k, 0.032 * k, 0.038 * k];
        let shirt_lab = [0.6 * k, -0.03 * k, -0.1 * k];
        let (skin_px, shirt_px) = OKLAB.with(|ok| (ok.to_rgb(skin_lab), ok.to_rgb(shirt_lab)));
        let mut data = Vec::new();
        for _ in 0..h {
            for x in 0..w {
                data.extend(if x < w / 2 { skin_px } else { shirt_px });
            }
        }
        let edge = WorkingImage {
            width: w,
            height: h,
            data,
        };
        let local = local_ab(&edge);
        let wide = wide_lab_at(&edge, &local, 1.0);
        let at = |x: usize| wide[(h / 2) * w + x];
        let near = |got: [f32; 3], want: [f32; 3], tol: f32| {
            (0..3).all(|c| (got[c] - want[c]).abs() < tol * k)
        };
        let (s, b) = (at(w / 2 - 3), at(w / 2 + 2));
        assert!(near(s, skin_lab, 0.004), "{ev}: {s:?}");
        assert!(near(b, shirt_lab, 0.004), "{ev}: {b:?}");
        // Far from the edge, a flat field reads itself, its edges
        // clamped, to the half float it is held in.
        for lab in wide.iter().take(3) {
            assert!(near(*lab, skin_lab, 5e-4), "{ev}: {lab:?}");
        }
    }
}

#[test]
fn the_weight_skin_takes_is_the_same_at_any_exposure() {
    // The same skin two stops down and up, and in shade: the wide mean
    // made of it, and the gain the weights put on it, are the same.
    // Skin a little more saturated than [`skin`]'s, so its chroma is
    // past the confidence's ramp (`mixer::CHROMA_FULL`) two stops down
    // too: the ramp is of the chroma, and below it a color fades toward
    // its grey, darker the more.
    let n = 48;
    let image = skin_of(n, 0.08);
    let local = local_ab(&image);
    let wide = wide_lab_at(&image, &local, 1.0);
    let mut bw = BlackWhite {
        enabled: true,
        ..BlackWhite::OFF
    };
    bw.weights[1] = -1.0;
    let gain = |c: [f32; 3], reference: Reference, bw: &BlackWhite| {
        let off = Mixer {
            enabled: false,
            ..Mixer::default()
        };
        let color = greycard_edit::Color::default();
        let out = mix_with(c, &off, &color, bw, &Tint::OFF, Some(reference));
        let flat = BlackWhite {
            weights: [0.0; BANDS],
            ..*bw
        };
        let plain = mix_with(c, &off, &color, &flat, &Tint::OFF, Some(reference));
        (oklab(out)[0] / oklab(plain)[0]).log2() * 3.0
    };
    for ev in [-2.0f32, 2.0] {
        let g = 2f32.powf(ev);
        let shaded = WorkingImage {
            data: image.data.iter().map(|v| v * g).collect(),
            ..image.clone()
        };
        let local_g = local_ab(&shaded);
        let wide_g = wide_lab_at(&shaded, &local_g, 1.0);
        for i in [n * n / 2 + 7, n * 10 + 30, n * 30 + 12] {
            let px = image.pixel(i % n, i / n);
            let at = gain(
                px,
                Reference {
                    mean: local[i],
                    wide: Some(wide[i]),
                },
                &bw,
            );
            // The exposure: the same mean, scaled.
            let exposed = gain(
                px.map(|v| v * g),
                Reference {
                    mean: local[i],
                    wide: Some(wide[i]),
                }
                .scaled(g.cbrt()),
                &bw,
            );
            // The shade: the mean made of the darker picture.
            let shade = gain(
                px.map(|v| v * g),
                Reference {
                    mean: local_g[i],
                    wide: Some(wide_g[i]),
                },
                &bw,
            );
            assert!(at < -0.2, "{at}");
            assert!((exposed - at).abs() < 1e-3, "{ev}: {at} {exposed}");
            assert!((shade - at).abs() < 1e-3, "{ev}: {at} {shade}");
        }
    }
}

/// The autocorrelation of `v`, an `n` square, less its 13-pixel mean,
/// `lag` pixels along the rows and the columns, both ways' mean, `pad`
/// in from its edges.
fn repeats(v: &[f32], n: usize, pad: usize, lag: usize) -> f32 {
    let t = n - 2 * pad;
    let mut high = Vec::with_capacity(t * t);
    for y in pad..n - pad {
        for x in pad..n - pad {
            let mean = (y - 6..=y + 6)
                .map(|r| v[r * n + x - 6..=r * n + x + 6].iter().sum::<f32>())
                .sum::<f32>()
                / 169.0;
            high.push(v[y * n + x] - mean);
        }
    }
    let own = high.iter().map(|v| v * v).sum::<f32>() / (t * t) as f32;
    let mut sum = 0.0;
    for i in 0..t {
        for j in 0..t - lag {
            sum += high[i * t + j] * high[i * t + j + lag];
            sum += high[j * t + i] * high[(j + lag) * t + i];
        }
    }
    sum / (2 * t * (t - lag)) as f32 / own
}

/// A flat pale blue off an X-Trans sensor, `n` pixels square: its chroma
/// on the confidence's ramp, where the noise left in the mean moves the
/// weight most; demosaiced by the default, whose flat noise is colored
/// and as wide as a few pixels.
fn pale_blue(n: usize) -> WorkingImage {
    use greycard_core::DemosaicMethod;
    use greycard_core::develop::demosaic_cfa_balanced;
    use greycard_core::develop::dual::DualContrast;
    use greycard_core::develop::noise::NoiseModel;
    use greycard_core::raw::CfaPattern;
    let pattern = CfaPattern::xtrans();
    let (hue, chroma) = (255f32.to_radians(), 0.014);
    let blue = OKLAB.with(|ok| ok.to_rgb([0.7, chroma * hue.cos(), chroma * hue.sin()]));
    // A base ISO's shot noise, and what a camera's matrix adds to it.
    let model = NoiseModel {
        a: [6e-4, 2e-4, 4e-4],
        b: [1e-6; 3],
    };
    let mut state = 0x2545_f491_4f6c_dd1du64;
    let mut uniform = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 40) as f32 / (1u64 << 24) as f32
    };
    let samples: Vec<f32> = (0..n * n)
        .map(|i| {
            let c = pattern.color_at(i / n, i % n).rgb_index().expect("RGB");
            let (u, v) = (uniform().max(1e-7), uniform());
            let gauss = (-2.0 * u.ln()).sqrt() * (std::f32::consts::TAU * v).cos();
            blue[c] + model.sigma(c, blue[c]) * gauss
        })
        .collect();
    let (data, _) = demosaic_cfa_balanced(
        &samples,
        n,
        n,
        &pattern,
        DemosaicMethod::Markesteijn3Bilinear,
        DualContrast::Noise(model),
        None,
    )
    .expect("the demosaic");
    WorkingImage {
        width: n,
        height: n,
        data,
    }
}

/// [`pale_blue`] under the Red filter: the grey carries no weave of the
/// wide mean's own taps (issue 1258).
#[test]
fn a_pale_blue_off_x_trans_takes_no_weave_under_the_red_filter() {
    let n = 168;
    let image = pale_blue(n);
    let stops = |weights| -> Vec<f32> {
        let grey = mono(&image, weights);
        grey.iter().map(|v| v.max(1e-6).log2()).collect()
    };
    let plain = stops([0.0; BANDS]);
    let red = stops(greycard_edit::bw::Filter::Red.weights());
    // A lattice repeats at its step and not a pixel short of it or past
    // it; noise, however wide its blotches, falls off evenly.
    let lattice = |v: &[f32], lag: usize| {
        let at = |lag| repeats(v, n, 24, lag);
        at(lag) - 0.5 * (at(lag - 1) + at(lag + 1))
    };
    for lag in 2..=8 {
        let (with, without) = (lattice(&red, lag), lattice(&plain, lag));
        eprintln!("{lag} pixels: {with:+.3} under the filter, {without:+.3} without");
        assert!(with - without < 0.08, "{lag}: {with} {without}");
    }
}
