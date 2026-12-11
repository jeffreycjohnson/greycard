# §857. An fp16 denoiser tile checked before it is kept

## Where it came from

A tester on an Apple silicon Mac saw blocks of wrong pixels in the
viewport after the learned denoiser ran (pixls, 2026-12-10). Macs run
the denoiser through Core ML at fp16 (§422); every other machine runs
fp32. The check on a tile's answer asked only that its values be
finite and that its mean sit near the input's, and wrong but finite
values in part of a tile pass both. We could not reproduce it: no Mac
here shows it, and the store on Linux holds no fp16 file. So the fix
is a guard on what fp16 returns, not a cure of its cause.

## What a tile is asked now

At every precision, a value that is not finite in any of the three
channels refuses the tile. Before, only the channel each sample was
read against was looked at, so a NaN in another reached the picture.

An fp16 answer is also asked four things, each against the tile's own
input:

- its range: no value further outside the input's range, over every
  channel, than 6 units and 0.35 of the span, the span taken as at
  least 0.75 of the tile's brightest input;
- its far share: under 1% of the samples far from their input;
- its runs: no 32 far samples in a row or in a column;
- its blocks: no 32-pixel window, at steps of 16, more than a quarter
  far.

A refused fp16 tile is run again at fp32 and that answer is judged by
the plain check alone, so a wrong refusal costs time and never changes
the picture. After three refusals in a run, fp16 is off for the
process: the fp32 session takes the fp16 one's place, so only one is
held (§421). Nothing is said on screen; the log has each refusal.

## How the limits were set

The first range bound, each channel against its own input, refused
correct fp32 answers: the network rebuilds a clipped or thinly sampled
channel past its own samples, by up to a sixth of the span on blown
highlights and point lights. So the bound is over every channel, the
share is 0.35, and a tile clipped all the way across, whose span is
only the gap between the clips, takes its allowance from its
brightness. On 23 full-frame fp32 runs (high ISO, night with point
lights and saturated light, long exposures, clipped highlights, two
X-Trans frames, a 61 MP and a 100 MP frame; three tiers where it
matters) the worst answer sits at 0.42 of the range limit and under
0.005 of every other. `denoise_limits`, an ignored test, repeats the
measurement and fails past half a limit or with no frame read.

## What was kept from before

An fp16 answer is stored under a key of its own, with a version, so a
later change to the check reads none of the old. On a Mac the fp32 key
moves once too: earlier fp16 answers were stored under the plain key
and cannot be told from fp32 ones. A Mac's edited thumbnails and
previews are made again for the same reason, by one bit of their
recipe that only a Mac sets. On Linux and Windows nothing is made
again.

## What is left

- fp16 itself is unmeasured: the limits come from fp32 answers, on
  the belief that a correct fp16 answer differs from them by far less
  than the room left. A Mac run is on the release checks.
- A far patch under about 15 pixels a side that stays in range passes,
  as does an error under about 10 units.
- Fine high-contrast texture the network rightly smooths could be
  refused by the block test; three such tiles in one run turn fp16
  off until a restart, at a cost in speed alone.
- An export, a merge, or an **Edit in** file made from a bad answer
  is the user's own file and is not made again.
