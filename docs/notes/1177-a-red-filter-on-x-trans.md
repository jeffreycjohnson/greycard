# §1177. A red filter's weave on X-Trans (2027-01-01)

Issue 1258: under Black & White with the Red filter, blue areas of an
X-Trans frame showed a regular pattern with every demosaic but plain
Mimizan.

## Where it came from

The wide mean the weight reads its hue and chroma from (§802) was 5x5
single pixels, four apart. A pixel shared most of its taps with the one
four along and none with the one beside it, so the color noise left in
the mean repeated every four pixels: a weave of the taps' own, not of
X-Trans's six.

It showed where three things met:

- **A pale blue.** Under an Oklab chroma of 0.03 the weight fades toward
  nothing (`mixer::confidence`), and there a small change of chroma is a
  large change of weight. A deep blue sky hardly shows it: the weight's
  noise is 0.001 stops or less there, against 0.014 to 0.036 of the
  picture's own.
- **The Red filter,** whose weight on blue is the largest of any.
- **Colored noise.** X-Trans's default leaves 1.5 times Markesteijn's on
  flat ground and Mimizan half of it (§979), the order the report has
  them in.

We had suspected the demosaic's own repeat of six pixels. It is there,
under a percent, with and without the filter, and about the same in
Mimizan.

## The mean now

A tap is the mean of two pixels by two, and ten by ten of them lie edge
to edge, so every pixel of a 19-pixel square is read. The two nearest
taps a side both take the pixel itself in, which keeps the mean the same
under a turn or a mirror. The weights, the edges' sigma, and the rounding
are §802's. On the GPU a tap is four loads. One read of the sampler, at
the corner its four texels share, would be a quarter of the reads, but a
card's filter is less exact than its arithmetic: an NVIDIA card's picture
was up to 24 levels from the CPU's in 9 of the parity sweep's 400 edits,
where lavapipe's filter passed. Rounding each tap to a half float on
lavapipe fails the same sweep, and at the sweep's first edit by the same
5.1 levels at the same pixel.

A reduced picture, in the viewport or a small export, takes as many taps
as cover that square or more, and never under four by four: six by six
at a half (22 full-size pixels), four by four at a third (21), a quarter
(28), and under. We first rounded the count down, which left 14, 9, and
12 pixels and a noisier weight than before. In stops, on a flat pale
blue under Red and on skin under a lowered Red weight:

| size | before | rounded down | now |
|---|---|---|---|
| full | 0.031, 0.031 | 0.023, 0.030 | 0.023, 0.030 |
| a half | 0.026, 0.029 | 0.031, 0.038 | 0.021, 0.026 |
| a third | 0.027, 0.034 | 0.051, 0.050 | 0.023, 0.028 |
| a quarter | 0.021, 0.027 | 0.040, 0.043 | 0.019, 0.022 |
| an eighth | 0.014, 0.012 | 0.025, 0.030 | 0.013, 0.010 |

A white cloud's rim against a blue sky stays within two pixels at each
of those sizes. The pixel at the rim takes more of the sky's darkening
than it did, 0.18 stops for 0.13 at a half, and 0.05 for 0.01 at a
quarter; the next one in, under 0.01.

## Measured

The weave is how far the grey's autocorrelation at four pixels stands
over that at three and five, less the same without the filter: nothing
for noise or texture. On the flat blue the old mean wove worst, of an
X-T2 frame at ISO 200:

| demosaic | weight's noise, stops | weave before | weave now |
|---|---|---|---|
| markesteijn-3 | 0.0131 to 0.0050 | 0.086 | -0.005 |
| markesteijn-3-bilinear | 0.0146 to 0.0051 | 0.210 | -0.007 |
| mimizan | 0.0018 to 0.0018 | 0.003 | 0.000 |
| mimizan-bilinear | 0.0113 to 0.0041 | 0.158 | -0.004 |

Of the other windows tried on that frame's default: single pixels two
apart left 0.092, every other pixel of the square 0.077, and every pixel
of a 17-pixel square -0.005, at 289 taps. Eight by eight of the new taps
took the weave out too, but a 15-pixel square left skin under a lowered
Red weight more blotched than §802 had it.

Timed alone, the mean takes 0.29 core-seconds a megapixel where it took
0.08, and every pixel of a 17-pixel square 0.83.

On the GPU it is 426 loads a pixel where it was 51. The mean held for the
whole source is drawn in bands of a megapixel, each its own submission,
so a 45 MP source on a slow integrated GPU stays clear of the two-second
watchdog (§412); the bands hold what one draw held, to the bit. Drawing
the two-by-two means' Oklab into a scratch texture first would take it to
about 130 loads, for a second pass and its texture. We left that out: the
held mean is drawn once the source and the white have rested, and the
frames of a white balance drag, which work the mean out live, would want
it each frame.

## What moves

Every picture with Black & White on and a weight set moves a little, off
any camera; none with it off. No setting and no sidecar field changes.
It is process 18's, and the kept pictures' recipes go to 0x8029 and
0x802a.

## What it leaves

The weight still wanders with the noise, now smoothly, 0.02 stops on a
dark pale blue. §802's blotches on a dim frame are that, and still open.
