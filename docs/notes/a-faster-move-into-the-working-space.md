# A faster move into the working space

The move into the working space (`develop::finish`) is now faster when
the picture is turned or a camera profile is used, and its output is the
same bit for bit. Every change is held to that standard: none trades
exactness for speed, so no reference test and no kept picture moves.

**Where the time went.** On a 40 MP frame (7728x5152, 12 threads), the
move with no profile and no turn is one pass of the matrix, about 30 ms.
That is close to the memory's bandwidth, so making the arithmetic
cheaper cannot help it, and it is left alone. A turn added a second full
pass, and a profile's map and look table were about 0.4 s and 0.5 s
each. That time is spent on computation, not memory, at about 60 and
75 ns a pixel on one core.

**The matrix goes in with the turn.** The matrix is the pixel's alone,
so when no stage between it and the turn reads the working space (no
map, no gain table, no look), the turn applies it as it copies:
`orient_matrixed`. With any of those stages, the matrix runs first as
before. `the_matrix_with_the_turn_is_the_matrix_then_the_turn` holds
the two orders to the same bits for all eight tags.

**The lookup reads each corner once.** `HueSatMap::lookup` recomputed a
corner's index and loaded it for each channel, 24 loads a pixel; it now
loads the 4 (or 8) corners once and does the same sums in the same
order. The modulo on the hue's index runs only where the scale rounds
a hue a hair under 360 up to the last node.

**No `fmodf` for a hue within a turn.** `rem_euclid` on an f32 calls the
C runtime's `fmodf`, and a pixel through a map made three of those calls.
`wrap_degrees` answers as `rem_euclid(360.0)` does, to the bit: within a
turn the remainder is the hue itself (`fmod` is exact), `x - 360` is
exact by Sterbenz's lemma, and `x + 360` is the very sum `rem_euclid`
makes. Values past those ranges, and the ends where a zero's sign is at
stake, still go to `rem_euclid`. `to_hsv`'s six sectors take the same
path. `the_quick_wrap_is_rem_euclid` checks the edges, both zeros, NaN,
the infinities and a sweep.

**A pair drops its mosaic.** The move of a model-and-plain pair cloned
the prepared frame for the plain picture, mosaic and all (22 ms at
40 MP), though nothing after the demosaic reads it. It is dropped first.

**What was tried and left out.** Handing `apply_matrix` row-sized jobs
in place of one pixel each changed nothing measurable; rayon already
split the work well. Building with SSE4.1 did not speed up the map,
so `floor` was not the cost.

**Measured.** On the 40 MP frame (medians, the base commit against this
change, alternating runs on an idle machine):

| | before | after |
|---|---|---|
| no profile, no turn | 30 ms | 30 ms |
| no profile, quarter turn | 98–119 ms | 91–96 ms |
| map and look | 0.91–0.94 s | 0.50–0.51 s |
| map and look, quarter turn | 1.00–1.02 s | 0.60–0.61 s |

The profile was a stand-in at an Adobe profile's sizes (a 90x30x1 map,
a 36x8x16 look) with a linear look. An sRGB-encoded look adds an encode
and a decode a pixel, which is not measured here. The timing harness
(`develop/timing.rs`) has the ops `finish`, `finish_turned`,
`finish_profiled`, `finish_profiled_turned`, `profile_map`,
`profile_look` and `prepared_clone` for measuring it again.

**What is left.** The turn's copy reads in column order for a quarter
turn, which caches poorly; copying in tiles is the next step there.
Merging the matrix, the map, the gain table and the look into one pass
would remove passes, but the map and look are bound by computation, so
it would gain little.
