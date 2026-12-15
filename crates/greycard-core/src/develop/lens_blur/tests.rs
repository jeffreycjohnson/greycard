use super::*;

fn picture(w: usize, h: usize, f: impl Fn(usize, usize) -> [f32; 3]) -> WorkingImage {
    let mut data = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        for x in 0..w {
            data.extend_from_slice(&f(x, y));
        }
    }
    WorkingImage::from_data(w, h, data).unwrap()
}

fn plane(w: usize, h: usize, f: impl Fn(usize, usize) -> f32) -> Vec<f32> {
    (0..w * h).map(|i| f(i % w, i / w)).collect()
}

/// A repeatable value in 0..1 for a pixel.
fn noise(x: usize, y: usize, seed: usize) -> f32 {
    let mut v = (x as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (y as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F)
        ^ (seed as u64).wrapping_mul(0x1656_67B1_9E37_79F9);
    v ^= v >> 29;
    v = v.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    v ^= v >> 32;
    (v % 10_000) as f32 / 10_000.0
}

const FOCUS: Focus = Focus {
    disparity: 0.5,
    range: 0.0,
};

fn blur_at(radius: f32) -> Blur {
    Blur {
        radius,
        boost: 0.0,
        clip: 1.0,
    }
}

fn energy(image: &WorkingImage) -> f64 {
    image.data.iter().map(|&v| v as f64).sum()
}

#[test]
fn the_bins_split_each_pixel_linearly() {
    for c in [-1.0f32, -0.7, -0.04, -0.01, 0.0, 0.03, 0.5, 2.0, 5.0, -3.0] {
        let total: f32 = (0..BINS.len()).map(|k| share(c, k)).sum();
        assert!((total - 1.0).abs() < 1e-6, "{c}: {total}");
    }
    assert_eq!(share(0.0, FOCUS_BIN), 1.0);
    assert_eq!(share(-1.0, 0), 1.0);
    assert!((share(-0.02, FOCUS_BIN) - 0.5).abs() < 1e-6);
    // Inside the range in focus; at infinity the deepest bin.
    let f = Focus {
        disparity: 0.5,
        range: 0.1,
    };
    assert_eq!(relative_coc(0.52, &f), 0.0);
    assert_eq!(relative_coc(0.0, &FOCUS), -1.0);
    assert_eq!(relative_coc(1.0, &FOCUS), 1.0);
    assert_eq!(relative_coc(f32::NAN, &FOCUS), 0.0);
    assert_eq!(relative_coc(10.0, &FOCUS), 2.0);
}

#[test]
fn amount_0_is_the_picture_to_the_bit() {
    let (w, h) = (61usize, 47usize);
    let image = picture(w, h, |x, y| {
        [noise(x, y, 1), 2.0 * noise(x, y, 2), noise(x, y, 3)]
    });
    let q = plane(w, h, |x, y| noise(x, y, 4));
    for radius in [0.0f32, 0.2] {
        let out = lens_blur(&image, &q, None, &FOCUS, &blur_at(radius));
        assert!(
            out.data
                .iter()
                .zip(&image.data)
                .all(|(a, b)| a.to_bits() == b.to_bits())
        );
        let prepared = prepare(&image, &q, None, &FOCUS);
        let out = blur(&image, &prepared, &blur_at(radius), prepared.rect());
        assert!(
            out.data
                .iter()
                .zip(&image.data)
                .all(|(a, b)| a.to_bits() == b.to_bits())
        );
    }
    assert_eq!(radius(0.0, 6000, 4000), 0.0);
    assert!((radius(100.0, 6000, 4000) - 90.0).abs() < 1e-3);
}

/// One plane of depth, all of it behind the focus: the blur moves
/// light and keeps all of it.
#[test]
fn one_depth_plane_keeps_its_energy() {
    for (radius, w, h) in [(6.0f32, 90usize, 70usize), (40.0, 200, 150)] {
        let image = picture(w, h, |x, y| {
            [noise(x, y, 5), noise(x, y, 6) * 3.0, noise(x, y, 7) * 0.1]
        });
        let q = vec![0.0f32; w * h];
        let out = lens_blur(&image, &q, None, &FOCUS, &blur_at(radius));
        let (a, b) = (energy(&image), energy(&out));
        assert!(((b - a) / a).abs() < 1e-4, "radius {radius}: {a} to {b}");
        // And it did blur.
        let moved: f64 = out
            .data
            .iter()
            .zip(&image.data)
            .map(|(p, q)| (p - q).abs() as f64)
            .sum();
        assert!(moved / a > 0.1);
    }
}

/// A point behind the focus makes a flat disc of radius `R`: the area
/// over half its height is `pi R^2` within a pixel of radius, and
/// inside its rim it is flat.
#[test]
fn a_point_makes_a_flat_disc_of_its_radius() {
    for (radius, w, h) in [(6.0f32, 41usize, 41usize), (40.0, 200, 200)] {
        let (cx, cy) = (w / 2, h / 2);
        let image = picture(w, h, |x, y| {
            if (x, y) == (cx, cy) {
                [1.0; 3]
            } else {
                [0.0; 3]
            }
        });
        let q = vec![0.0f32; w * h];
        let out = lens_blur(&image, &q, None, &FOCUS, &blur_at(radius));
        let lum: Vec<f32> = out.data.chunks(3).map(|p| p[0]).collect();
        let total: f32 = lum.iter().sum();
        let plateau = total / (std::f32::consts::PI * radius * radius);
        let area = lum.iter().filter(|&&v| v > plateau / 2.0).count() as f32;
        let measured = (area / std::f32::consts::PI).sqrt();
        assert!(
            (measured - radius).abs() <= 1.0,
            "radius {radius}: measured {measured}"
        );
        let s = step_of(radius) as f32;
        let inside: Vec<f32> = (0..w * h)
            .filter(|&i| {
                let (x, y) = ((i % w) as f32 - cx as f32, (i / w) as f32 - cy as f32);
                (x * x + y * y).sqrt() < radius - 2.0 * s
            })
            .map(|i| lum[i])
            .collect();
        let mean = inside.iter().sum::<f32>() / inside.len() as f32;
        assert!(
            inside.iter().all(|v| (v - mean).abs() < 0.02 * mean),
            "radius {radius}: not flat inside"
        );
    }
}

/// A subject in focus on the left, the background far behind on the
/// right: no more than 1% of the subject's light reaches the background
/// a pixel past the edge, and the subject is not touched.
#[test]
fn a_depth_step_keeps_the_subject_out_of_the_background() {
    let (w, h, edge) = (120usize, 60usize, 60usize);
    let image = picture(w, h, |x, _| {
        if x < edge {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 0.05, 0.4 + 0.004 * x as f32]
        }
    });
    let q = plane(w, h, |x, _| if x < edge { 0.5 } else { 0.0 });
    let out = lens_blur(&image, &q, None, &FOCUS, &blur_at(20.0));
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) * 3;
            if x < edge {
                for c in 0..3 {
                    assert_eq!(out.data[i + c].to_bits(), image.data[i + c].to_bits());
                }
            } else if x > edge {
                assert!(out.data[i] < 0.01, "red {} at {x}", out.data[i]);
            }
        }
    }
}

