# Markesteijn's X-Trans demosaic on the GPU (2026-12-07)

Every Bayer demosaic had a device version and Markesteijn's did not,
so an X-Trans frame's base develop always demosaiced on the CPU: 0.66 s
with three passes on a 26 MP frame on the machine measured below.
This adds its GPU version, `xtrans.wgsl` and `xtrans.rs` in
greycard-gpu. It is held to the reference (`develop/xtrans.rs`), whose
arithmetic is unchanged, and its result is the reference's to the bit.

## The tiles are the reference's

The reference's result depends on its tiles (114 pixels, stepping by
98). A tile reads as zero what it never wrote near its edges, and
through the derivatives and the 5x5 homogeneity sums that reaches the
first sites it writes, so a version without the same tiles cannot
match it. The GPU keeps them, as the GPU AMaZE keeps its own: every
buffer holds a block a tile, a batch is a row of tiles (or as much of
a row as the device binds), and a tile row's written rows come back as
a band of whole frame rows. The border, a frame under 32 pixels a side
(all border), and the ceiling the result is clamped to come from the
reference's own functions on the CPU, now public with the tile
positions and the pattern's geometry (`fill_border`, `tile_starts`,
`tile_writes`, `geometry`).

Each of the reference's loops becomes a kernel with one thread a site.
That is sound only if no loop reads a value the same loop writes,
since the reference's sequential order would then show. A check over
all 36 phases found that none does: the refine's reads at `-2*hex` and
`+hex` land on greens, and the 2x2 greens' reads land on non-green or
solitary green sites, none written in that stage. The one exception is
the green bounds. The reference keeps one entry for a pair of columns,
lets the later write win, and gives the second site of a pair the
first one's bounds, so that loop runs as the reference does, with one
thread a row.

## To the bit

A GPU can differ from the CPU in three places, and each is closed off:

- **Fused or reordered arithmetic.** Every product and sum goes through
  `pin`, the same barrier the CA correction uses (`pinned`), so no
  compiler fuses a multiply into an add or reorders a sum. The
  constants are the reference's f32 literals.
- **Division.** The final mean divides by a count of one to eight
  directions, and a GPU's division need not be correctly rounded.
  `div_count` divides the significand in integers and rounds to
  nearest even, as the CPU's division does. It falls back to the
  hardware's division only below about 2^-111, where no picture's mean
  falls.
- **Decisions.** Everything else is comparisons, minimums, maximums and
  integer sums, which are exact on both. With the values bit-identical,
  every choice of direction is the reference's too.

The tests (`tests/xtrans.rs`) compare bit for bit with no tolerance:
five scenes (one with a patch past 1.0 and samples below zero) at six
sizes, four phases, and both pass counts; every one of the 36 phases
on a four-tile frame; and batches of one and three tiles against one
batch. All pass on an AMD Radeon RX 9070 XT under DX12 and under
Vulkan. They have not yet run on NVIDIA, Apple, Intel or lavapipe.

## Cost

Three passes keep eight directions of RGB per tile, plus the green
bounds, the derivatives and the homogeneity maps: 2.1 MB a tile, 165 MB
for the 79 tiles across a 40 MP frame. That fits the default 128 MB
binding with the directions in one buffer of 99 MB. A row wider than
the binding allows is split across batches, which the seam test
covers. On the RX 9070 XT at 6240x4160, best of one after a warm-up:

| Passes | GPU | CPU (same machine, all threads) |
|---|---:|---:|
| One | 123 ms | 296 ms |
| Three | 133 ms | 674 ms |

The one-pass and three-pass times are close, so at this size the upload
and the read back cost about as much as the kernels.

## In the engine

`Stage::demosaics_on_device` now includes both Markesteijn methods, so
the viewport, the prefetch and an export lent a device run an X-Trans
demosaic there, and the walk calls `Context::demosaic_markesteijn`. As
with the Bayer ones, a device that declines or fails leaves the
demosaic to the CPU. Since the learned denoiser takes the place of the
demosaic it stands in for, an X-Trans frame's learned denoiser is now
placed on the device, as a Bayer frame's already was.
