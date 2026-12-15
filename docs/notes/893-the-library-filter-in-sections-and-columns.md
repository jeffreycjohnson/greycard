# §893. The Library filter in sections and columns

A filter that lays out every choice at once (every star, flag, and
label, and a chip for each camera, lens, and day in the folder) fills
the grid's header and still hides most counts off its end. Lightroom
Classic's Library Filter answers that with sections that open on demand
and columns that stay open with their counts, and people who come from
it look for both. The Library filter takes that shape over the single
`filter::Filter` and its text (§160's terms); nothing here keeps a
separate filter.

## The bar

The bar's top row is **Filters**, then **Text**, **Attribute**, and
**Metadata**, then the count, saved filters, **Clear**, and **Sort**. Each
of the three is a toggle of its own: a click turns its section on or
off, and on together they stack top to bottom in that order. A section
turned off keeps its criteria active, and its toggle shows a dot while
it does (`FilterState.text-in-force` and the other two), so a filter
never hides behind a collapsed section; **Clear** clears the filter.
The open sections are persisted in settings (`filter_tabs`).

- **Text**: the search field, with §160's terms.
- **Attribute**: one row with the flags (Pick, Unflagged, Reject), the
  rating (a star chip a level, with "or more" or "exactly"), the color
  labels, and a **Type** menu. Each chip has its count; Ctrl+click (Cmd
  on a Mac) holds a chip out, drawn red.
- **Metadata**: columns, four at first: Date, Camera, Lens, Keyword. A
  column's header is a menu of every facet (Camera, Lens, File type,
  Style, ISO, Focal length, Date, Keyword) plus Remove column; a **+**
  after the last adds one, up to six. The columns are kept in the
  settings by facet field (`filter_columns`), so a facet added in a
  later build never shifts a saved choice, and a field a build does not
  know is passed over.

**The counts are the chips' counts.** Each column counts the folder as
the rest of the filter leaves it, its own facet aside: `facet_rows`. Lightroom's columns narrow left to right, each by the
ones before it; these narrow by all the others, so a column's counts do
not depend on where it sits. They are counted only while a Metadata
section is on, the grid's or the CULLING section's
(`filter_columns::shown`).

## Picking in a column

A click on a row picks it alone, and a click on the only row picked
goes back to **All**. Ctrl+click (Cmd on a Mac) adds a row or takes it
off; Shift+click picks the run from the rows already picked to it,
among the rows at its level. **All** clears the column's facet
(`filter::clear_part`). Rows in one column add up; columns narrow each
other.

**Date is a tree.** It lists years, newest first, each opening to its
months and a month to its days (`FacetChip.depth`, `expandable`,
`expanded`; the rows open are `date_open`). A year or month picked is
kept as its prefix, `2026` or `2026-09`, and the library matches it
with `LIKE 'prefix%'` against the capture day, so a picked year holds
every day under it without listing them.

**ISO and Focal length pick a range.** A click writes the value as both
ends; Shift+click stretches the range from the picked run's far end;
the terms go into the text (`filter::with_span`: `iso>=400 iso<=1600`),
and terms typed there read back as the rows picked. Ctrl+click picks
values that are not side by side: a range on show is first turned into
the discrete picks it covers, then the value is toggled. Discrete ISO
and focal picks are kept with the filter, so a saved filter or the
filter restored at start opens as the same picks.

## The Type menu

The Attribute row ends in **Type** and a button naming what it shows:
All, Raw, Not raw, or one format. Its menu lists those three, a line,
and each format this build reads but a raw. A menu is the narrowest of
the choices drawn, says its choice in words, and offers a single format
without a second control.

The menu keeps nothing of its own. Raw is the File type column's Raw
row on; Not raw is that row held out; a format is its row on; All is
every row off (`filter::choose_kind`). It reads its choice back from
the rows (`filter::kind_choice`), so a row picked in the column is the
menu's choice, and a set the menu has no name for reads Mixed. A raw
with the camera's JPEG beside it is a raw. The Attribute toggle's dot lights for a Type choice, and the
Metadata toggle's with it, since the rows are that section's too.

## Saved filters

Saved filters are a list of their own, `filter-presets.json` beside the
settings, apart from the smart collections: a smart collection is a
place as well as a filter, and a filter kept to put back on anywhere
has no place. The bookmark saves the filter on show under a name asked
on the collections' sheet, which refuses a name another saved filter
has. The dropdown beside it (`FilterPresetState`) names the filter on
show: **No filter** with none set, a saved filter's name when the
filter is exactly it, **Custom filter** otherwise. Its menu puts a saved
filter back on, deletes the one on show, and offers Save as smart
collection.

## The CULLING section

The CULLING section's **Show** is the same bar, stacked to the panel's
width: the toggles on a row, the count and buttons on one of their
own, the Attribute groups a line each, the Metadata columns one under
another. Its sections turn on and off apart from the grid's, are not
kept, and start off: on, they made the panel tall enough to push the
sections below out of view, and a dot already says what is in force.

## The header's height

The grid sizes its header before the bar is laid out, so the sheet
under it flows once. `FilterRoom.sections` adds each section's fixed
height to the two rows: the field's, the Attribute row's, and a
column's at six rows. The top row is the toggles and the buttons alone,
and does not wrap.
