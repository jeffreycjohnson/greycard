# The defringe on the GPU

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
edges clamped, the taps in the reference's order), and writes each
pixel's squared chroma deviation and its hue windows' weight to two
planes; each workgroup also sums its deviations. Those sums come back
(700 KB at 45 MP) and are added in double in order for the frame's
mean, which sets the threshold. `apply` then replaces the chroma of
what clears it with the weighted average over the window and writes a
band of rows of about 64 MB, read back while the next is drawn, as the
lens correction's are; each workgroup sums what the stats count.

**No chroma planes.** The reference keeps `a` and `b` as two planes.
Here they are made again from the picture wherever a kernel reads them,
a matrix and three cube roots a pixel: the tile load makes each about
three times at the default radius, and the apply makes its window's
again for the few pixels it replaces. That is compute a GPU has to
spare, and it saves the run two planes of the frame, 360 MB at 45 MP.
The run holds the input (540 MB), the deviation and weight planes
(360 MB), and three buffers of 64 MB (a band and the two staging
buffers it is read back through), and keeps nothing after it.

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
