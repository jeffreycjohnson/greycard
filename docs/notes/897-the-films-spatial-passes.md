# §897. The film's spatial passes

The film model of §886 is per pixel. This adds what spreads light
or density across the frame, in upstream's order (spektrafilm at
3bb2c2d): halation while the negative is exposed; the couplers'
spread and the grain as it develops; and in the scan the glare and
the unsharp mask. `Film::render_rect` renders any rectangle of a
frame, and a tile is the whole frame's pixels to the bit.

**Checked against upstream.** A script runs upstream's own stages
on small frames inside the sandbox and writes 37 arrays; the tests
in `tests/spatial_refs.rs` read them (they are not in the repo and
the tests are ignored without them). With upstream's blurs written
out in the test, our formulas meet upstream's to 5e-7 in log
exposure and 1e-6 in density, and the unsharp mask to 1e-7. The
grain is random, so it is compared by statistics over three stocks,
two pitches, and six greys: mean density within 3e-3, variance
within 3.3%, and the spectrum with no trend across frequency. A
frame with every effect on agrees to within our own seed-to-seed
spread once the two wide blurs are upstream's.

The references found one port error: upstream's blur from 3 pixels
up is a Young and van Vliet recursion, whose tail is far heavier
than a Gaussian's, about ten times at four sigmas. A true Gaussian
put a tenth too little light a dozen pixels from a lamp.

**Where we differ, on purpose.**

- *The blurs are fixed kernels.* We take the recursion's impulse
  response as a separable kernel, cut at 1e-5 of its peak, so a
  tile needs a bounded margin and matches the whole frame exactly.
  Blurs wider than 6 pixels run on a coarse grid with the kernel
  sampled at the cells' spacing; the cells run past the frame and
  are gathered from the frame mirrored pixel by pixel, so the edge
  is right at any frame size.
- *Edges are mirrored.* Upstream's recursion starts its backward
  pass from the lagged forward one, an edge rule of its own. On the
  small reference frames this is the largest difference left, 8e-3
  to 2e-2; on a 24 MP frame it is a band of about 300 pixels along
  each edge, mostly the couplers' 200 µm tail.
- *Past 24 pixels the kernel is one shape, stretched.* The
  recursion's second moment shrinks as sigma grows (variance over
  sigma squared 1.17 at 24 pixels, 1.12 at 50, 1.00 at 100, 0.68 at
  200) and it grows faint negative lobes, so upstream's wide blurs
  depend on the pixel pitch. We hold the 24-pixel shape and stretch
  it: never negative, and the same at every pitch. The cost is up
  to 17% more second moment than upstream between 24 and 100
  pixels, where the couplers' tail sits at 24 MP (1.8e-2 in the
  couplers' correction on the references). A threshold of 64 to 100
  would follow upstream closer at today's sizes; it is open.
- *The grain's numbers are ours.* One Poisson draw a layer, from a
  pcg3d hash keyed by the edit's seed and the pixel's place in the
  frame, with every logarithm, exponential, and cosine from `libm`.
  Given the same density the grain and the glare are the same bits
  on any tile, thread count, or platform. The per-pixel model ahead
  of them uses the platform's math, so a whole render is not
  promised bit-identical across platforms.
- *The glare is folded.* With a linear output the glare is added
  after the folded scanner as the viewing white times its share,
  within the fold's own error (ΔE 0.064 at most, 0.0043 on
  average, against 0.065 and 0.0041 without glare). An encoded
  output takes the table path.

**What stays in pixels.** The grain's last blur (0.65 pixels) and
the glare's (0.5) are in pixels, as upstream has them, so a preview
at a coarser pitch shows smoother grain than the export seen at the
same size: about 0.45 of the RMS where the grain is white at that
pitch. Upstream's halation also changes kernel at 3 pixels, so a
half-size render differs from the full one right beside a source
(up to 45% in blue) and agrees to 5e-3 of the glow's peak away from
it. The viewport will need its own answer to both.

**Time.** A 24 MP frame on four threads: 8.6 s on the folded path
(halation 1.9, couplers 1.6, grain 2.7, print and scan the rest)
and 10.8 s on the table path. That is an export's cost, not a
slider's; the GPU twin is what makes it interactive.

Nothing in the editor calls this yet.
