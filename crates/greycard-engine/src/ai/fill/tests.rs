use super::*;

/// A kept fill is served shared at the half precision it is kept at,
/// and blended from there: the picture is the one its values rounded
/// to half and widened to f32 first gave, to the bit, when made, when
/// served from memory, and when read back from disk.
#[test]
fn a_kept_fill_blends_to_the_bit_as_widened() {
    let dir = crate::testing::scratch_dir("fill-at-half");
    let mut ai = Ai::for_test_on_disk(Store::at(dir.join("models")));
    ai.providers = vec![Provider::Cpu];
    ai.forget(Some(PathBuf::from("open.CR3")));
    let (w, h) = (200usize, 100usize);
    let image = WorkingImage {
        width: w,
        height: h,
        data: (0..(w * h * 3) as u32)
            .map(|i| (i.wrapping_mul(2654435761) >> 8) as f32 / (1u32 << 24) as f32)
            .collect(),
    };
    // A soft edge, so the blend's weights are not all one.
    let patch = Patch {
        id: 5,
        method: greycard_edit::retouch::Method::Fill,
        points: vec![[0.5, 0.5]],
        radius: 0.08,
        feather: 0.5,
        opacity: 0.8,
        ..Default::default()
    };
    let region = patch.region(w, h).unwrap();
    let retouch = Retouch {
        enabled: true,
        patches: vec![patch.clone()],
    };
    // Not a half: 0.3 is kept as 0.2998...
    let made = 0.3f32;
    let widened = half::f16::from_f32(made).to_f32();
    assert_ne!(widened, made);
    let mut want = image.clone();
    greycard_core::develop::retouch::apply_replacement(
        &mut want,
        &region,
        &vec![widened; region.width * region.height * 3],
        patch.opacity,
    );
    let bits = |im: &WorkingImage| im.data.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
    let develop = |ai: &mut Ai| {
        let mut picture = image.clone();
        retouch.apply_with(&mut picture, |p, r, b| {
            Some(FillValues::from(ai.fill(p, r, b).expect("a fill").0))
        });
        picture
    };
    ai.fill_by_test = Some(made);
    assert_eq!(bits(&develop(&mut ai)), bits(&want), "made");
    // From here none is made: what is served is kept.
    ai.fill_by_test = None;
    assert_eq!(bits(&develop(&mut ai)), bits(&want), "from memory");
    ai.forget(Some(PathBuf::from("open.CR3")));
    assert_eq!(bits(&develop(&mut ai)), bits(&want), "from disk");
    // Served twice, it is the one kept, not a copy of it.
    let (one, _) = ai.fill(&patch, &region, &image).expect("kept");
    let (two, _) = ai.fill(&patch, &region, &image).expect("kept");
    assert!(Arc::ptr_eq(&one, &two));
}