/// A light just behind the subject's edge stays hidden behind it; a
/// light in front of the subject spills over it.
#[test]
fn a_light_behind_the_edge_hides_and_one_in_front_spills() {
    let (w, h, edge) = (120usize, 60usize, 60usize);
    let base = |_: usize, _: usize| [0.2f32; 3];
    let behind = picture(w, h, |x, y| {
        if (x, y) == (edge + 3, h / 2) {
            [50.0; 3]
        } else {
            base(x, y)
        }
    });
    let q = plane(w, h, |x, _| if x < edge { 0.5 } else { 0.0 });
    let out = lens_blur(&behind, &q, None, &FOCUS, &blur_at(12.0));
    for y in 0..h {
        for x in 0..edge {
            let i = (y * w + x) * 3;
            assert_eq!(out.data[i].to_bits(), behind.data[i].to_bits());
        }
    }
    // Its disc is on the background side.
    let i = (h / 2 * w + edge + 8) * 3;
    assert!(out.data[i] > 0.25, "{}", out.data[i]);

    let (px, py) = (edge - 10, h / 2);
    let front = picture(w, h, |x, y| {
        if (x, y) == (px, py) {
            [50.0; 3]
        } else {
            base(x, y)
        }
    });
    let q = plane(w, h, |x, y| {
        if (x, y) == (px, py) {
            1.0
        } else if x < edge {
            0.5
        } else {
            0.0
        }
    });
    let out = lens_blur(&front, &q, None, &FOCUS, &blur_at(6.0));
    // Spread over the subject around it, a radius of 6 at its bin.
    for (dx, dy) in [(-4i32, 0i32), (0, 4), (3, -3)] {
        let (x, y) = ((px as i32 + dx) as usize, (py as i32 + dy) as usize);
        let i = (y * w + x) * 3;
        assert!(out.data[i] > 0.3, "{} at {dx},{dy}", out.data[i]);
    }
}

