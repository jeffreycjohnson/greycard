# The learned denoiser not loaded for an answer on disk

An answer in the denoise cache is keyed by the tile the denoiser runs
at and whether its fp16 file runs, and both were known only once it
was loaded: the load picks the provider, the provider the tile, and
Core ML the fp16 file. So the CLI loaded the tier before every
develop, and the window loaded it once a session, to read an answer
that was already there. On a Windows machine with a 16 GiB card that
load was about 0.7 s of a cached X-Trans develop (the fast tier on
WebGPU, 5 runs each, alternated: median 4.22 s loaded, 3.49 s not).

## What is kept, and what is worked out

What the last load settled on is kept beside the answers, in
`denoise/runs/<model id>.txt`: the model file's hash and the
provider, nothing more. Every load writes it
(`DenoiseCache::keep_runs`). Before a load, the CLI's develop and the
engine's first develop of a session read it (`DenoiseCache::kept_runs`)
and make the key as a load settling on that provider would, here and
now:

- the tile from `denoise::tile_on`, which `Denoiser::choose` uses
  too: `choose_tile` with this machine's adapter and memory, and
  `GREYCARD_DENOISE_TILE`;
- whether the fp16 file runs from `denoise::core_ml_choice`, which
  `Denoiser::from_store` uses too: on Core ML only, with the file
  here, fp16 refused neither by `GREYCARD_DENOISE_FP32` nor in this
  process, and Core ML not failed on the file on record.

Only a miss loads; if the load settles on another key, the answer is
read again by it before the network runs.

An earlier draft kept the tile and fp16-ness themselves. A record made
on another card then keyed by that card's tile, and read answers at a
larger tile than this one runs, which the engine's reads by its own
tiling never do; and a recorded fp16 load was trusted after the fp16
file had gone or Core ML had failed it. Keeping only the provider
leaves the record nothing to be stale about but the provider itself:
one no longer offered (the models moved to the CPU) reads nothing, and
one a load would no longer settle on costs a miss and a load.

What working the key out costs: on WebGPU the adapter is asked for its
kind and memory, once a process, which the window has done already;
on Core ML with the fp16 file here, ONNX Runtime starts to read the
provider record. Neither loads the model.

## Beside it

- A session whose frames are all answered starts the quiet fetch of a
  tier's Core ML file all the same (`Ai::denoiser_answered_unloaded`),
  as the load it no longer makes would have.
- The CLI keyed an answer by how it ran after the run, the window by
  how it ran before it. A run that turned fp16 off part way was kept
  by the CLI under the fp32 key, which its next run never read. The
  CLI now keys as the window does: the fp16 run's answer, every tile
  of it checked, under the fp16 key.
- A hit no longer passes the off-card gate (§712), which refuses the
  load and not the answer; the window already read answers by its held
  tiling after dropping the session, without it.
