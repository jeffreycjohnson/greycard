# §819. The defringe on the GPU (2026-12-05)

The defringe (§74, its hue windows §121) ran on the CPU on every
machine. It sits between the lens correction, which runs on the device,
and the base the viewport keeps, so every develop of an edit with it on
paid for it on the CPU, whatever the card. It is now
`greycard_gpu::Context::defringe`, a stage the walk runs on the device
the way it runs the lens correction: a picture in memory in, a picture
in memory out (`Stage::in_memory_on_device`), with the reference
taking it back on any error.

**Two kernels and a sum.** `deviation` takes a 16 by 16 tile's Oklab
chroma with the blur's reach around it into workgroup memory, blurs it
with the reference's separable Gaussian (the rows, then the columns,
edges clamped, the taps in the reference's order), and works out each
pixel's squared chroma deviation and its hue windows' weight. Over
the whole frame it only sums the deviations a workgroup; those sums
come back (700 KB at 45 MP) and are added in double in order for the
frame's mean, which sets the threshold. Then, a band of rows of about
64 MB at a time, `deviation` runs again over the band and the
window's reach of rows above and below it and writes the two values
to planes the band's size, and `apply` replaces the chroma of what
clears the threshold with the weighted average over the window. Each
band is read back while the next is drawn, as the lens correction's
are; each workgroup sums what the stats count.

**No chroma planes.** The reference keeps `a` and `b` as two planes.
Here they are made again from the picture wherever a kernel reads them,
a matrix and three cube roots a pixel: the tile load makes each about
three times at the default radius, and the apply makes its window's
again for the few pixels it replaces. That is compute a GPU has to
spare, and it saves the run two planes of the frame, 360 MB at 45 MP.

**What a run holds.** The input, 12 bytes a pixel, and a band's worth
whatever the frame's size: three buffers of 64 MB (the band and the
two staging buffers it is read back through) and the band's two
planes, about 35 MB; it keeps nothing after it. That is the lens
correction's shape, the input and its bands, and the demosaic's, a
frame and bands of a fixed size. As first written the planes were the
frame's, 8 bytes a pixel more: 20 bytes a pixel and about 200 MB at
once, 0.68 GB at 24 MP and 1.4 GB at 61 MP, against 12 and about
240 MB, 0.53 and 0.97 GB, now. The cost is the deviations made twice: on
lavapipe at 6 MP the run went from 0.26 to 0.35 s at the defaults and
from 1.67 to 2.06 s at radius 5 and a threshold of 0.

**Submissions.** The walk's develops, the prefetch's among them, run
on the window's queue, so a long submission holds the window's frames
behind it, and one past the driver's watchdog loses the device (§412).
Each pass is split into submissions held to the walk's budget
(`Hold::budget`, 250 ms), as the sharpen's iterations are: a run
times a probe of one row of tiles for each kernel, then sizes each
submission to the budget at the rate it last measured, at most twice
the pixels of the last one timed, and waits for each, so the window's
frames run between them. Between them it also asks the walk whether to
give way, as the sharpen does, so a prefetch or a develop a newer one
supersedes stops there rather than at the end of the run. A band's last submission carries its copy
out and is timed when its rows land, so a band is still drawn while
the one before it is unpacked. However a run is split, the picture
and the stats are the same to the bit. On lavapipe at 24 MP, radius 5
and a threshold of 0, where a band was one submission of over a
second, the run is 45 submissions, the longest 0.27 to 0.35 s with
the unpacking its timing takes in. The apply's cost is in the pixels
it replaces, each reading its whole window, 441 taps at radius 5: a
rate learned on flat rows sized a submission that then landed on
fringed ones at several times the budget. So the band's planes' pass
also counts, a tile at a time, the pixels the apply will replace, and
the apply's submissions are sized by the pixels plus the replaced ones
times the window's taps. On lavapipe, a 1536 by 1024 frame flat above
and flecked below at radius 5 under a 30 ms budget went from a longest
submission of 95 ms to 28 to 33.

**The tile.** At the widest radius, 5, the blur reaches 15 pixels each
side, so a tile with its apron is 46 by 46. One channel at a time fits
workgroup memory (the tile, its blurred rows, and the sums' 256 slots
come to 15.5 KB of the 16 KB every device gives); both at once would
not, which is why the deviation pass loads the tile twice.

**A merge's radius.** §796 counts the radius in the sensor's pixels,
so on a High Res merge the blur runs at 1.57 or 2 times the slider's
radius in the picture's pixels, and the slider's widest, 5, at up to
10. The tile holds a blur of 15 taps past the center, a radius of 5
in the picture's pixels: the default on any merge, and every radius up
to 3.17 on a hand-held one and 2.5 on a tripod one, runs here. A wider
one is declined as unsupported before anything is sent up, and the walk
runs the reference for that stage, as it does for a lens correction
the device declines. Holding the widest would take a tile of 76 by 76,
past the workgroup memory every device gives, so it would be a second
path through planes of the frame, for a radius few will set on a kind
of frame few have.

**Built on first use.** The two pipelines are built by the first run
that needs them, as the demosaic's are, and not with the context, so a
session without the defringe never builds them and a device that
cannot build them loses the defringe alone, its frames on the CPU. The
context is made on the worker's thread and the defringe runs there, so
the build moves from the first develop of every session to the first
develop with the defringe on; the window's thread pays neither. On
lavapipe it is 12 to 15 ms.

**How close.** The threshold is a cut, so a pixel within rounding of it
could land on the other side, and so could a hue at a window's edge;
the tests allow two in a thousand. On the scenes in
`crates/greycard-gpu/tests/defringe.rs` (fringed bars, a red patch,
noise, every radius from 0.5 to 5, the windows at full, part and shut,
thresholds 0 to 60) none did on an AMD Radeon RX 9070 XT, and the
worst channel was 8e-6 apart, most under 1e-6. On a real frame, a
24 MP Fujifilm raw of the night sky whose noise puts a third of it past
the default threshold, 299 of its 72 million channels were more than
1e-4 apart, about a hundred pixels on the other side of the cut; the
stats agreed to six figures. Drawn sixteen rows a band, the picture and
stats are the whole run's to the bit.

**What it buys.** On that frame and card, at the defaults, the
reference takes 0.78 s on the CPU and the GPU 0.33 s, the upload of the
picture and the read back of the result included (`cargo run --release
-p greycard-gpu --example bench`). Most of the GPU's time is those two
copies, which the walk pays because the defringe hands its picture back
in memory for the base; a defringe that stayed on the device into the
Detail section's run would save them, but the base the viewport keeps
is a picture in memory, so that would move the base, which is a larger
change than this one.