/// Each choice runs where what it needs is here, and says why not
/// otherwise; a patch drawn asks for the sticky choice and falls to
/// the other remove, then to LaMa; the default is Fast only on
/// unified memory with its files here, and Patch where neither
/// remove can ever run: no WebGPU, or a card under the remove's
/// smallest need.
#[test]
fn the_fill_choices_run_where_their_models_are() {
    use FillChoice::{Best, Fast, Patch as Lama};
    let all = FillHaves {
        fill: true,
        remove: true,
        fast: true,
        webgpu: true,
        card: Some(16 << 30),
    };
    for c in FillChoice::ALL {
        assert_eq!(all.why_not(c), None);
        assert_eq!(all.missing(c), None);
        assert_eq!(all.drawn(c), c);
    }
    let no_fast = FillHaves { fast: false, ..all };
    assert_eq!(no_fast.why_not(Fast), None, "a download is not a reason");
    assert_eq!(no_fast.missing(Fast), Some(&REMOVE_FAST));
    assert_eq!(no_fast.missing(Best), None);
    assert_eq!(no_fast.drawn(Fast), Best);
    // Fast's files need the remove's beside them: that first.
    let no_remove = FillHaves {
        remove: false,
        fast: false,
        ..all
    };
    assert_eq!(no_remove.missing(Fast), Some(&REMOVE));
    assert_eq!(no_remove.missing(Best), Some(&REMOVE));
    assert_eq!(no_remove.drawn(Best), Lama);
    let cpu = FillHaves {
        webgpu: false,
        ..all
    };
    assert_eq!(cpu.why_not(Best), Some(FillNotHere::NoGpu));
    assert_eq!(cpu.why_not(Fast), Some(FillNotHere::NoGpu));
    assert_eq!(cpu.default_choice(false), Lama);
    assert_eq!(cpu.why_not(Lama), None);
    assert_eq!(cpu.drawn(Fast), Lama);
    let no_lama = FillHaves { fill: false, ..all };
    assert_eq!(no_lama.why_not(Lama), None);
    assert_eq!(no_lama.missing(Lama), Some(&greycard_ai::FILL));
    assert_eq!(all.default_choice(true), Fast);
    assert_eq!(all.default_choice(false), Best);
    assert_eq!(no_fast.default_choice(true), Best);
    // A 4 GB card: both removes never here, said with the figures,
    // and a Fill drawn is Patch's; its memory not known, as on
    // unified memory, nothing is greyed.
    let small = FillHaves {
        card: Some(41 * (1 << 30) / 10),
        ..all
    };
    let need = remove_needs(512, false);
    for c in [Best, Fast] {
        assert_eq!(
            small.why_not(c),
            Some(FillNotHere::Card {
                need,
                have: 41 * (1 << 30) / 10
            })
        );
        assert_eq!(small.drawn(c), Lama);
    }
    assert_eq!(small.why_not(Lama), None);
    assert_eq!(small.default_choice(false), Lama);
    assert_eq!(
        small.why_not(Best).unwrap().words(),
        "Needs 6.3 GiB VRAM, 4.1 available. Use Patch."
    );
    let at_need = FillHaves {
        card: Some(need),
        ..all
    };
    assert_eq!(at_need.why_not(Best), None);
    let unknown = FillHaves { card: None, ..all };
    assert_eq!(unknown.why_not(Best), None);
    assert_eq!(unknown.default_choice(false), Best);
}

