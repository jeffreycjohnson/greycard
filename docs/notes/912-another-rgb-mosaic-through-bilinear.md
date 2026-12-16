# §912. Another RGB mosaic, through bilinear

A Fujifilm S100FS's RAF converted to DNG by Adobe's converter carries a
4x2 RGBGBGRG pattern (issue 556). rawler reads it, pattern and all, and
the develop refused it at the door, since it demosaiced 2x2 Bayer and
6x6 X-Trans alone. This adds the kind and its plainest develop. The
S100FS file itself is refused again for now, for the reasons at the
end: its layout is staggered.

**A third kind of mosaic.** `Mosaic::OtherRgb` is a pattern of red,
green, and blue filters alone that is neither Bayer nor X-Trans, on a
rectangular grid, and that bilinear can fill: every 3x3 window of the
repeating pattern holds all three colors (`CfaPattern::bilinear_fills`).
The window is 3x3 and not the 5x5 bilinear reaches, because at a
frame's corner the 5x5 is cut to a 3x3, and a crop can put any phase
of the pattern there; a 4x1 RGBG passes at 5x5 and leaves black at the
edge. Bilinear is its one method (`DemosaicMethod::for_kind`):
it reads each color's neighbors wherever the pattern puts them, 3x3 and
then 5x5 (`wider_mean`), which a 4x2 always fills. Every other method
resolves to it (`DemosaicMethod::for_mosaic`), so a stored AMaZE+VNG4
develops a frame of it without a word, and the menu offers bilinear
alone. A pattern with a color that is not red, green, or blue, one a 3x3
window of which misses a color, or one on a staggered grid is still
`Mosaic::Other` and refused as before; the
refusal's test moved to a 3x3 with no blue, since its old 3x3 GRGBGBGRG
now develops. The index keeps the new kind as `other-rgb`.

**What stands down.** Each step that reads a Bayer or X-Trans layout
already asked its own test, and they answer no for the new kind: the
noise measure (`noise::measures`), so the profiled denoise has no model
and does nothing; the hot pixels (`hotpixels::repairs`); the CA
correction (`ca::corrects`, and the engine's `measures_ca`); the
learned highlight fill (`highlight_fill_skip`). Two did not:

- Opposed and segments take any RGB pattern, so the highlight
  reconstruction would have run. `resolve_settings` sets it to Clip
  for the new kind; the edit keeps what it asked for.
- The learned denoiser has a Bayer network and an X-Trans one. The
  stage list skips it on the new kind as unavailable, as it does a file
  with no mosaic.

**The reduced develop's bin.** A bin of two holds each color of a
Bayer cell; X-Trans takes three. Another RGB pattern takes two where every
cell of two holds all three colors, checked over the period of the bin
and the pattern together, and three otherwise, which the 3x3 rule
makes enough (`reduced::rgb_cell`). The 4x2 takes two at every phase. A bin asked between goes up to a multiple of
it (`fit_bin`), as X-Trans's does.

**Left.** No device version: bilinear runs on the CPU, as it does on
Bayer. A demosaic made for the pattern, and the steps above taught it,
wait on whether anyone shoots it beyond this one body. The S100FS's own
RAF arrives staggered and unrotated (§777) and is still refused; that is
a separate read, not this.

**The staggered layout is refused.** The S100FS DNG's `CFALayout` is
2, staggered: every other column of sites sits half a row down, the
layout §777 refuses in the RAF. Read as a square grid its fine edges
zigzag, and its `DefaultScale` (3840/5440 across, 3840/2720 down),
which we do not read, leaves the picture about twice too long one way
and half the other. We would rather refuse a frame than open it in the
wrong shape, so `CfaPattern` carries the layout (`staggered`, from
rawler's `CFALayout` and from our own tag read for the index), and a
staggered pattern is `Mosaic::Other` whatever its colors, in the
develop, the index, and the DNG writer. The RAF, which rawler hands
out staggered as a 4x2, is refused the same way.

Reading `DefaultScale` is not one call: the engine carries one frame
size for the bin, the memory, the crops, the masks, and the retouch,
and the tag wants a mosaic size and a picture size apart, with a
resample after the warp. rawler already has the value
(`camera.default_scale`), and a Nikon D1X and a Kodak DC120 carry one
too and develop stretched today. That and a demosaic for the staggered
grid wait on the backlog.
