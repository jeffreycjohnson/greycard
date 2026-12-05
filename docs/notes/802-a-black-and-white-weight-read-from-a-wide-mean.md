# §802. A black and white weight read from a wide mean (2026-12-03)

Issue 369: with Black & White on, lowering the Red or Orange weight
mottled skin, where Lightroom darkened it evenly.

## Why it mottled

Two things, checked in the code and on frames.

- The weights were a tent between the bands' centers, steepest between
  Red at 25° and Orange at 60°. Skin sits on that slope and wanders a
  few degrees of hue across it, so one band's weight turned small hue
  changes into lightness.
- The hue was read from the mixer's 5x5 mean, too small to average
  demosaiced chroma noise, which is blotchy at ten pixels and more.

## The weight

A pixel's weight is the tent's mean over a stretch of hue, worked out
exactly from the tent's piecewise integral: continuous round the
circle, never steeper than the tent. The stretch is `BREADTH · L / C`
degrees, from 1° to 180°: wide for a pale color, narrow for a
saturated one, and the same at any exposure, since Oklab's L, a, and b
all scale by the cube root of light. A first version keyed it on
chroma alone, and the same skin took a different tone at -2 EV than at
+2; a filter does not depend on how bright the scene is.

`BREADTH` is 1.6, so daylight skin reads about ±23° and lips ±10°.
Measured on a daylight portrait under Red at -0.6, the blotch falls
from 0.019 stops to 0.005, and Orange at -1 darkens skin by 0.55
stops. At 2.86 the blotch is 0.004 and Orange at -1 is down to 0.40:
past 1.6 the stretch flattens hue variation that is the skin's own,
and takes the slider's reach with it.

## The mean

The hue is read from a wider mean that keeps edges: 5x5 taps four
pixels apart, each weighted by its distance in a and b from the
pixel's own 5x5 mean, with a sigma of 0.04 times the pixel's L. At
0.07 a white wall against a blue sky took the sky's weight four pixels
in; at 0.04 the rim is the old one's width. The step is a whole number
of texels at every reduction, and both means stop at the frame's box,
so the viewport and the export agree at a crop.

On the GPU the mean depends on the source and the preview white, not
on any slider, so it is drawn once into a half-float texture when both
have held for 250 ms, and a drag reads one texel a pixel. The band
within the taps' reach of the frame's edge, and every frame until the
mean is held, is worked out per pixel, to the same half float, so the
two paths draw the same bytes on lavapipe and on an NVIDIA card; on
Metal a few bytes of a frame land a level apart. A test holds them to
a level, and to one byte in a hundred, across a crop, a turn, a
mirror, a straighten, a perspective, and reductions.
The texture is 360 MB at 45 megapixels, exists only while Black &
White is on, goes with the lend, and an allocation refused falls back
to the per-pixel path. On lavapipe a frame with Black & White on costs
1.2 times one with it off at 1:1 and 1.1 at fit.

The process is 6: an edit with weights set renders differently, and
the kept pictures of such edits are made again. With Black & White
off nothing moves but one thing: the mixer's and the range masks' 5x5
mean now stop at the crop on the GPU as they did in the export, so a
color edit within two pixels of a crop's edge draws as it exports.

## What it leaves

A dim, noisy frame improves little (0.26 to 0.21 stops on a tester's
ISO 6400 frame): its chroma noise is larger than this mean reaches. A
mean of two levels took it to 0.07 and bled lips into skin, so it was
not kept. The pink specks in the report were the highlight clipping
warning, not the render.
