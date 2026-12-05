# §817. Overwrite if changed (2026-12-05)

An export's **If it exists** gains **Overwrite if changed** (issue
293, PR 338 by @Binogulus, finished with us): a frame whose file is
already what this export would write is passed over, and a file we
wrote that is now out of date is written over without a question.

**What says "the same".** Each export record keeps a fingerprint of
everything that decides the bytes: the edit, the metadata as it is
written (label and stars included), the settings field by field, the
source, the contents of files the edit names, the lens database, the
ICC profile, a mark's picture and faces, and the build's commit. A
frame written without something its edit names, or with a removal
stepped down to 512 for the card's memory, is recorded with no
fingerprint and is never passed over.

**What says "ours".** The record also keeps the BLAKE3 of the bytes
written, hashed as they go to the disk. A file is ours when any
record of the frame has its size and hash, not the newest by time,
since clocks disagree across machines. Ours and current: passed over.
Ours and stale: written over. Anything else is not proved ours: the
sheet asks about it, and it is written beside, never over.

**Limits.** Develop, stack, and merge on the command line refuse the
policy; `export` takes `overwrite-if-changed`. The grid's Exported
mark does not yet tell a stale export from a current one.
