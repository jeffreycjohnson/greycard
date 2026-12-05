# §810. The Settings sheet tidied (2026-12-04)

**Goal.** The sheet had grown a row at a time since §401 and read
unevenly: some groups headed and some not, a page's first heading
repeating the page's name, hints far from the control they explain,
fields and segmented rows of different heights, labels and inputs at
ragged places, and a few rows whose words needed the guide. The pass
makes every page the same shape and renames or moves what was unclear.
No setting changes what it does, with one exception (the rescan,
below).

## One shape for every page

- A page is headed groups and nothing else. `Heading` is the group's
  name in capitals; its rows stand in `indent` (16 px) under it, and
  the sheet is 16 px wider (pane 456 px) to pay for that. `Rule` draws
  a line before every heading but a page's first.
- No heading repeats its page: INTERFACE, LIBRARY, MODELS and KEYS are
  gone, and the rows they held have a heading that says what they are.
- Keys uses the same `Heading` and `Rule` as the other pages; its own
  heading style is gone. AI models does too.
- A hint is laid out with its control, 4 px under it, so it reads as
  that row's and not the next one's.
- The widths and heights are the sheet's properties, not literals in
  the rows: `label-w` (68 px) for a row's label, `field-w` (96 px) for
  a number field, `control-h` (30 px) for fields and boxes,
  `segmented-h` (32 px) for segmented rows, `row-gap` and
  `section-gap` for the room between rows and around headings. A
  segmented row is 2 px taller than a field on purpose: at the same
  height it looked the smaller of the two.
- Rows that must line up share a label width measured from their
  words: the grid's three rows (`Toggle` gains `label-preferred` and
  uses §809's `column`), and the cache's two limits.

## What moved and what was renamed

| Page | Groups |
|---|---|
| Interface | APPEARANCE, LANGUAGE, EDITING, COLOR MANAGEMENT |
| Library | STARTUP, GRID, SIDECARS, RAW+JPEG, CACHE, NETWORK FOLDERS |
| Editing | NEW EDITS, PRESETS |
| Export | DEFAULTS, EDIT IN, METADATA |
| AI models | DOWNLOADS, MASKS, REMOVE, DENOISE |
| Keys | the key table's groups |
| About | UPDATES, FOLDERS |

- The canvas, actual pixels, the monitor profile and the soft proof
  went from Editing to Interface: they say how the picture is shown,
  not how it is edited. The panel's section rows (one open at a time,
  reset the order) join the canvas under EDITING, both being about
  the editing view.
- Export is a page of its own (§401's five categories, six with
  Models, are seven): the export sheet's defaults, Edit in, and the
  author and copyright, which were the tail of Editing.
- NEW EDITS gathers what a frame starts with: the lens switch, the
  crop's aspect ("Crop", was "Aspect" under CROP) and the fill
  ("Retouch", was "Fill" under RETOUCH).
- Models is "AI models" on the sheet, its lines under MASKS, REMOVE
  and DENOISE. The category's kept name is still `Models`, so a
  settings file from before opens where it did.
- The version is the first row of UPDATES, "Current version".
- Renamed: "Edits go" to "Save edits", "Keep up to" to "Thumbnails up
  to", THUMBNAILS to CACHE, the second STARTUP row gets its label
  "Open in", and the wheel switch names the key it means (⌘ on a Mac,
  Ctrl elsewhere).
- RAW+JPEG is a choice of two, "One frame" or "Separate frames",
  where it was a switch whose label was a sentence. The setting is
  the same boolean.

## The cache as lines and bars

The cache said everything in one sentence. It is now a `CacheLine` a
kind (thumbnails, local previews): count, size, limit and percent,
with a `Meter` (new in `controls.slint`) filled to match.
`thumb_cache_lines` builds them; `thumb_cache_words` is left for the
states with nothing to measure: off, still counted, no cache folder.
A limit of 0 MB stays the way to turn a cache off: 0 MB is a size.

## The rescan is a switch

"Rescan every N minutes, 0 for never" used a number to mean off, and
0 minutes is not an interval. The sheet has a "Rescan network
folders" switch, and the minutes row only while it is on. On disk
`network_poll_minutes` stays the number it was, 0 for off, so a
settings file reads the same in an older build; in the field, 0 or
anything that is no whole number puts the last value back.

## Limits

- The pages still repeat their own layout, and a category's name is
  listed in several places in the sheet. A page, a section and a
  labelled-row component would take most of it; not done here, to
  keep this a change of looks and words.

## At landing

PR 366, by @TobiasGrothmann. At landing the rescan's setting kept its
number on disk, the labels the pass had dropped came back, a long
switch label wraps in its column (§809), and the models are grouped
by a kind on the registry's `Model`, not by their words.
