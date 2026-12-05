# §816. A Mac's window tagged with the monitor's space (2026-12-05)

On a wide-gamut Mac display the picture in the window was flatter
than its export in Preview (issue 376). macOS color-matches every
layer from the space it is tagged with to the display. Since wgpu-hal
30.0.2 the Metal surface tags its layer sRGB at every `configure`;
30.0.1 left it untagged, which macOS passes through. The viewport's
values are already the monitor's, through the display table, so the
window server took them for sRGB and converted them a second time.

**The tag.** We tag the layer with the profile the display table is
built for, the MONITOR section's choice (`layer_space`). On that
display ColorSync's conversion is then the identity; moved to another
display the window is converted as any tagged picture is. wgpu tags
the layer again at every `configure`, so we check the tag after each
frame is drawn and before it is presented.

**The interface.** Slint draws into the same layer as sRGB values,
which the tag would read through the monitor's profile: a dark grey
0.65 stop darker under Adobe RGB, every color stronger under a wide
profile. Slint has no color-managed surface, so our vendored femtovg
renderer (`vendor/README.md`) re-encodes what it draws for the tag:
every color, gradient stop, shadow, glyph, and pixel buffer, relative
colorimetric from sRGB. The picture and the navigator come as
textures already in the monitor's values and are left alone. The two
interface colors the viewport's shader writes, the canvas and focus
peaking's paint, are re-encoded on our side. Nothing is set off a
Mac, or where the profile changes no value.

**By tables.** Where both profiles are matrix profiles the
re-encoding is a 3x3 and two tables, three to five times quicker
than Little CMS, which stays as the fallback. It is set before the
first frame's clear, so no dark frame shows at launch, and again at
a change of the Monitor choice.

**Measured.** On an M5 under all four Monitor choices the panel
reads 30, 30, 30 and the slider's blue 110, 168, 255, as in an sRGB
window; the buffers cost about 40 ms a second at worst, said in the
log once a second.

**Limits.** Blending and gradients are worked in the tag's encoding,
which moves an edge or a midpoint a little. For a display profile
made of lookup tables the fallback is up to 9 levels from exact
under System; interface colors only, never the picture. Not yet run:
System on an sRGB display, and a second display.
