//! A whole frame through a real film, its spatial passes on, on the
//! real pack (`GREYCARD_FILM_DATA`, as in `real_pack.rs`). Ignored, and
//! failing when run without it. The timing wants a release build:
//!
//!     cargo test --release -p greycard-film --test frame -- --ignored --nocapture

use std::path::PathBuf;
use std::time::{Duration, Instant};

use greycard_film::frame::{Image, SpatialParams, pixel_um};
use greycard_film::spatial::Rect;
use greycard_film::{DATA_ENV, Film, Pack, Params, Path};

fn pack() -> Pack {
    match std::env::var_os(DATA_ENV) {
        Some(d) => Pack::open(&PathBuf::from(d)).unwrap(),
        None => panic!(
            "{DATA_ENV} names no pack directory; set it to spektrafilm's src/spektrafilm/data"
        ),
    }
}

/// A synthetic scene: a ramp across, a color wash down, and lamps.
fn scene(w: usize, h: usize) -> Image {
    let mut img = Image::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) * 3;
            let g = 0.184 * 2f32.powf(-6.0 + 9.0 * x as f32 / w as f32);
            let t = y as f32 / h as f32;
            img.data[i] = g * (1.0 + t);
            img.data[i + 1] = g;
            img.data[i + 2] = g * (2.0 - t);
            if (x / 37 + y / 41) % 23 == 0 && x % 37 < 3 && y % 41 < 3 {
                img.data[i..i + 3].copy_from_slice(&[60.0, 50.0, 40.0]);
            }
        }
    }
    img
}

fn film(pack: &Pack, w: usize, h: usize) -> Film {
    let p = pack.profile("kodak_portra_400").unwrap();
    let sp = SpatialParams::for_film(p, pixel_um(35.0, w, h), 2026);
    Film::new(
        pack,
        "kodak_portra_400",
        "kodak_portra_endura",
        &Params::new(),
        &sp,
    )
    .unwrap()
}

#[test]
#[ignore = "needs GREYCARD_FILM_DATA"]
fn a_frame_renders_end_to_end_and_in_tiles() {
    let pack = pack();
    let (w, h) = (300, 200);
    let f = film(&pack, w, h);
    let img = scene(w, h);
    let whole = f.render(&img, Path::Table, 4);
    assert!(whole.data.iter().all(|v| v.is_finite()));
    eprintln!("reaches, pixels: {:?}", f.reaches());
    let r = Rect::new(113, 77, 64, 48);
    let tile = f.render_rect(&img, r, Path::Table, 2);
    for y in 0..r.h {
        for x in 0..r.w {
            assert_eq!(tile.at(x, y), whole.at(r.x + x, r.y + y));
        }
    }
}

#[test]
#[ignore = "needs GREYCARD_FILM_DATA; a timing, so run it in release"]
fn cost_of_a_24_megapixel_frame() {
    let pack = pack();
    let (w, h) = (6000, 4000);
    let f = film(&pack, w, h);
    let img = scene(w, h);
    eprintln!(
        "pitch {:.2} µm, reaches {:?} pixels",
        pixel_um(35.0, w, h),
        f.reaches()
    );
    for path in [Path::Table, Path::Folded] {
        let t = Instant::now();
        let (out, times) = f.render_rect_timed(&img, Rect::new(0, 0, w, h), path, 4);
        let total = t.elapsed();
        assert!(out.data.iter().all(|v| v.is_finite()));
        let sum: Duration = times.iter().map(|(_, d)| *d).sum();
        eprintln!("{path:?}, 4 threads: {total:.2?}");
        for (name, d) in &times {
            eprintln!(
                "  {name:20} {d:>10.2?} {:5.1}%",
                100.0 * d.as_secs_f64() / sum.as_secs_f64()
            );
        }
    }
}

#[test]
#[ignore = "needs GREYCARD_FILM_DATA"]
fn the_glare_folds_within_the_folds_own_error() {
    use greycard_film::color::{self, RgbSpace};
    let pack = pack();
    let lab = |rgb: [f32; 3]| {
        let xyz = color::mulv(&RgbSpace::Rec2020.to_xyz(), rgb.map(f64::from));
        color::xyz_to_lab(xyz, color::xy_to_xyz(color::D65_XY))
    };
    let (w, h) = (256, 192);
    let img = scene(w, h);
    let p = pack.profile("kodak_portra_400").unwrap();
    for glare in [false, true] {
        let mut sp = SpatialParams::off(pixel_um(35.0, w, h));
        if glare {
            sp.glare = SpatialParams::for_film(p, sp.pixel_um, 3).glare;
        }
        let f = Film::new(
            &pack,
            "kodak_portra_400",
            "kodak_portra_endura",
            &Params::new(),
            &sp,
        )
        .unwrap();
        let a = f.render(&img, Path::Table, 4);
        let b = f.render(&img, Path::Folded, 4);
        let de: Vec<f64> = (0..w * h)
            .map(|i| color::delta_e_2000(lab(a.at(i % w, i / w)), lab(b.at(i % w, i / w))))
            .collect();
        let max = de.iter().cloned().fold(0.0, f64::max);
        let mean = de.iter().sum::<f64>() / de.len() as f64;
        eprintln!("glare {glare}: folded against the table, max ΔE {max:.3}, mean {mean:.4}");
        // The fold's own error at 33³, measured in §886: 0.19 at most.
        assert!(max < 0.25, "{max}");
    }
}
