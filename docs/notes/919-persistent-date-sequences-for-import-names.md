# §919. Persistent per-date sequences for import names

`{date-seq}` is an import-only naming token. Its primary purpose is
to create unique filenames across a photo portfolio when combined
with any format that includes YYYY, MM and DD in the filename.

It counts new frames starting at 0001 for each capture date and continues
across import jobs and destinations on the same computer. In other words
if images are imported from e.g. three different cameras for the same date,
the date-seq will count them sequentially. `{seq}` remains the frame's
position in the current import, and export naming is unchanged.

The counters are persisted between sessions in greycard's application data,
under `import-sequences/counters.json`, rather than in a destination.
A destination-scoped counter would restart when the user chose another
folder, contrary to the requested global sequence. The small JSON file
is protected by an OS file lock and replaced atomically, so concurrent
jobs do not allocate the same number and an interrupted write leaves
the previous state intact.

A number is reserved only after duplicate detection, but before a new
frame is copied. A frame recognized as already imported therefore uses
no number, and a failed copy can leave a gap; reserving first prevents a
later frame from reusing a number after a crash. The preview reads the
next number without reserving it, so another import may change it.