/// A subject composited over a background under a soft matte: with the
/// matte handed in, the blur of a background that is a plain gradient
/// gives back the composite, the soft edge kept and no fringe of the
/// subject's color left over the background.
#[test]
fn a_known_composite_comes_back_through_the_matte() {
    let (w, h) = (120usize, 100usize);
    let alpha = plane(w, h, |x, y| {
        let d = ((x as f32 - 60.0).powi(2) + (y as f32 - 50.0).powi(2)).sqrt();
        ((28.0 - d) / 6.0 + 0.5).clamp(0.0, 1.0)
    });
    let fg = |x: usize, y: usize| [0.8, 0.35 + 0.002 * x as f32, 0.1 + 0.001 * y as f32];
    let bg = |x: usize, _: usize| [0.05, 0.15 + 0.001 * x as f32, 0.5];
    let image = picture(w, h, |x, y| {
        let (f, b, a) = (fg(x, y), bg(x, y), alpha[y * w + x]);
        [0, 1, 2].map(|c| a * f[c] + (1.0 - a) * b[c])
    });
    // The depth knows only the far background; the matte the subject.
    let q = vec![0.0f32; w * h];
    let out = lens_blur(&image, &q, Some(&alpha), &FOCUS, &blur_at(10.0));
    let (mut err, mut n) = (0.0f64, 0usize);
    for y in 15..h - 15 {
        for x in 15..w - 15 {
            let i = y * w + x;
            for c in 0..3 {
                err += (out.data[3 * i + c] - image.data[3 * i + c]).abs() as f64;
                n += 1;
            }
        }
    }
    let err = err / n as f64;
    assert!(err < 2e-3, "mean difference {err}");
}

/// A scene at twice the resolution with twice the radius, averaged down,
/// meets the scene at one.
#[test]
fn twice_the_scene_averaged_down_meets_the_scene() {
    let scene = |x: f32, y: f32| -> ([f32; 3], f32) {
        let subject = (x - 50.0).powi(2) + (y - 40.0).powi(2) < 18.0f32.powi(2);
        let bar = (95.0..101.0).contains(&x);
        if bar {
            ([0.1, 0.4, 0.1], 1.0)
        } else if subject {
            ([0.7, 0.4, 0.3], 0.5)
        } else {
            let t = 0.3 + 0.2 * (x / 7.0).sin() * (y / 9.0).cos();
            ([t, 0.5 * t, 0.2], 0.1)
        }
    };
    let make = |k: usize| {
        let (w, h) = (128 * k, 96 * k);
        let at = |x: usize, y: usize| {
            scene(
                (x as f32 + 0.5) / k as f32 - 0.5,
                (y as f32 + 0.5) / k as f32 - 0.5,
            )
        };
        let image = picture(w, h, |x, y| at(x, y).0);
        let q = plane(w, h, |x, y| at(x, y).1);
        lens_blur(&image, &q, None, &FOCUS, &blur_at(10.0 * k as f32))
    };
    let (one, two) = (make(1), make(2));
    let (w, h) = (one.width, one.height);
    let mut diffs = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        for x in 0..w {
            for c in 0..3 {
                let at = |xx: usize, yy: usize| two.data[(yy * two.width + xx) * 3 + c];
                let down = (at(2 * x, 2 * y)
                    + at(2 * x + 1, 2 * y)
                    + at(2 * x, 2 * y + 1)
                    + at(2 * x + 1, 2 * y + 1))
                    / 4.0;
                diffs.push((down - one.data[(y * w + x) * 3 + c]).abs());
            }
        }
    }
    diffs.sort_by(f32::total_cmp);
    let mean = diffs.iter().map(|&d| d as f64).sum::<f64>() / diffs.len() as f64;
    let p99 = diffs[diffs.len() * 99 / 100];
    assert!(mean < 4e-3, "mean {mean}");
    assert!(p99 < 0.02, "p99 {p99}");
}

/// The blur of tiles, each read with its margin, is the blur of the
/// whole to the bit.
#[test]
fn tiles_are_the_whole_to_the_bit() {
    let (w, h) = (150usize, 110usize);
    let image = picture(w, h, |x, y| {
        let v = noise(x, y, 9);
        if v > 0.995 {
            [3.0; 3]
        } else {
            [v, 0.5 * v, 0.3]
        }
    });
    let q = plane(w, h, |x, y| {
        if (x as i32 - 70).pow(2) + (y as i32 - 50).pow(2) < 900 {
            0.5
        } else if x > 120 {
            0.9
        } else {
            0.05 + 0.002 * y as f32
        }
    });
    let params = Blur {
        radius: 14.0,
        boost: 0.6,
        clip: 1.0,
    };
    let prepared = prepare(&image, &q, None, &FOCUS);
    let whole = blur(&image, &prepared, &params, prepared.rect());
    let m = margin(params.radius);
    let (tw, th) = (37usize, 29usize);
    for ty in (0..h).step_by(th) {
        for tx in (0..w).step_by(tw) {
            let out = Rect {
                x: tx,
                y: ty,
                width: tw.min(w - tx),
                height: th.min(h - ty),
            };
            let x0 = tx.saturating_sub(m);
            let y0 = ty.saturating_sub(m);
            let win = Rect {
                x: x0,
                y: y0,
                width: (out.x + out.width + m).min(w) - x0,
                height: (out.y + out.height + m).min(h) - y0,
            };
            let part = prepared.window(win);
            let mut data = Vec::new();
            for y in win.y..win.y + win.height {
                data.extend_from_slice(
                    &image.data[(y * w + win.x) * 3..(y * w + win.x + win.width) * 3],
                );
            }
            let sub = WorkingImage::from_data(win.width, win.height, data).unwrap();
            let tile = blur(&sub, &part, &params, out);
            for y in 0..out.height {
                for x in 0..out.width {
                    for c in 0..3 {
                        let a = tile.data[(y * out.width + x) * 3 + c];
                        let b = whole.data[((y + ty) * w + x + tx) * 3 + c];
                        assert_eq!(a.to_bits(), b.to_bits(), "at {},{}", x + tx, y + ty);
                    }
                }
            }
        }
    }
}

