# Kept fills looked up quicker (2026-12-09)

A Fill is made once by its model and kept, in memory and on disk, so a
develop after it only looks the fill up and blends it in. With every
fill kept, the retouch step still took over a second on a 45 MP frame,
and nearly two with a crop: none of it in a model, most of it in the
lookups, and all of it again on every slider move that walks the
retouch.

## Where the time went

`the_kept_fills_timed` (in `ai/fill/tests.rs`, ignored; run it with
`--release --ignored --nocapture`) makes four Fills on a 45 MP frame
with the test stand-in for a model, a spot of radius 0.02, one of 0.1,
a stroke across 30% of the frame and a thin stroke corner to corner,
then times a develop that finds every one kept, and its parts. Before
this change, with no crop:

| Part | Time | Share |
|---|---|---|
| The windows' prints, the fill's key, made twice a fill | ~430 ms | ~39% |
| Each kept fill copied out of memory | ~210 ms | ~19% |
| The frame copied for the retouch to patch | 176 ms | ~16% |
| The fills blended into the frame | 34 ms | 3% |

Under a crop, what the crop hides of each window, the other half of a
fill's key, was found pixel by pixel on each of about four lookups a
fill: 0.8 s more, though it hid nothing from three of the four.

Every one of these costs follows the fill's window, not what it covers.
The thin stroke covers little, but its window is 41 MP, and it was most
of each figure.

## What changed

- **A window's crop key is worked out once** for the window and the
  picture's size under a crop, and kept until the crop changes
  (`Ai::hidden_key`). The outline is convex, so a window whose four
  corner pixels are inside it by a margin hides nothing, and is settled
  from them without visiting a pixel (`Shown::holds`). The margin is
  some hundred times the rounding of the pixel test, so the corners
  never call a window whole where that test would find a pixel out.
- **The print is made a row of blocks to a thread** (`reduced_print`).
  Each block's pixels are added in the order one pass down the window
  adds them, so the print is the same to the bit, and a fill kept on
  disk before this is found again. A develop still makes two a fill,
  once to count the fills ahead and once to serve each, since the
  second is taken of the picture as the fills before it left it.
- **The retouch patches the frame in place** where nothing else holds
  it, as every other stage on the working picture does, rather than
  copying it first. A frame a kept point holds is still copied.

The copies of the fills themselves are taken out by keeping fills at
half precision, shared ([Kept fills at half precision](kept-fills-at-half-precision.md)).

## After

The same test, run twice before and twice after on the same machine
with nothing else building, each figure the best of three:

| | Before | After |
|---|---|---|
| The step, no crop | 1.12, 1.12 s | 0.92, 0.85 s |
| The step, under the crop | 2.01, 2.01 s | 0.82, 0.83 s |
| Fills ahead counted, no crop | 0.36 s | 0.18 to 0.20 s |
| Fills ahead counted, under the crop | 0.99 to 1.00 s | 0.18 to 0.19 s |
| The long stroke's print | 147 to 190 ms | 37 to 39 ms |
| The long stroke's crop key | 162 ms | none |

Under the crop, the step now takes what it does with none. The test
copies the frame itself before each step (190 ms), as the walk did, so
the in-place patching is not in these figures; in the walk it takes
that copy off any step whose frame nothing else holds.

## Tests

`a_window_held_by_its_corners_is_the_pixels_own` holds the hidden
pixels found from the corners to the pixel test, for windows inside,
outside and across the outline of a crop, a crop under an angle, and a
keystone with a mirror. `a_windows_crop_key_follows_the_crop` asks a
window's key under one crop, another, the first again and none, and
holds each to the one worked out afresh.
`the_print_by_rows_of_blocks_is_the_plain_ones` holds the print to the
single-threaded one, kept in the tests as it was, to the bit, for
windows at the picture's edges and the whole picture, at factors one,
two and three.
