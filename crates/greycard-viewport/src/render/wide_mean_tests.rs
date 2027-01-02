//! The held wide mean's texels (`wide_mean`), read back: drawn in bands
//! as in one draw, and the CPU's.

use super::tests::{bw_frame, parity_frame};
use super::*;
use crate::testing::device;
use greycard_core::image::WorkingImage;

/// The texels of the wide mean `renderer` draws of `image` at the white
/// `white`, in submissions of at most `band` texels.
fn held(
    renderer: &mut Renderer,
    image: &WorkingImage,
    white: [[f32; 3]; 3],
    band: u32,
) -> Vec<half::f16> {
    renderer.wide_mean.quiet = std::time::Duration::ZERO;
    renderer.wide_mean.band = band;
    renderer.upload(&Halves::from_image(image, None));
    let mut edit = greycard_edit::Edit::default();
    edit.bw.enabled = true;
    edit.bw.weights[0] = -0.6;
    let v = View {
        white,
        ..View::with_look(&edit)
    };
    let drawn = renderer.wide_mean.draws;
    // The second sync finds the source and the white rested.
    renderer.sync_wide(&v);
    renderer.sync_wide(&v);
    assert_eq!(renderer.wide_mean.draws, drawn + 1);
    let source = renderer.source.clone().expect("a source");
    let (texture, held) =
        renderer
            .wide_mean
            .for_draw(Some((&source, renderer.full)), Some(&source), &white);
    assert!(held);
    renderer.read_texels(texture).expect("read back")
}

/// The mean drawn in bands, one submission each, is the mean drawn in
/// one, to the bit: bands of a row, of a few with a short one last, and
/// of nearly the whole, of a source whole and one held reduced.
#[test]
fn the_wide_mean_in_bands_is_the_one_draws() {
    let Some((device, queue)) = device("the wide mean's bands") else {
        return;
    };
    let (w, h) = (160usize, 97usize);
    let image = bw_frame(w, h);
    let white = [[1.08, 0.02, 0.0], [0.0, 1.0, 0.0], [0.0, 0.03, 0.9]];
    let mut renderer = Renderer::new(&device, &queue);
    let most = renderer.most_side;
    for reduced in [1, 2] {
        renderer.most_side = if reduced > 1 {
            (w as u32).div_ceil(reduced)
        } else {
            most
        };
        let whole = held(&mut renderer, &image, white, u32::MAX);
        assert_eq!(renderer.reduced_by(), reduced);
        assert!(whole.iter().any(|v| *v != whole[0]));
        for band in [1, 7 * w as u32 + 3, 90 * w as u32] {
            let banded = held(&mut renderer, &image, white, band);
            assert!(banded == whole, "1/{reduced}, bands of {band} texels");
        }
    }
}

/// The held mean is the CPU's, texel by texel, over the sweep's frame
/// of corners, and so nothing filters its taps (issue 1258). An NVIDIA
/// card's filter gives about a half float's precision, and lavapipe's
/// gives the exact mean, so what such a filter does is put into the
/// shader and seen: each tap rounded to a half float is past the
/// tolerance the loads are held to.
#[test]
fn the_wide_mean_is_the_cpus_and_a_filtered_tap_is_not() {
    use greycard_render::finish::{local_ab, wide_lab_at};
    let Some((device, queue)) = device("the wide mean against the CPU") else {
        return;
    };
    let mut image = parity_frame();
    for v in &mut image.data {
        *v = half::f16::from_f32(*v).to_f32();
    }
    let white = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let want = wide_lab_at(&image, &local_ab(&image), 1.0);
    // The most a texel's L, a, or b is from the CPU's, over its
    // lightness: of the lit texels, as near black a half float's own
    // steps and the flush to zero are large beside it.
    let most = |mut renderer: Renderer| {
        let got = held(&mut renderer, &image, white, u32::MAX);
        let texels = got.as_chunks::<4>().0.iter().zip(&want);
        texels
            .filter(|(_, c)| c[0] > 0.1)
            .flat_map(|(g, c)| [0, 1, 2].map(|k| (g[k].to_f32() - c[k]).abs() / c[0]))
            .fold(0.0, f32::max)
    };
    let loads = most(Renderer::new(&device, &queue));
    let shader = include_str!("../viewport.wgsl");
    let tap = "let raw = wide_pair(center + vec2<i32>(dx, dy), lo, hi);";
    assert!(shader.contains(tap));
    let rounded = tap
        .replace("wide_pair(", "half_of(wide_pair(")
        .replace(", hi);", ", hi));");
    let filtered = most(Renderer::with_shader(
        &device,
        &queue,
        &shader.replace(tap, &rounded),
    ));
    eprintln!(
        "the wide mean from the CPU's: {loads:.2e}, its taps to a half float: {filtered:.2e}"
    );
    assert!(loads < 5e-3, "{loads}");
    assert!(filtered > 2e-2, "{filtered}");
}

/// No function the wide mean is made by reads the sampler: lavapipe's
/// filter is exact at a corner, so only a card would show one.
#[test]
fn nothing_the_wide_mean_is_made_by_samples() {
    let shader = include_str!("../viewport.wgsl");
    for name in [
        "fs_wide",
        "wide_lab",
        "wide_lab_in",
        "wide_pair",
        "wide_tap",
        "local_ab_in",
        "edge_load",
    ] {
        let from = shader
            .find(&format!("\nfn {name}("))
            .unwrap_or_else(|| panic!("no {name} in the shader"));
        let body = &shader[from..];
        let body = &body[..body.find("\n}").expect("its end")];
        assert!(!body.contains("textureSample"), "{name} filters");
    }
}
