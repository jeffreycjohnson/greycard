# §1133. Every bracket merged in one step (2026-12-29)

Stack brackets (§1124) finds a card's brackets, and each was still
opened, selected, and merged by hand (§523). **Merge to HDR** now takes
them all: over a selection of several brackets it runs once for each.
The merge itself is untouched. This is who gets one, and the queue.

**What is merged.** Decided from the selection, as stacks work today,
where a closed stack is one frame selected:

- **A closed stack** stands for all its frames, those a search leaves out
  of the list too. Before, its top alone
  was taken, so three stacks selected made one merge of three middle
  exposures, which nobody wants.
- **Open stacks**, when more than one is touched or a closed one is
  selected too: the frames selected of each.
- **Other frames** are looked at together, a folder at a time, and the
  brackets among them merged.
- **With no bracket's stack selected, and fewer than two brackets among
  the other frames**, the selection is one merge of the frames it shows,
  as before. A bracket the finder does not know must stay mergeable, and
  selecting its frames is how; so must one whose frames are each on top of
  a stack of their own. Where stacks are selected this holds up to nine
  frames, a bracket's most: a card's bursts all selected are not one
  merge. Under four frames of no stack nothing is looked for.

`greycard_library::brackets::brackets_of` says what is a bracket, by
§1124's rule, over one group of frames at a time, so no bracket takes a
frame of two stacks. A stack is merged only when each frame of it is of a
bracket; a raw's own JPEG is no frame. A stack of two brackets is two
merges. Where one frame is of none we skip the stack rather than guess
which were meant.

**One bracket in pieces.** An uneven bracket, dialed by hand, may be
found as two: two pairs, or an even part and a pair. Split so
it would be two poor merges where there was one good one. So two found one
right after the other are one when either has no exposure within the
other's range. Two brackets shot back to back overlap, whatever the light
did between them.

**Skipped.** What is of no bracket is counted as the selection counts it,
a closed stack as one, and said once as the run starts. A bracket merged
already is skipped too, as is one a run still has to make. A run stopped,
or failed in part, is then asked again with the same selection and does
what is left, where it would have made second copies of the rest. That a
bracket is merged is read from the merge's own tag, which names its frames
and their hashes, in its stack or beside the frames. A
name says nothing: another program writes `-HDR.dng` too. To merge such a
bracket again, open its stack and select its frames, or delete the merge.

**Settings.** The HDR merge has no menu of its own, so there was none to
extend: it runs on the engine's defaults, alignment and deghosting judged
from the frames, and each merge judges its own. A choice added later
would hold for the whole run.

**One at a time.** The merges go into the queue single merges wait in,
which runs one. Each asks for its own memory as it starts, as a merge
alone does (§1129), with a hold of its own on what the editor keeps, let
go with it. It has let its frames go before the next asks, so a run
of any length needs the memory of its largest merge: `hdr_memory.rs`
counts five in a row within what one is asked for. Between two merges the
editor may hold frames again, and the next asks for them again. A bracket
refused its memory is a failure like any other: it is kept with the
reason, writes nothing, and the rest are asked in their turn.

**One row.** A run is one row on the jobs list, as an export's batch is,
and not forty of the same name. Its bar counts brackets. A merge that
fails is kept by its first frame's name with the reason, listed under the
row when the run ends (§1118), and the rest go on.

**Stop.** A single merge has none and runs to its end. A run's takes out
what has not begun and lets the merge in hand finish, be written, and be
stacked. A merge asked after the run still runs.

**Names and stacks.** As a single merge's: `<first>-HDR.dng` after the
first frame the list shows, which for a stack is its top, numbered when
the name is taken. The name is settled as each merge starts, after the
last is written, so two brackets that would share one do not. The result
goes on top of its bracket's stack, which keeps its other members.

**Where it runs.** The finding reads the index and some tens of kilobytes
of each frame that might be of a bracket, on a thread of its own. The
edits are taken as the window holds them when the merge is asked.

**Left.** One closed stack selected alone is still one frame, and is
refused as before. A selection from a collection is merged the same way,
and its results are not stacked, as a single merge's are not. A bracketed
panorama has its first half here: each view merged, in order, ready to
stitch.
