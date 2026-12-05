# §815. VNG4 inline and two bands in flight on the GPU (2026-12-05)

PR 395, by @alanqchen.

GPU VNG4 demosaicing previously ran a separate `vng_planes` pass writing
two full-band interpolated-green planes and looped over a storage buffer
of per-phase gradient terms inside `vng_green`. In addition, the dual
blend mask blur ran inside dynamic loops guarded by Naga, band readback
waited for each band to finish before submitting the next, and staging
copies ran on a single CPU core.

## What changed

- **Inline VNG4 5x5 gradients and neighbor green averages (`vng4.wgsl`,
  `demosaic.rs`, `demosaic.wgsl`).** Because all four phases of any
  standard 2x2 Bayer pattern share the exact same 32 gradient terms,
  `demosaic::vng_gradients` injects the unrolled, order-pinned gradient
  sums (`g0`..`g7`) directly into `vng4.wgsl` at pipeline build time
  (checked at runtime against `vng4::gradient_terms`). Neighbor green
  averages are computed inline from the same 25 local samples, removing
  both the `vng_planes` pass and the `terms` storage buffer.
- **Unrolled dual-demosaic mask blur (`dual.wgsl`).** Both
  `dual_blur_rows` and `dual_blur_columns` unroll the fixed 6 symmetric
  Gaussian tap pairs using shared `pinned(...)` from `demosaic.wgsl` to
  preserve sequential summation order.
- **Two bands in flight + parallel staging copy (`lib.rs`, `demosaic.rs`).**
  Added `Context::wait_for(SubmissionIndex)` so band `k + 1` is uploaded
  and submitted while band `k` executes on the GPU (reusing
  `staging[k % 2]` once `k` is unmapped). Staging buffer copies larger
  than 1M floats run in parallel across Rayon chunks (`copy_back`) to
  amortize page faults on freshly allocated output frames.

## Verification

- `cargo fmt --check`, `cargo clippy -p greycard-gpu --all-targets -- -D warnings`.
- Unit tests Naga-validate the expanded module, verify `Params` offsets,
  check `written_terms()` across all four Bayer patterns, and test
  `copy_back` across chunk boundaries.
- Integration tests in `crates/greycard-gpu/tests/demosaic.rs` verify
  reference parity across all Bayer layouts, dual thresholds, HDR
  headroom, and 1/2/multi-band splits.
- On a 102 MP frame, inlining the VNG green moves VNG4's output by
  float rounding only: 38% of values differ from the previous kernel's,
  95% of those by 1–2 ulps and none by more than 16, well under one
  16-bit level. The mask blur and the band pipelining are each
  bit-identical to the step before them.
- On M1 Pro at 102 MP (with readback): VNG4 drops from
  ~0.93 s to ~0.14 s (~0.20 s from inlining, ~0.14 s after 2-band
  pipelining), RCD from ~0.23 s to ~0.16 s, and RCD dual from ~0.35 s
  to ~0.26 s.