/// The blur by strips of the whole frame's planes is the whole's to the
/// bit, at every strip height down to one row, with Boost and without.
#[test]
fn strips_are_the_whole_to_the_bit() {
    let (w, h) = (140usize, 96usize);
    let image = picture(w, h, |x, y| {
        let v = noise(x, y, 4);
        if v > 0.99 {
            [2.5; 3]
        } else {
            [v, 0.4, 0.6 * v]
        }
    });
    let q = plane(w, h, |x, y| {
        if (x as i32 - 50).pow(2) + (y as i32 - 40).pow(2) < 700 {
            0.5
        } else if y > 80 {
            0.95
        } else {
            0.04 + 0.003 * x as f32
        }
    });
    let prepared = prepare(&image, &q, None, &FOCUS);
    // 12 px gathers at full taps up to its widest bin (24 px, a step of
    // 2); 40 px gathers every bin past 16 px averaged down, by steps of
    // 2 to 5, which the strips' heights are not multiples of.
    for (radius, boost) in [(12.0, 0.0), (12.0, 0.7), (40.0, 0.0), (40.0, 0.7)] {
        assert!(radius < 16.0 || step_of(radius * 2.0) == 5);
        let params = Blur {
            radius,
            boost,
            clip: 1.0,
        };
        let whole = blur(&image, &prepared, &params, prepared.rect());
        for rows in [1, 7, 33, 95, 96, 500] {
            let strips = blur_strips(&image, &prepared, &params, rows);
            assert!(
                strips
                    .data
                    .iter()
                    .zip(&whole.data)
                    .all(|(a, b)| a.to_bits() == b.to_bits()),
                "radius {radius}, boost {boost}, {rows} rows"
            );
        }
    }
}

/// Boost raises a lone light at the clip by up to four times where it
/// is fully out of focus, leaves a value under the knee alone, and
/// spares a light among many, whose blur would only merge into white.
#[test]
fn boost_raises_only_lone_lights() {
    assert_eq!(boosted([0.5; 3], -1.0, 1.0, 1.0, 0.0), [0.5; 3]);
    assert_eq!(boosted([1.0; 3], -1.0, 1.0, 1.0, 0.0), [4.0; 3]);
    assert_eq!(boosted([1.0; 3], 0.0, 1.0, 1.0, 0.0), [1.0; 3]);
    assert_eq!(boosted([1.0; 3], -1.0, 0.0, 1.0, 0.0), [1.0; 3]);
    assert_eq!(boosted([1.0; 3], -1.0, 1.0, 1.0, BOOST_CROWD), [1.0; 3]);
    let half = boosted([1.0; 3], -1.0, 0.5, 1.0, 0.0)[0];
    assert!((half - 2.5).abs() < 1e-6);
    let boost = Blur {
        radius: 40.0,
        boost: 1.0,
        clip: 1.0,
    };
    let (w, h) = (200usize, 200usize);
    let q = vec![0.0f32; w * h];
    // A lone light behind the focus brightens its disc nearly fourfold.
    let lone = picture(w, h, |x, y| {
        if (x, y) == (100, 100) {
            [1.0; 3]
        } else {
            [0.0; 3]
        }
    });
    let ratio = energy(&lens_blur(&lone, &q, None, &FOCUS, &boost))
        / energy(&lens_blur(&lone, &q, None, &FOCUS, &blur_at(40.0)));
    assert!((ratio - 4.0).abs() < 0.05, "{ratio}");
    // A field where every other pixel is a light is not raised.
    let crowd = picture(
        w,
        h,
        |x, y| if (x + y) % 2 == 0 { [1.0; 3] } else { [0.0; 3] },
    );
    let ratio = energy(&lens_blur(&crowd, &q, None, &FOCUS, &boost))
        / energy(&lens_blur(&crowd, &q, None, &FOCUS, &blur_at(40.0)));
    assert!((ratio - 1.0).abs() < 1e-3, "{ratio}");
}

