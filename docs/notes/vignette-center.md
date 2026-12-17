# A center for the vignette (2026-12-16)

**Asked.** The vignette (§32, §721) is always about the frame's
middle. A subject off to one side wants it about the subject, picked on
the picture as the lens blur's focus is (§875).

**Decided.** `Vignette.center`, the point the shape is about, as
fractions of the frame's width and height from its top left.

- **The shape.** It moves whole: its size, Midpoint, Feather, and
  Roundness mean what they did, and the weight at a point is the
  middle's at the same offset. The corner far from the center is then
  further out on the falloff and the near one further in. Stretching
  each side to reach its own corner would bend the ellipse into four
  unlike quarters.
- **The frame's, not the picture's.** The center sits on the crop, as
  the rest of the vignette does, so a crop changed afterward moves it
  over the picture, and a turn or a flip does not carry it along.
- **Pick center.** A button in the section, working as Pick focus does:
  it takes a tool up, a click on the picture sets the center and puts
  the tool down, and Esc or the button again puts it back. A click off
  the picture sets nothing and leaves it in hand. It reads the place
  only, through `view_to_frame`, and the shader draws the result, so no
  develop runs. The section's reset returns it to the middle.
- **The edit.** In the middle the center is not written, so existing
  sidecars and develop keys are as they were. Moved, it holds feature
  level 26 (§724): an earlier build would draw the vignette about the
  middle and drop the field.
- **Carried.** It is a part of its own in the copy sheet, presets, and
  sync, `vignette.center`, since where a subject stands is often one
  frame's alone.

**Left.** A mark on the picture where the center is, a drag of it, and
a center that follows a turn or a flip.
