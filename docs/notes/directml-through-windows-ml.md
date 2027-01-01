# DirectML on Windows, through Windows ML

*2026-12-31*

On Windows the learned models ran on WebGPU alone. On a Radeon RX 9070 XT
DirectML runs most of them two to seven times as fast, so it is now
offered beside WebGPU, on x86-64, and the two are timed.

## Where DirectML comes from

ONNX Runtime is one library a process (`ort` keeps one), and no library
made has both DirectML and WebGPU: pyke's, which greycard ships, has
WebGPU. Three ways were tried.

- A library built here with both. It works, and greycard would have to
  build and host it.
- Two libraries in one process, Windows' for DirectML and ours for
  WebGPU, the second spoken to through the C API. It works, with the
  pictures the same, and was taken out: it is a second wrapper to keep
  for what a plugin does.
- Windows ML's shared ONNX Runtime, which has DirectML, and Microsoft's
  WebGPU plugin for it. This is what is here (`windows_ml.rs`).

Both are packages in folders named for their version, so no path to one
lasts. Windows 11's dynamic dependencies find them by name and least
version (2.6.4 for the runtime, 0.6.0 for the plugin) and keep them while
the process runs. It took about 5 ms. The calls are looked up as they are
run, since Windows 10 has none of them.

It is used where Windows has both packages and both libraries load.
Otherwise greycard's own library is, as before. A library is checked
before `ort` has it: `ort` 2.0.0-rc.13 takes a load that failed for done,
and the next use of it panics.

Where the runtime is there and the plugin is not, Windows can install the
plugin, through the runtime's provider catalog. It is a download of about
14 MB, and greycard asks before its downloads, so the window asks first,
after the first denoise or fill of a session, or at the next develop
after a mask, as it does for Intel's provider for the NPU. Nothing asks
Windows without that yes, the command line included. It is for the next
start, since a process keeps the library it began with. It is not offered
before Windows 11 24H2, whose catalog is the first to install, nor over
an older plugin, which the catalog leaves as it is. With the plugin
removed from the test machine, it came back in under 5 s, and it did too
when greycard ended first. The runtime itself is not installed: that
takes Microsoft's installer.

`GREYCARD_WINDOWS_ML=0` turns all of this off. So do
`GREYCARD_DIRECTML_OFF` and `GREYCARD_MODELS_CPU`, and it is off in tests.

## Where Windows refuses our own library

§1172 loads greycard's library at the start, to learn whether Windows
lets it, as Smart App Control does not. Windows ML's copy is chosen before
that, so where it is used ours is neither tried nor in the process, and a
PC that refuses ours should keep its GPU on Microsoft's. With a junk file
in place of our library a denoise ran on DirectML; with Smart App Control
on it has not been tried. Windows ML's copy is still loaded at the first
model and not at the start: if it will not load, ours is tried then, and
if that is refused too, §1172's offer of the CPU runtime follows.

## The plugin's uploader

§563 turned off the events Microsoft's builds give Windows. The WebGPU
plugin has an uploader of its own (`telemetry_1ds.cc`), on by default,
which `with_telemetry(false)` does not reach. In a run of 40 s it opened
an HTTPS connection to an outside address. With `ORT_DISABLE_TELEMETRY=1`
set first, the same program opened none. greycard sets it before any of
these libraries is loaded, and before Windows is asked for the plugin.

Asking has events of its own: the catalog's library names some for the
request and the download, marked as Microsoft's telemetry, which Windows
can forward under the user's diagnostic data setting. We know of no
switch for those. They are only in a run that asks.

## Which models

The denoisers, Sky, Subject, click-to-select, People, and the generative
remove. Not LaMa, which fails on DirectML, and not Depth, which is slower
there unless its input has a fixed size, and then takes 2.9 GiB for 2.0.

Each is raced against WebGPU once and the answer remembered, as Core ML
is. The two share one card, so they are opened one at a time and DirectML
again where it wins. The remove is too large to open twice: DirectML
takes the first removal, WebGPU the next, and the faster the rest. Subject
and People need more of the card on DirectML, and are offered it only
where there is room.

