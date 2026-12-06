# The profiled denoise on the GPU (2026-12-04)

The profiled denoise was most of a develop that asked for it: on a 40
MP X-T50 frame, 7.7 to 8.5 s. Of that the non-local means took 4.9 s,
the seven à trous scales about 0.35 s each, and the variance grids
0.15 s. `denoise.wgsl` runs the whole of it, the default hybrid, the
means alone, and the wavelets alone, in 0.72 s.

## One plan for both

What a denoise runs (the strength each method's ramp gives, the floor
of a silent channel, the scale count, the means' window and
dissimilarity scale, what the means leave in each band, and each
scale's gain, noise and threshold floor) is now resolved before a pixel
is read, into `denoise::Plan` and `nlm::Kernel`. The CPU's
`denoise_profiled` runs from the plan, and so does the device; the
wavelet chain takes each scale's shrink from the same `band` function.
The core tests are unchanged and pass, so the refactor moved no bit of
the reference. The residual band ratios, which run the means on a
512-pixel field of noise, stay on the CPU (45 ms).

## The kernels

The run holds one picture the frame's size, the means' answer, as an
R32Float array texture (a 40 MP frame's storage planes are past the
128 MiB a storage buffer may bind), and beside it bands of rows within
256 MiB: the frame goes up a band at a time for the means, and the
wavelets run a band of rows at a time over the reach of the scales
after it, so a band is the whole frame's run to the bit. That is 27.5
bytes a pixel at 24 MP and 18.4 at 61 MP, where three pictures and the
pyramid held about 40. The card is asked for the bytes first, as a
model's run asks it, its kept working sets given back before a second
ask; short, the frame's denoise is the CPU's.

- **The means**, a workgroup a tile of 16 by 16. The tile and its reach
  (search radius plus patch radius, at most 8) are loaded once and
  transformed as they load; then for each of the window's offsets the
  squared differences of the tile and its patch margin go into
  workgroup memory once, and each pixel reads its patch sum from there.
  The answer is written as luma and chroma when the wavelets follow, or
  out of the stabilized space when it is the last step.
- **The pyramid**, a workgroup a tile of the variance grid: each
  pixel's detail against the level's 5-tap blur, squared and summed
  over the tile, and the blur taken every other pixel into the next
  level.
- **Each scale**, a pixel a thread: the guarded 5x5 blur at the scale's
  spacing into the other picture, and its detail, soft-thresholded
  against the grid interpolated between tile centers, added to the
  band's sums.
- **The finish** sums the residue and the detail, rotates back and
  leaves the stabilized space.

Each pass goes to the device in submissions of as many rows as the
walk's budget holds at the rate the kernel last ran at, as the
sharpen's do: 250 ms, or 8 ms for the settle, which nobody waits on,
so the window's frames are not held behind it.

The weight is the reference's polynomial for `exp2`; its rounding of
the exponent to the nearest integer is WGSL's `round`, which rounds
half to even as the reference's magic sum does. Means a wider window or
patch than the tile holds, a scattered window, means on a frame so
clean the reference's running sums round past what the device can
follow (its range squared by its noise past 2500, `MEANS_PRECISION`),
and a monochrome frame's one plane stay on the CPU, refused before
anything is changed. The
answer is read back into a buffer of its own, which takes the picture's
place only once it is whole, so a device that fails part way leaves the
CPU's fallback the picture it started from.

## How close it is

The reference sums a patch with running sums, adds a tile's variance in
double, and takes the means' offsets in its own order; these sum
directly in single precision. On synthetic frames of 333x251, 640x480
and 90x70 (the last of only three wavelet scales) every method is the
reference's to 4.4e-6 at most. On real frames, demosaicked as the
develop does and denoised with the default options:

| Frame | Largest difference | Scale | CPU | GPU |
|---|---|---|---|---|
| X-T3, 26 MP | 5.2e-5 | 2.84 | 4.95 s | 0.46 s |
| X-T50, 40 MP | 4.0e-6 | 0.30 | 7.59 s | 0.74 s |

A walk with the denoise on the device is the walk with only the denoise
on the CPU to 8.3e-6, relative, after every stage that follows it.

## In the walk

The denoise is an in-memory stage like the CA, the demosaic and the
lens: every walk with a device places it there, runs it on its own,
and on a refusal or an error runs it on the CPU.
