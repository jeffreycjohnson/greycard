# §856. The output sharpen's mask in the viewport

§47 gave the capture sharpen a Show mask, so its threshold is set by
looking at where it falls. The output sharpen's Threshold had nothing
of the kind: it was set by squinting at 1:1 for grain.

**What it is.** Show mask in OUTPUT SHARPEN, greyed with the section
off, as SHARPEN's is with its own. It paints the same red at the same
strength over the picture where the sharpen acts. `--output-sharpen-mask`
paints it for a screenshot.

**What it paints.** The capture sharpen's mask is its blend: a gate
that says, apart from how hard it sharpens, where it sharpens. The
output sharpen's gate is the threshold's soft knee (§663): of a
difference `d` from the blur it passes `soft(d, t) / d = d² / (d² +
t²)`, half at the threshold, nearly all well above it, a little below.
That share is the mask, so a threshold is read the same way on both:
edges solid, a flat that is left alone clear. With a mask's own
settings a pixel has several terms (§730); their shares are weighed by
their amounts, and a pixel where no term acts is not painted. The
amount is not in the mask: how hard it sharpens is what the picture
under the red shows.

A threshold of nothing passes everything, and the knee alone would
then paint a flat whole on a difference of the float's own rounding,
a different whole on another card. `FAINT`, half an 8-bit level, goes
under the threshold, `d² / (d² + t² + FAINT²)`: a difference no screen
shows moved paints next to nothing, and at a real threshold it moves
the share by under a hundredth.

**How.** `output_sharpen::passed` and `shown` in the render crate are
the reference, with `mask` over a whole picture; the viewport's last
sharpen pass works the share out beside the delta it already makes,
from the same blurs, and paints it after the capture sharpen's. The
flag rides in the sharpen's spare `osharp.y`. Overlays drawn alone,
under focus peaking, keep the sharpen's passes while the mask is on,
since the mask is made there. Drawn alone as grey (`mask_alone`) it
is what the edge test reads back against the CPU at every zoom and
pan it already checks: a quarter of a level on the mean, under two at
the worst, where the knee's slope magnifies the blur's rounding off
the pixel grid.

**Not.** The export writes no mask, as §47's does not. The toggle is
not hidden by a look edit as a local mask's is (§277), nor by its own
sliders: moving the Threshold with the mask on is the point.
