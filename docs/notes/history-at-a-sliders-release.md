# History at a slider's release (2026-12-10)

A step of the history is the panel at rest: every change starts the
save timer (`schedule_save` in `greycard-ui/src/panel/edit.rs`), and
when the controls have rested `SAVE_MS` (800 ms) the panel is recorded
and the sidecar written. A drag that pauses with the slider still held
rests too, so one drag can leave several steps: one at each pause and
one after the release. Some people read the history as a list of what
they did, and a drag is one thing done.

## What changed

A switch in Settings, under Interface: **Record history only when a
slider is let go**, off by default and kept in `settings.json` as
`history_on_release`.

The develop panel's slider (`EditSlider` in
`greycard-slint/ui/kit/slider.slint`) says when the pointer holds it,
in a global, `SliderHold`: `held` set at the left button's press, and
cleared, with `released` called, at its release or at a cancel. The
switch is `SliderHold.on-release`.

With the switch on, the save timer that comes due while a slider is
held starts again instead of recording, and `released` records at
once (`slider_released`) when a save is due. With nothing due, a click
that moved nothing, the release does nothing.

The timer is restarted rather than let go so that it stays running
while the step waits. Everything that saves a due change before it
acts (a frame left, an undo, a reset, a Lightroom or RawTherapee
import) asks `save_timer.running()`, and finds the held drag's change
due as before.

## What it leaves alone

- A slider moved by the keys, the wheel, or a typed number records
  after the rest, as before: there is no hold to wait for.
- The curve's points, the color wheels, the crop's handles and the
  filter's range slider are not `EditSlider`s and keep the rest.
- The picture follows the slider as before: only the record, and the
  sidecar's write that goes with it, wait for the release.

If a slider were taken off the screen while held, `held` would stay
set until the next press of any slider, and the step would wait until
then or until something saved a due change. Nothing in the panel
folds a section under the pointer's drag, so this is not seen.

`a_slider_held_records_its_step_at_the_release_when_asked` in
`greycard-ui/src/panel/edit/tests.rs` drags Exposure with a pause
past the rest, both ways.
