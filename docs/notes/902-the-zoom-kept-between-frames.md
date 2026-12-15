# §902. The zoom kept between frames

Issue 540 asked to keep the zoom and the place when moving to another
frame, to check a burst for focus at 1:1 without zooming in again on
each frame; discussion 311 asked that a frame zoomed into earlier come
back where it was left, as Lightroom does. Until now the two modes
disagreed: Develop opened every frame fitted (`placeholder_arrived`,
and the landing's "gives way, fitted"), while Cull's loupe on the
camera's JPEGs kept the zoom and the view's center as a pixel,
centering a frame of another size. Cull drawn Developed opens frames
as Develop does, so it fitted too.

## The setting

**Keep the zoom between frames**, in Settings, Interface, under
WORKSPACE, off by default. Off, nothing changes in either mode. On,
Develop, Cull on the camera's JPEG, and Cull drawn Developed follow one
rule: the zoom of the frame left carries, a fit as a fit, and the place
is the frame's own if its view was moved by hand earlier in the
session, else the same spot of the frame as the one left. Cull's compare of 2 or 4 frames
lays its tiles out as before. Space and Z from the fit view still go to
the camera's focus point: nothing is carried from a fit.

Off by default because a fitted frame on arrival is a deliberate rule
in Develop: a frame chosen shows whole first, and the camera's JPEG
standing in is often a small one, drawn at its own pixels until the
develop lands. Who turns it on is checking detail and wants the scale kept.

Kept as `keep_zoom` in settings.json, written as the switch is
flipped, as Show actual pixels is.

## The same spot, as fractions of the frame

The place is noted as fractions of the frame laid out (the view's
center over the frame's size), not as a pixel. Frames of one size land
on the same pixel either way; a portrait among landscapes, a cropped
frame, or another camera's frame lands on the same part of the picture
rather than on a pixel that may not exist or means another place. The
zoom number carries as it is, so 1:1 stays 1:1 of whatever is drawn.
In Cull that is the camera's JPEG, in Develop the develop; a step from
Cull to Develop at 1:1 changes scale, as it always has.

A frame left at a zoom notes its place by its frame key (path and
version), for the session only, never in a sidecar, and only if its
view was moved on it by hand: a zoom, a pan, the navigator
(`viewport::view_taken`, which marks `Develop::placed`). A frame only
passed through notes nothing. Were each given the place it was shown
at, a burst stepped through on the eyes, gone back over, and panned to
the hands would come back on the eyes at every frame of the second
pass. A frame left at a fit forgets nothing. A file moved or renamed
takes its place with it.

## Noted on leaving, taken on the first layout

`viewport::leaving` runs before the open frame changes, wherever it
changes: `cull_select`, and in Develop `open_frame` and `pick_pending`.
It reads the view only if the picture laid out is that frame's own
(the loupe's layout in Cull or for a stand-in, else the render's), so a
frame stepped through before its picture came, the picture before
still held on screen, notes nothing and passes on the view carried to
it.

The view carried waits in `Develop::arriving` for the frame it was
carried to, and goes when another frame is chosen. The first layout of
that frame's own picture takes it: the camera's picture standing in
(`cull::lay_out_current`), whose zoom `placeholder_arrived` keeps
instead of fitting and which the develop then takes on as a zoom chosen
on the stand-in (`stood_view`); or, with no stand-in, the develop
itself (`frame_on_show`), the landing keeping the zoom instead of
fitting. Cull's loupe takes it in the same layout.

A zoom or a pan made before that layout is made on the picture of the
frame before, still on screen. `view_taken` moves the view in
`arriving` by as much, as fractions of the picture on screen
(`view_size`), so a pan goes on from the frame's own place where it has
one, and the zoom chosen is the develop's as the one carried is. A fit
made then arrives fitted. With no develop landed yet this session
there is no picture to hold and the view is fitted meanwhile: that is
no fit asked for, and the zoom carried stands through any number of
steps. Z or Space from a fit waits until the open frame's own picture
is drawn rather than take the focus point of the frame still on
screen, or a point in pixels of a picture not laid out yet.

What is left of a touchpad's scroll begun on the frame before (events
less than 150 ms apart are one scroll) moves the view but is no move
by hand of this frame: a burst stepped through in the glide of a flick
would otherwise give each frame a place.

## The stand-in at the zoom carried

§765 holds a camera picture standing in to its own pixels, so that a
small JPEG is not taken for the editor's rendering enlarged. That
stays: a small one (`Preview::small`, under 3000 px) is drawn at its
own pixels, the zoom carried waiting beneath it, and the develop lands
on the view carried.

A full-size camera JPEG may still be smaller than the develop (an
X-T5's is 4416 px for a frame of 7728), and held to its pixels it
changes scale when the develop lands. So at the zoom carried it is
drawn at the develop's scale once every pixel of it is in hand
(`stand_in_most`), and by §765's rule until then. A pan keeps it there;
another zoom by hand, or the switch off, puts it back under §765's
rule.

The zoom carried is the develop's already, so the develop takes it as
it is from a stand-in of another size. A free zoom chosen on the
stand-in keeps its scale on screen instead, as before; taken that way,
a zoom carried from the wheel would have shrunk at every step.

The full-size JPEG is asked for (`ask_full_stand_in`) only once the
screen-size copy is up, so a slow read or decode never holds that
back, and only where the zoom carried draws that copy past its own
pixels. It goes by the loupe's plan (`loupe_plan`), as Cull's own ask
for 1:1 does, so nothing is asked of a file out of reach. Nor is
anything under a network mount: the develop is reading the raw over the
share already, so the stand-in keeps to its own pixels until that
lands. Only the camera's JPEG is drawn so, in the raw or beside it:
not the edit's picture an edited frame stands in with, nor a quick
develop, which is small by design. Nor at a fit.
