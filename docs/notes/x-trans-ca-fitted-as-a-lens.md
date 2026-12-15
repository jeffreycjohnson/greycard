# X-Trans CA fitted as a lens (2026-12-12)

The roadmap carried the X-Trans CA correction's shortfall against
Bayer's (86% and 98% of the error left on the bench, where Bayer
leaves 80% and 90%, §343), and blamed the green the resample reads.
On a real frame the shortfall looked otherwise: a tree line against a
grey sky keeps a purple fringe on the left flank of each tree and a
green one on the right in the top-right corner, corrected or not.
This section is what that came from and the three changes that take
most of it out. All three are in `develop/ca_xtrans.rs` and
`ca_xtrans.wgsl`; the Bayer correction is not touched.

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
- On the tree line the tiles' votes swing between -3 and +3 px from one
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

`change` is a mean of absolute differences, so noise alone makes it
more than zero, and at high ISO the widened guard would take nearly
everything on flat green. It is taken less a floor (`Floor`): 1.25
standard deviations of the mosaic's green at the site's level, from
the noise model measured on the frame (`noise::estimate_noise`), the
same line in level the denoisers read. On a flat, noisy mosaic with
a shift of half a pixel to two forced on it, the widened guards
depart from the reference's at 11% to 23% of the sites with no floor,
1% at half a sigma, 0.01% at one and none from 1.25. At the edges of
the tests' texture, in a little noise, more than half the sites the
widened guards act at without the floor keep it; in heavy noise,
where green's edges are near the noise, the guards come back to the
reference's. The floor is taken once for the fit's frame and kept in
the fit, so a fit applied to another frame (a bracket) resamples it
alike, and the GPU takes it in its uniform. The develop hands the
correction the noise model its prepare already measured, for the hot
pixels or the denoisers (`fit_ca_knowing`); only a develop that
measured none has the correction measure it. Measuring it again
cost about 115 ms a 40 MP frame, on either path. On a test frame
the two give floors within 1% of each other, and taking one for the
other moves 55 of its 40 million sites by more than 0.01.

## The overshoot allowance

The reference desaturates where the corrected difference has the
other sign from the old one: the mean of the two in place of the
correction. A real shift carries the difference across zero by about
as much as green changes there, and halving those left a fringe on
each flank of an edge. The overshoot is now desaturated only where it
crosses by at least `change` (`overshoots`). On flat green that is
every crossing, as before.

Both guards fade over a ramp from `change` to twice it rather than
switch at `change`: a switch there jumps by `change`, so a last-bit
difference in `change` flipped it, on one GPU at 177 of 301,056
samples of a test mosaic against the CPU's, and between neighbors
alike on a frame. A correction that grows the difference by `change`
to twice it is taken in part, and an overshoot that crosses zero by
that much desaturated in part; at `change` zero both are the
reference's switches.

## The lens's shift

The reference fits each color and direction on its own: a polynomial
of order four in tile position, sixteen coefficients, to the 3x3
medians of the votes. It is free to follow where the picture biases
the votes, and on X-Trans, whose votes are cast on a stand-in Bayer
mosaic of estimates, the bias is larger, worst in the corners, where
the shift is largest.

A lens's lateral CA is a shift along the radius: a magnification of
red and of blue against green that grows toward the corners, and a
translation where the lens sits off the sensor's center. `Radial`
models that, for each color, as `t + u (a + b |u|^2)`, `u` the point
from the frame's center in half diagonals: four coefficients a color
for both directions. They are fitted by weighted least squares to the
tiles' own votes (not their medians: the model is the smoothing), by
each tile's weight, and reweighted twelve times by Tukey's biweight on
the robust scale of each tile's miss, so tiles the lens does not
explain are set aside. Past the farthest tile the fit kept, the
magnification is held at what it is there: the cubic term, set by
tiles nearer the center, would otherwise run on to the limit in
corners no tile voted for. The reference's gate still decides whether
there is a shift to correct; where the model cannot be fitted (fewer
than eight tiles with a plausible vote, or no solution) the polynomial
is read as before.

