# One drag, one step (2026-12-11)

A step of the history is the panel at rest: every change starts the
save timer (`schedule_save` in `greycard-ui/src/panel/edit.rs`), and
when the controls have rested `SAVE_MS` (800 ms) the panel is recorded
and the sidecar written. A drag that paused with the slider still held
rested too, so one drag could leave several steps: one at each pause
and one after the release. A drag is one thing done, and the history
should read that way.

This was first proposed as a switch in Settings. In review it became
how sliders always work: a pause mid-drag leaving a step was never
wanted, so there is nothing to switch.

## What changed

The develop panel's slider (`EditSlider` in
`greycard-slint/ui/kit/slider.slint`) says when the pointer holds it,
in a global, `SliderHold`: `held` set at the left button's press, and
cleared, with `released` called, at its release or at a cancel.

The save timer that comes due while a slider is held starts again
instead of recording. `released` starts the rest over from the release
(`slider_released`) when a save is due, so the step comes `SAVE_MS`
after the release, not at it. Recording at the release itself was
tried first, and split a double-click on the track in two: the first
press jumps the value and its release recorded the jump, then the
double-click's reset was a second step. Counted from the release, the
reset lands inside the rest and the two are one step, as before.

The timer is restarted rather than let go so that it stays running
while the step waits. Everything that saves a due change before it
acts (a frame left, an undo, a reset, a Lightroom or RawTherapee
import) asks `save_timer.running()`, and finds the held drag's change
due as before.

A slider can go while it is held: a tool's key pressed over the drag
switches the tab, Escape closes the export sheet under its quality
slider, and the slider never sees its release. `held` would then stay
set until the next press of any slider, and nothing would be
recorded until then. Two things end it. The window's own events,
heard ahead of Slint (`panel/side_buttons.rs`, where a left release
already ends a section drag no header will end), end any hold at the
left button's release or as the window loses the focus
(`hold_ends`), whichever slider is left to hear it; the slider that
does hear the release afterwards finds the hold ended and does not
release it twice. And `hold_dropped` ends it at once where what the
slider edits goes even with the button still down: a tab chosen
(`panel/mask.rs`), a frame opened (`browser/open.rs`), culling
entered (`cull.rs`). A target switched keeps the hold: the same
slider is under the pointer, now editing the new target, and a pause
there is still mid-drag.

## What it leaves alone

- A slider moved by the keys, the wheel, or a typed number records
  after the rest, as before: there is no hold to wait for.
- The curve's points, the color wheels, the crop's handles and the
  filter's range slider are not `EditSlider`s and keep the rest.
- The picture follows the slider as before: only the record, and the
  sidecar's write that goes with it, wait for the release.

The tests are in `greycard-ui/src/panel/edit/tests.rs`: a drag held
still, a double-click on the track, a hold ended by its tab, by its
frame, and by the window's release its slider never hears.
