# The GPU offered again after a loss (2026-12-10)

**What was wrong.** When the window's GPU device is lost, greycard saves,
quits, and starts again with `--cpu-ops` (`gpu_lost`). That run developed
slower with no word why and no way back to the card short of launching
again by hand.

**Decided.** A banner in the middle of the top bar, "Error encountered on
the GPU: Disabling GPU acceleration", with **Attempt to Re-Enable GPU** and a
dismiss (×). It is up only in a start again after a loss: every such start
carries a hidden `--after-device-loss` beside `--cpu-ops`, so the run knows
its ops are on the CPU for a loss and not because `--cpu-ops` was typed.

A model kept off the card by its provider record (`providers.json`) or by
§712's off-card record raises no banner. The edits are still on the GPU
then, so "Disabling GPU acceleration" would not be true, and a button that
let every model session go would drop the sound ones too. The Noise
section's own Try again covers that case.

**Attempt to Re-Enable GPU** asks the window to close as Ctrl+Q does, so an
import or a frame move finishes first, and the quit (the open frame's edit,
the settings, the index all saved) starts greycard again on the file open
now, without `--cpu-ops`, `--after-device-loss` or `--after-model-loss`;
the start waits for this process to end, as the loss's own start again
does. A loss during the run itself still wins at the quit: it starts again
on the CPU, as before. A scripted run never starts again.

**The retry is offered once.** The run the button starts carries a hidden
`--gpu-retried`. A loss in that run hands it on to its own start again, and
that run's banner reads "Error encountered on the GPU again: GPU
acceleration stays off", with the dismiss and no button. Testers have cards
that hang or freeze the machine at every loss; for them each press was
another freeze. A launch by hand carries no `--gpu-retried`, so it offers
the retry again after its own loss.

**Dismiss** hides the banner for the rest of the run. Nothing is kept: the
next launch asks afresh.

**Why the top bar.** Its middle is empty, and a strip of its own under it
would move every pane down by its height. The banner hides with the top bar,
in the lightbox and when Tab hides the panes.

**Known limits.**
- A model put off the card by its provider record or by §712's off-card
  record stays off it after the retry: those keep the Noise section's Try
  again.
- A loss at any time in the retried run counts as the retry failing, not
  only one right after it.
- A machine that freezes outright never gets as far as the start again, so
  no banner is shown; the next launch by hand is on the GPU.

**Tests.** The start again carries `--after-device-loss` once, and
`--gpu-retried` only when its run had it; only `--cpu-ops` with
`--after-device-loss` offers anything, and with `--gpu-retried` it offers no
retry; Attempt to Re-Enable GPU starts on the file open now with none of the
loss's arguments and with `--gpu-retried`, nothing without the ask or in a
scripted run, and the loss's own start again if the device was lost before
the quit; the window's banner shows its buttons (`TopBar::gpu-again-button`,
`TopBar::gpu-banner-dismiss`) as offered and stays down once dismissed; each
hidden argument is a plain launch.
