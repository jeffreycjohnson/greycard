# The denoise cache's read in one pass

A develop whose learned denoiser's answer is on disk (§37) logged
"denoiser cached 0.35 s" on a 40 MP X-T50 frame: the network did not
run, yet the line was as long as a whole prepare. Timed part by part
on the cached answer itself, a 105 MB linear DNG of 7728×5152, on a
Ryzen 5 5600X:

| part | ms |
|---|---|
| the key, a hash of 40 M prepared samples | 22 |
| reading the file | 25 |
| rawler's decode of it, lossless JPEG | 150–160 |
| `to_f32`, a new 480 MB buffer | ~70 |
| less the black, times the scale | ~80 |
| the touch that keeps it in the budget | 0.4 |

The hash, which the cache's header called the cost to watch, is a
sixteenth of it. Half is the decode, and almost all the rest the two
serial passes over the answer's 120 M samples that turned it back into
the prepared units.

**One pass.** `native_to_prepared` converts and scales together, a
chunk of 16 K pixels a rayon task, writing in place when the file gave
floats. The arithmetic is the same, in the same order, so the answer is
the same to the bit; `the_parallel_pass_is_the_serial_one` holds it to
the serial formula from integers and floats over a length whose last
chunk is short.

Timed against the code before it, the two builds taking turns on the
same answer, eight reads a run: the read went from a median of 350–374
ms to 225–245 ms. The develop's line should read about 0.25 s.

**What is left.** The decode, about 150 ms, is most of the rest. Two
ways past it, neither taken here: keep the last answer in memory by its
key, so developing the open file again reads nothing; or keep answers
uncompressed, about twice the disk for each, trading the budget's room
for the decode.
