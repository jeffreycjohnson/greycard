# The picture's copies to and from the GPU

After §758. `Context::upload` puts a developed picture on the device as
three planes of full floats, once a base develop; `Context::download`
reads one back for an export's finish on the CPU, the CLI, and the
`*_image` ops. Both ran at about 2 GB/s on an RX 9070 XT over PCIe 5,
where the bus takes several times that.

## What was slow

The read back went a band of rows and a plane at a time. Each made a
staging buffer of its own, copied, waited for the device, copied the
mapped rows into a `Vec`, and only then wove that plane into the
pixels: three waits a band, nothing of the CPU's and the GPU's work at
once, and every byte copied twice on the CPU.

The upload split one plane at a time out of the pixels, three passes
over the picture a band, and handed each to `write_texture`, which
copies it again into staging of its own.

## A band at a time, two staging buffers in turn

Both now go a band of rows at a time, its three planes laid one after
the other in staging, each row padded to the 256 bytes a copy between
a buffer and a texture asks. One copy moves all three planes, the
texture's three layers being one copy's depth.

Two staging buffers are made for the run and taken in turn. On the
way back the next band is copied while the CPU weaves the last one
into pixels, in parallel and straight from the mapped staging. On the
way up the CPU splits the next band, in one pass and in parallel, while
the device copies the last one; the buffer it fills is waited on for
its own submission only (`wait_on_until`), not everything since.

The upload's split still goes through a band-sized `Vec` and one copy
into the mapped staging: `wgpu::WriteOnly` of a slice is not `Send`, so
splitting straight into mapped memory from several threads would need
`unsafe`. That copy is now most of what the upload costs.

## The band's size

Measured by `what_a_read_back_costs` in `greycard-gpu`'s
`tests/readback.rs`, the best of three, at bands of 4 to 96 MB of
staging: 16 MB was best both ways. Larger bands slow the upload, the
`Vec` no longer staying in the CPU's cache; 96 MB was a third slower
up and a little slower back. 4 MB starts to pay each copy's fixed cost.

| RX 9070 XT, Windows | before up | before back | after up | after back |
|---|---|---|---|---|
| 24 MP | 66 ms | 144 ms | 44 ms | 43 ms |
| 45 MP | 121 ms | 251 ms | 73 ms | 77 ms |
| 102 MP | 265 ms | 563 ms | 163 ms | 170 ms |

The read back is about 7 GB/s of the picture's 12 bytes a pixel, three
times what it was; the upload about 7.5 GB/s, 1.6 times. The test that
the picture comes back to the bit, over several bands and a width that
pads its rows, holds.
