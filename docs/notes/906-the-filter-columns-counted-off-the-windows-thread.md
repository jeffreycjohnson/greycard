# §906. The filter's columns counted off the window's thread

A change of the Library filter with the Metadata section open (§893)
held the window for 300 to 460 ms over a folder of 100,000 frames, in
a release build. Two thirds of it was `facet_rows` counting the
Camera, Lens, and Style columns (and Date a second time, unused) with
a `GROUP BY` each on the index, on the window's thread, at every chip
pressed and every key typed. The Date, ISO, and Focal length columns
were already read off it (`want_narrowed`), with the very same rows
(`within`) and the very same filter a facet (`index_filter` less the
facet's own).

## One read for every facet the index counts

`library::NARROWED` now holds every facet the index answers: Date,
ISO, Focal length, Camera, Lens, and Style. The one read off the
window's thread counts them all, and `facet_counts` makes the camera's,
the lens's, and the style's chips from the counts held, as the Date
and ranged columns already did. The keyword and the kind stay counted
in hand (`filter::in_hand`): theirs come from the sidecars and the
paths, fresher than a row and there before the index has the folder.

What this keeps from the narrowed read, unchanged: one read out at a
time, asked again on its landing when the filter moved meanwhile; a
second's pause after a landing when only the index moved; a failed
read keeps the counts held and is tried once more; counts or a read of
another folder or view are never shown. The `facets_last` copy kept
for a failed query goes with the query.

What it changes on screen: a Camera, Lens, or Style column shows the
last filter's counts for the time the read takes, as Date, ISO, and
Focal length did, and a folder's columns are blank until its first
read lands. A landing shows every column the index counts again
(`filter_columns::show_narrowed`, from `library::narrowed_rows`),
leaving the keyword's and the kind's as they are. While the folder's
first read is out, the note under the tabs does not say the files have
no camera, lens, or date (`library::narrowed_waiting`); it says so on
the landing if the read finds none and neither the keyword nor the
kind has a row.

## Measured

One change of four kinds over 100,000 indexed frames, a culled
shoot's stars, flags, labels, and keywords on them, timed a part of
the refresh at a time with a timer kept out of this change. On the
window's thread, a release build, the best of three (2026-12-13):

| Change | Metadata closed | Open, before | Open, now |
|---|---|---|---|
| A star chip (50,000 shown) | 134 ms | 402 ms | 160 ms |
| A camera chip (25,000 shown) | 145 ms | 458 ms | 161 ms |
| A keyword chip (18,000 shown) | 91 ms | 318 ms | 142 ms |
| A key typed (100 shown) | 50 ms | 138 ms | 114 ms |

The read off the thread takes about 540 ms for the six facets, where
the three took about 320 ms on the same machine, so the columns land
about half a second after the grid at that size.

## What is left on the window's thread

With the section open or not, what the numbers above still hold:

- **The grid's rows**: a `Thumb` made for every frame shown, about
  2.2 µs each, 110 ms at 50,000, where the views draw a screenful.
- **The index's pass**: `ids_passing` over every id of the folder, 67
  ms for a camera chip.
- **The text's passes**: each pass over the frames with a word typed
  lowercases every file name and keyword again, about 22 ms a pass,
  and a key makes three or more (the filter, the chips' counts, the
  keyword's and the kind's columns, the narrowed read's rows).
- **The keyword's and the kind's counts**, 13 to 43 ms with the section
  open.

Each is a change of its own, left for one.
