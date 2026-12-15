//! A pack made in code, small enough to reason about: for this crate's
//! tests and for those of the crates that run its model elsewhere (the
//! GPU's), which have no real pack to read.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::curves;
use crate::pack::{CurvesModel, NeutralFilters, Pack, Profile, SpectraTable};
use crate::spectra::{self, BANDS, Illuminant};

/// A small profile in upstream's JSON, the shape a real one has
/// with made-up numbers.
pub fn synthetic_profile(id: &str, film: bool) -> Value {
    let wl: Vec<f64> = (0..BANDS).map(spectra::wavelength).collect();
    let row3 = |i: usize| json!([-(i as f64) * 0.01, -1.0, -2.0]);
    let le: Vec<f64> = (0..16).map(|i| -3.0 + 7.0 * i as f64 / 15.0).collect();
    let dc: Vec<Value> = le
        .iter()
        .map(|l| json!([l + 3.0, l + 3.1, l + 3.2]))
        .collect();
    let layers: Vec<Value> = le
        .iter()
        .map(|_| json!([[0.1, 0.2, 0.3], [0.4, 0.5, 0.6], [0.7, 0.8, 0.9]]))
        .collect();
    // A NaN at the first band, as upstream's data has at the ends.
    let mut cd: Vec<Value> = (0..BANDS).map(row3).collect();
    cd[0] = json!([null, null, null]);
    let mut base: Vec<Value> = (0..BANDS).map(|_| json!(0.1)).collect();
    base[0] = Value::Null;
    json!({
        "metadata": {"version": "0.3.2", "copyright": "test", "created": "2026-01-01", "license": "test"},
        "info": {
            "stock": id, "name": "Test", "type": "negative",
            "support": if film { "film" } else { "paper" },
            "stage": if film { "filming" } else { "printing" },
            "use": "still", "antihalation": "strong",
            "target_print": if film { json!("test_paper") } else { Value::Null },
            "channel_model": "color", "densitometer": "status_M",
            "log_sensitivity_density_over_min": 0.2,
            "reference_illuminant": if film { "D55" } else { "TH-KG3" },
            "viewing_illuminant": "D50",
            "fitted_cmy_midscale_neutral_density": [1, 2, 3]
        },
        "data": {
            "wavelengths": wl,
            "log_sensitivity": (0..BANDS).map(row3).collect::<Vec<_>>(),
            "hanatos2025_adaptation_window_params": if film { json!([430.0, 30.0, 590.0, 70.0]) } else { json!([]) },
            "hanatos2025_adaptation_surface_params": if film { json!([[1.0, 2.0], [3.0, 4.0], [5.0, 6.0]]) } else { json!([]) },
            "channel_density": cd,
            "base_density": base,
            "midscale_neutral_density": vec![0.5; BANDS],
            "log_exposure": le,
            "density_curves": dc,
            "density_curves_layers": layers,
            "density_curves_model": {
                "model_type": "cdfs",
                "centers": [[0.0, 1.0], [0.0, 1.0], [0.0, 1.0]],
                "amplitudes": [[0.5, 0.5], [0.5, 0.5], [0.5, 0.5]],
                "sigmas": [[0.3, 0.3], [0.3, 0.3], [0.3, 0.3]]
            }
        }
    })
}

