# A Fujifilm raw's own lens correction

*2026-12-28*

A RAF carries the correction its camera renders the JPEG with: the
distortion, the lateral aberration, and the vignetting of the lens at
the frame's focal length and aperture, each a short table.
The roadmap had the makers' embedded corrections waiting on rawler. For
Fujifilm there was nothing to wait for: rawler's `ifd` for the raw image
is the directory the tables are in (0xF00B, 0xF00F, 0xF010).

**What is in them.** Each tag is a scale, the radii, then a value a
radius, the aberration's red and then its blue. The radii are fractions
of the half diagonal. An X-T20 and an X-T100 write eleven (ten for the
aberration), a tenth apart. An X-T50 and a GFX 100S II write nine,
evenly spaced in the radius squared, the last past the corner, and end
the aberration with the scale again. Both layouts are read by their
counts, and any other count that divides is too. The distortion and
the vignetting are percents, the aberration a fraction.

**Checked against the camera.** The green photosites, warped as the
engine warps them, were matched against the embedded JPEG in five rings
from the center: 6 frames of an X-T20 (one zoom, 18 to 55 mm), 22 of an
X-T50 (seven lenses, the same zoom among them, 10 to 300 mm), 18 of
an X-T100 (the zoom again), and one of a GFX 100S II (a 55 mm at f/1.7).
Five of the X-T50's seven lenses have a distortion to check. The bodies
do not apply the same table the same way.

- On the X-T20 and the X-T50 the distortion's radius is the output
  picture's, framed as the camera frames it, not the corrected
  picture's before the framing. Read the second way, the radius that
  fits best moves with the focal length, 0.97 to 1.05; read the first
  way it stays within 1.00 to 1.04.
