# §900. Cull's scopes of the camera's JPEG

§123 hid the scopes in Cull: they read the develop, and on the
camera's JPEG there is none. With the Picture choice beside them that
made the panel jump, the block there in **Developed** and gone in
**Camera JPEG** (issue 595). Keeping the block's room empty stops the
jump and wastes 84 to 180 pixels of a panel that is short of them, so
the scopes are drawn of the picture on screen instead.

**What is read.** The copy of the picture the loupe is drawing, the
window-size one at fit and the full one at 1:1, so nothing is decoded
for it. In a versions compare that is the version's own picture. It is
read at about 512 pixels on the long edge, as the develop's analysis
is, laid out as shown: the loupe turns and mirrors at draw time, and
a waveform of the stored buffer would lie on its side beside a turned
frame.

**Where.** On a thread of its own, through the scopes' CPU reference
(`scope::bins`), all four kinds. The thread holds one waiting job and
a new ask replaces it, so a run of arrows bins the frame it stops on.
A result is shown only if it is the last asked, and a step takes the
old frame's scope down at once, before the new picture is looked for:
a frame with no picture must not sit under its neighbor's histogram.
The ask follows the picture's draw and never holds it; a step costs
what it did. A folded head asks nothing.

**Color.** The develop's scopes bin the export space's values under
the sRGB curve. The camera's picture is sRGB as decoded (a picture
file's own profile is applied; a raw's embedded preview is taken as
sRGB as it stands, as the loupe shows it), so for another export
space it goes through linear light to that space's primaries and
back under the curve. The two modes' scopes then read on one scale,
though of two different pictures.

**Left off there.** The pointer's readout, the clipping squares, and
Selection read the develop. Selection keeps its room and is inert.