/// The remove makes a Fill drawn for it when it can run, its window
/// taken down however large, but a long thin stroke past four times its
/// side is LaMa's; where it cannot run, the patch is left as it was; a
/// patch drawn for LaMa stays LaMa's.
#[test]
fn the_engine_is_chosen_by_the_store_the_providers_and_the_window() {
    let window = |width, height| Window {
        x: 10,
        y: 20,
        width,
        height,
    };
    let gpu = [Provider::WebGpu, Provider::Cpu];
    let cpu = [Provider::Cpu];
    // A wide hole's depth, which LaMa would see far coarser than its own.
    const WIDE: f32 = 1000.0;
    let engine = |marked, have, providers: &[Provider], w| {
        engine_for(marked, have, providers, w, WIDE).map_err(|e| match e {
            NoFill::Missing(m) => m.id,
            NoFill::NoGpu => "no GPU",
            NoFill::Failed(why) => panic!("{why}"),
            NoFill::Card { .. } | NoFill::TooLarge { .. } => panic!("engine_for asks no card"),
            NoFill::Later => panic!("engine_for never defers"),
        })
    };
    assert_eq!(
        engine(true, true, &gpu, window(1024, 600)),
        Ok(Engine::Remove)
    );
    assert_eq!(engine(true, true, &gpu, window(1, 1)), Ok(Engine::Remove));
    // Past the remove's size it is taken down, up to four times.
    assert_eq!(
        engine(true, true, &gpu, window(1025, 600)),
        Ok(Engine::Remove)
    );
    assert_eq!(
        engine(true, true, &gpu, window(2000, 2000)),
        Ok(Engine::Remove)
    );
    assert_eq!(
        engine(true, true, &gpu, window(4096, 300)),
        Ok(Engine::Remove)
    );
    // Past four times, still the remove's, taken down further (the
    // owner's 102 MP frame, and most of a 150 MP one).
    assert_eq!(
        engine(true, true, &gpu, window(5000, 5000)),
        Ok(Engine::Remove)
    );
    assert_eq!(
        engine(true, true, &gpu, window(6928, 4856)),
        Ok(Engine::Remove)
    );
    assert_eq!(
        engine(true, true, &gpu, window(15000, 10000)),
        Ok(Engine::Remove)
    );
    // A thin stroke there is LaMa's, as is one LaMa would see more
    // than four times finer; up to four times it is the remove's.
    let thin = |w| engine_for(true, true, &gpu, w, 15.0).ok();
    assert_eq!(thin(window(300, 4097)), Some(Engine::Lama));
    assert_eq!(thin(window(8064, 96)), Some(Engine::Lama));
    assert_eq!(thin(window(4096, 96)), Some(Engine::Remove));
    assert_eq!(engine(true, true, &cpu, window(2000, 2000)), Err("no GPU"));
    assert_eq!(engine(true, true, &cpu, window(500, 500)), Err("no GPU"));
    assert_eq!(engine(true, false, &cpu, window(500, 500)), Err("no GPU"));
    assert_eq!(engine(true, false, &gpu, window(500, 500)), Err(REMOVE.id));
    assert_eq!(
        engine_for(true, false, &cpu, window(5000, 500), 15.0).ok(),
        Some(Engine::Lama)
    );
    // Past four times, where the remove cannot run, LaMa's as it was
    // before the remove took such windows; up to four times, left.
    assert_eq!(
        engine(true, false, &cpu, window(5000, 500)),
        Ok(Engine::Lama)
    );
    assert_eq!(
        engine(true, true, &cpu, window(5000, 500)),
        Ok(Engine::Lama)
    );
    assert_eq!(
        engine(true, false, &gpu, window(5000, 500)),
        Ok(Engine::Lama)
    );
    assert_eq!(engine(true, false, &gpu, window(4096, 500)), Err(REMOVE.id));
    for providers in [&gpu[..], &cpu[..]] {
        assert_eq!(
            engine(false, true, providers, window(500, 500)),
            Ok(Engine::Lama)
        );
    }
    // A Fast patch runs four steps, a Best one 25.
    let mut fill = Patch {
        method: greycard_edit::retouch::Method::Fill,
        ..Default::default()
    };
    fill.set_fill_choice(FillChoice::Fast);
    assert_eq!(steps_for(&fill), greycard_ai::remove::Steps::Lcm4);
    fill.set_fill_choice(FillChoice::Best);
    assert_eq!(steps_for(&fill), greycard_ai::remove::Steps::Euler25);
    // The seed's noise is the patch's own.
    let p = |id, seed| Patch {
        id,
        seed,
        ..Default::default()
    };
    assert_ne!(remove_seed(&p(1, 0)), remove_seed(&p(2, 0)));
    assert_ne!(remove_seed(&p(1, 0)), remove_seed(&p(1, 1)));
}