#[test]
fn empty_and_nan_inputs_are_answered() {
    let empty = WorkingImage::new(0, 0);
    let out = lens_blur(&empty, &[], None, &FOCUS, &blur_at(10.0));
    assert_eq!((out.width, out.height), (0, 0));
    let one = picture(1, 1, |_, _| [0.3; 3]);
    let out = lens_blur(&one, &[0.0], None, &FOCUS, &blur_at(10.0));
    assert!((out.data[0] - 0.3).abs() < 1e-6);
    let (w, h) = (20usize, 15usize);
    let image = picture(w, h, |x, y| {
        if x == 4 && y == 4 {
            [f32::NAN, f32::INFINITY, -1.0]
        } else {
            [0.2, 0.3, 0.4]
        }
    });
    let q = plane(w, h, |x, _| if x == 7 { f32::NAN } else { 0.1 });
    let matte = plane(w, h, |x, _| if x == 9 { f32::NAN } else { 0.0 });
    let out = lens_blur(&image, &q, Some(&matte), &FOCUS, &blur_at(5.0));
    for (i, v) in out.data.iter().enumerate() {
        if i / 3 != 4 * w + 4 {
            assert!(v.is_finite(), "{i}");
        }
    }
}

/// A slow slope of depth, in front of the focus and behind it, under a
/// picture of soft vertical bars: each row keeps the picture's mean,
/// with nothing from under the layers showing through in the middle of
/// a bin, and the bars soften steadily with the blur, no step where one
/// bin hands over to the next.
#[test]
fn a_smooth_depth_ramp_gives_a_smooth_blur() {
    let (w, h) = (256usize, 240usize);
    let image = picture(w, h, |x, _| {
        [0.3 + 0.2 * (x as f32 * std::f32::consts::TAU / 64.0).sin(); 3]
    });
    // In front: c from 0 at the top to 2 at the bottom; behind: from -1
    // at the top to 0 at the bottom.
    for front in [true, false] {
        let q = plane(w, h, |_, y| {
            let t = y as f32 / (h - 1) as f32;
            if front {
                0.5 * (1.0 + 2.0 * t)
            } else {
                0.5 * t
            }
        });
        let out = lens_blur(&image, &q, None, &FOCUS, &blur_at(8.0));
        let rows: Vec<(f32, f32)> = (20..h - 20)
            .map(|y| {
                let row: Vec<f32> = (64..192).map(|x| out.data[(y * w + x) * 3]).collect();
                let mean = row.iter().sum::<f32>() / row.len() as f32;
                let (lo, hi) = row
                    .iter()
                    .fold((f32::MAX, f32::MIN), |(a, b), &v| (a.min(v), b.max(v)));
                (mean, hi - lo)
            })
            .collect();
        for (i, &(mean, _)) in rows.iter().enumerate() {
            assert!(
                (mean - 0.3).abs() < 0.005,
                "front {front}, row {}: mean {mean}",
                i + 20
            );
        }
        for (i, p) in rows.windows(2).enumerate() {
            // Softer with every row in front, sharper behind.
            let step = if front {
                p[0].1 - p[1].1
            } else {
                p[1].1 - p[0].1
            };
            assert!(
                step > -5e-3,
                "front {front}, row {}: {} to {}",
                i + 20,
                p[0].1,
                p[1].1
            );
        }
    }
}

/// A range's edge is smooth: the blur leaves the range with no corner.
#[test]
fn the_focus_range_has_a_soft_edge() {
    let f = Focus {
        disparity: 0.5,
        range: 0.2,
    };
    let c = |d: f32| relative_coc(0.5 * (1.0 + d), &f);
    assert_eq!(c(0.05), 0.0);
    assert!(c(0.15) > 0.0 && c(0.15) < 0.02);
    let slopes: Vec<f32> = (0..200)
        .map(|i| {
            let d = 0.05 + i as f32 * 0.002;
            (c(d + 1e-3) - c(d)) / 1e-3
        })
        .collect();
    assert!(slopes.windows(2).all(|p| (p[1] - p[0]).abs() < 0.05));
    // The range does not take from the deepest blur behind.
    assert_eq!(relative_coc(0.0, &f), -1.0);
}

/// The matte's spread is its disparities' middle and tails.
#[test]
fn the_matte_spread_is_read_under_it() {
    let q: Vec<f32> = (0..100).map(|i| i as f32 / 100.0).collect();
    let matte: Vec<f32> = (0..100).map(|i| if i >= 50 { 1.0 } else { 0.2 }).collect();
    let s = matte_spread(&q, &matte).unwrap();
    assert!((s.median - 0.745).abs() < 0.011, "{s:?}");
    assert!(s.low < s.median && s.median < s.high);
    assert_eq!(matte_spread(&q, &vec![0.0; 100]), None);
}

