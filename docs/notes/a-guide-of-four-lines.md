# A guide of four lines

Issue 630. Verticals and Horizontals each trace two lines, and each
sets the turn. A facade shot from below and from one side needs both,
and the second run moves the turn the first one set, so the uprights
lean again. §75 left a four-line guide undone for that reason: the
two pairs would have to be weighed, and nothing said how.

## The decision

PERSPECTIVE gains a third button, **Four lines**, beside the two
where the panel has room for three and under them where it has not. It
takes two lines that should stand upright, then two that should lie
flat, and sets Angle, Vertical, Horizontal, and Shear at once. The two
pair guides are as they were.

**Nothing is weighed, since §803.** Each pair gives a vanishing point,
which is two conditions, so the two pairs are four. A turn and two
tilts are three numbers, which is why the pairs disagreed. The shear
is the fourth, and with it there is one answer that makes all four
lines true. It is not a fudge: our tilts are of a lens whose focal
length is the plane's half side, so two of them together leave the
angles of a real facade a little off square, and the shear is what
puts them back.

**The stretch is kept.** It moves no line off its axis, so four lines
say nothing about it. A facade's true proportions need the focal
length, or a length known in the picture.

## The solve

In the terms of §803, `A = [[ax, c], [c, ay]]`, with `c` the shear's
tangent. The vanishing points, their quarter turns and mirror undone
as §75 does, lie along `R A (1, 0)` and `R A (0, 1)`. `R` is rigid, so
the angle between the two falls short of a quarter turn by

    atan(c / ax) + atan(c / ay)

which is a quadratic in `c`, taken at the root that is zero with no
lean. With no stretch it is half the shortfall. The turn is then the
level pair's direction less `atan(c / ax)`, and each point gives the
tilts' row dotted with its axis, as in §75: two equations for the
row's two parts.

The turn and the shear are read from the lines alone, so the tool run
again on its own result gives the same answer, as the pairs do.

**What is refused.** A pair that says nothing, as before. Also a turn
past 45 degrees or a shear past 20: held at its limit, either would
leave all four lines crooked, and what asks for one is most often the
pairs drawn in the wrong order. The status line says which it was, and
the tool stays in hand. The upright pair is read as soon as it is
drawn, so one edge traced twice is said then; a level pair that says
nothing leaves the uprights, and lines past the limits start over.

A tilt past 40 is held there, as a pair's is. Under a shear each pair
asks something of both tilts, so the other is solved again with that
one held: its own pair comes out true, and only the pair that asked
for too much is left leaning.

## In the window

**The order is fixed**, uprights then levels, and the plate over the
picture says which is next. Telling them apart by their slant would
let them come in any order, but a strong tilt with a turn can lean an
edge past 45 degrees, where the guess is wrong and nothing shows it.

`Guiding` keeps every stroke before the last, in source pixels, with
the tool they are for (`GuideTool`), and hands back the set when it is
whole. Strokes of one tool never complete another's. The kept lines
are all drawn. A quarter turn, the frame's own or the edit's, drops
them: they were drawn for the way up the picture was, and the frame's
turn changes the pixels they are in. The pair guides had that fault
too.

## Not done

- Taking back one stroke: Escape drops them all.
- Detected lines, the other half of issue 630.

## Tests

In `geometry.rs`: over turns, both tilts, and shears, plain and under
quarter turns, mirrors, and a stretch, four lines drawn on the plane
and taken to the source give back the settings that made them, and all
four are true under the answer; a tilt past its limit, with the other
pair still true; and what is refused. In the window's tests: four
strokes on the view set the sliders, and the lines then stand true on
the view to half a pixel; a refusal changes nothing; and a turn drops
the kept lines.
