# A guide's lines dragged by their ends (2026-12-31)

Level and the perspective guides let go of their lines the moment they
were followed. A line a little off its edge meant drawing the whole set
again, four strokes for one bad end. The lines now stay on the picture
with a handle at each end, and an end dragged sets the correction again.

## The decision

**The tool still lets go.** Only its lines stay. So the crop's own
handles work at once, as they did, but where an end lies over one, and
nothing that asks whether a tool is in hand changes its answer. Escape is the crop's again
too, one press to leave: a press spent on the lines alone was one too
many.

**The lines come back with the crop, and with their tool.** Each frame's
are kept for the session, by its version, as the place its view was left
at is. The crop shows the ones in force. A tool taken up again shows the
last of its kind even after something else set the correction, since that is
what it was asked for: an end dragged sets it by them, and a first new
stroke takes their place. With nothing half drawn, Escape leaves the crop
from there in one press too. Draw hides them all, as its drag may start
anywhere. A frame's own turn does as well: the ends are in the pixels of
the way up it was.

**Reset all clears them.** A tool taken up after it starts afresh. They
are marked and not thrown away, so the reset's undo shows them again
while the correction they gave is in force; changed after that, their
tool no longer has them.

**The guides share their lines.** Verticals' pair is the upright half of
Four lines', and Horizontals' the level half, so changing tool does not
lose what was drawn. The four are held as the solve dealt them, uprights
first, since they may be drawn in any order. With one half known, Four
lines asks for two more strokes and not four; with both, it shows them
and sets nothing until an end is dragged, since taking up a tool should
not change the picture. A half is joined to only while it is in force,
and not again once its four were refused: joined every time, two new
uprights drawn first would be refused every time.

**A line can be moved before the next is drawn.** The strokes a guide
keeps have the same handles while it is in hand. There a handle takes a
press only on its own mark, 12 px, where a followed line's takes 20: the
sides of a window's frame are drawn corner to corner, and the next has to
start close by the last one's end. A press on the mark itself moves that
end, so a line cannot start there exactly. An end that would lay a line
along another drawn, within 3 px on the view, goes back: of two
lines laid together the solve refuses only an exact repeat, and two a
hair apart would set something wild.

**The picture holds still under a drag and follows at the release.** An
end is laid on something in the picture. If the correction followed the
pointer, the picture would move under it, and each move would be read
through the last one's answer.

**An end moved is the line drawn again.** The ends are in source pixels,
as the strokes before the last already were (§75), and the solve is the
guide's own, which does not depend on the correction in force. The
level's is relative, so its line is read off the view as it then stands.
Lines the solve refuses change nothing: the end goes back, and the status
line says why. A line made too short goes back without a word, as a
stroke too short is no stroke. A drag the window cuts short counts as far
as it got, as a crop handle's does.

**With no tool in hand, the lines show only while what they set is in
force.** `Followed` holds each set beside the geometry it gave, and shows
the last whose turn, tilts, and shear, those its tool sets, are the
panel's. So an undo
of a drag brings back the end with the correction, a redo likewise, and
an Angle set by hand, Auto level, a mirror, or a preset hides lines that
no longer say what the picture does. Nothing has to tell the lines about
any of those.

## Not done

- The lines are not in the edit, so they are gone when greycard closes.
  In the sidecar they would need a level of their own, and to be turned
  and carried with it.
- A line is moved by its ends, not by its body.

## Tests

In `geometry.rs`: which lines are in force, over a move, its undo, a
change of what they set and of what they do not. In the window's tests,
with the pointer: a pair's end and the level's dragged, the lines then
true on the view; undo and redo; Escape and Done; an end moved between
two strokes, and the next drawn from close by it; the lines there again
with the crop, their tool, and their frame, and not with another frame's;
a pair as half of four, and four as two pairs; four started over from a
pair; Reset all and its undo; an end refused; and no line left over a
culled frame.
