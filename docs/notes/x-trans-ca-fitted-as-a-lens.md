# X-Trans CA fitted as a lens (2026-12-12)

The roadmap carried the X-Trans CA correction's shortfall against
Bayer's (86% and 98% of the error left on the bench, where Bayer
leaves 80% and 90%, §343), and blamed the green the resample reads.
On a real frame the shortfall looked otherwise: XT506703, a tree line
against a grey sky, keeps a purple fringe on the left flank of each
tree and a green one on the right in the top-right corner, corrected
or not. This section is what that came from and the three changes
that take most of it out. All three are in `develop/ca_xtrans.rs`,
`ca_xtrans.wgsl`, and the edge search; the Bayer correction is not
touched.

## What the bench measures

The bench's "CA error left" (`--ca-error`, Kodak and McMaster
mosaicked on X-Trans, 1.5 px at the corners) has a floor. An exact
inverse of the aberration, applied to the mosaic, still leaves 51.2%
of red's error and 70.7% of blue's, because the measure compares
against the unaberrated picture and the aberrated one was resampled
and blurred on the way. The correction as it was left 83.2% and
93.4%. So most of the roadmap's figure is the floor, and the bench's
pictures, 768 pixels wide and smaller, give the fit few tiles: some
get no fit and some a wrong one. The frames are the better measure,
and the one used below: on the frames' edges (their strongest
gradients), the mean offset of red and
blue against green after the correction, in pixels; and on its flat
areas, how much the correction changed them, which a correction should
not do.

Two experiments located the rest:

- On Kodak with a known uniform shift, the exact shift forced in place
  of the fitted one and the resample's guards off leaves 6% and 3% at
  1 px. With the guards on, 28% and 29%. The two guards, the one that
  takes a correction only where it lessens the color difference and
  the one that desaturates an overshoot, each cost about half the gap.
- On XT506703 the tiles' votes swing between -3 and +3 px from one
  tile to the next in the corners, where the trees and the sky make
  them, and the polynomial of order four follows them. A model with
  only the freedom a lens has removed the fringes in a render of the
  corner, so they are lateral CA the fit missed, not purple fringing
  the correction cannot reach.

## The take guard, widened by green's change