The solve refuses only an exact zero pivot, so a nearly singular fit
comes back. Tiles that span little of the frame's radii (a ring, a
strip) leave the magnification's two terms nearly one, and the fit
agrees with the votes where the tiles are by large, opposite
coefficients that run away between them: a ring of 40 tiles voting
0.8 px give or take 1.5 came out at `a` 29.6 and `b` -75.6, 8.2 px of
shift inside it, which the clamp would have held at almost 4. A fit is
kept only if its coefficients are finite and no tile's shift is more
than half again the largest vote it kept, and a quarter of a pixel;
otherwise the polynomial is read. A NaN, which passes the clamp, fails
there. `Fit` carries the model, and `shift_at` reads it,
so the GPU's resample, which takes its shifts from the CPU's fit,
follows without change; the GPU's pass calls `ca_xtrans::fit_votes`
in place of the Bayer one.

Four coefficients rather than five (a `|u|^4` term too) or three
(no `|u|^2` term): on the frames four and five were alike, and on the
bench five was worse (85.3% and 95.7%) and three better, the bench's
small pictures giving the fit too few tiles for a fifth.

## What it did

On the frames, the mean edge offset, red and blue, in pixels, and the
flat areas' change (RMS, times 10^4):

| | Forest and sky, 239 edges | flat | Defocused lights, ~342 edges | flat |
|---|---|---|---|---|
| Polynomial, green guard | 0.260 / 0.371 | 212.6 | 0.247 / 0.397 | 193.3 |
| Lens, green guard | 0.255 / 0.357 | 211.0 | 0.231 / 0.392 | 165.0 |
| Lens, overshoot allowance | 0.249 / 0.347 | 206.7 | 0.205 / 0.400 | 162.6 |

The first set is a forest against the sky; the second has defocused
lights and clipped highlights. Frame by frame the lens's shift helps
most where the polynomial was worst (one forest frame's red 0.340 to
0.167 px, another's 0.206 to 0.064). A few frames' blue is worse, that
second frame's 0.402 to 0.616 among them; those frames have few edges
to measure. In the tree line's corner the largest fitted shift went
from 2.0 and 2.8 px, red and blue, to 1.1 and 1.5, and the fringes on
both flanks of the trees are mostly gone.

These were measured before the hold past the farthest tile, the noise
floor, and the check on the fit. On these frames the kept tiles reach
almost to the corners and the fits were plausible, so the first two
should change little and the third nothing. The floor takes back some
of the widening wherever the frames are noisy.

## Tried and dropped

A guided read, the color difference taken as affine in green across
the read's sites and evaluated at the site's green, corrects a
synthetic two-color edge that a plain read cannot (51% of its error
left even with the exact shift and the true green). It changed nothing
on Kodak or on the frames, so it is not carried.

## Left out

- Bayer. Its votes are cast on its own samples, not a stand-in, so
  its corners should bias the polynomial less; the lens's fit may still
  help there, but it has not been measured, and it would move Bayer
  off RawTherapee's bits. A set of Bayer frames with lateral CA
  toward the corners is where to measure it. The overshoot allowance
  needs `change`, which Bayer's resample does not make.
- The bench's figure for the three together was not taken; the bench
  is mostly its floor, as above. The roadmap's line asked for a
  sharper green; that remains open, and the line's figures and
  diagnosis want rewriting from this section.

The corrected red and blue of every X-Trans frame with CA correction
on move, so this is process 9, and the edited pictures' recipes go
to 0x8011 and 0x8012 with it, as at 7: the CA is before the masks'
tap, so a learned mask's raster of an X-Trans frame keeps its key,
and `DEVELOP_RECIPE` is not raised. The render gate's pictures stay
within its tolerance; the set is blessed under 9 unchanged.

The tests, in `ca_xtrans.rs`:

- the take guard and the overshoot allowance on their own;
- noise alone not widening the guards, on a flat, noisy mosaic at two
  noise levels and two shifts, and the guards still widening at a
  noisy texture's edges;
- a known noise taken as the floor, and the noise the fit would
  measure giving the fit that measures it;
- the lens's shift fitted past a tenth of a 6000x4000 frame's tiles
  voting junk out to 3 px, every tile within 0.05 px;
- the lens held past the tiles that voted;
- a fit on a thin ring of tiles refused, and a fit that is not finite;
- no lens fit from too few plausible votes;
- the frame's correction made by the lens's shift on every pass.

The GPU's tests against the reference (`greycard-gpu/tests/ca_xtrans.rs`)
pass, the floor in its uniform.
