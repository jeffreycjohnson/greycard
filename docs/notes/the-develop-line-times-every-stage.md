# The develop's log line times every stage and says where it ran

The "developed" line in the log is what a tester sends when a picture is
slow. It left out much of the answer:

- The local contrast, the dehaze, and the sharpen on the GPU had no
  time, and the dehaze and the sharpen had none on the CPU either.
- A stage on the CPU was not said to be there, and the lens, the
  defringe, the lens blur, and the film did not say so on the GPU.
- A walk tried again (the card short of room, a stage the device
  declined, a learned denoiser that failed) started its times over, so
  the seconds of the first try were in the total and nowhere else.
- Nothing said how much of the total no stage accounted for.

## The line now

    developed 8192x5464: base made, prepare on the CPU 0.31 s, CA on the
    GPU 0.25 s, demosaic on the GPU 0.09 s, …, upload queued on the GPU
    in 0.12 s, sharpen at radius 0.77 over 48% on the GPU 0.03 s;
    0.80 s on the CPU, 0.37 s on the GPU, 0.12 s queuing for the GPU,
    0.06 s between stages, total 1.35 s

(The figures are made up, to show the shape.) The stages are in the
order they ran. `walk::StageTime` carries each one's name, seconds, and
`walk::On`:

- **on the CPU** and **on the GPU**: the stage was waited for. The
  dehaze, the effects, and the sharpen are so: each reads back what it
  measured, and so waits for its own work and any queued before it.
- **queued on the GPU in**: the local contrast and the upload return once
  their work is queued. The seconds are what the develop spent in them,
  not what the card did. The card's work shows in the next stage that
  reads something back, in an export's download, or, for the viewport's
  last op, in the window's frame and not in the line at all.
- **given up on the GPU after**: the stage declined or failed part way.
  The ones of its run before it keep their times, and the run's stages
  follow again, where they ran in the end.
- no place: a model's, on the provider named beside it, or read from the
  cache; and the learned masks of an export.

The prepare is many steps on the CPU, so its time is followed by theirs
in brackets: the levels, the crop, a DNG's opcodes, the noise measured,
the hot pixels, the white balance, the sharpen's radius, the clip map,
the highlights. Core times them (`Prepared::seconds`), since they all run
in its one call. Those too short to show are left out, and what is left
is "other".

The learned denoiser's time has its steps too: the model loaded, the
cache missed, and the network's run (its version and provider) or its
answer read from the cache. The demosaic it makes beside the network's,
for the blend, is no model's: it is the "plain demosaic", a stage of its
own with its own place, and not in the denoiser's seconds.

After the stages come the sums. The queued seconds have their own,
"queuing for the GPU", since they are no measure of the card's work; a
run given up counts as the GPU's. A fill's model runs inside the retouch,
so its seconds, made or failed, are taken out of the CPU's and counted in
the models'.
"Between stages" is the total less all of them: copies, the choice of
steps, the depth map, the textures made for a run. Sums too small to
show are left out.

The export's line and the prefetch's have the same stages and sums. The
export's one time for "the local contrast, dehaze, and sharpen" is now
one for each, and the wait for them is in the download.

## Not done

The card's own time for a queued op. Waiting for the card after each op
would give it, and would slow every develop to fill in a log line.
Timestamp queries would give it without the wait, but they are an
optional device feature, and the passes are spread over the ops' own
files.
