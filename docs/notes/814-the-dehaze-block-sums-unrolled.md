# §814. The dehaze block sums unrolled on the GPU (2026-12-05)

PR 394, by @alanqchen.

In GPU dehaze (`greycard-gpu/src/dehaze.rs`), `block_sums` previously ran
a nested dynamic loop over each `factor x factor` block (e.g., 64
iterations at 102 MP where `factor = 8`), which Naga emits with
loop-bound guards and drivers do not unroll.

## What changed

- **Factor-specialized block-sum template (`dehaze_sums.wgsl`).**
  For `factor` in `1..=MAX_UNROLLED_FACTOR` (`8`, covering up to
  12288 px / 102 MP), `dehaze::sums_source(factor)` unrolls the
  `factor x factor` row-major block additions without loop guards.
  Out-of-bounds pixels return `vec3<f32>(0.0)` so partial edge blocks
  produce the exact sum while CPU `Reduced::from_block_sums` divides by
  the in-bounds pixel count.
- **Same output as before.** Each unrolled addition goes through
  `pinned()`, which XORs the bits with a zero the compiler cannot prove
  is zero, so Metal's fast math cannot regroup them: the block sums
  keep the dynamic loop's order and are bit-identical to it.
- **Dynamic fallback for larger factors.** Factors above
  `MAX_UNROLLED_FACTOR` (e.g., 16384 px or 32768 px textures) fall back
  to `dehaze.wgsl`'s existing dynamic `block_sums` kernel, avoiding
  unbounded `factor^2` code generation.
- **Error-scoped lazy pipeline cache.** Specialized pipelines are
  compiled once per factor inside `scoped(...)` (so failed builds are
  never cached) using a stored `sums_pl` pipeline layout.

## Verification

- `cargo fmt --check`, `cargo clippy -p greycard-gpu --all-targets -- -D warnings`.
- Unit tests Naga-validate `dehaze.wgsl` and all specialized
  `dehaze_sums.wgsl` shaders for `factor = 1..=8`, assert placeholder
  expansion, and verify `Params` offsets.
- Integration tests in `crates/greycard-gpu/tests/dehaze.rs` verify
  reduced block sums (exact on Vulkan, within Metal's reassociation
  bound on Metal) and apply accuracy (including 16384 px fallback).
- On a 102 MP frame, the block sums and the dehaze applied at 0.5 and
  -0.3 hash bit-identical to the previous kernel's output.
- On M1 Pro at 102 MP (`factor = 8`, best of 5), dehaze drops from
  0.121 s to 0.091 s.
