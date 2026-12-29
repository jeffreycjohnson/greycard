# The denoiser's graph on WebGPU

*2026-12-29*

A Radeon RX 9070 XT on Windows (WebGPU on D3D12) took 14.2 s for the
best tier on a 40 MP X-Trans frame, and 7.1 s on a 24 MP Bayer one,
where an RTX 5070 Ti was measured at 2.9 s for a 24 MP frame (§508's
backlog line). We looked for where the time went, and took out what was
not arithmetic. The answers are the same, byte for byte.

## Where it went

ONNX Runtime's profile of one 1200-sample tile of `xtrans-best`: 255 ms
a run, of which the shaders are 183. In the rest the GPU waits on the
CPU, and the CPU is in the operators that make a large tensor,
10 to 20 ms each, whatever they compute. The provider keeps freed
buffers for the next run in buckets by size, and lets the largest go: a
tile of 624 samples, whose largest tensor is 156 MB, ran the same with
every buffer kept, and one of 720, at 207 MB, ran in 64 ms rather than
90. The network's last layers hold 96 planes at full resolution, 553 MB
at the default tile, so each is allocated and cleared by the driver
again in every tile.

Of the shaders, the last convolution took 24 ms for little arithmetic:
three planes out, where the provider's quick shader is for multiples of
four.

## What changed

`graph.rs` makes the graph over as WebGPU opens the file, so the pinned
files stay as they are and no new ones are published. Its header has
the three changes: the leaky ReLU before the pixel shuffle, the mosaic
joined through a convolution that copies it, and a fourth plane of
zeros. Each is exact. It knows the denoisers by how their graphs end,
leaves any other model alone, and if what it made fails to build or to
run its warm-up, the file is opened as before, still on WebGPU.

The tile is fitted to the frame (`Tiling::fitted`). Every tile is run
whole, so a frame just over a whole number of them paid for a row that
was mostly mirrored. It is only made smaller, for the card's memory,
and the margin stays. Core ML and the NPU, whose sessions take one
shape, keep theirs.

A tile's samples are put into the stabilized space and back on every
core.

## Measured

On the RX 9070 XT, whole runs without the load, before and after:

| Frame | Tier | Before | After |
|---|---|---|---|
| X-Trans, 7728x5152 | Best | 14.2 s | 9.2 s |
| X-Trans, 7728x5152 | Balanced | 9.5 s | 5.5 s |
| X-Trans, 7728x5152 | Fast | 5.5 s | 3.4 s |
| Bayer, 6048x4032 | Best | 7.1 s | 4.7 s |

At the best tier, the answer was compared byte for byte on both frames
between the file's own graph and the one made over, and between the
fitted tile and a smaller one: identical each time. Another card may
round differently. No other card was tried.

The run's peak on the card over the loaded tier, from DXGI's count of
this process's use read every 2 to 5 ms, one run each, 24 MP frames at the
best tier and the default tile:

| Frame | Before | After |
|---|---|---|
| Bayer, 6048x4032 | 4.07 GiB | 3.45 GiB |
| X-Trans, 6000x4000 | 5.05 GiB | 3.48 GiB |

The guard's figures (`greycard-engine`, `ai/memory.rs`) stay as they are.
With the tile not fitted, its worst case, the new graph's peak was within
them at 1024, 512, 384 and 256 for each tier tried, but for the Bayer best
at 256: 0.46 GiB where they allow 0.45, before the margin of 0.5. The
Bayer fast tier was not tried. The process's RAM did not change to speak
of (1.32 GiB to 1.33 on X-Trans, 0.89 to 0.91 on Bayer).

## Weighed and left

- **Keeping every buffer** (`storageBufferCacheMode` `simple`): 166 ms
  a tile rather than 192, on the new graph. The mode is one for the
  process, so every model's largest buffers would stay on the card for
  the session, where the remove and the editor need the room.
- **fp16**: 204 ms a tile against 255 on the old graph, but with every
  buffer kept, 169 against 170 on the new one: here its gain is smaller
  buffers, not quicker arithmetic. It changes the answer.
- **Dawn's Vulkan backend**: not in the library greycard ships on
  Windows ("No supported adapters").
- **A smaller tile alone**, under the size the buckets keep: the margin
  costs what the buffers save.
