# §818. The GPU AMaZE in fewer passes (2026-12-05)

GPU AMaZE demosaicing (`greycard-gpu/src/amaze.rs`, `amaze.wgsl`)
previously zeroed all 27 scratch planes up front in `init` (~17 GB of
writes at 102 MP), ran pass 3 (`choose`) one cell per memory stall with
160-thread workgroups, dispatched 19 separate passes, uploaded the
entire mosaic before submitting batch 0, and waited for each batch
before submitting the next.

## What changed

- **Lazy scratch plane zeroing (`init`, `clear`).** Because no pass
  reads a plane before its first writer, each first-writer pass zeroes
  only the cells it skips, eliminating ~17 GB of upfront writes on a
  102 MP frame.
- **Pass 3 block-walk (`choose`, `walk`, `walk_blocks`).** Generates an
  unrolled 8-cell block loop in `walk` that preloads lookahead samples
  up front, evaluates the recurrence in registers using the reference's
  `var3`, and writes all 8 results together with 16 walkers per
  workgroup (cutting `choose` from ~0.16 s to ~0.06 s on 102 MP).
- **Pass fusion and plane reduction (19 -> 16 passes, 27 -> 24 planes).**
  - Folds `disagreement` and `nyquist_test` into `weights` (`cddiffsq`),
    dropping `CDDIFFSQ` (~0.114 s -> ~0.070 s).
  - Folds the `border` ring pass into `output` (`ring_at`), removing
    `Shape::Band`.
  - Has `init` write only `CFA` (`curvature` and `output` read green
    sites directly from `CFA`).
  - Recomputes red/blue diagonal gradients (`delp`, `delm`) inline in
    `chroma_diagonal` with order-pinned sums (`diagonal_wt`, `across`),
    dropping `DELP`/`DELM` (~0.090 s -> ~0.071 s).
  - Packs the 24 remaining planes evenly across the four storage bindings
    (`PER_BINDING = 6`, 6 planes per binding with no gaps, plane-major
    layout), keeping `CFA`/`GREEN`/`VCD`/`HCD` in `s0` and
    `VCDALT`/`HCDALT` in `s1`.
- **Pipelined mosaic uploads, 2-batch queue, and parallel staging copy.**
  Uploads mosaic rows incrementally ahead of the first batch that reads
  them (through `Context::upload_mosaic_rows`, the CA correction's
  upload taking a row range), keeps two batches in flight via
  `Context::wait_for` with a bounded fallback poll, and copies mapped
  staging buffers in parallel using `demosaic::copy_back`.

## Verification

- `cargo fmt --check`, `cargo clippy -p greycard-gpu --all-targets -- -D warnings`.
- Unit tests Naga-validate the expanded WGSL, assert `//#walk_blocks`
  expansion, verify `PLANES = 24` / `PER_BINDING = 6` bounds, and assert
  `s0`/`s1` binding assignments (`CFA`, `GREEN`, `VCD`, `HCD`, `VCDALT`,
  `HCDALT`).
- Integration tests in `tests/amaze.rs` (including minimal 1-pixel
  partial tiles `(129, 129)`) and `tests/demosaic.rs` (AMaZE dual) pass.
- No explicit `fma` anywhere: `var3` is unchanged from the reference and
  `across` uses plain products with `pinned` barriers. Lazy zeroing and
  pipelining are bit-identical to the step before them. On Mesa lavapipe
  (software Vulkan, 105 test inputs), all 105 outputs are bit-identical
  to `master`. On hardware backends that fuse multiply-adds across
  expressions, pass 3 and pass fusion shift float rounding slightly: on
  an RTX 5070 Ti (Vulkan, 24 MP CR2), 0.062% of samples differ by at
  most `1.05e-3` (4/105 identical, 0.31% differing samples overall,
  worst error against CPU matching `master` at `5.95e-2`; DX12 9/105
  identical, CR2 max `1.04e-3`, worst error `5.75e-2` vs `6.19e-2` on
  `master`); on an M1 Pro (Metal, 102 MP), 0.10% of samples differ by up
  to `7e-3`, with the largest error against the CPU reference over the
  interior at `5.6e-3` (vs `7.1e-3` on `master`).
- Measured end-to-end (with readback): on an M1 Pro at 102 MP (best of
  7), AMaZE drops from 0.74 s to 0.43 s and default AMaZE+VNG4 from
  0.86 s to 0.58 s. On an RTX 5070 Ti (Vulkan, best of 5) at 24 MP
  (6000×4000), AMaZE drops from 63.1 ms to 44.7 ms (DX12: 148.2 ms to
  127.9 ms; lavapipe: 1083 ms to 694 ms).
