# The learned pair's plain demosaic on the GPU (2026-12-07)

The learned denoiser's step makes a pair: the network's answer and a
plain demosaic of the same mosaic, which the blend mixes by the edit's
strength. The plan places the step where it would place the demosaic it
stands in for, on the device when one is lent, but the step ran on the
CPU whatever the plan said: the network on its own providers, and the
plain demosaic on the CPU through `demosaic_prepared`.

With the network's answer read from the disk cache, that plain demosaic
was most of the step's time, and the step's time is what the log shows
as "learned denoiser". On X-Trans it is Markesteijn's three passes,
0.66 s on a 26 MP frame where the device version
([Markesteijn's X-Trans demosaic on the GPU](markesteijn-on-the-gpu.md))
takes 0.13 s.

## What changed

The step now makes the plain demosaic on the device where the plan puts
the step there (`plain_for_pair` in `walk.rs`), through the same
dispatch as the demosaic's own stage, now one function both call
(`demosaic_on_device`). Elsewhere it is the CPU's, as before.

- **A profiled denoise** in the step's settings keeps it on the CPU,
  where the reference runs the demosaic and the denoise together.
- **A device that declines or fails** leaves this demosaic to the CPU.
  A decline is logged and costs nothing. A failure goes to the walk,
  which judges it as it judges the demosaic's own stage, through the
  one function both now call (`device_failed`): a card short of room
  for the demosaic's working set sends only this demosaic to the CPU;
  any other error sends the rest of the frame there while the session
  keeps the device, and the rest of the session once it is lost.
- **The step's place** is recorded as the device's when its plain ran
  there, and the CPU's otherwise. A point kept after it then serves
  only a plan that puts the step on the device, so a pair made from the
  device's demosaic never stands in for one the CPU would make, which
  on Bayer can differ.
- **The result:** on X-Trans the plain is the reference's to the bit,
  as the device's Markesteijn is. On Bayer it is the device demosaic's,
  within that op's own bounds of the reference: the picture the walk
  without the network would have made on the same device.

The network's answer from the cache is unchanged: its key hashes the
whole mosaic, and its file is a DNG decoded and rescaled on the CPU.
That and a model loaded only to learn its tiling, on the first open
after a start, are the rest of the step's time.

## Tests

`a_learned_pair_s_plain_demosaic_runs_on_the_device` makes the plain of
a Bayer frame and of an X-Trans frame on a lent device, fails if the
device declines, and holds each to the device's demosaic to the bit,
and the X-Trans one to the CPU's as well. With a profiled denoise it
holds the plain to the reference's demosaic and denoise.
`a_learned_step_with_a_device_demosaic_is_the_device_s` walks both
frames on a device and holds the learned step's recorded place to the
device's. Both pass on an AMD Radeon RX 9070 XT.