/// A pack small enough to reason about: a flat spectral table of
/// 8 by 8 cells (every chromaticity's spectrum is flat, so the film
/// sees every color as grey), a film with three band sensitivities
/// and dyes, and a paper with the same.
pub fn synthetic_pack() -> Pack {
    let film = synthetic_profile("test_film", true);
    let paper = synthetic_profile("test_paper", false);
    let mut film = Profile::from_json(film.to_string().as_bytes(), "test_film").unwrap();
    let mut paper = Profile::from_json(paper.to_string().as_bytes(), "test_paper").unwrap();
    // Three bands of sensitivity and of dye: blue, green, red, as
    // red, green, blue layers and cyan, magenta, yellow dyes.
    let band = |l: usize, c: usize| {
        let center = [61usize, 36, 14][c];
        (-(((l as f64 - center as f64) / 6.0).powi(2))).exp()
    };
    for p in [&mut film, &mut paper] {
        for l in 0..BANDS {
            for c in 0..3 {
                // Scaled so mid grey exposes the film near log 0,
                // on its straight line.
                p.log_sensitivity[l][c] = (band(l, c) + 1e-6).log10() - 0.75;
                p.channel_density[l][c] = band(l, c);
            }
            p.base_density[l] = 0.05;
        }
        p.log_exposure = (0..64).map(|i| -3.0 + 7.0 * i as f64 / 63.0).collect();
        p.density_curves = p
            .log_exposure
            .iter()
            .map(|&x| std::array::from_fn(|_| 0.1 + 2.5 * curves::norm_cdf(x / 1.5)))
            .collect();
        p.density_curves_layers = None;
        p.curves_model = CurvesModel {
            centers: vec![vec![0.0]; 3],
            amplitudes: vec![vec![2.4]; 3],
            sigmas: vec![vec![0.7]; 3],
        };
        p.window = None;
        p.reference_illuminant = Illuminant::Daylight(5500);
        p.viewing_illuminant = Illuminant::Daylight(5000);
    }
    let side = 8;
    let values = vec![1.0f32; side * side * BANDS];
    let spectra =
        SpectraTable::from_npy(&crate::npy::write_f16(&[side, side, BANDS], &values)).unwrap();
    let mut profiles = BTreeMap::new();
    profiles.insert(film.id.clone(), film);
    profiles.insert(paper.id.clone(), paper);
    Pack {
        profiles,
        neutral_filters: NeutralFilters::default(),
        kg3: [1.0; BANDS],
        spectra,
        hashes: BTreeMap::new(),
    }
}

/// [`synthetic_pack`] with color in it, for a twin of the model that
/// must read the chromaticity table the right way round: each cell's
/// spectrum leans red with its first index and blue with its second,
/// unevenly, so a lookup with its indices swapped or its border
/// mishandled reads a different exposure. And a slide, `test_slide`,
/// for the positive's couplers.
pub fn synthetic_pack_in_color() -> Pack {
    let mut pack = synthetic_pack();
    let side = 8;
    let bump = |l: usize, center: f64| (-(((l as f64 - center) / 10.0).powi(2))).exp();
    let mut values = Vec::with_capacity(side * side * BANDS);
    for i in 0..side {
        for j in 0..side {
            let (u, v) = (i as f64 / (side - 1) as f64, j as f64 / (side - 1) as f64);
            for l in 0..BANDS {
                let s = 0.3 + 1.5 * u * u * bump(l, 61.0) + 0.8 * v * bump(l, 14.0)
                    - 0.2 * u * v * bump(l, 36.0);
                values.push(s as f32);
            }
        }
    }
    pack.spectra =
        SpectraTable::from_npy(&crate::npy::write_f16(&[side, side, BANDS], &values)).unwrap();
    let mut slide = pack.profiles["test_film"].clone();
    slide.id = "test_slide".to_string();
    slide.polarity = crate::pack::Polarity::Positive;
    slide.density_curves = slide
        .log_exposure
        .iter()
        .map(|&x| std::array::from_fn(|_| 0.1 + 3.0 * curves::norm_cdf(-x / 1.2)))
        .collect();
    pack.profiles.insert(slide.id.clone(), slide);
    pack
}

/// [`synthetic_pack_in_color`] with sublayer curves on its films, each
/// dye's normalized curve split 0.5, 0.3, and 0.2 among its sublayers,
/// so a whole frame renders with the grain on: the pack the engine's
/// and the window's tests hand the develop.
pub fn synthetic_pack_for_frames() -> Pack {
    let mut pack = synthetic_pack_in_color();
    for id in ["test_film", "test_slide"] {
        let film = pack.profiles.get_mut(id).expect("made above");
        let norm = curves::normalized(&film.density_curves);
        film.density_curves_layers = Some(
            norm.iter()
                .map(|r| [0.5, 0.3, 0.2].map(|f| r.map(|v| v * f)))
                .collect(),
        );
    }
    pack
}
