# A photosite with no reading

§759 left one door open: a float raw's NaN photosite developed as a
bright blotch of some twenty pixels. The normalize clamped each
sample to its range, and a clamp passes a NaN. The hot pixel repair
compares a site with its neighbors, and every comparison with a NaN
is false, so it never flagged one. The demosaic then spread it. An
infinite photosite came out of the clamp at white, a highlight the
repair might keep: its others test spares a bright site whose
neighbors of other colors are lit.

**No reading, not light.** A NaN or infinite stored sample is a
photosite that read nothing. It is not a level, so it is neither held
at white nor at the picture's limit as `admit` holds a picture's
sample (§759). The normalize puts it at zero, so nothing that reads
the normalized mosaic (the bench, the learned denoise's data, the
decoder's checks) sees a NaN.

**Made again, not left to the hot pixel repair.** At zero the site is
a dead one, but the repair takes a dead site only when it is on and
the neighbors are bright enough to tell it from noise, and it reads
it against a noise estimate the site was part of. So the develop
marks each such site from the stored samples, right after the crop
and before the DNG's opcode lists. Then it makes the site again as a
DNG's listed bad pixel is made: the median of the good sites of its
color within two photosites, four when none is that near (§513,
§744). It runs whatever the hot pixel setting, on a Bayer, X-Trans,
or monochrome mosaic.

A linear float raw, already demosaiced, has no mosaic to read one
color's neighbors from and keeps the zero: one dark pixel, as `admit`
makes of a NaN.

Every finite sample normalizes as before, to the bit, and a frame of
integer samples skips the marking.

**Cost.** On a 24-megapixel frame the normalize's test is lost in its
noise (33 ms on integer samples, 46 ms on float, either way). A float
frame is scanned once for a sample that is not finite, 2 ms, and the
marks, 10 ms more, are made only when the scan finds one.
