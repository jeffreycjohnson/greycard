# §931. A DNG's own brightness

Every raw opened at its body's baseline (§141, §342): 0.8 stops for
most, a measured number for a body whose JPEGs sit apart. A DNG carries
`BaselineExposure`, its maker's word on how bright the file should be
shown, and we read it and did nothing with it. A phone's DNG, a
Leica's, a Pentax's, or a converter's linear DNG then opened where a
Canon raw would, up to a stop or more off what its maker and Lightroom
show (#532).

A DNG with its maker's tag now opens at a neutral plus the tag. The
neutral is 0.44 stops: our 0.8 less the 0.36 that Lightroom's own
panorama DNGs of an R6 Mark II carry (§348), one of the two bodies the
0.8 was fitted on. It rests on that one figure. The R5 Mark II's tag is
not measured; if it differs, the neutral is 0.8 less the mean of the
two.

Where it lives. The render's body baseline stays as it was, and the
difference goes into the frame's start as a lift, as the Fujifilm DR
lift and a phone's own render do: a fact of the file, laid on
the edit a frame opens with. Choosing the baseline by process version
would not hold, because the process is stamped again at every step,
and an old edit would jump at its first slider move. A lift under 0.03
stops is none, and the lift is held to four stops either way.

What does not move:

- An edit already made. Its states hold no file lift, so it renders at
  its body's number to the bit. Reset, the Original, and a new version
  from the Original take the file's lift.
- Our own DNGs: merges, panoramas, focus stacks, and what `develop
  --dng` writes. Their tag holds our headroom, not a maker's word, and
  a merge opens with its reference edit's lift as before.
- A file under a profile tone curve or a phone's own render (§839):
  the lift cancels inside the match to the file's own picture.
- Presets, paste, and sync never carry the lift.

A lift under zero is edit level 27, so an older build opens such an
edit read-only instead of dropping the lift on a write. The library
re-reads each DNG row's lift once (schema 35), and an unedited DNG's
kept pictures are remade, since its start edit changed. The process
version stays: no existing edit renders differently.

The Lightroom import takes the file's lift out of its offset for a
measured body, so an Adobe DNG lands where that body's raw lands, and
counts from the lift the edit under it holds, so an import over an
older edit lands in the same place.

Left open: a linear DNG we write from a tagged DNG opens at its body's
number, away from its source, because the writer adds our headroom to
the source's tag and nothing in the file tells them apart; a merge or
stack loses its lift on Reset; and looks fitted on a DNG-shooting body
were fitted at the old brightness.
