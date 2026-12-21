# Samples below black kept, under a pedestal

On a long exposure pushed several stops (an astro frame, a night
foreground), the deepest shadows came out purple. §549 had measured
the cause on an ISO 1250 frame and kept it: `normalize_levels` clamps
every photosite at zero once the black is off, which cuts read noise's
negative half and lifts each channel's mean at black by about 0.4 of
its noise. The lift is the same in every channel before the gains; the
gains (red and blue near twice green's) make it magenta. §549 found it
under one raw unit and a 2% tint, and waited on a frame with true black
in it. Three frames from a tester have it:

| darkest 1% of blocks, `develop()` | R/G | B/G |
|---|---|---|
| Nikon dark frame, 60 s at ISO 320, before | 1.41 | 1.25 |
| Nikon dark frame, after | 3.27 | 3.61 (luminance under zero) |
| DSCF9571 (X-Trans, night), before | 1.73 | 1.76 |
| DSCF9571, after | 0.98 | 0.36 |
| `_Z636290` (Nikon), before | 1.00 | 0.94 |
| `_Z636290`, after | 0.57 | 0.56 |

On the dark frame 59% of the photosites sit under the stated black, on
DSCF9571 6%: where there is no light, the clamp is the whole of the
color, and at a push of five stops it is what the shadows show.

**Why a pedestal, not the rework §549 laid out.** Since §549 the GPU
has its own RCD, AMaZE, VNG4, X-Trans, dual, CA, and denoise, so
keeping negatives through every pass would be some twenty files on
both sides and their parity. Every pass between the levels and the
move into the working space holds its values at zero, and that is
harmless if nothing real is under zero. So:

- `normalize_levels_below` keeps samples under black, down to
  `BELOW_BLACK_FLOOR` (a whole range under: only damage reaches it).
  `normalize_levels` and `normalize_levels_to` are as they were.
- The noise estimate and the hot pixel repair read the mosaic cut to
  `0..1`, as before, and a repaired site takes its repair
  (`take_repairs`, as the headroom already did): the model and the
  repairs are what they were, to the bit.
- The highlight reconstruction, the clip codes, and the sharpen radius
  run on the kept samples: each already reads only what is over zero
  (`max(0.0)`) or over a floor.
- After the clip, `pedestal_for` picks one level that lifts all but ten
  in a million samples to zero, but no further than six sigmas of the
  noise at black (read from the median of the samples under zero,
  which a dead column or zeroed bad pixels cannot move) and never past
  a twentieth of the white, and `lift` adds it, the same in every
  channel since the gains are on. `Prepared::pedestal` carries it.
  The CA correction, the demosaic, the denoise (CPU and GPU), the bin,
  and the file's warps run on the lifted mosaic, their zero now some
  sigmas under the true black.
- `finish` takes it off before the matrix, and what is under zero goes
  into the working space under zero, as an out-of-gamut channel
  already does.
- Its other readers take it off where they read the true level: the
  highlight fill's `Camera` (and puts it back on what it writes),
  `demosaic` for a linear DNG (before its cut to `0..1`), and the CLI's
  DNG camera image.
- The learned denoiser is given `lowered` samples, at their true level,
  and its packing cuts them at zero: it was taught on read noise cut at
  zero against clean targets, so it takes the cut's lift out itself.
  Given the lifted mosaic instead, its transform reads a black at P as
  noise of `sqrt(a P + b)` where there is `sqrt b`, and it denoises the
  shadows too little: on DSCF9571 they came out visibly noisier. Its
  answer is lifted again for `finish`.
- The file's `OpcodeList3` gain maps go on the true level
  (`apply_post_ops_lifted` takes the pedestal off around each map), so
  a map's gain does not multiply it; its warps resample with weights
  that sum to one and carry it through.
- A merge's frames (`merge::walk_loaded`) take it off and cut at zero
  again, as they were before: the exposure match and the clip mask
  read levels over zero. A merge that keeps what is under black, which
  a stack of dark sky would want, is a change of its own.
- The highlight bench takes it off and cuts at zero in `prepare_scaled`:
  it swaps in mosaics of its own and scores them at the true level.

A frame with nothing under black gets a pedestal of zero and develops
as it did. `read_noise_at_black_develops_to_black_in_every_channel`
develops read noise at black under gains of (2, 1, 4): with the clamp
its means come out at 4.1, 2.7, and 8.3 ten-thousandths, magenta, and
with the pedestal at zero within their sampling error. Exported at
+6 EV, the dark frame went from a purple wash to black; nothing in the
render after the move into the working space minded a luminance under
zero (the gamut op already takes channels under zero).

**What it costs.** The noise model is unchanged, so in the lifted
domain the profiled denoise reads a pixel at black as `a·P` noisier
than it is: a touch more smoothing at black and nowhere else. The
ratio demosaics (RCD, AMaZE) read a lifted black, which tames their
ratios there. Whether the learned denoiser's answer at black is as
neutral as the profiled one's is taken on its training, not measured
here. The mosaic gain maps of `OpcodeList2` keep under zero under
(their gain is never negative), and a `MapTable` or `MapPolynomial`
reads under zero as its curve does.

**What it shows.** On the Nikon the clamp was hiding a black that is
too high: the dark frame's true black is 1005.7 (R), 1006.6 (G), and
1005.7 (B) against the 1008 the file states, measured inside the crop
(the border outside it is lit picture, not masked). With the clamp's
magenta gone, that error reads green in the darkest blocks of
`_Z636290`. The Fuji's black is right: DSCF9571's darkest blocks
develop to the color its raw means give. A black per channel, or one
measured from a dark frame, is a change of its own.
