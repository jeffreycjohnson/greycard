# False color suppression after the demosaic

The Markesteijn port (§322) took RawTherapee's `xtrans_interpolate` and
nothing after it. RawTherapee's "False color suppression steps"
(`CcSteps`) is not part of that function. It is a pass of its own that
`RawImageSource::getImage` runs on the picture any demosaic made, Bayer
or X-Trans, at the full size only. The highlight benchmark runs
RawTherapee with it at 0 (`external.rs`), so nothing compared so far
had it on either side. This adds it as an option, off by default.

**The op.** `develop::false_color::suppress_false_color`, ported from
`processFalseColorCorrection` and its thread function, with the YIQ
conversions from `rawimagesource_i.h`. Each step takes the picture to
YIQ, replaces I and Q with their 3x3 median, then puts each pixel back
from its own Y and the 3x3 mean of those medians. A speck of chroma
goes, and the luma, where the detail is, stays. The edges are the
reference's own: the first and the last row are left alone, the first
and the last column take their median-free chroma back through the
round trip, and column `w-2` is never medianed, because the
reference's loop writes the median in pairs and then puts the
unfiltered values back at the last two columns.

**Held to the bit.** The test transcribes the reference's one-thread
loop, with its ring of three rows and its paired median, and the port
must match it bit for bit on even and odd widths, over one to three
steps, on pictures shorter than a band and on pictures that cross
several. The port works on bands of rows in parallel instead of one
ring, so the only thing that could move a bit is the order of the 3x3
mean's sum. The ring holds the row, the next row, and the row before, in that
order, except for the last row, which the reference sums from the top.
The port sums in the same order.

**Two departures.** RawTherapee's threads each take a band of rows, and
the rows at a band's edge take their neighbor across the edge
unfiltered. So its picture along those rows changes with the number of
threads. The port filters every row as one thread does. The result is
also clamped to `0..=max(1, largest value in)`, as the engine's
demosaics clamp, because smoothing a saturated color's chroma can push
a channel below zero. The clamp comes after the last step only, and
the steps in between take each other's values unclamped, as the
reference's steps do.

**Where it runs.** Between the demosaic and the profiled denoise, in
`demosaic_prepared` and in `develop::demosaic`, whose camera RGB a
linear DNG stores.
`Stage::Demosaic` carries the step count, so a changed count is a
different stage and a different picture kept, while the prepared
mosaic is kept (the prepare's key leaves the field out). On a device,
the demosaic's picture already comes back to the host, so the walk
runs the same CPU pass on it. The GPU and the CPU therefore give the
same picture without a shader of their own. The walk times the pass
apart from the GPU's demosaic, as "false color" in the develop's log
line, so the GPU's time stays the demosaic's alone.
Following RawTherapee, a bin does not run it: a reduced picture of a
frame not open (`Purpose::Reduced`) leaves it out where it is binned,
and runs it only for a raw small enough to be made at bin 1. The open
frame's view and an export both run it.
The plain half of a learned pair does too, on either side, and
`Stage::Learned` carries the count as `Stage::Demosaic` does. Without
it a changed count would resume the pair kept at the old one, and the
view would differ from an export.

**The edit.** `Edit::false_color`, 0 to `FALSE_COLOR_STEPS` (5, as
RawTherapee's slider goes), is in the Demosaic section: presets, sync,
paste, and the section's reset carry it with the method. A sync onto
a frame whose mosaic does not take the method used to drop the whole
section. Now it keeps that frame's own method and still lays the rest
of the section, the false color and the highlight fill, because both
work on either mosaic. At 0 it is
left out of the sidecar, so no edit or develop key written before it
moves. Set, it raises the file's write floor to level 22 and keys the
op's version (`key::FALSE_COLOR`). A larger count, from a hand-written
file, develops as 5 and is kept as written. The slider sits under the
method in DEMOSAIC, and `greycard develop` takes `--false-color N`.

**Not carried from a .pp3.** The importer treats a .pp3's raw sections,
the demosaic method among them, as the engine's choice and not an edit
to carry, and `CcSteps` belongs with those.

**Its speed.** A first cut took each window's median by a general
selection over its nine values: 0.48 s for one step on a 6000x4000
picture in a release build and 2.0 s for five, and in the editor's
debug build a five-step develop of an X-T5 frame spent 31 s in the
demosaic against 0.6 s without it. Now each column of three is sorted
once for the three windows that share it, and a window's median is the
median of three: the largest of its columns' least values, the median
of their middles, and the least of their largest. That is the same
element a full sort picks, ties included, which a test holds against
selection. Each pixel's Y comes from the pixel just before its row is
put back.

**Its memory.** Whole-frame planes for I, Q, and their medians cost
four floats a pixel: 384 MB on a 24 MP frame and 1.6 GB on a 100 MP
one, on top of the develop's own buffers. So a step works in bands of
64 rows, each holding its own rows' chroma and medians and two rows
around them. The rows a band reads from its neighbors, two at each
edge, have their chroma taken before any band writes, so each band
sees the step's input as one thread does. A thread keeps its band's
planes from one band to the next, so the extra memory is a few bands a
thread. It is still exact against the reference's loop.

On a Ryzen 5 5600X with little else running, a 6000x4000 picture takes
0.12 to 0.13 s for one step in release and 0.52 to 0.55 s for five,
about 0.1 s for each step after the first. In debug it takes 1.2 s
and 5.5 s. (`time_on_a_full_frame`, the best of five, over five runs
in release and three in debug.) The whole-frame planes were timed at
0.14 s and 0.41 s in release, so the bands are no slower at one step
and about 30% slower at five: the price of the memory.

**Not scored yet.** No reference image scores how much false color it
removes on X-Trans against the default of none, so it stays off by
default.