/// A fill whose model ran and failed is not run again on every
/// develop: `fill` gives back why, and the kept picture is not made
/// again for it, until its seed moves on or another file opens.
#[test]
fn a_failed_fill_is_not_run_again() {
    // LaMa's file at its size, so the store has it and the engine
    // is LaMa's; its contents would not load.
    let dir = crate::testing::scratch_dir("failed-fill");
    let store = Store::at(&dir);
    for f in greycard_ai::FILL.files {
        let path = store.path(&greycard_ai::FILL, f);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::File::create(&path)
            .unwrap()
            .set_len(f.bytes)
            .unwrap();
    }
    let mut ai = Ai::for_test(store, vec![Provider::Cpu]);
    let image = WorkingImage::new(200, 100);
    let mut patch = Patch {
        id: 7,
        method: greycard_edit::retouch::Method::Fill,
        points: vec![[0.5, 0.25]],
        radius: 0.05,
        ..Default::default()
    };
    let retouch = |patch: &Patch| Retouch {
        enabled: true,
        patches: vec![patch.clone()],
    };
    let region = patch.region(image.width, image.height).unwrap();
    assert!(ai.could_fill_more(&retouch(&patch), &image));
    let (window, _) = ai.window_of(&patch, &region, &image);
    ai.remember_failure(
        &patch,
        window,
        (image.width, image.height),
        "the card answered garbage".into(),
    );
    assert!(!ai.could_fill_more(&retouch(&patch), &image));
    match ai.fill(&patch, &region, &image) {
        Err(NoFill::Failed(why)) => assert_eq!(why, "the card answered garbage"),
        other => panic!("{:?}", other.map(|(_, e)| e)),
    }
    // Another variation is tried.
    patch.seed = 1;
    assert!(ai.could_fill_more(&retouch(&patch), &image));
    patch.seed = 0;
    // So is the patch changed.
    let mut bigger = patch.clone();
    bigger.radius = 0.06;
    assert!(ai.could_fill_more(&retouch(&bigger), &image));
    // And so is it on another file.
    ai.forget(None);
    assert!(ai.could_fill_more(&retouch(&patch), &image));
    // What is ahead is counted a patch at a time: a failed one is
    // not, nor one that is not a Fill.
    let mut heal = bigger.clone();
    heal.id = 8;
    heal.method = greycard_edit::retouch::Method::Heal;
    let both = Retouch {
        enabled: true,
        patches: vec![patch.clone(), bigger.clone(), heal],
    };
    assert_eq!(ai.fills_unmade(&both, &image), 2);
    ai.remember_failure(
        &patch,
        window,
        (image.width, image.height),
        "refused".into(),
    );
    assert_eq!(ai.fills_unmade(&both, &image), 1);
    // On a picture the fill was not made from, the fill is ahead
    // of a develop (the count is asked before the retouch) but a
    // kept point past the retouch is not refused for it: a fill
    // in memory for the patch and window is kept there.
    let bigger_region = bigger.region(image.width, image.height).unwrap();
    let (bigger_window, _) = ai.window_of(&bigger, &bigger_region, &image);
    ai.keep_fill(
        &bigger,
        &bigger_region,
        &image,
        bigger_window,
        (Engine::Lama, false),
        vec![0.5; bigger_region.width * bigger_region.height * 3],
    );
    let mut later = image.clone();
    later.data.iter_mut().for_each(|v| *v += 0.1);
    assert!(!ai.fill_kept(&bigger, &bigger_region, &later));
    assert_eq!(ai.fills_unmade(&both, &later), 1);
    assert!(!ai.could_fill_more(&both, &later));
    assert_eq!(ai.fills_unmade(&both, &image), 0);
    crate::testing::remove_dir_retry(&dir);
}