/// A bright lamp in front of the focus beside a wall in focus, and a
/// dark pillar nearer still past the wall: the pillar's soft edge shows
/// the wall it stands before, never the lamp's light, which the wall
/// between does not carry either.
#[test]
fn a_front_edge_shows_what_stands_behind_it() {
    let (w, h) = (300usize, 200usize);
    let image = picture(w, h, |x, y| {
        if (85..115).contains(&x) && (85..115).contains(&y) {
            [5.0; 3]
        } else if x >= 150 {
            [0.01; 3]
        } else {
            [0.05; 3]
        }
    });
    let qf = 0.1f32;
    let q = plane(w, h, |x, y| {
        if (85..115).contains(&x) && (85..115).contains(&y) {
            qf * 1.45
        } else if x >= 150 {
            qf * 1.6
        } else {
            qf
        }
    });
    let f = Focus {
        disparity: qf,
        range: 0.0,
    };
    let out = lens_blur(&image, &q, None, &f, &blur_at(30.0));
    let row: Vec<f32> = (128..200).map(|x| out.data[(100 * w + x) * 3]).collect();
    assert!(row.iter().all(|&v| v <= 0.0501), "{row:?}");
    assert!(row.windows(2).all(|p| p[1] <= p[0] + 1e-4), "{row:?}");
}

/// A soft, dark leaf in focus whose alpha the depth gives noisily, over a
/// dark background far behind, in a frame whose other in-focus things
/// and other background are bright (so the estimate starts far from the
/// leaf's colors):
/// where the alpha is noisy the result stays between the picture and the
/// blurred background, with no line of dots along the edge of the alpha.
#[test]
fn a_noisy_alpha_over_a_dark_picture_leaves_no_line() {
    let (w, h) = (200usize, 160usize);
    let bright = |x: usize, y: usize| x >= 150 && y < 40;
    let sky = |x: usize, y: usize| x < 40 && y < 20;
    let image = picture(w, h, |x, y| {
        let grain = 0.004 * (noise(x, y, 11) - 0.5);
        if bright(x, y) {
            [3.0, 2.5, 0.3]
        } else if sky(x, y) {
            [1.5, 1.6, 2.0]
        } else if x < 80 {
            [0.02 + grain, 0.022 + grain, 0.018 + grain]
        } else {
            [0.03 + grain, 0.035 + grain, 0.02 + grain]
        }
    });
    // Behind on the left; on the right in focus, the alpha noisy over
    // twenty columns (c from -0.04 to 0).
    let q = plane(w, h, |x, y| {
        if bright(x, y) || x >= 100 {
            0.5
        } else if x < 80 {
            0.0
        } else {
            0.5 * (1.0 - 0.04 * noise(x, y, 12))
        }
    });
    let out = lens_blur(&image, &q, None, &FOCUS, &blur_at(20.0));
    let (mut low, mut high) = (f32::MAX, f32::MIN);
    for y in 60..h - 10 {
        for x in 80..100 {
            let i = (y * w + x) * 3;
            for c in 0..3 {
                let v = out.data[i + c];
                let lo = image.data[i + c].min(0.016);
                let hi = image.data[i + c].max(0.037);
                low = low.min(v / lo);
                high = high.max(v / hi);
            }
        }
    }
    assert!(
        low > 0.85 && high < 1.15,
        "from {low} to {high} of the bounds"
    );
}

/// A thin light post behind the focus, between two bins, on a plain far
/// background: it spreads by its own circle of confusion, never by the
/// farther bin's whole disc.
#[test]
fn a_thin_object_behind_blurs_at_its_own_radius() {
    let (w, h, r) = (400usize, 60usize, 100.0f32);
    for c in [-0.04f32, -0.07] {
        let image = picture(w, h, |x, _| {
            if (199..202).contains(&x) {
                [1.0; 3]
            } else {
                [0.2; 3]
            }
        });
        let q = plane(w, h, |x, _| {
            if (199..202).contains(&x) {
                0.5 * (1.0 + c)
            } else {
                0.0
            }
        });
        let out = lens_blur(&image, &q, None, &FOCUS, &blur_at(r));
        let y = h / 2;
        let (mut m0, mut m2) = (0.0f64, 0.0f64);
        for x in 150..250 {
            let e = (out.data[(y * w + x) * 3] - 0.2).max(0.0) as f64;
            m0 += e;
            m2 += e * (x as f64 - 200.0).powi(2);
        }
        let sigma = (m2 / m0).sqrt();
        let own = ((r * c.abs()).powi(2) as f64 / 4.0 + 0.75).sqrt();
        assert!(sigma < 1.25 * own, "c {c}: spread {sigma}, own {own}");
    }
}

