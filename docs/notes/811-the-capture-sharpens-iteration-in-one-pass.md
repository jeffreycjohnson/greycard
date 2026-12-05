# §811. The capture sharpen's iteration in one pass on the GPU (2026-12-05)

PR 390, by @alanqchen.

Capture sharpening on the GPU previously ran two tile dispatches per
Richardson-Lucy iteration (`blur_ratio` and `blur_multiply`), plus a
full-tile early-stop scan (`check`) on every iteration and a separate
clip-mask dilation pass ahead of contrast blending. At 102 MP, reading
and writing full intermediate ratio textures every iteration dominated
wall time.

## What changed

- **Fused clip dilation and unrolled 6-tap blend blur
  (`sharpen_planes.wgsl`).** `prepare` writes the raw clip mask into
  `work.tmp` (via a swapped bind group), and `clip_blend` dilates the
  3x3 neighborhood inline while computing the contrast mask directly
  into `work.blend`, removing a full-frame pass and texture round-trip.
  The fixed 6-tap-per-side blend Gaussian blur uses explicit unrolled
  passes (`blur_rows_six`, `blur_cols_six`) with order-pinned additions
  to match the prior loop's rounding while avoiding Naga loop guards.
- **Single-pass Richardson-Lucy iteration (`sharpen_iterate.wgsl`).**
  For kernel radii where a sufficiently wide output patch (`>= 16`
  pixels per side, covering all standard `half <= 6` frames) fits
  within the default 16 KiB WebGPU workgroup storage limit
  (`PATCH_STORAGE_BYTES = 16,032`), each workgroup loads the
  `(patch + 4 * half)` estimate region into shared memory, performs
  both separable convolutions and the ratio/multiply update in one
  pass, and ping-pongs between `work.estimate` and `work.ratio`.
  Extra-wide multi-frame merge kernels (`half >= 7`) and devices with
  smaller workgroup storage fall back to the two-pass
  `sharpen_tiles.wgsl` kernels.
- **Candidate-marked early stopping (`check_marked`).** Instead of
  scanning every 32x32 block every iteration, `iterate` flags only
  blocks where a pixel dipped below the floor pedestal into the second
  half of `settled`; `check_marked` runs on the following iteration
  while the previous estimate is still intact in the alternate atlas
  plane.
- **Lazy, error-scoped pipeline cache.** Specialized `(half, patch)`
  iteration pipelines are compiled on first use inside `scoped(...)` so
  a failed build is never cached.

## Verification

- `cargo fmt --check` and `cargo clippy -p greycard-gpu --all-targets -- -D warnings`.
- Unit tests validate all generated `(half, patch)` WGSL shaders with
  Naga, verify `PATCH_STORAGE_BYTES` fits default WebGPU limits, and
  check `Params` offsets.
- Integration tests in `crates/greycard-gpu/tests/sharpen.rs` verify
  CPU-reference parity across kernel widths, odd/even iteration counts
  (including 1 and 2 iterations with `stop_early`), tiny dimensions
  (`3x4`, `5x5`), multi-frame merge radii, and pacing/batching modes.
- On M1 Pro at 102 MP, total capture sharpen drops from ~2.09 s to
  ~0.64 s (with bit-identical GPU output).
