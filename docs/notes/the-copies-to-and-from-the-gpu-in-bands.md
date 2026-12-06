# The copies to and from the GPU in bands

Every op in greycard-gpu that takes a frame from the CPU or gives one
back went through the same few functions: `Context::upload` and
`download` for a picture in full floats (§758's three planes),
`upload_mosaic` for a raw's mosaic, and `read_texture` for a plane.
They moved about 2 GB/s on an RX 9070 XT over PCIe 5, where the bus
takes several times that.

## What was slow

The read back went a band of rows and a plane at a time. Each band
made a staging buffer of its own, copied, waited for the device,
copied the mapped rows into a `Vec`, and only then wove that plane
into the pixels: three waits a band, the CPU and the GPU never at
work at once, and every byte copied twice on the CPU. A plane's
read (the CA's result, the sharpen's mask and delta) was copied a
third time, from the `Vec<u8>` into a `Vec<f32>`.

The upload split one plane at a time out of the pixels, three passes
over the picture a band, into a band-sized `Vec`, and handed each to
`queue.write_texture`, which copies it again into staging it makes
for that one call and keeps until the copy has run.

## A band at a time, two staging buffers in turn

`transfer.rs` does both for every caller. A band's layers lie one
after another in staging, each row padded to the 256 bytes a copy
between a buffer and a texture asks, so one copy moves all three
planes of a picture, the texture's layers being the copy's depth.
Two staging buffers of about 16 MB are made for the run and taken in
turn:

- **Up**, the CPU fills a band straight into mapped staging, in
  parallel, while the device copies the band before. Each task of 16
  rows maps its own part of each layer (`get_mapped_range_mut` takes
  disjoint ranges of one mapped buffer), splits a row into a scratch
  row of its own, and copies it in. A `WriteOnly<[u8]>` is not
  `Send`, so the parts cannot be handed out from one map; mapping
  them in the task needs no `unsafe`. A buffer is waited on for its
  own submission only, the band before last, not everything since.
- **Back**, the device copies the next band while the CPU unpacks
  this one, in parallel, straight from the mapped staging into the
  caller's pixels or plane: one copy on the CPU.

Nothing else is held: no band `Vec`, and none of `write_texture`'s
staging, which piled up behind the queue until its copies ran. A run
holds 32 MB of staging where it held a 32 MB plane and up to the
frame's size of the queue's staging on the way up, and a 64 MB
staging buffer and a 64 MB plane on the way back. Nothing new is on
the card.

AMaZE's mosaic, uploaded a batch's rows at a time as its batches
need them, goes the same way; the demosaics' own buffers (§815) and
the lens's and the defringe's banded read backs, which already kept
two bands in flight, are as they were.

## What it buys

`what_a_read_back_costs` in `tests/readback.rs`, the best of two runs
of three:

| RX 9070 XT, Vulkan | up before | back before | up after | back after |
|---|---|---|---|---|
| 24 MP | 67 ms | 139 ms | 31 ms | 42 ms |
| 45 MP | 117 ms | 247 ms | 53 ms | 76 ms |
| 102 MP | 257 ms | 565 ms | 120 ms | 171 ms |

About 7 GB/s both ways where it was 2. The ops at 40 MP (7728 by
5152, an X-T50's frame), the best of two runs of three:

| op at 40 MP | before | after |
|---|---|---|
| CA, Bayer | 143 ms | 99 ms |
| CA, X-Trans | 241 ms | 181 ms |
| defringe | 272 ms | 211 ms |
| profiled denoise | 1091 ms | 884 ms |
| sharpen, read back (`sharpen_image`) | 694 ms | 405 ms |
| local contrast, read back (`local_contrast_image`) | 573 ms | 355 ms |
| upload | 108 ms | 54 ms |

Measured by `op_timing` in `tests/op_timing.rs`, on made-up frames
of that size; an op that keeps its result on the card (the editor's
sharpen and local contrast) gains only its upload.

The editor's own log puts a 40 MP frame's upload at 0.6 to 0.8 s,
five times what the same upload takes here; the copies are not that
difference, and what is has not been found.

16 MB a buffer, measured at 4 to 96 MB: 4 MB was a fifth slower up,
32 MB no faster than 16 for twice the memory, and from 64 MB on a
buffer made mapped took 0.1 s more to upload.
