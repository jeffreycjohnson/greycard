# The GPU offered again after a loss (2026-12-10)

**What was wrong.** A lost GPU device leaves greycard on the processor in
two ways, and neither said so:

- The window's device lost: greycard saves, quits, and starts again with
  `--cpu-ops` (`gpu_lost`). That run developed slower with no word why and
  no way back to the card short of launching again by hand.
- A model's load that failed on a lost device: the provider record
  (`providers.json`) keeps the failure, and every later launch opens that
  model past the GPU ("remembered failing ... [Device] is lost."). The
  X-Trans Best denoiser ran at about 160 s a 40 MP frame where the card
  takes 16 s, with only the log to say why.

**Decided.** One banner in the middle of the top bar, "Error encountered on
the GPU: Disabling GPU acceleration", with **Attempt to Re-Enable GPU** and a
dismiss (×). It is up when either holds:

- The run is a start again after a loss. Every such start carries a hidden
  `--after-device-loss` beside `--cpu-ops`, so the run knows its ops are on
  the CPU for a loss and not because `--cpu-ops` was typed.
- A model was opened past a GPU provider for a lost device's failure, one
  its record holds or one its load met just now (§712's words: Dawn's
  `device_lost`, "is lost.", D3D's `DXGI_ERROR_DEVICE_*`). The load notes
  it for the process
  (`runtime::off_gpu_for_lost_device`), and the window reads that after
  each develop lands, so the banner comes up with the develop that loaded
  the model.

**Attempt to Re-Enable GPU** takes every lost device's failure off the provider
record (`runtime::forget_lost_device_failures`; a failure of any other kind,
and every success, stays) and lets the worker's model sessions go, so each
model loads on the GPU at its next use. A load writes its own entry to a
record read afresh under a lock the button's change takes too
(`record::update`), never from the copy it read at its start, so a load
under way when the button is pressed cannot put the failure back. In a run
forced onto the CPU the button then also asks the window to close as Ctrl+Q
does, so an import or a frame move finishes first, and the quit (the open
frame's edit, the settings, the index all saved) starts greycard again on
the file open now, without
`--cpu-ops`, `--after-device-loss` or `--after-model-loss`; the start waits
for this process to end, as the loss's own start again does. A loss during
the run itself still wins at the quit: it starts again on the CPU, as
before. A scripted run never starts again.

**Dismiss** hides the banner for the rest of the run, a develop's landing
included. Nothing is kept: the next launch asks afresh.

**Why the top bar.** Its middle is empty, and a strip of its own under it
would move every pane down by its height. The banner hides with the top bar,
in the lightbox and when Tab hides the panes.

**Known limits.**
- A model put off the card by §712's off-card record stays off it: that
  record keeps its own Try again in the Noise section.
- A model whose answer is already cached is not run again by Attempt to
  Re-Enable GPU; the GPU is used at its next run.
- The button lets every model session go, those sound on the GPU too, and
  each loads again at its next use.
- Another greycard process writing the record at the same moment is still
  a plain last-write-wins.
- A device lost again at the retry is recorded again as any is, and the
  banner comes back with the develop that meets it.

**Tests.** The start again carries `--after-device-loss` once; only
`--cpu-ops` with it is a forced run; Attempt to Re-Enable GPU starts on the file
open now with none of the loss's arguments, nothing without the ask or in a
scripted run, and the loss's own start again if the device was lost before
the quit; the window's banner is up for a forced run and stays down once
dismissed; a lost device's failure passed over is noted once, and forgetting
takes only it off the record; a load's write after the button keeps the
failure off; `--after-device-loss` is a plain launch.
