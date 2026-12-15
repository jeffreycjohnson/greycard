# §899. The grain past 1:1

Zoomed past 100% the view showed grain finer than the export holds
(issue 597). The export reads the grain once for each output pixel,
at its center. The view read it at every screen pixel's own place in
the frame, so at 400% it drew sixteen grain values inside one picture
pixel. On a tight crop, where the grain is smaller than a pixel (its
size follows the frame's width, §33), the view was fine grain and the
export per-pixel noise. It dates from the smooth zoom becoming the
default (§765); with the blocks drawn the two agreed.

**What the view shows now.** Past 1:1 the grain is the export's,
magnified as the picture is. Where the picture's pixels are drawn as
blocks, each block has its pixel's grain. Otherwise the grain is
blended between the four nearest picture-pixel centers with the
picture's own bilinear weights and edge rule. We blend the signed
noise and apply it once to the view's color, which on a flat picture
is exactly the export's grained pixels magnified. At 100% and below
nothing changed, to the bit.

**Why not snap everywhere.** The first version snapped the grain to
the picture pixel in both modes. Over a smoothly drawn picture that
is hard squares, and at 101% or 125% the doubled rows and columns
make a faint lattice that crawls with the pan: the beat the smooth
zoom exists to avoid. An independent review caught it.

**Drawn ahead.** Four grain reads a screen pixel cost 23 ms a 4K
frame at 400% on an RTX 5070 Ti, against 6 ms for the one read
before, and 1.2 s on integrated graphics. So past 1:1 a small pass
writes the grain once for each picture pixel in view into a half
float texture, and the picture's pass loads one texel or four. The
same frame now takes 2.0 ms on the one card and 67 ms on the other,
less than before the fix. The area is exact, since the frame's space
is only scaled and shifted from the screen's; the texture grows in
steps and is let go at 1:1, with no grain, and when the pictures are
lent. It is at most the target's size over the zoom: 67 MB just past
100% on a 4K screen. A card that refuses it reads the grain directly.

**Left.** A mask's grain strength is still read at each screen
pixel. The match is to the full-size export: one resized smaller
reads the grain at its own, larger pixels. At exactly 1:1 under a
crop with a fractional origin the view's grain sits a fraction of a
pixel from the export's. The real cure for grain finer than a pixel
is to filter it to the output's pixel, which the grain's rebuild
takes up.