/// Values that are not numbers in the focus, an infinite disparity, and
/// a radius that is not a number are all answered.
#[test]
fn nan_focus_infinite_disparity_and_nan_radius_are_answered() {
    let nan_range = Focus {
        disparity: 0.5,
        range: f32::NAN,
    };
    assert_eq!(relative_coc(0.0, &nan_range), -1.0);
    assert_eq!(relative_coc(0.5, &nan_range), 0.0);
    assert_eq!(relative_coc(f32::INFINITY, &FOCUS), 2.0);
    assert_eq!(relative_coc(f32::NEG_INFINITY, &FOCUS), -1.0);
    let nan_focus = Focus {
        disparity: f32::NAN,
        range: 0.0,
    };
    assert_eq!(relative_coc(0.2, &nan_focus), 0.0);
    let (w, h) = (30usize, 20usize);
    let image = picture(w, h, |x, y| [noise(x, y, 13); 3]);
    let q = plane(w, h, |x, _| x as f32 / 30.0);
    for radius in [f32::NAN, f32::NEG_INFINITY, -3.0] {
        let out = lens_blur(&image, &q, None, &FOCUS, &blur_at(radius));
        assert!(
            out.data
                .iter()
                .zip(&image.data)
                .all(|(a, b)| a.to_bits() == b.to_bits())
        );
    }
    let out = lens_blur(&image, &q, None, &FOCUS, &blur_at(f32::INFINITY));
    assert!(out.data.iter().all(|v| v.is_finite()));
}

/// A subject's hair edge under the matte, where the depth says front:
/// the background seen through the hair is not laid over the subject as
/// a front object.
#[test]
fn a_matte_edge_is_neither_front_nor_back() {
    let (w, h) = (120usize, 60usize);
    let red = [1.0f32, 0.0, 0.0];
    let blue = [0.0f32, 0.0, 1.0];
    let image = picture(w, h, |x, _| {
        if x < 60 {
            red
        } else if x < 64 {
            [0.5, 0.0, 0.5]
        } else {
            blue
        }
    });
    let matte = plane(w, h, |x, _| {
        if x < 60 {
            1.0
        } else if x < 64 {
            0.5
        } else {
            0.0
        }
    });
    // The depth puts the hair edge in front, as a 504 px map can.
    let q = plane(w, h, |x, _| {
        if x < 60 {
            0.5
        } else if x < 64 {
            1.0
        } else {
            0.0
        }
    });
    let out = lens_blur(&image, &q, Some(&matte), &FOCUS, &blur_at(10.0));
    for y in 0..h {
        for x in 0..60 {
            let i = (y * w + x) * 3;
            assert!(
                out.data[i + 2] < 1e-3,
                "blue {} over the subject at {x}",
                out.data[i + 2]
            );
        }
    }
}

/// A front object on a slow slope of depth below an in-focus band of a
/// contrasting color: nothing of the band shows through the front in the
/// middle of a bin.
#[test]
fn a_front_ramp_over_a_contrasting_band_shows_nothing_through() {
    let (w, h) = (128usize, 240usize);
    let image = picture(w, h, |_, y| if y < 40 { [0.9; 3] } else { [0.3; 3] });
    let q = plane(w, h, |_, y| {
        if y < 40 {
            0.5
        } else {
            let t = (y - 40) as f32 / (h - 41) as f32;
            0.5 * (1.0 + 0.06 + 1.94 * t)
        }
    });
    let out = lens_blur(&image, &q, None, &FOCUS, &blur_at(8.0));
    for y in 60..h - 20 {
        for x in 20..w - 20 {
            let v = out.data[(y * w + x) * 3];
            // A residual of about 1% of the contrast at a bin boundary,
            // where the nearer bin's share bends; linear shares leak a
            // quarter mid-bin.
            assert!((v - 0.3).abs() < 0.012, "row {y}: {v}");
        }
    }
}

/// Partly crowded lights are partly raised.
#[test]
fn partly_crowded_lights_are_partly_raised() {
    let g = boosted([1.0; 3], -1.0, 1.0, 1.0, 0.5 * BOOST_CROWD)[0];
    assert!((g - 2.5).abs() < 1e-5, "{g}");
    let g = boosted([1.0; 3], -1.0, 1.0, 1.0, 0.75 * BOOST_CROWD)[0];
    assert!((g - 1.75).abs() < 1e-5, "{g}");
}