The reference takes a correction only where it lessens the color
difference at a site. A real shift moves the difference about as much
as the picture moves there, so at an edge a right correction often
grows it, and the guard refused near half the sites. On X-Trans,
whose read is softer than Bayer's, that held the correction short.
The guard now also takes a correction that grows the difference by
less than `change`: how much green changes between the site and the
shifted points the read takes, their mean by the read's positive
weights. On flat green (a defocused light's colored rim) `change` is
near zero and the guard refuses as the reference does: that color
does not follow green, and moving it would be wrong.

## The overshoot allowance

The reference desaturates where the corrected difference has the
other sign from the old one: the mean of the two in place of the
correction. A real shift carries the difference across zero by about
as much as green changes there, and halving those left a fringe on
each flank of an edge. The overshoot is now desaturated only where it
crosses by at least `change` (`overshoots`). On flat green that is
every crossing, as before.

## The lens's shift

The reference fits each color and direction on its own: a polynomial
of order four in tile position, sixteen coefficients, to the 3x3
medians of the votes. It is free to follow where the picture biases
the votes. On X-Trans the votes are cast on a stand-in Bayer mosaic
of estimates, so the bias is larger, and it is worst in the corners,
where the shift is largest.

A lens's lateral CA is a shift along the radius: a magnification of
red and of blue against green that grows toward the corners, and a
translation where the lens sits off the sensor's center. `Radial`
models that, for each color, as `t + u (a + b |u|^2)`, where `u` is
the point from the frame's center in half diagonals. That is four
coefficients a color for both directions, fitted by least squares and
reweighted twelve times by Tukey's biweight on the robust scale of the
misses, so what the lens does not explain is set aside. The
reference's gate still decides whether there is a shift to correct.
`Fit` carries the model and `shift_at` reads it, so the GPU's
resample, which takes its shifts from the CPU's fit, follows without
change.

Four coefficients rather than five (a `|u|^4` term too) or three
(no `|u|^2` term): on the frames four and five were alike, and on the
bench five was worse (85.3% and 95.7%) and three better, because the
bench's small pictures give the fit too few tiles for a fifth.

## Fitted to edges, not votes

Fitted to the votes, the lens took most of the corners' fringes out of
XT506703. On XT504054, a frame with strong lateral CA (1 px of red at
the edges, uncorrected), it was worse in the extreme corners than the
polynomial: blue 0.258 px against 0.138. The votes it was fitted to
are biased there, and four coefficients cannot follow a bias the way
sixteen can. So the lens is now fitted to the edges themselves, where
the frame has enough of them (`ca_xtrans/edges.rs`):

- **Finding edges.** Green is smoothed (the mean of the green sites in
  each 3x3), and its structure tensor is summed over a 15x15 window at
  every fourth site. A site is a candidate where the tensor is coherent
  (its squared coherence at least 0.85), its normal is within 32
  degrees of the radius (lateral CA moves edges along the radius, so
  an edge along it shows none), and it lies beyond 0.3 of the half
  diagonal. The strongest candidate in each 24x24 cell is kept, which
  spreads the edges over the frame.
- **Reading an edge.** Each color's own sites within 7 sites across
  the edge and 10 along it are binned by their distance across it,
  half a site a bin. The plateaus beyond 4.5 sites give the color's
  two levels and its noise. The edge's position is where a step with
  the same area under its scaled profile would sit. An edge is kept
  where green's step is eight times its noise, and red's and blue's
  are each six times theirs, the same sign, and at least a fifth of
  green's. A color's offset is its position less green's, along the
  radius.
- **The fit.** Each edge gives one equation a color: the lens's shift
  at the edge, taken along its normal, against the offset read. The
  same robust fit is used, with a small ridge. With fewer than 100
  clean edges the lens is fitted to the votes as before, and where
  that fails the polynomial is read.

The bins are centered on whole and half sites. With bins that started
at -7, axis-aligned sites fell exactly on bin boundaries, so a
rounding put them in either bin. That moved a position by 0.11 px
between the CPU and the GPU, and it biased every position by +0.25.

A frame of the sensor's size gives from none to five thousand clean
edges. About half the frames measured had fewer than 30 and fell back
to the votes: soft, low-contrast frames, where there is little
lateral CA to see. On the frames measured, as few as 78 to 130 edges
fitted closer than the votes. The tests' 400x320 texture, the same
picture in every color, gives 55 soft edges whose offsets read 0.075
px from none and fit 0.16 px of shift, so the minimum is 100.

## What it costs

On the CPU, summing the tensor outright at every candidate took 186
ms a pass at 40 MP. The window's sums are now running sums: down the
window by rows, in double precision, and across it by prefix sums. A
band of full rows was memory bound, so the work goes in blocks of a
row of cells by sixteen cells, in parallel. That is 70 to 77 ms a
pass at 40 MP (7728x5152).

On the GPU (an AMD Radeon RX 9070 XT, Vulkan) a workgroup of 64
threads takes a cell. It smooths the cell's green into workgroup
memory, sums the 36 candidates' tensors there, and picks the
strongest. Each color's profile is summed by ten threads, four rows
each, and the blocks are then added in order. The cells, 80 bytes
each, are read back, and the CPU keeps the clean edges and fits the
lens. That is 35 ms a pass at 40 MP, 1.5 ms of it the read back,
against about 330 ms for the whole correction. Summing a profile on
one thread a color took 53 ms.

The GPU's tensor is summed in single precision and the CPU's in
double, so the two paths agree to a tolerance, not to the bit. The
smoothed green and the profiles' sums are taken in the same order on
both. Where a cell's two strongest candidates are within a rounding,
either path may pick either, and a site that close to a bin's
boundary falls in either bin. On the tests' rings that is 1 cell in
816, and the positions otherwise agree within 2e-5 sites; the lens's
largest shift agrees within 1.5e-3 px. The rings first read 7 cells
differently: centered on the frame, they gave each cell candidates
that mirror each other, with tied strengths. The test's rings are now
centered a fraction of a site off the frame's center.

## What it did

On the frames, the mean edge offset, red and blue, in pixels, scored
on edges the fit did not use (the fit took the edges of half the
tiles and was scored on the others'), and the
flat areas' change (RMS, times 10^4):

| | Polynomial | Lens, votes | Lens, edges |
|---|---|---|---|
| June, 1813 edges | 0.229 / 0.230 | 0.202 / 0.193 | 0.197 / 0.161 |
| June, corners | 0.148 / 0.219 | 0.152 / 0.161 | 0.158 / 0.137 |
| June, flat | 123 | 93 | 64.6 |
| November | 0.260 / 0.359 | 0.249 / 0.327 | 0.259 / 0.290 |
| August | 0.238 / 0.415 | 0.217 / 0.419 | 0.216 / 0.415 |
| XT504054 | 0.081 / 0.121 | 0.093 / 0.157 | 0.075 / 0.081 |
| XT504054, corners | 0.093 / 0.138 | 0.136 / 0.258 | 0.065 / 0.098 |

June is a subset of 2026-06's frames, XT504054 among them; November
2026-11-09, a forest and sky; August 2026-08-01, with defocused
lights and highlights. Blue gains the most, and XT504054's corners,
which the fit to votes made worse, are now better than the
polynomial's. June's corners' red is 0.01 px behind the polynomial's,
on 160 edges.

The guards' part, measured before the edge fit, with the lens fitted
to the votes (same measure, unscored edges):

| | November, 239 edges | flat | August, ~342 edges | flat |
|---|---|---|---|---|
| Polynomial, green guard | 0.260 / 0.371 | 212.6 | 0.247 / 0.397 | 193.3 |
| Lens, green guard | 0.255 / 0.357 | 211.0 | 0.231 / 0.392 | 165.0 |
| Lens, overshoot allowance | 0.249 / 0.347 | 206.7 | 0.205 / 0.400 | 162.6 |

## Tried and dropped

- A guided read, the color difference taken as affine in green across
  the read's sites and evaluated at the site's green, corrects a
  synthetic two-color edge that a plain read cannot (51% of its error
  left even with the exact shift and the true green). It changed
  nothing on Kodak or on the frames, so it is not carried.
- Variations on the fit to the votes, tried on XT504054, left its
  corners' blue at 0.26 px; the bias is in the votes, not the fit.

## Left out

- Bayer. Its votes are cast on its own samples, not a stand-in, so
  its corners should bias the polynomial less. The lens may still
  help there, but it has not been measured, and it would move Bayer
  off RawTherapee's bits. The March 2022 frames are where to measure
  it. The overshoot allowance needs `change`, which Bayer's resample
  does not make.
- The bench's figure was not retaken; the bench is mostly its floor,
  as above. The roadmap's line asked for a sharper green; that remains
  open, and the line's figures and diagnosis want rewriting from this
  section.

The tests, in `ca_xtrans.rs` and `ca_xtrans/edges.rs`:

- the take guard and the overshoot allowance on their own;
- the lens fitted to 3000 edges, a tenth of them junk, every point of
  a 6000x4000 frame within 0.05 px, and no fit from fewer than 100;
- magnified rings read at their edges, the offsets within 15% of the
  magnification and the corners' shift where it should be;
- the running sums against the window's sums, and the band's smoothed
  green against each site's, to the bit;
- a step read back where it is, and only clean edges kept.

The GPU's tests (`greycard-gpu/tests/ca_xtrans.rs`) check each cell
the GPU reads against the reference's on rings and the texture, and
the correction fitted from the GPU's edges against the reference's.
