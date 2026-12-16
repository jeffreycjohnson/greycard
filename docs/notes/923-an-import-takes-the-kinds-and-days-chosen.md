# §923. An import takes the kinds and days chosen

An import from a card took every frame on it. Two asks: leave the
camera's JPEGs behind, and take one day's shoot, not the whole card
(issue 645, discussion 59).

**One narrowed scan.** The sheet's choices make a `Choice`, and
`Scan::chosen` returns the scan narrowed by it. The button's count,
the figures, `{seq}` and `{total}`, the check for frames already
there, and the copy all read that one list, so none can disagree
with another. What is left out is counted under "Left on the card".

**Kinds.** All files, or Raws only. With Raws only a raw's JPEG and
that JPEG's XMP stay on the card, the raw's own XMP goes with it, and
a JPEG with no raw is left. The choice is kept in the settings as the
sheet's others are.

**Days.** A box for each capture day, shown when the card holds two
or more. A raw and its JPEG are one frame on the raw's day. The day
is the day the frame's `{date}` folder gets, never the file's time: a
card's file times shift with daylight saving and with the time zone
of the computer that reads it. The list shows at once from file
times, and a thread then reads each frame's capture date and moves it
where it belongs; a tick belongs to a date, so a frame that moves
follows its new day's tick. At Import the days not yet read are read
first, and the report says how many frames their days left out.

**The read.** The capture date comes from a read of the file's head
that describes no image (`decode::probe_pieces_counted`): 66 to 264
KB for most raws and about 1.2 MB for an ORF, where the whole-file
probe read 17 to 107 MB, with the same answers on our samples. It
falls back to the file's ends and then the whole file. Each frame is
read once: the import names the frame from the read the day list
made.

A choice of single frames by hand is not built; it would be a third
field on `Choice` and a grid of thumbnails on the sheet.