- On the X-T100 it is the raw's, where the light landed. Read so, a
  radius of one is the corner at every focal length with nothing to
  fit, and every ring matches at 0.85 to 0.95. Read the other bodies'
  way it wants 1.06 at 18 mm and 1.00 at 55 mm. The other bodies want
  0.98 at the wide end and 1.02 at the long end read the X-T100's way,
  so neither reading serves all three. darktable and RawTherapee (whose
  code is darktable's) read every body the X-T100's way.
- The X-T100 also never frames below 1: at the wide end its JPEG leaves
  out what straightening the barrel frees at the edges. We show it, as
  the other bodies do, so our picture there is 2.5% wider at 18 mm.
- The GFX 100S II, the other Bayer body, fits the raw's radius at 1.00
  too, 0.93 to 0.97 in every ring. The framed picture's fits nearly as
  well at 1.02, so one frame of one lens agrees with the X-T100 without
  proving it. It does frame below 1, at 0.990, as we do. Its light is
  within 0.05 stops of the table's out to the corner.
- On the X-Trans bodies it stays at about 1.02, not 1, and not the
  sensor's border: the whole raw's half diagonal is 1.009 and 1.016
  times the picture's on the two. Nothing in the file says why, so it is
  a constant with that said beside it. The camera's
  framing agrees: 0.9752 measured at 18 mm on the X-T20, 0.9755 from
  the tables with it and 0.9745 without.
- Apart from that the camera frames by the least magnification with no
  edge empty, which is our automatic scale.
- With the tables a frame matches out to the corner, least where the
  frame itself is soft (0.17 in the last ring of a 15 mm at f/1.4, 0.71
  at f/16); without the distortion the match is nothing past the middle.
- The light, against a tone curve fit in the middle of the frame, goes
  from -0.98 stops at the corner to +0.05 (a 15 mm at f/1.4), and stays
  within 0.05 on most frames. Two frames of a 35 mm and one of a 90 mm
  are 0.10 to 0.15 off, not explained: the scene's color and the camera's
  local tone are in the measurement too.
- Red and blue move the way the tables say, measured on the raw alone on
  the X-T20, to about half a pixel (blue on the XF18-55mm to about one, below).

**Where it goes.** The tables ride on the frame's `Shot` and stand in
for the profile of the file's own lens, so the Lens section's switches,
the export, the panorama, and the measured aberration treat them as they
treat a profile. They want no lens database. A lens picked by hand is
that lens's profile alone, which is how to go back to lensfun's. The
panel names the lens the file names, and "camera" where it says
"lensfun".

The distortion and the vignetting are new models in core, a table of
eleven points read by Catmull-Rom, on the CPU and the GPU: a polynomial
missed the vignetting's fall near the center. The aberration is fit to
the model we had, within 0.15 pixel at 24 MP.

**The measured aberration stays.** Where the develop measures the
aberration on the mosaic, the tables' stands down to it, as a profile's
does. Both were put through the same resample on 107 raws (X-T20, X-T50,
X-T100, one GFX 100S II, to ISO 3200), and what was left was read by a
registration of the color planes apart from the fit's own. The median
left, in raw pixels:

| | none | measured | tables |
|---|---|---|---|
| red | 0.45 | 0.13 | 0.33 |
| blue | 0.49 | 0.23 | 0.33 |

The measured one was better by over 0.03 in 151 of 197 comparisons, the
tables in 21, mostly blue at the long end (the XF70-300mm at 300 mm).
The tables' blue is off on the XF18-55mm, by about 0.9 pixel near the
corner at 18 mm and 0.7 the other way at 55 mm. The camera's JPEGs tend
to keep the same miss, clearest on the X-T100, so it is likely the
tables' and not our reading of them. The tables' aberration is still
used where nothing is measured.

**A table that does nothing.** Two third-party lenses (a 56 mm and a
90 mm) write zeros for the distortion, and the camera's JPEG is left
uncorrected. There the lensfun profile keeps its part, as before. A
manual lens's three tables all do nothing, and count as none.

**Merges.** A bracket's or a focus stack's DNG is in its reference's
geometry, so its tag carries the reference's tables and it is corrected
as the frame is. The tag's tables are held to the ranges a RAF's are, and
ones outside them are left for the lensfun profile. One merged before
this has none, and keeps the lensfun profile. A panorama's lens is
corrected in the merge.

**The digital teleconverter.** An X-T50's at 1.4x (CropMode 8) writes
the full frame, with the crop noted beside it, and the tables of the
same lens's uncropped frame, value for value. Over the whole frame they
match the camera's JPEG within a pixel, so they are used. (The embedded
JPEG is the full frame too.) With lensfun's profile that frame, an
XC35mmF2 at f/2, was up to 8 pixels off and 0.64 stops too light in the
corner, against 0.12 with the tables.

**Left out.** A frame cropped any other way (the 1.25x modes, a full
frame lens on a GFX) keeps the lensfun profile: none was at hand to say
what its radii are fractions of. darktable reads modes 2 and 4 with the
radii times 1.25, and the rest as uncropped.

The sensor decides which reading a body gets, X-Trans or not, and two
Bayer bodies stand for all of them: the X-T100's relatives (X-A5, X-A7,
X-T200, XF10) were not tried. The pattern itself has no reason to
matter, so it is a marker for the bodies' processing at best.

A tag that does not read as above gives the lensfun profile, with a line
in the log.

**Older edits.** An edit made before this keeps the lensfun correction
it was made on, so no crop or mask moves under it. The Lens section
holds the choice, `camera_tables`: a new edit of a `.RAF` starts with it
on, and an edit that does not say has it off, through every later step.
Resetting the Lens section, or the whole edit, turns it on for a RAF;
picking **From the file** after another lens does for any file with the
tables. It belongs
to the frame, as a DNG's lift does: a preset, a paste, or a sync leaves
each frame's own, and it does not make a frame edited. A frame nobody
developed takes the tables.

**Cost.** The choice is write level 50. An older build opens a Fujifilm
frame edited here read-only; every other file is as it was. An edit
made before it keeps its id and its kept pictures. A merge made in the
editor takes the reference's edit, the choice with it. Nothing in a
DNG's name says it has tables, so the command line writes an edit with
the choice on beside a merge that does, unless one is there.

**Camera Match.** The fit develops a frame with its tables, as the JPEG
it is compared with was. `FIT_VERSION` stays 5, which no release has
had yet.
