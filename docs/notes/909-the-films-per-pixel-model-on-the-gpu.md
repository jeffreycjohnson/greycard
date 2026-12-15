# §909. The film's per-pixel model on the GPU

The film simulation's per-pixel model (§897, §905) ran on the
processor alone. Before it can sit in the develop it needs a GPU twin,
as every op has. This is the first step: the folded path of
`Model::render` as one compute pass, with nothing wired to it yet.

## The same tables

The folded path is tables: a chromaticity table read with sixteen
Mitchell taps, the enlarger and the scanner each folded into a cubic
table of values and slopes, and nine curves. The shader builds none of
its own. `Model::baked()` hands out the model's own parts, and the
upload writes them as they are: the chromaticity table as a 2D
rgba32f texture, each cubic table as two 3D textures (values with
three slopes, and each cell's bounds), the curves in one storage
buffer read by a fixed sixteen-step search, which FXC compiles. So the
GPU differs from the reference by f32 against f64 and nothing else,
and there is one source of truth for the tables.

Every texture is read with `textureLoad`, so no filterable float
format is asked of the card. At 33 points a side the two tables take
about 6.6 MB; at 65, about 52 MB.

`greycard-gpu` now depends on `greycard-film`, which depends on
nothing of ours outside its tests.

## How close

Against the folded reference the worst difference is 5e-7 on lavapipe,
9e-7 on an RTX 5070 Ti, and 1.2e-6 on an integrated Radeon, over a
grey ramp of seventeen stops, primaries and secondaries, near black,
values to 1e6, and negative channels. The test's bound is 2e-5. The
tables' own error against the exact sums is 9e-4 to 2.9e-3 on the real
data, a thousand times the GPU's.

The test that always runs uses a made pack whose chromaticity table
varies across both axes and which holds a slide as well as a negative:
with a constant table a swap of the lookup's two indices passed, and
with a negative alone the reversal branch never ran. A second test on
the real data pack is ignored and wants `GREYCARD_FILM_DATA`.

A model built without the fold is declined.

## What is left

The spatial passes (halation, the couplers' diffusion, grain, glare,
the unsharp mask) split the render at its stages and come next; an
encoded output with glare or the unsharp mask needs the unfolded path
on the GPU. The engine should hold the uploaded tables by the model's
parts, so an exposure change rewrites a uniform and no table.
