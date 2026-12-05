# §812. The CA votes reduced in parallel on the GPU (2026-12-05)

PR 391, by @alanqchen.

In GPU lateral chromatic aberration correction (`greycard-gpu/src/ca.rs`),
two kernels accounted for most of the runtime: `vote`, which accumulated
all 12 per-tile quadratic-fit sums sequentially on thread 0 inside a
guarded loop, and `blur_lines`, which ran a dynamic loop with per-tap
uniform branching over `factor_r`, `factor_b`, and `tmp`.

## What changed

- **12-thread vote reduction (`vote` / `site_terms`).** Each of the 12
  quadratic-fit sums (`[direction][term][color]`) is reduced by its own
  workgroup thread. Because red and blue occupy alternating rows of an
  even-height chunk (`SPLIT_ROWS = 12`, using 16,128 bytes of workgroup
  storage, within the 16 KiB WebGPU default), each thread walks its
  assigned color's sites in exact row-major order without contention.
  Per-site term evaluation and per-thread reduction are unrolled in
  `ca::source`, with pinned additions to preserve exact summation order.
- **Unrolled factor blur with direct plane bindings (`blur_lines`).**
  `blur_lines` now uses a dedicated `blur_layout` binding the source
  (`texture_2d<f32>`) and destination
  (`texture_storage_2d<r32float, write>`) directly, removing the unused
  `tmp` binding from `guard_layout` and the unused `plane`/`from_tmp`
  uniform fields. The interior of each line is unrolled 8 pixels per
  iteration with pinned running-sum updates matching the CPU reference's
  `sum + (in - out)` order, while leading and trailing edge taps remain
  exact.

## Verification

- `cargo fmt --check`, `cargo clippy -p greycard-gpu --all-targets -- -D warnings`.
- Unit tests validate the expanded WGSL with Naga, assert all template
  placeholders were expanded, and check `Params` / `TileResample`
  offsets.
- Integration tests in `crates/greycard-gpu/tests/ca.rs` verify parity
  against the CPU reference (vote sums and guard outputs).
- On a 102 MP frame the vote pass alone is bit-identical to the
  previous kernel. Pinning the blur to the reference's order moves the
  corrected mosaic by float rounding only (up to ~1e-5 relative, under
  one 16-bit level).
- On M1 Pro (best of 5), total GPU CA time drops from 1.15 s to 0.35 s
  at 102 MP (vote pass 0.43 s -> 0.044 s) and 0.29 s to 0.09 s at 24 MP
  (vote pass 0.107 s -> 0.011 s).