/// The remove's answer at the frame's own pixels is smooth under
/// the hole, as its VAE gives it back; the frame's noise is put
/// back there all the same, where LaMa's at its own pixels keeps
/// its own.
#[test]
fn a_removes_answer_gets_the_frames_noise_back() {
    assert!(regrains(Engine::Remove, 1.0));
    assert!(!regrains(Engine::Lama, 1.0));
    assert!(regrains(Engine::Lama, 0.5));
    let (w, h, sigma) = (240usize, 240usize, 0.01f32);
    let mut state = 0x7e57_u64;
    let mut gauss = || {
        let mut u = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            ((state >> 11) as f32 + 0.5) / (1u64 << 53) as f32
        };
        let (u1, u2) = (u(), u());
        (-2.0 * u1.ln()).sqrt() * (std::f32::consts::TAU * u2).cos()
    };
    let mut image = WorkingImage::new(w, h);
    for px in image.data.as_chunks_mut::<3>().0.iter_mut() {
        let shared = sigma * gauss();
        for v in px.iter_mut() {
            *v = 0.3 + shared + 0.3 * sigma * gauss();
        }
    }
    // A disc of radius 40 in the middle.
    let (rx, rs) = (70usize, 100usize);
    let cover: Vec<f32> = (0..rs * rs)
        .map(|i| {
            let (x, y) = ((i % rs) as f32 - 50.0, (i / rs) as f32 - 50.0);
            ((40.0 - (x * x + y * y).sqrt()) / 4.0).clamp(0.0, 1.0)
        })
        .collect();
    let region = Region {
        x: rx,
        y: rx,
        width: rs,
        height: rs,
        cover,
        ring: vec![0.0; rs * rs],
    };
    let (window, _) = window_for(&region, w, h);
    assert!(window.width <= greycard_ai::remove::MAX);
    let covered = |px: usize, py: usize| {
        (rx..rx + rs).contains(&px)
            && (rx..rx + rs).contains(&py)
            && region.cover[(py - rx) * rs + px - rx] > 0.0
    };
    let (ww, wh) = (window.width, window.height);
    let mut values = Vec::new();
    let mut hole = Vec::new();
    for py in window.y..window.y + wh {
        let row = (py * w + window.x) * 3;
        values.extend_from_slice(&image.data[row..row + ww * 3]);
        hole.extend((window.x..window.x + ww).map(|px| f32::from(u8::from(covered(px, py)))));
    }
    let input = Rgbf::new(ww, wh, values);
    // The decoder's answer: the picture outside, flat inside.
    let mut decoded = input.clone();
    for (i, &m) in hole.iter().enumerate() {
        if m > 0.0 {
            decoded.data[i * 3..i * 3 + 3].copy_from_slice(&[0.3; 3]);
        }
    }
    let made = greycard_ai::remove::composite(&input, &hole, &decoded).expect("an honest answer");
    let mut out = Vec::with_capacity(rs * rs * 3);
    for y in 0..rs {
        for x in 0..rs {
            out.extend(made.at(rx + x - window.x, rx + y - window.y));
        }
    }
    let middle: Vec<usize> = (0..rs * rs).filter(|&i| region.cover[i] >= 1.0).collect();
    // Summed in f64: thousands of equal values summed in f32 put
    // the mean off by more than the flatness asked for below.
    let spread = |data: &[f32]| {
        let v: Vec<f64> = middle
            .iter()
            .map(|&i| f64::from(data[i * 3] + data[i * 3 + 1] + data[i * 3 + 2]) / 3.0)
            .collect();
        let mean = v.iter().sum::<f64>() / v.len() as f64;
        (v.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / v.len() as f64).sqrt() as f32
    };
    // Not exactly flat: the middle's evening carries a trace of the
    // band's own grain into the hole, a hundredth of the grain.
    assert!(spread(&out) < 0.02 * sigma, "flat before: {}", spread(&out));
    let r = regrain(&mut out, &region, window, None, &image, 3).expect("the frame has noise");
    let want = sigma * (1.0f32 + 0.09 / 3.0).sqrt();
    let after = spread(&out);
    assert!((after / want - 1.0).abs() < 0.2, "{after} against {want}");
    assert!(r.after[0] > 0.8 * r.frame[0], "{:?} {:?}", r.after, r.frame);
}

