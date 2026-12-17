# §929. Mosaic strips end on whole blocks

The GPU Markesteijn (§836) puts the mosaic into its texture a strip of
rows at a time, each strip just ahead of the tiles that read it, so the
device starts on the first tiles while later rows go up. On an Apple M5
Max, X-Trans exports came back with a few bright specks in random
places, different from run to run (#666).

The kernels were right. Reading the texture back after a strip went up
sometimes showed a block, 16x8 or 32x16 texels, of one repeated value
that was nowhere in the raw, just above where the strip ended. We think
it is how the device tiles or compresses a texture, but we cannot see
that from here. What decides it is the row the strip ends on. Runs that
differ, of 60 at 7728x5152, one pass for Markesteijn:

| Strips end on a multiple of | Markesteijn | AMaZE |
|---|---:|---:|
| 1 (as they fell) | 14 | not run |
| 8 | 8 | not run |
| 16 | 0 | 0 |
| 32 | 0 | not run |
| 16, and 3 rows more | not run | 15 |
| 16, and 6 rows more | not run | 23 |

Markesteijn's strips ended three rows past a tile, on any row. They now
end on a multiple of 16, or at the last row. At most 15 rows go up a
strip early, and the whole mosaic goes up as before.

AMaZE fills its texture the same way and is left as it is: its tiles
step by 128 with a margin of 16, so its strips already end on a multiple
of 16. A change to either number would have to keep that.

`a_cameras_frame_is_the_same_on_every_run` runs one large frame twenty
times. It runs on macOS only, since no other device has shown the fault
and twenty such frames are slow on a software GPU.
