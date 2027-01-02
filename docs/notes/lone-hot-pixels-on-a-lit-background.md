# Lone hot pixels on a lit background

The Aggressive hot pixel repair (§924) asked every site to stand three
times its brightest same-color neighbor, as Normal does. A defect adds
its signal to what the scene put on the site, so on a midtone it can be
far past the noise and still under twice its neighbors. On a Nikon Z 5
frame (ISO 1000, 1/80 s; discussion 1262) Aggressive took 19 sites, the
same as Normal, and left about 90 lone ones past six sigmas.

Aggressive now takes them by local contrast, in `hotpixels/local.rs`, on
Bayer and X-Trans. Normal is unchanged, and a monochrome sensor, whose
frames have not been measured, gets the old rules alone.

**The test.** A site must be six sigmas and 1.2 times past its brightest
same-color neighbor, and its departure from the median of its same-color
neighbors must exceed 11/24 of the summed departures of the rest of its
5x5. That sum is RawTherapee's hot pixel filter, at its threshold of 50.
On plain noise the sum decides, not the sigmas: at the Z 5's noise about
half the defects go at nine sigmas and nine in ten at fifteen. On Bayer,
where the brightest neighbor stands out the same way, the next is the
reference, so that two defects side by side do not repair each other.

A site past three times its neighbors is the older rules' to judge, by
the other colors, and their verdict stands but for a three in a row and
a site on a lit background (below): on a night sky nearly every star is
such a site.

**What keeps light.** RawTherapee's filter does not look at the other
colors. Ours takes the mean share of the site's excess on the four sites
beside it, adds one deviation of that mean's noise, and spares the site
from 0.1. The sharpest star puts 0.13 on each of the four, and one off
center more. The repair runs before the white balance, where white reads
about half as high on red as on green by daylight and otherwise again by
lamplight, so the shares are compared by a typical body's response to
daylight, tungsten, and shade, and light by any of them is light. Taken
as shot, a sharp white star on a green site read 0.076 and was taken;
with daylight's response alone, so were lamps. The mean, not the
brightest neighbor, since the red defect of that discussion has one
green neighbor raised and the other three not; one alone may be raised
by 0.25.

**What keeps detail.** Those rules alone took 510 sites of an X-T50 frame
of 1/8 s, nearly all of them picture. Round a defect that recurs across
frames, no other site of the 5x5 departs by more than about 0.3 of its
excess, where in that frame the largest was 0.44 in the middle case. So
0.3 is the most, and the root mean square of the departures is held to
1.8 sigmas on Bayer and 1.5 on X-Trans: 22 sites are left there.

**Three in a row.** Six greens on the Z 5 frame have both row neighbors
raised by 0.18 to 0.50 of their excess and nothing above or below; the
same search down the columns finds none. Their rows are all multiples
of twelve apart, which suggests the autofocus rows, unconfirmed. The
three go together, since the middle alone would leave two specks of
another color. A lamp's color can raise a green's blue or red pair to
three times the other, and an amber one's far more, so two things are
asked. The pair above and below must be under 0.15 of the weaker side,
its noise added. And the four diagonal sites, greens too, which a light
raises whatever its color, must be under 0.03 of the excess on the mean.
Their noise is added to that only where the site is past three times its
neighbors, since the faint rows on a midtone do not survive it: with it
everywhere, three of the six are lost. Bayer's greens only, where it has
been seen. The older rules' verdict is set aside here, and in one case
more:

**Past the ratio.** A site past three times its neighbors is the older
rules' to judge, and they spare it when one of the eight round it is
past three sigmas, half again its background, and 0.08 of the excess. So
on an X-T50 frame at one second a defect at 3.4 times stayed where
fainter ones went; it stands out in 9 of 24 other frames of the body.
Judging every such site here took 41 more on one night frame of the
X-T20 and 23 on one of the X-T50. Nearly all of the first recur over
four frames of that night, two of another, and one of a third, but only
4 of the second do in five others. What parts that defect from them is
its background, at seven sigmas, and theirs on the X-T20 under four. A
defect adds the same on any background, so on a lit one the ratio parts
nothing, while past it on a dark sky are the stars. So from five sigmas,
which a sky well over the noise is at too, the new test judges these
too, with none of the eight past five. Over eighteen frames that adds
this one defect, on the two frames that show it, and nothing else.

**Measured.** Sites added to the old Aggressive's, and how many stand
four sigmas out at the same position in frames of the same body from
other nights (X-T20: 2022 to 2024; X-T50: the next frame). Chance is
0.01 to 0.16% of positions.

| frame | old, recurring | added, recurring |
|---|---|---|
| X-T20, 13 s, ISO 200 | 11, 11 | 21, 17 |
| X-T20, 13 s, ISO 200 | 14, 13 | 23, 16 |
| X-T20, 30 s, ISO 200 | 6177, 671 | 334, 74 |
| X-T20, 10 s, ISO 200 | 1939, 425 | 10, 6 |
| X-T20, 10 s, ISO 800 | 4088, 556 | 3, 2 |
| X-T20, 13 s, ISO 800 | 10511, 929 | 15, 6 |
| X-T20, 13 s, ISO 800 | 1335, 89 | 11, 3 |
| X-T20, 30 s, ISO 800 | 2326, 1200 | 19, 12 |
| X-T50, 1/15 s, ISO 1000 | 40, 10 | 7, 6 |
| X-T50, 1/8 s, ISO 500 | 47, 13 | 22, 4 |
| Z6III, 120 s, star trails | 17, 7 | 30, 5 |

The Z6III's is against one dark frame of the same body, half as long. A
site that does not recur is not shown to be a false take, nor a defect.
With no second frame to check by: the Z 5 gains 91, both dots of the
discussion among them, and a GFX100S II daylight frame of 102 MP gains
47, lone dots by eye in both. On the X-T50's second frame most of the 18
that do not recur sit on colored detail and are likely false.

The lone sites do not count towards the density that lowers the gate,
which was measured without them. The pass about doubles the repair's
time, 26 to 57 ms on the Z 5's 24 MP, in Aggressive only.

**What is left.** On a made white star or dash as sharp as a lens draws,
by each light, on a midtone or a dark sky, at most 4 in 144 positions
are taken that the older rules left. A strongly colored, sharp light
puts little on the other colors and can still be dimmed, now on midtones
too: an amber lamp at a blur of 0.5 photosites, centered on a green, is
taken for a three in a row there in up to half the cases, and on a dark
sky in at most 6 of 40. At a blur of 0.4 it is nearly always taken at
some strengths, on a dark sky too; at a random position in the site,
about one in twenty. On X-Trans an amber point that sharp, centered on a
red site, is taken past the ratio in up to half the cases. Strongly
colored detail is the same case: on an X-T50 frame of red and orange
flowers 21 of the 22 sites added are red, and 18 stand out in no other
frame of the body, most of them on the flowers' own detail. The change
is slight, and it is left so: a stricter test there may spare red
defects too. On a background near the noise, a defect within two sites
of a far brighter one can be taken while that one is set to its old
value. Permanent defects that one frame cannot settle wait on the defect
map.