/// A deep hole in a flat field of known noise, filled smooth at a
/// smaller scale as the model fills it, comes back with its
/// surround's noise: far below it before the grain, within 15%
/// after, and the same on a second run. The field's grain is
/// mostly shared by the three channels, as a developed frame's is,
/// and the grain put back keeps that split of luma and chroma
/// rather than coloring the hole.
#[test]
fn a_deep_hole_filled_small_gets_the_frames_noise_back() {
    let (w, h, sigma) = (640usize, 640usize, 0.01f32);
    let mut state = 0x5eed_u64;
    let mut gauss = || {
        let mut u = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            ((state >> 11) as f32 + 0.5) / (1u64 << 53) as f32
        };
        let (u1, u2) = (u(), u());
        (-2.0 * u1.ln()).sqrt() * (std::f32::consts::TAU * u2).cos()
    };
    let mut image = WorkingImage::new(w, h);
    for px in image.data.as_chunks_mut::<3>().0.iter_mut() {
        let shared = sigma * gauss();
        for v in px.iter_mut() {
            *v = 0.2 + shared + 0.3 * sigma * gauss();
        }
    }
    // A disc of radius 150 with a soft edge.
    let (rx, ry, rs) = (150usize, 150usize, 340usize);
    let cover: Vec<f32> = (0..rs * rs)
        .map(|i| {
            let (x, y) = ((i % rs) as f32 - 170.0, (i / rs) as f32 - 170.0);
            ((150.0 - (x * x + y * y).sqrt()) / 8.0).clamp(0.0, 1.0)
        })
        .collect();
    let region = Region {
        x: rx,
        y: ry,
        width: rs,
        height: rs,
        cover,
        ring: vec![0.0; rs * rs],
    };
    let (window, depth) = window_for(&region, w, h);
    let hole: Vec<f32> = (0..window.width * window.height)
        .map(|i| {
            let (px, py) = (window.x + i % window.width, window.y + i / window.width);
            let inside = (rx..rx + rs).contains(&px) && (ry..ry + rs).contains(&py);
            let c = if inside {
                region.cover[(py - ry) * rs + px - rx]
            } else {
                0.0
            };
            f32::from(u8::from(c > 0.0))
        })
        .collect();
    let mut values = Vec::new();
    for py in window.y..window.y + window.height {
        let row = (py * w + window.x) * 3;
        values.extend_from_slice(&image.data[row..row + window.width * 3]);
    }
    let input = Rgbf::new(window.width, window.height, values);
    // The model's answer at its scale: smooth, the known pixels'
    // mean in the hole.
    let made = greycard_ai::fill::filled(&input, &hole, depth, 1024, |img, part| {
        let known: Vec<usize> = (0..part.len()).filter(|&i| part[i] == 0.0).collect();
        let mut mean = [0.0f32; 3];
        for &i in &known {
            for (c, m) in mean.iter_mut().enumerate() {
                *m += img.data[i * 3 + c] / known.len() as f32;
            }
        }
        let mut out = img.clone();
        for (i, &m) in part.iter().enumerate() {
            if m > 0.0 {
                out.data[i * 3..i * 3 + 3].copy_from_slice(&mean);
            }
        }
        Ok(out)
    })
    .unwrap();
    assert!(
        made.scale < 0.5,
        "a hole this deep is filled small: {}",
        made.scale
    );
    let mut out = Vec::with_capacity(rs * rs * 3);
    for y in 0..rs {
        for x in 0..rs {
            let (px, py) = (rx + x, ry + y);
            out.extend(made.image.at(px - window.x, py - window.y));
        }
    }
    // The luma's and the chroma's standard deviations per channel
    // over the pixels `pick` names.
    let spread = |data: &[f32], pick: &dyn Fn(usize) -> bool| {
        let v: Vec<[f32; 2]> = (0..data.len() / 3)
            .filter(|&i| pick(i))
            .map(|i| {
                let [r, g, b] = [data[i * 3], data[i * 3 + 1], data[i * 3 + 2]];
                [(r + g + b) / 3.0, (r - b) / 2.0]
            })
            .collect();
        let n = v.len() as f32;
        [0, 1].map(|k| {
            let mean = v.iter().map(|p| p[k]).sum::<f32>() / n;
            (v.iter().map(|p| (p[k] - mean).powi(2)).sum::<f32>() / n).sqrt()
        })
    };
    let middle = |i: usize| region.cover[i] >= 1.0;
    let surround = spread(&image.data, &|i| {
        let (x, y) = ((i % w) as f32 - 320.0, (i / w) as f32 - 320.0);
        (x * x + y * y).sqrt() > 200.0
    });
    let before = spread(&out, &middle);
    let mut again = out.clone();
    regrain(&mut out, &region, window, None, &image, 7).expect("the frame has noise");
    regrain(&mut again, &region, window, None, &image, 7).unwrap();
    assert_eq!(out, again);
    let mut patched = image.clone();
    greycard_core::develop::retouch::apply_replacement(&mut patched, &region, &out, 1.0);
    let after = spread(&patched.data, &|i| {
        let (x, y) = (i % w, i / w);
        (rx..rx + rs).contains(&x) && (ry..ry + rs).contains(&y) && middle((y - ry) * rs + x - rx)
    });
    // Luma: the shared part and a third of the rest; chroma: the
    // rest's alone.
    let want = [
        sigma * (1.0f32 + 0.09 / 3.0).sqrt(),
        0.3 * sigma / 2f32.sqrt(),
    ];
    for k in 0..2 {
        assert!(
            (surround[k] / want[k] - 1.0).abs() < 0.05,
            "surround {surround:?}"
        );
        assert!(
            before[k] < 0.3 * surround[k],
            "before {before:?} against {surround:?}"
        );
        assert!(
            (after[k] / surround[k] - 1.0).abs() < 0.15,
            "after {after:?} against {surround:?} (before {before:?})"
        );
    }
}

