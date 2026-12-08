# The learned blend on every core

*2026-12-07*

The learned denoiser's blend (§567) mixes the network's picture and
the plain demosaic after both are in the working space. It ran on one
thread: a copy of the plain, then one pass over every sample. On a
45-megapixel frame that is a few hundred megabytes read and written by
one core while the rest of the pool waits, on every develop whose
Luma or Chroma is short of full.

It now runs on the rayon pool, in blocks of 16,384 pixels, and writes
its output once instead of copying the plain and writing over it.
Each pixel depends on nothing but its own two inputs, so how the
picture is cut into blocks changes no sum: the result is the same bit
for bit at any thread count (§510), and the equal-strengths path is
still the old per-sample mix bit for bit. A block is a whole number of
pixels, so no pixel is split between two tasks.

The ends still make no copy: at both strengths full the model is
handed on, at both zero the plain. A test blends a picture of three
blocks and part of a fourth against one serial pass, on both paths.

Timed on a Ryzen 5 5600X (6 cores, 12 threads, 32 GB), release build,
the old function and the new side by side on noise, the median of 15
runs, with each output checked bit-identical to the old:

| Frame | Luma / Chroma | Before | After | |
|---|---|---|---|---|
| 24 MP | 0.5 / 0.5 | 114.5 ms | 38.4 ms | 2.98x |
| 24 MP | 0.41 / 1.0 | 121.4 ms | 45.4 ms | 2.67x |
| 45 MP | 0.5 / 0.5 | 226.4 ms | 73.0 ms | 3.10x |
| 45 MP | 0.41 / 1.0 | 233.8 ms | 74.2 ms | 3.15x |
| 61 MP | 0.5 / 0.5 | 321.5 ms | 104.7 ms | 3.07x |
| 61 MP | 0.41 / 1.0 | 316.3 ms | 105.1 ms | 3.01x |

About three times, not twelve: the blend does a few multiplies per
sample, so it is bound by memory, not arithmetic. At 45 MP the old
version moved about 2.7 GB (copy the plain, then read the model and
read and write the output) in 226 ms, about 12 GB/s from one core; the
new one moves about 1.6 GB in 73 ms, about 22 GB/s, near what the
5600X's dual-channel memory gives. The split path costs no more than
the equal one, since the extra dot product hides behind the same
memory traffic.

The blend is still the CPU's only; there is no GPU blend to check it
against.
