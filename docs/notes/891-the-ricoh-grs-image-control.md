# §891. The Ricoh GR's Image Control

The camera match now reads a Ricoh GR's Image Control (issue 377),
so a GR III, IIIx, III HDF, or IV groups by its style as the other
makers do. Worked out and checked on a tester's set of 64 DNGs from
a GR III HDF, shot one setting at a time.

**Where it is.** The GR writes a DNG and keeps its maker note in
`DNGPrivateData`, behind `RICOH\0` and a byte order, as a Pentax
note. rawler reads neither that header nor that place, so the note
is read by a small bounded IFD reader of our own: capped at 1 MiB,
1024 entries, and 64 KiB a value, every offset checked, and reached
by a fuzz target. A converter's DNG, or a file without `DNGVersion`,
gets the maker and no style.

**What is read.**

- `0x004F`, the Image Control, a 16-bit code. Standard (256),
  Positive Film (262), and Negative Film (267) were seen in files
  first; the other names follow the menu's order, and a second set
  showed all twelve (below).
- `0x0247`, the control's parameters: 22 signed 16-bit words.
  Words 0 to 6 are Saturation, Hue, High/Low Key, Contrast,
  Contrast (Highlight), Contrast (Shadow), and Sharpness; words 9
  and 10 are Shading and Clarity; each is 0 at its default and runs
  to ±4. Words 7 and 8 read 0x8000 on a color style, taken as "does
  not apply". The rest never moved in the set.
- `0x0069`, Highlight Correction: one byte for the setting and one
  for whether the camera applied it. Auto that was not applied
  reads as off, as Fujifilm's DR Auto at 100% does (§832).
- `0x0079`, Shadow Correction: Off, Low, Medium, High, or Auto.
- `0x0222`, the white balance shift, and `0x007D`, the peripheral
  correction, which does not affect the group.

**What is fixed.** A frame is fixed when its style is one of the
five color ones whose settings we read (Standard, Vivid, Positive
Film, Retro, and Negative Film), every parameter is at its default,
there is no white balance shift, and both corrections are off. A
moved parameter, a shift, or a correction keeps the frame in its
group, not fixed. The other styles (Bleach Bypass, Cross
Processing, and the monotones) keep their names and are never
fixed: their settings sit in a layout we do not read, and a wrong
"fixed" would spoil a fitted look. HDR Tone is never fixed, as it
maps each scene. Anything we cannot name reads as no style.

**A second set.** A GR IIIx HDF's frames, one for each Image
Control in the menu's order, twice, read as the twelve styles in
that order, so every code is checked on files. Vivid and Retro
keep their settings in the layout we read, and joined the fixed
styles on that. No frame of that set was at a style's defaults, so
that each setting reads 0 at Vivid's and Retro's defaults is taken
from the three styles where we saw it. Retro fills the eighth
word, which the other color styles leave unset; we do not know
what it sets, print it as "Image Control word 8", and call a frame
fixed only where it reads 0.

**Custom slots.** A custom slot or a user mode writes exactly what
its base style with the same settings writes, so it groups under
the base style.

**The library.** Schema 31 marks Ricoh DNG rows without a maker
unread, so a library indexed before this reads them once more.

**`greycard info`** prints the style it read, for every maker, on
one line; `GREYCARD_STYLE_DEBUG=1` adds the note's raw tags, which
is how this layout was settled from one run over the set.

**Not known yet:** the layout of the styles we do not read, the
monotone styles' Toning, Filter Effect, and Grain, and which way the white balance
shift's two bytes run (taken from ExifTool's Pentax table).
