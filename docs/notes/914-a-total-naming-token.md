# §914. A total naming token

The request in [discussion 59](https://github.com/jessolmstead/greycard/discussions/59#discussioncomment-19805575)
is for names like `20261123 Show (3 of 40)`. `{total}` is available
in import Name and Folders, and export Name. It is an unpadded count;
existing patterns and `{seq}` keep their meanings.

On import the count is the new frames planned for this attempt. A raw
and its camera JPEG are one frame, and frames recognized in the
destination or library, or as earlier frames on the same card, do not
count again. A retry plans again, so its total may be smaller. The
count stays fixed if the import later stops or fails; it is not a
promise that all planned frames were written.

Only a pattern using `{total}` needs a duplicate check before copying.
The check uses the existing size and head/tail comparisons, or the
whole file with Verify, and remembers hashes for the run. It happens
on the import worker, reports progress, and can be canceled. A failure
to check stops the attempt rather than inventing a total. A change to
a source or matched candidate's size or modification time, or a
different duplicate result at copy time, stops the attempt.
The sheet shows `[total]` in its example and says the count is pending,
instead of inventing one. Other patterns keep the existing single-pass
import.

This avoids provisional names and their recovery, collision, companion,
and backup complications. No persistent last-import cache is needed:
it would have to cope with files moved, changed, or deleted since the
last run and must not substitute for the existing comparison.

`{seq}` is independent: it counts the scanned frames, even those
already imported. On a partly imported card it can have gaps or exceed
`{total}`. A fully new set numbers naturally with `{seq} of {total}`.
Changing that counter or renaming library files is not part of this.

On export, `{total}` is the number of frames in that queued set,
including any that are later skipped or fail. Names are chosen before
writing, and one queued set must not change another's total.
