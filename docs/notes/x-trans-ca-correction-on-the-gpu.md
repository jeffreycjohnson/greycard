# The X-Trans CA correction on the GPU

§331 left the X-Trans CA correction on the CPU: the GPU's took Bayer
only, declined an X-Trans frame, and the worker ran the reference.
That was 0.84 s on a 40 MP X100VI frame at four threads then and
0.65 s after §343, every base develop of an X-Trans frame. This is
its GPU version, `ca_xtrans.wgsl` and `ca_xtrans.rs` in greycard-gpu,
held to the reference (`develop/ca_xtrans.rs`) the way §126 holds the
Bayer port to its own.

## What runs where

The split is §126's: every data-parallel stage on the device, every
decision on the CPU by the reference's own code. A pass is:

- **Green at every site and the stand-in Bayer mosaic**, a thread a
  site, from the reference's interpolation table uploaded once (108
  entries, the 36 sites of the period by three colors, the weights
  solved in double by `sites::interpolation`).
- **The votes**, which are the Bayer port's own green and vote kernels
  (`ca.wgsl`) on the stand-in, as the reference casts them with
  `ca::measure_votes`. The stand-in is written to the plane the pass's
  resample writes next, so it costs no plane of its own. The sums come
  back, and `ca::fit_votes` fits them, as on Bayer.
- **The reads**, made on the CPU from the fit by the reference's code,
  now public as `ca_xtrans::Reads`: each tile's shift, each tile's
  reads (a read for each site of the period; their plane-exact
  weights are solved in double, §343, which a shader could only
  approximate), and the reads that replace a tile's by the frame's
  edge. A read reaches at most `READ_REACH`, seven sites, from its
  site, so only a site within seven of an edge can have one: the edge
  band, its top and bottom rows and its side columns, an entry a site,
  is uploaded whole, an entry marked to keep the tile's read where
  every site of it is inside. About 45 MB a pass at 40 MP.
- **The resample**, a thread a site: green at the point each read's
  site's light came from by that site's own tile's shift (made on the
  fly, four reads of the green plane, where the reference makes a
  plane of them first), then the reference's guards.

The color-shift avoidance's factors on 3x3 cells and their multiply
are this shader's; its blur between is the Bayer port's running sum,
on planes a ninth of the mosaic's. The measured-on-another-mosaic
path (a frame with headroom) runs too, as the reference's
`fit_ca`/`apply_ca`. The planes: the mosaic, its two corrected
versions, the X-Trans green and the Bayer measure's padded green,
0.8 GB at 40 MP, made for the run and dropped at its end, as §126's.

The Bayer port gave up nothing to share: its bind group, guard group,
blur dispatch and sum read back are now functions both call, with the
operations they dispatch unchanged. Its tests pass as they did,
the 672x448 mosaic measured on its clipped copy included: that one
failed its flat mean bound on an AMD card before the change as after,
with the same figures to the last digit (7.4e-6 against 1e-6), and
§797 found it the Bayer port's own and scaled the bound with the fit.

## A flat field read to the bit

The first build agreed with the reference to 2e-7 on the synthetic
mosaics but stepped 376 samples of 200,000 on a mosaic cut at 0.9, as
a frame with headroom is measured. Every one was a clipped red or blue
site at a clipped patch's edge, where the reference had moved the
sample by up to 4% and the GPU had left it.

The reference's green at such a site was the weighted sum of five
clipped greens. Its weights are exact on a plane and sum to one only
to rounding, so the sum was 0.9 give or take an ulp, of a sign set by
the rounding; the color difference `old = green - sample` was that
ulp; and the resample's overshoot guard (`old * int < 0`: desaturate
by half the correction) took its sign as a decision. The reference
desaturated where the ulp fell one way, the GPU (whose multiply and add
fuse) where it fell the other. Half a correction at a clipped edge,
decided by rounding, is no measurement on either path. The same held
by the frame's edge, where green is the mean of the color's sites
nearby: a GPU's division is not correctly rounded, and three ones over
three came out an ulp under one there.

So the reference now takes both from the first site: that sample and
the weighted differences from it (the weights sum to one), and at the
edge that sample and the mean of the differences. A flat field reads
back to the bit at every site and every edge, on both paths, whatever
the rounding (a test holds it at three phases and three levels), and
the guards there decide on what the picture says. A plane still reads
back as a plane. This moves the reference's output: on the synthetic
mosaics by rounding, and at clipped edges by the steps it no longer
takes. On a 24 MP X-Trans landscape (6000x4000, a fit of order four
over 1,691 tiles) the two builds of the reference are 7.0e-6 apart on
average and 3.3e-2 at most; 15,620 of the 24 million samples (0.07%)
move by more than 1e-3, and at 57% of those the old build had moved
the sample further from what it was, as the desaturations by rounding
would. The fit's largest shift moves by 5e-5 px.

## How far apart

`crates/greycard-gpu/tests/ca_xtrans.rs`, on an RTX 5070 Ti, three
phases of the pattern at 400x320, 523x389 and 672x448 (tile grids cut
short by varying amounts, sizes the 3x3 cells do not divide), one,
two and three passes, the avoidance on and off, a frame measured on
its clipped copy, an unaberrated one, a flat one and one under the
smallest side:

- The first pass's votes, tile by tile against the reference's
  `ca_xtrans::standin_votes`: within 2.4e-6 px (1.3e-5 before the
  anchoring below), the weights within 1.5e-6 relative, the same
  tiles voting and the nearest tile's margin to the gate within
  1.6e-6 of the gate.
- The decisions (corrected, the blocks, the fit's order) equal, the
  largest shifts within 2.2e-6 px.
- The samples: 0 or 1 of 128,000 to 301,000 take the other side of a
  guard (held to 1e-4 of them), the rest within 1e-4 relative; the
  mean 1e-9 to 4e-9 without the avoidance and 1.8e-7 to 2.3e-7 with
  it, whose factors are quotients the GPU rounds otherwise (held to
  1e-6). Green is untouched to the bit.

On the 24 MP frame (`examples/bench.rs`) the decisions are equal, the
largest shifts within 3e-5 px (an order-four fit over 1,691 tiles
extrapolates its votes' rounding further), and the mosaics 2.2e-7
apart on average and 8.5e-4 at most.

A picture whose padded green is wider than the device's textures is
refused as `Unsupported` before any GPU work, as on Bayer, and the
worker runs the reference.

## How much faster

The op alone, `examples/bench.rs`, release, the 16-core desktop
against the RTX 5070 Ti, on the 24 MP frame, four runs each with other
work on the machine: 0.99 to 1.22 s on the CPU, 0.32 to 0.49 s on the
GPU, the first GPU run with its planes made. Between two and a half
and three times quicker, and the CPU is free for the rest of the base
develop meanwhile. It was not broken down by stage; the CPU's share
of the GPU's time (the reads, 1,944 tiles' and 140,000 edge sites' a
pass, the fit, and the read back of the corrected mosaic) is where to
look if it is ever wanted lower.

## Left out

The stand-in and the reads are the reference's, so §343's shortfall
against Bayer is this one's too; the roadmap's line for it stands.
The edge band's reads are made and uploaded whole every pass, most of
them marked to keep their tile's; a list of only those that do not
would be a tenth of the upload, if the upload ever showed. And the
corrected mosaic is read back for the CPU's Markesteijn, as the Bayer
port's was before the GPU demosaic; a GPU X-Trans demosaic (the
roadmap's line) would keep it on the device.
