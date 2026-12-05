# §813. The lens resampling unrolled on the GPU (2026-12-05)

PR 393, by @alanqchen.

When a lens chromatic aberration model shifts R, G, and B to separate
source coordinates, `lens.wgsl` previously called `sample_cubic` three
times per pixel, loading all three `texture_2d_array` layers at all 16
Catmull-Rom taps (144 texture loads per pixel) and discarding two
channels each time, inside nested loops that Naga emits with loop-bound
guards.

## What changed

- **Single-plane CA resampling (`sample_cubic_channel`, `channel_at`).**
  When `p.ca != 0u`, each channel samples only its own texture layer
  (`c`), cutting texture loads by 3x (144 -> 48 per pixel).
- **Unrolled 4x4 Catmull-Rom taps (`tap3`, `tap`).** Clamp the 4
  horizontal and 4 vertical tap indices as `vec4<i32>` once and write
  the sixteen taps out directly in `lens.wgsl`, avoiding loop guards and
  keeping the shader self-contained with no host-side templating.
- **Same output as before.** The taps are added row by row in the
  order of the loop they replace, each sum through `pinned()`, which
  XORs its bits with a zero the compiler cannot prove is zero, so
  Metal's fast math cannot regroup them. The result is bit-identical to
  the previous kernel's rather than merely within the reference's
  tolerance; factoring `wy` out of each row would be equivalent
  mathematically but rounds differently.

## Verification

- `cargo fmt --check`, `cargo clippy -p greycard-gpu --all-targets -- -D warnings`.
- Unit tests Naga-validate `lens.wgsl`.
- Integration tests in `crates/greycard-gpu/tests/lens.rs` verify parity
  with the CPU reference across distortion, CA, and vignetting models.
- On a 102 MP frame, both the distortion-and-vignetting and the
  distortion, CA, and vignetting cases hash bit-identical to the
  previous kernel's output.
- On M1 Pro (with CA model, upload + readback included, best of 5), lens
  correction drops from 0.46 s to 0.33 s at 102 MP and 0.118 s to
  0.080 s at 24 MP.