A denoised frame keeps its key in the disk cache, since the answers are
the same to within one level in 65,535.

## Measured

On the RX 9070 XT, the model already loaded. WebGPU is the library
greycard ships, DirectML is Windows ML's. Memory is what the process
takes of the card at its peak, as the checks before a run read it, once
the two have been timed.

| Model | WebGPU | DirectML | Memory, WebGPU | Memory, DirectML |
|---|---|---|---|---|
| Denoise Best, X-Trans, 40 MP | 8.6–9.0 s | 2.4–2.7 s | 2.8 GiB | 1.7 GiB |
| Denoise Best, Bayer, 24 MP | 4.6–4.7 s | 1.4–1.5 s | 3.6 GiB | 3.6 GiB |
| Denoise Balanced, Bayer, 24 MP | 3.2 s | 1.1 s | 2.5 GiB | 1.8 GiB |
| Denoise Fast, Bayer, 24 MP | 1.9 s | 0.9–1.0 s | 1.6 GiB | 1.1 GiB |
| Subject | 0.30 s | 0.10–0.18 s | 6.0 GiB | 8.2 GiB |
| Sky | 0.05 s | 0.03 s | 0.8 GiB | 0.5 GiB |
| Click-to-select, the picture | 0.09 s | 0.07 s | 2.5 GiB | 2.3 GiB |
| People, the picture | 0.89 s | 0.37–0.5 s | 4.4 GiB | 8.1 GiB |
| Remove at 1024, 4 steps | 10.7 s | 3.3 s | 7.4 GiB | 6.4 GiB |
| Remove at 1024, 25 steps | 31 s | 4.2 s | 6.7 GiB | 5.3 GiB |

The load that times the two takes a little more on some: 2.7 GiB for
click-to-select and 8.8 for People. A removal opens its models a part at
a time, 10 to 19 s of loading on either that the table leaves out, and
DirectML's took the longer.

DirectML takes the card's memory in blocks that double in size, so a
denoiser's peak turns on how its tile was fitted to the frame: Best for
X-Trans took 1.7 GiB at 40 MP and 3.6 at 24. Each denoiser was measured
at every tile a frame can be fitted with. The check before a run asks for
the most of those for X-Trans, which at Best is less than WebGPU's figure
(3.6 GiB for 5.1), so a card between the two keeps its whole tile. For
Bayer, WebGPU's figure covers DirectML at every tile and is still used.

Microsoft's WebGPU plugin is slower than the library greycard ships on
some models: a Subject run took 292 ms, and a call of the remove's UNet
1,176. That matters only where DirectML is not used.

AMD's own provider for Windows ML was tried too. It matched DirectML on
the denoiser (38 to 48 ms a tile for 38 to 42) and took 10 ms off Sky,
for a first compile of half a minute to two and a half minutes. It is
not used.

## Left

- Where Windows ML will not load and Windows refuses ours too, the models
  end on the CPU runtime with the list of providers made before that: for
  that run each tries WebGPU first, fails, and goes to the CPU, and the
  generative remove is offered and fails.
- Where Windows refuses our own library and has the runtime but not the
  plugin, the window offers the CPU runtime and never the plugin, which
  would give the GPU back: the plugin is offered only where the models run
  on the GPU already.
- A plugin that loads and then will not register, or has no device for
  the card, leaves LaMa and Depth on the CPU for that run, where our own
  library had them on the card.
- The offer's no is for good when its button is pressed; Escape or a click
  outside the sheet is the session's. Settings has no way back from the
  button: `windows_ml_declined` in `settings.json` does. The command line
  has no way to ask for the plugin either.
- A plugin older than 0.6.0 is not used, and 0.6.0 is only the version
  tried, not a known least.
- The races are run again whenever Windows updates either package.
- One race settled on WebGPU for People's decoder with 2.8 GB of the card
  free, where DirectML is quicker with room.
- One Subject mask of a tree, seen in the app, was partial. The cause was
  not found.
- Not tried: NVIDIA, Intel, a card of 8 GB, Windows 10, or a PC without
  Windows ML.
