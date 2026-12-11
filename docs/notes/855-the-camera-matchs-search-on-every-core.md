# §855. The camera match's search on every core

Where a camera match spends a frame was timed on 40 frames of one
group, a Fujifilm X-T20 under Provia (6000 by 4000, a 1920 by 1280
camera JPEG), in a release build on a 12-thread machine, each part of
`measure` alone:

| Part | Per frame |
|---|---|
| The develop | 2.97 s |
| ↳ open 0.15, prepare 0.30, CA 0.60, demosaic 0.64, lens 0.49, capture sharpen 0.65 | |
| The JPEG laid over it (`lay`) | 2.17 s |
| ↳ the registration (`register_through_grain`) | 1.97 s |
| ↳ one finish at 2048 | 0.19 s |
| The exposure matched (2.8 finishes on average) | 0.58 s |
| The camera JPEG decoded | 0.04 s |

About 5.7 seconds a frame, so the 40 frames of a group take nearly four
minutes; the group's fit and its 40 held-out fits after them took
7.4 s. The full-size resize each finish starts with, which reading the
code suggested first, is 34 ms, about 2 percent.

The registration was a third of the frame, and nearly all of it was
`register`'s search: 25 scales by 169 shifts at 512 wide, then 13 by
49 at 1024, each scale's warp and each shift's correlation one after
another on one thread. A portrait frame took twice as long as a
landscape one (2.7 s against 1.4 s): the search is sized by width, so a
tall frame has 2.25 times the pixels.

## What changed

Each scale's warp and each shift's correlation run across the threads,
and the scores are kept in the order the scales and shifts are listed.
The pick then walks them in that order with the same test as before,
the first of the highest, so the placement is the old one to the bit
whatever the threads: the scores are the same function at each
placement, and the walk is the same walk. A test holds one thread
against two, five and eight to the bit
(`the_search_across_threads_is_the_search_on_one`).

On the same 40 frames the registration went from 1.97 s to 0.76 s
(0.64 landscape, 0.90 portrait), and a frame from 5.7 s to 4.4 s, a
fifth less. Every frame came out as before: the same exposure passes
and correlations, the same 58,794 block pairs, and the same held-out
ΔE, 0.013789487.

## What is left

The 0.76 s left is the work about the search, still on one thread:
both pictures' luminance at full size, their resizes to 512 and 1024,
and the blurred score (`softened_ncc`). The portrait cost (a search
sized by the long edge) and the develop's capture sharpen and CA
correction, which the fit's flat blocks may not need, would move the
fit's numbers, so each waits on a measure of the held-out error.
