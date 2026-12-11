//! The strict tile checks' limits measured on real answers: each frame
//! named in `GREYCARD_LIMITS` is denoised on the CPU with every tile's
//! assessment kept and nothing refused by the strict tests
//! (`Denoiser::measure`), and each test's worst against its limit is
//! printed, a tile at half a limit or past it named. A tile past a
//! limit at fp32 is one the strict tests would refuse at fp16 though
//! the network is sound. The test fails unless a frame ran and every
//! right answer sits under half of every limit.
//!
//! `GREYCARD_MODELS` is the model store, read only; `GREYCARD_LIMITS`
//! is one frame a line, `kind|tier|path`, `tier` a tier's name (best,
//! balanced, fast), or `tier+fp16` for its fp16 file where the store
//! has it. Run with `--ignored --nocapture`.

use std::path::Path;

use greycard_ai::denoise::{Denoiser, TileMeasure};
use greycard_ai::runtime::Provider;
use greycard_core::develop::{DevelopSettings, prepare};
use greycard_core::raw::SensorLayout;

#[test]
#[ignore = "needs GREYCARD_MODELS and GREYCARD_LIMITS, and minutes on the CPU"]
fn the_strict_limits_on_real_answers() {
    let store = std::env::var_os("GREYCARD_MODELS")
        .map(greycard_ai::Store::at)
        .expect("GREYCARD_MODELS is not set: nothing was measured");
    let frames =
        std::env::var("GREYCARD_LIMITS").expect("GREYCARD_LIMITS is not set: nothing was measured");
    greycard_ai::runtime::status().expect("ONNX Runtime");
    println!(
        "{:<28} {:<13} {:>5} {:>17} {:>17} {:>6} {:>6} {:>6} {:>6} {:>6}",
        "kind", "tier", "tiles", "over r/g/b", "far r/g/b", "far", "row", "column", "block", "s"
    );
    let mut worst_all = 0.0f32;
    let mut ran = 0usize;
    for line in frames.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let [kind, tier, path] = line.splitn(3, '|').collect::<Vec<_>>()[..] else {
            panic!("not kind|tier|path: {line}");
        };
        let frame = greycard_core::decode::decode_path(path).expect("decodes");
        let xtrans = matches!(&frame.layout, SensorLayout::Cfa(p) if p.is_xtrans());
        let (name, fp16) = match tier.strip_suffix("+fp16") {
            Some(name) => (name, true),
            None => (tier, false),
        };
        let model = greycard_ai::denoiser_for(name, xtrans).expect("a tier");
        let file = if fp16 {
            store
                .core_ml_path(model)
                .expect("the fp16 file in the store")
        } else {
            store.path(model, &model.files[0])
        };
        assert!(file.is_file(), "{} is not in the store", file.display());
        let mut net = Denoiser::load(Path::new(&file), &[Provider::Cpu]).expect("loads");
        let prepared = prepare(&frame, &DevelopSettings::default(), true).expect("prepares");
        let pattern = prepared.pattern.clone().expect("a mosaic");
        let noise = prepared.noise_model().expect("a noise model");
        net.measure(true);
        let start = std::time::Instant::now();
        let tiling = net.tiling();
        net.run(
            &prepared.samples,
            prepared.width,
            prepared.height,
            &pattern,
            &noise,
            tiling,
        )
        .expect("runs");
        let seconds = start.elapsed().as_secs_f32();
        let tiles = net.measured();
        let worst = |f: &dyn Fn(&TileMeasure) -> f32| tiles.iter().map(f).fold(0.0f32, f32::max);
        let over: [f32; 3] = std::array::from_fn(|c| worst(&|t| t.assessment.over[c]));
        let far: [f32; 3] = std::array::from_fn(|c| worst(&|t| t.assessment.far[c]));
        let far_all = worst(&|t| t.assessment.far_all);
        let run = worst(&|t| t.assessment.run);
        let column = worst(&|t| t.assessment.column);
        let block = worst(&|t| t.assessment.block);
        println!(
            "{kind:<28} {tier:<13} {:>5} {:>5.2}/{:>5.2}/{:>5.2} {:>5.2}/{:>5.2}/{:>5.2} {far_all:>6.2} {run:>6.2} {column:>6.2} {block:>6.2} {seconds:>6.0}",
            tiles.len(),
            over[0],
            over[1],
            over[2],
            far[0],
            far[1],
            far[2],
        );
        println!(
            "    noise a {:?} b {:?}, {}x{}",
            noise.a, noise.b, prepared.width, prepared.height
        );
        for t in &tiles {
            let a = &t.assessment;
            let top = a
                .over
                .iter()
                .chain(&[a.far_all, a.run, a.column, a.block])
                .fold(0.0f32, |m, &v| m.max(v));
            if top >= 0.5 {
                println!(
                    "    tile at {:?}: over {:.2?}, far {:.2?} (all {:.2}), row {:.2}, \
                     column {:.2}, block {:.2}",
                    t.at, a.over, a.far, a.far_all, a.run, a.column, a.block
                );
                println!(
                    "        input {:.1?}, under {:.1?}, past {:.1?}",
                    a.input, a.under, a.past
                );
            }
            assert!(a.broken().is_none(), "{:?}", a.broken());
        }
        let top = over
            .into_iter()
            .chain([far_all, run, column, block])
            .fold(0.0, f32::max);
        worst_all = worst_all.max(top);
        ran += 1;
    }
    println!("worst of all against its limit: {worst_all:.2}");
    assert!(
        ran > 0,
        "GREYCARD_LIMITS names no frame: nothing was measured"
    );
    // A right answer sits under half of every limit, so an fp16 answer a
    // little worse than its fp32 one is still not refused.
    assert!(
        worst_all < 0.5,
        "a right answer at {worst_all:.2} of a limit"
    );
}