#[test]
fn the_inverse_undoes_the_matrix_and_the_transfer_round_trips() {
    let m = greycard_render::export::Space::Srgb.matrix();
    let inv = invert(&m);
    let v = [0.3f32, 0.5, 0.1];
    let back = mul(&inv, mul(&m, v));
    for k in 0..3 {
        assert!((back[k] - v[k]).abs() < 1e-5);
    }
    for &x in &[0.0f32, 0.002, 0.18, 0.5, 1.0] {
        assert!((decode(encode(x)) - x).abs() < 1e-5);
    }
}

/// A failure no try again helps: no runtime for good, or the remove
/// refused on a card with no 16-bit floats in its shaders. A model's
/// own failure, or the refusal's words on a card that has them, is
/// tried again.
#[test]
fn a_fill_is_never_made_here_only_for_what_stays() {
    let none = (false, "the card".to_string());
    let refusal = remove_f16_refusal(Some(&none)).expect("refused");
    assert!(never_for("bad input", true, None), "no runtime for good");
    assert!(!never_for("bad input", false, None), "a model's failure");
    assert!(never_for(&refusal, false, Some(&none)), "no f16");
    assert!(!never_for("bad input", false, Some(&none)));
    let has = (true, "the card".to_string());
    assert!(!never_for(&refusal, false, Some(&has)), "a card with f16");
}

/// A window's crop key is worked out once under a crop, and again
/// under the next: one kept under a crop is never served under
/// another, nor under none.
#[test]
fn a_windows_crop_key_follows_the_crop() {
    use greycard_edit::Geometry;
    use greycard_edit::geometry::Crop;
    let mut ai = Ai::for_test(Store::at("no-store"), vec![Provider::Cpu]);
    let (w, h) = (400usize, 300usize);
    let window = Window {
        x: 0,
        y: 0,
        width: 120,
        height: 90,
    };
    let crop = |x: f32| {
        let g = Geometry {
            crop: Some(Crop {
                x,
                y: 0.0,
                w: 1.0 - x,
                h: 1.0,
            }),
            ..Geometry::default()
        };
        crate::shown::Shown::of(&g, w as f32, h as f32, None).expect("a crop")
    };
    assert_eq!(ai.hidden_key(window, (w, h)), None);
    for x in [0.1, 0.2, 0.1] {
        let shown = crop(x);
        ai.set_shown(Some(shown));
        let want = crate::shown::fingerprint(shown.hidden(window, (w, h)).as_deref());
        assert!(want.is_some(), "the crop cuts the window");
        assert_eq!(ai.hidden_key(window, (w, h)), want, "at {x}");
        assert_eq!(ai.hidden_key(window, (w, h)), want, "kept, at {x}");
    }
    ai.set_shown(None);
    assert_eq!(ai.hidden_key(window, (w, h)), None);
}

