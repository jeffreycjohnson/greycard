# §908. The picture turned by a drag outside the crop

In crop mode a drag that began outside the frame drew a new crop. A
tester asked for what other editors do there: turn the picture (issue
607). We made the turn the plain drag and kept the draw for the Draw
tool in hand, or Alt held, as Alt already worked inside the frame.

## The turn

The angle follows the pointer's bearing about the crop's center, taken
where the view shows it at the press. Each move sets the Angle and
goes the slider's own way, so the crop refits as it does under the
slider, the grid shows while the drag lasts, and the release is one
history step. Shift turns at a tenth. The angle stops at 45 degrees
either way, and a drag past an end and back comes back to where it
left.

Within 24 pixels of the center a bearing swings by half a turn for a
pixel's move, so moves there are passed over and the bearing is taken
afresh where the pointer comes out. A press there begins to turn once
the pointer has left.

## What ends it

A click with no drag still zooms; the turn begins once the drag clears
the click's four pixels. Leaving crop mode, entering culling, and
another frame opening each put the turn down with its hold, so a
release after them changes nothing. The Level, the guides, the wheel,
and the middle button's pan are as they were.

Slint has no cursor for a turn, so the pointer keeps its shape.
