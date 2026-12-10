# The heal blur on every core (2026-12-09)

A Heal keeps the source's texture and takes the destination's color and
light: two Gaussian blurs of the patch's window, the source's and the
destination's weighted by what lies outside the cover, each three box
passes (`blur` in `greycard-core/src/develop/retouch.rs`). The box pass
ran on one thread, allocated a running-sum buffer for every row and
every column of every channel, and summed the columns down a stride of
the whole window's row, so nearly every read of a large window missed
the cache. It also made two new window-sized buffers a pass.

The window is the patch's box, the ring's reach included, so a long
stroke drawn on a slant has a window near the size of the frame while
its cover is a thin band. Measured on a 45 MP frame (8256 by 5504), each
part the best of three in a release build
(`the_retouch_step_timed` in `greycard-edit/src/retouch.rs`), a Heal
was 70 to 75 times its Clone, which does everything but the blur:

| Patch | Window | Heal | Clone |
|---|---|---|---|
| A spot of radius 0.02 | 0.3 MP | 78 ms | 1.1 ms |
| A spot of radius 0.1 | 7.9 MP | 2.27 s | 31 ms |
| A stroke of radius 0.01, 40 points | 5.3 MP | 1.51 s | 18 ms |
| A stroke of radius 0.004, 200 points, corner to corner | 39.9 MP | 12.41 s | 253 ms |

## What changed

The box pass works in place in the blur's own buffer, with one scratch
buffer the blur makes once and every pass reuses.

- **The rows** are summed one a task on every core, the channels
  together in one running sum interleaved as the row is.
- **The columns** are summed a strip of 128 floats at a time, a strip a
  task, each walking its rows in order and writing its own piece of
  each row back. A strip keeps only the running sums the window still
  reaches, a ring of 2r + 2 rows, or every row for a short window.
- **The result** is the old pass's to the bit: every running sum adds
  the same values in the same order as one column summed alone, and
  each mean is the same difference divided by the same count.
- **The two blurs** of a Heal still run one after the other. Run
  together they took 1.29 s against 1.30 s apart on the corner to
  corner stroke's window: each is bound by memory, not by threads, and
  together they held a third window of floats at once.

## The result

| Patch | Heal before | Heal after |
|---|---|---|
| A spot of radius 0.02 | 78 ms | 16 ms |
| A spot of radius 0.1 | 2.27 s | 363 ms |
| A stroke of radius 0.01, 40 points | 1.51 s | 250 ms |
| A stroke of radius 0.004, 200 points, corner to corner | 12.41 s | 2.34 s |

The region, the source's choice, the Clone, and the frame's copy took
what they took before. A Fill is not touched: it never blurs, and its
blend (`apply_replacement`) is unchanged. A retouch with both is quicker
by its Heals' time.

The peak of a Heal, worked out from its buffers and not measured, is
some 5.7 windows of floats in three channels, from some 6.7: the source and the destination windows, the weight, the
source's blur held while the destination's runs, and that blur's value
and scratch. On the corner to corner stroke a window is 480 MB. The
passes no longer allocate: the old ones made and let go of some twenty
windows a Heal.

## What is left

On the corner to corner stroke the blur is now about half the Heal. The
rest is the copy of the source and destination windows a pixel at a
time on one thread, the sum of the result on one thread, and the region
worked out again at each ask, since at 320 MB it is past what the kept
regions may hold (`REGION_BYTES`). Past those, the blur could be made
only near the cover rather than over the whole window, which on a long
slanted stroke is most of it.

## Tests

`the_box_pass_is_the_plain_ones_to_the_bit` holds the new pass to the
old one, kept in the tests as `box_pass_plain`, bit for bit: one and
three channels, widths that are and are not a whole number of strips, a
picture one pixel wide or tall, and a radius past the picture. The heal
and blur tests that were there pass unchanged. `the_retouch_step_timed`
is ignored, a measurement, run with
`cargo test --release -p greycard-edit --lib the_retouch_step_timed -- --ignored --nocapture`.