/// A develop's retouch step on a 45 MP frame with every Fill already
/// made and kept in memory, each part the best of three: the whole
/// step as the walk runs it, the frame's copy, the count of fills
/// ahead, and for each patch its window's print, the crop's key, the
/// kept fill served, its copy, and its blend into the frame. With no
/// crop and with one near the frame's edge.
#[test]
#[ignore = "a measurement, run with --release --ignored --nocapture"]
fn the_kept_fills_timed() {
    use greycard_edit::Geometry;
    use greycard_edit::geometry::Crop;
    use std::hint::black_box;
    use std::time::{Duration, Instant};
    let (w, h) = (8256usize, 5504usize);
    let image = WorkingImage {
        width: w,
        height: h,
        data: (0..(w * h) as u32)
            .flat_map(|i| {
                let v = (i.wrapping_mul(2654435761) >> 24) as f32 / 255.0;
                [v, v * 0.9, v * 0.8]
            })
            .collect(),
    };
    let best = |f: &mut dyn FnMut()| -> Duration {
        (0..3)
            .map(|_| {
                let t = Instant::now();
                f();
                t.elapsed()
            })
            .min()
            .unwrap()
    };
    let diagonal = |n: usize, from: [f32; 2], to: [f32; 2]| -> Vec<[f32; 2]> {
        (0..n)
            .map(|k| {
                let t = k as f32 / (n - 1).max(1) as f32;
                [
                    from[0] + (to[0] - from[0]) * t,
                    from[1] + (to[1] - from[1]) * t,
                ]
            })
            .collect()
    };
    let fill = |id: u64, points: Vec<[f32; 2]>, radius: f32| Patch {
        id,
        method: greycard_edit::retouch::Method::Fill,
        points,
        radius,
        ..Default::default()
    };
    let retouch = Retouch {
        enabled: true,
        patches: vec![
            fill(1, vec![[0.5, 0.35]], 0.02),
            fill(2, vec![[0.25, 0.3]], 0.1),
            fill(3, diagonal(40, [0.3, 0.2], [0.6, 0.4]), 0.01),
            fill(4, diagonal(200, [0.03, 0.03], [0.97, 0.63]), 0.004),
        ],
    };
    let crops = [
        ("no crop", None),
        (
            "a crop 2% in from each edge",
            crate::shown::Shown::of(
                &Geometry {
                    crop: Some(Crop {
                        x: 0.02,
                        y: 0.02,
                        w: 0.96,
                        h: 0.96,
                    }),
                    ..Geometry::default()
                },
                w as f32,
                h as f32,
                None,
            ),
        ),
    ];
    let copy = best(&mut || {
        black_box(image.clone());
    });
    eprintln!("{w}x{h}: frame copy {copy:?}");
    for (crop, shown) in crops {
        let mut ai = Ai::for_test(Store::at("no-store"), vec![Provider::Cpu]);
        ai.fill_by_test = Some(0.25);
        ai.set_shown(shown);
        let mut made = image.clone();
        retouch.apply_with(&mut made, |p, r, b| ai.fill(p, r, b).ok().map(|(d, _)| d));
        // From here a fill not served from memory fails: no stand-in,
        // and no model to make one.
        ai.fill_by_test = None;
        let step = best(&mut || {
            let mut picture = image.clone();
            ai.fills_unmade(&retouch, &picture);
            retouch.apply_with(&mut picture, |p, r, b| {
                Some(ai.fill(p, r, b).expect("kept").0)
            });
            black_box(picture);
        });
        let ahead = best(&mut || {
            black_box(ai.fills_unmade(&retouch, &image));
        });
        eprintln!("{crop}: whole step {step:?} | fills ahead counted {ahead:?}");
        // Each patch on the picture as it is when its turn comes.
        let mut picture = image.clone();
        for p in &retouch.patches {
            let region = p.region(w, h).expect("on the frame");
            let (window, _) = ai.window_of(p, &region, &picture);
            let print = best(&mut || {
                black_box(window_print(&picture, &region, window));
            });
            let key = best(&mut || {
                black_box(ai.hidden_key(window, (w, h)));
            });
            let served = best(&mut || {
                black_box(ai.fill(p, &region, &picture).expect("kept"));
            });
            let data = ai.fill(p, &region, &picture).expect("kept").0;
            let cloned = best(&mut || {
                black_box(data.clone());
            });
            let mut scratch = picture.clone();
            let blend = best(&mut || {
                greycard_core::develop::retouch::apply_replacement(
                    &mut scratch,
                    &region,
                    &data,
                    p.opacity,
                );
            });
            greycard_core::develop::retouch::apply_replacement(
                &mut picture,
                &region,
                &data,
                p.opacity,
            );
            eprintln!(
                "  {}: window {}x{} ({:.1} MP), region {}x{} ({:.1} MP), crop hides {} | \
                 print {print:?} | crop key {key:?} | served {served:?} | copy {cloned:?} | blend {blend:?}",
                p.name(),
                window.width,
                window.height,
                (window.width * window.height) as f64 / 1e6,
                region.width,
                region.height,
                (region.width * region.height) as f64 / 1e6,
                if ai.hidden_key(window, (w, h)).is_some() {
                    "some"
                } else {
                    "none"
                },
            );
        }
    }
}