/// Values past a half float's largest, and the largest float, in the
/// picture: everything comes out a number, nothing goes black, and the
/// picture far from them is as it would be.
#[test]
fn huge_values_stay_numbers() {
    let (w, h) = (120usize, 80usize);
    let image = picture(w, h, |x, y| match (x, y) {
        (30, 40) => [1e5; 3],
        (90, 40) => [f32::MAX; 3],
        (60, 20) => [f32::MAX, 0.2, 1e5],
        _ => [0.2, 0.3, 0.4],
    });
    // Behind on the left, in front on the right, in focus between.
    let q = plane(w, h, |x, _| {
        if x < 45 {
            0.0
        } else if x < 75 {
            0.5
        } else {
            1.0
        }
    });
    let params = Blur {
        radius: 8.0,
        boost: 1.0,
        clip: 1.0,
    };
    let out = lens_blur(&image, &q, None, &FOCUS, &params);
    for (i, v) in out.data.iter().enumerate() {
        let (x, y) = ((i / 3) % w, (i / 3) / w);
        if (x, y) == (60, 20) {
            continue; // in focus: the picture itself, the largest float
        }
        assert!(v.is_finite() && *v >= 0.0, "{v} at {x},{y}");
    }
    // Next to the huge lights, bright but numbers; far from them, the
    // picture.
    let at = |x: usize, y: usize| out.data[(y * w + x) * 3 + 1];
    assert!(at(33, 40) > 0.3 && at(87, 40) > 0.3);
    assert!((at(30, 70) - 0.3).abs() < 1e-3 && (at(60, 70) - 0.3).abs() < 1e-6);
}

/// The time and memory of the stage's work on a synthetic frame, for a
/// release run (the peak where the system says it, as Linux's
/// `VmHWM`): `GREYCARD_LB_MP` megapixels at
/// 3:2 (100), `GREYCARD_LB_ROWS` rows a strip (0, the whole at once),
/// the depth brought up from the model's size as the stage does.
#[test]
#[ignore = "a measurement"]
fn lens_blur_measured() {
    let var = |name: &str, or: usize| {
        std::env::var(name)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(or)
    };
    let mp = var("GREYCARD_LB_MP", 100);
    let rows = var("GREYCARD_LB_ROWS", 0);
    let h = ((mp as f64 * 1e6 / 1.5).sqrt()) as usize;
    let w = h * 3 / 2;
    let image = picture(w, h, |x, y| {
        let v = noise(x, y, 2);
        if v > 0.999 {
            [3.0; 3]
        } else {
            [v, 0.5, 0.3 * v]
        }
    });
    let (qw, qh) = (504usize, 336usize);
    let low = plane(qw, qh, |x, y| {
        if (x as i32 - 250).pow(2) + (y as i32 - 160).pow(2) < 6000 {
            0.5
        } else {
            0.05 + 0.002 * y as f32
        }
    });
    let started = std::time::Instant::now();
    let q = super::super::depth_edge::disparity(
        &low,
        (qw, qh),
        &image,
        &super::super::depth_edge::EdgeParams::default(),
    )
    .unwrap();
    let up = started.elapsed().as_secs_f64();
    let params = Blur {
        radius: radius(100.0, w, h),
        boost: 0.5,
        clip: 1.0,
    };
    let out = if rows == 0 {
        lens_blur(&image, &q, None, &FOCUS, &params)
    } else {
        let prepared = prepare(&image, &q, None, &FOCUS);
        drop(q);
        blur_strips(&image, &prepared, &params, rows)
    };
    let all = started.elapsed().as_secs_f64();
    let peak = std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("VmHWM"))
                .map(str::to_string)
        })
        .unwrap_or_default();
    eprintln!(
        "{w}x{h}, rows {rows}: depth up in {up:.2} s, all in {all:.2} s ({}); {peak}",
        out.data[out.data.len() / 2]
    );
}

/// The bilinear's tap at every pixel of a 100 MP frame's longer side, at
/// every step to 64 (Amount 100 at 100 MP takes 22): the texel is the
/// floor of `(2t + 1 - s) / 2s` held to the grid, exactly, as the old
/// float division found it on a CPU, and the weight its remainder over
/// `2s` within an ULP of 1 (two roundings), exact at a step that is a power of two.
/// The GPU finds the same texel and the same weight's bits (one integer
/// division and one product), so a strip never reads before its window.
#[test]
fn the_up_tap_is_the_exact_floor_and_its_remainder() {
    for s in 1..=64usize {
        for n in [1usize, 2, 3, 11648usize.div_ceil(s)] {
            for t in 0..(n * s).min(11648) {
                let (i, w) = up_tap(t, s, n);
                let k = 2 * t as i64 + 1 - s as i64;
                let two_s = 2 * s as i64;
                let (want_i, want_m) = if k < 0 {
                    (0, 0)
                } else if (k / two_s) as usize + 1 >= n {
                    (n - 1, 0)
                } else {
                    ((k / two_s) as usize, k % two_s)
                };
                assert_eq!(i, want_i, "t {t}, s {s}, n {n}");
                let exact = want_m as f64 / two_s as f64;
                assert!(
                    (w as f64 - exact).abs() <= f32::EPSILON as f64,
                    "t {t}, s {s}, n {n}: {w} against {exact}"
                );
                if s.is_power_of_two() {
                    assert_eq!(w as f64, exact, "t {t}, s {s}");
                }
                let old = ((t as f32 + 0.5) / s as f32 - 0.5).clamp(0.0, (n - 1) as f32);
                assert_eq!(old as usize, i, "t {t}, s {s}, n {n}: the old float index");
            }
        }
    }
}
