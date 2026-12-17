# Mimizan's X-Trans demosaic on the GPU

[Mimizan's demosaic](927-mimizans-x-trans-demosaic.md) came in on the CPU
alone, at about 20 s for a 24-megapixel frame. This adds its GPU
version: `mimizan.rs`, `mimizan.wgsl`, `mimizan_solve.wgsl`, and
`mimizan_fft.wgsl` in greycard-gpu, held to the reference
(`develop/mimizan.rs`) within a tolerance.

## What runs where

The search for the prior and the factors of each prior's sets stay on
the CPU. The covariances are too badly conditioned to factor in single
precision, and WGSL has no double. The reference already rounds its
factors to single before it solves with them, so the device solves with
the same numbers. Everything else is on the device: the slow means, the
windows' transforms, the 21 priors' solves and weights, the second step,
and the lift in light.

Neither CPU part is waited for more than it has to be. The search runs
while the device takes the slow means and the windows' spectra, which do
not depend on it. A prior's factors, about 13 ms each, are made while
the device works on the prior before. They are made in rayon's pool
through a scope, not on a thread of our own: a caller that is itself one
of the pool's would otherwise wait on a pool it was filling.

The reference's own functions still decide what is not arithmetic: which
frame is separated, how a bad sample is taken, the bilinear edges, how
much each color is lifted, and the clamp. They are now public as `Taken`
and `Bank`. `demosaic_mimizan` goes through `Taken` too, so the two
cannot drift apart there. Its numbers did not change.

## The transform

A window is 1056 pixels a side on every real frame. A line of it fits in
a workgroup's memory once but not twice, so the transform works in place,
in stages of 8, 4, 3, and 11, and leaves the line in digit-reversed order
for the write to undo. The stages are written out in WGSL for the length
asked for, which the tests use for small frames. A length with a prime
factor past 31 is declined, and the CPU takes the frame. Only a frame
under 960 pixels on a side can have one.

As in the reference, a way back transforms only the columns of the
window's core, and two windows' `G⁻¹m` go back in one transform.

## The solve

A set's covariance falls into two blocks of 18, or four of 9 where the
colors' noise is one. The solve's WGSL is written out for the blocks
found, every row and entry of it, so the 36 unknowns are registers and
not an array indexed in a loop. A pair of windows is solved at once, so
the factor is read once for the two. A last window alone is solved as
its own pair.

This took a prior's solves from about 12 to 5 ms under DX12, and from 15
to 5 ms under Vulkan. The written-out shader takes DX12 about 0.6 s to
build, once a run of the program, and longer the first time a driver
meets it. Vulkan takes 20 ms.

## Real sets

A set's covariance is Hermitian, and real where the tile is the same
turned by half about the window's origin. darktable's port of Mimizan
([its pull request](https://github.com/darktable-org/darktable/pull/23454),
by piratenpanda) turns each bin by a phase to have it so. Here it already
was: the separated frame starts on a symmetry line of the tile each way,
at every phase of the pattern, and a window starts a multiple of six from
there. So the covariance, its factor, and the carriers' coefficients are
now held as real, in the reference and on the device, and the factors
take half the room. With that, the search solves its windows side by
side, and the factoring works along rows a vector unit takes, in the same
order as before. The reference's output is the same to the bit on a
synthetic frame and three real raws.

| | before | after |
|---|---:|---:|
| The search | 0.85 s | 0.59 s |
| A prior's factors | 26 ms | 13 ms |
| The bank | 0.57 s | 0.44 s |
| 26 MP, synthetic | 1.8 s | 1.4 s |
| 24 MP, a raw | 1.8 s | 1.4 s |
| 40 MP, a raw | 2.5 s | 2.0 s |

The power laws raise the same number to their exponents at a bin whatever
the prior, so its log is now kept in a table, and a power is one
exponential in place of a power and a share of another. That halves the
powers, from 1.16 to 0.53 µs a set, but they were a sixth of the work: a
set of the search goes from about 6.8 to 6.1 µs on one thread, and the
search is about a tenth faster. On a synthetic frame and five real raws
the reference moves by 4e-19 at most. What is left of a set is 1.2 µs of
summing the covariance, 1.8 of factoring, and 2.6 of solving.

That port also factors on the device. We do not: that is in single
precision, which clean pictures' covariances are too badly conditioned
for.

## Single precision

The reference has its weights and second step in double. In single, two
places would lose a small difference of near numbers, and both are
summed about a nearby value instead:

- The second step's covariance is taken about the blurred color at the
  window's middle. As a mean of products less a product of means, it
  would be rounding alone where the picture is flat. This needs the 13x13
  window whole, not a pass each way, since every pixel has its own middle.
- The lift compares a block's photosites with the whole block, two means
  that differ by little. They are summed less the block's first value.

A photosite's own color is written from its sample. The reference gives
the same, to the rounding of the curve there and back.

## How close

On the synthetic scenes (flat, colored detail, edges, a zone plate, and
a dark picture with a burnt patch, with and without gains) the worst
sample is 2.6e-5 off with white at 1, and the means are 5e-9 to 2e-7. A
16-bit step is 1.5e-5. The tests hold every sample to 2e-4, and the mean
to 1.5e-6. The edges have no noise, and on a very small frame, 84x72, the
reference itself is past that mean when its input moves by a
ten-millionth, so the scenes are tested at 120x96.

On three real raws the means are 3e-10 to 2e-8. Two of them are within
the same 2e-4. On the third, 93 of 120 million samples are past it, by up
to 2.3e-3, all in blown areas. There the second step chooses between
estimates that only rounding tells apart. The reference does it too:
against itself, with its input moved by a ten-millionth, it has about 10
such samples, up to 7e-4. The test on real raws allows one sample in a
hundred thousand.

Run on an AMD Radeon RX 9070 XT under DX12 and Vulkan. It has not yet
run on NVIDIA, Apple, Intel, or lavapipe.

## Speed

On that card with a Ryzen 5 5600X, the demosaic alone:

| Frame | GPU | CPU |
|---|---:|---:|
| 26 MP, synthetic | 1.4 s | 18.1 s |
| 40 MP, a raw | 2.0 s | 29.7 s |

Of the 1.4 s, the search is 0.59 s, on the CPU, and the bank 0.44 s. A
prior takes 21 ms, which is the device's: its factors take the CPU 13 ms
meanwhile. The bilinear
edges were 0.14 s over the whole picture. They are now made only where
the separated frame leaves it out, seven rows and columns at most, which
took 0.1 s off the whole. The result is the same to the bit.

Sending the factors through two buffers kept mapped, in place of the
queue's own write, was tried and was slower: 0.61 s for the bank, against
0.55 s without it in the same runs.

The submissions are small, a pair of windows or a band of a pass, with
at most three waiting. The editor's own frames get their turn between
them. A band is sized from the rate its pass was timed at on the device,
by the sharpen's rule (`pace.rs`), so that three together keep to the
quarter second one submission may take. A pass starts with eight rows and
each timed band is at most twice the last. Only the first ones on a
device are timed, since timing a band means waiting for it alone. A
quick card soon has the largest band, 2³⁰ texels read, and no more
waits. A pair of windows is not cut: it took about a millisecond here.
This has not been tried on a slow card.

## Memory

The bank keeps 48 bytes a pixel on the device, and half a spectrum a
window: about 1.5 GB at 26 megapixels and 2.2 GB at 40. The second step's
planes are made after the bank's are let go, and take about as much. A
device without the room fails the op, and after one more try the CPU takes
the frame. That is several times most ops' room, so as for the lens blur
the shortage is Mimizan's own: its demosaic of a picture as large stays
on the CPU for a while, and the other ops keep the card.

## In the engine

`Stage::demosaics_on_device` includes Mimizan, so the viewport, the
prefetch, and an export lent a device run it there. The walk hands it the
white balance gains, as the CPU's develop does. The result comes back to
the CPU like the other demosaics'.
