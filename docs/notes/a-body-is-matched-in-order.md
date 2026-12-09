# A body's name is matched in order

Pictures from a Fujifilm X-T100 opened with the lens corrections of an
X100T: `greycard_lens::Database::camera` found lensfun's X100T for
them, a compact on the `fujix100` mount, so the body took that
camera's fixed lens and crop.

## Why

`camera` compared names as bags of tokens: a database name fit when
each of its tokens was among the file's, scored by how many of the
file's it covered. "X100T" is `x 100 t` and "X-T100" is `x t 100`, the
same set, so both scored 1.0. The X100T comes first in lensfun's
files, and the first of a tie stood.

A bag is right for a lens, whose makers write the same words in any
order ("RF24-105mm F4 L IS USM" against "Canon RF 24-105mm F4L IS
USM"). A body's name is a model number, and the same tokens in another
order are another body.

## What changed

A database name now fits a body when its tokens appear in the file's
in the same order, with the file's other words allowed between them:
"EOS R6" still fits "Canon EOS R6", and a maker's flourish still costs
only score. Lens matching (`score`) is unchanged.

A database token the same as the one before it may take that one's
match, and counts once toward the score. lensfun files the Olympus
Stylus 1s as "Stylus1,1s", `stylus 1 1 s`, and the camera writes
"Stylus1s", with one 1: the bag let the repeat through, and in order
the second 1 would find nothing. Counted twice, it would score 4/3 and
outrank a name the same outright.

Over the 1692 body names in lensfun's database as fetched on
2026-12-08, looked up by their own maker and name, 24 found another
body before and 2 after. Besides the X-T100, the change sets right the
Nikon 1 S2, V2, V3 and J2 to J5 (found as the S1, V1 and J1), the
Canon EOS D30, D60 and D2000 (found as the 30D, 60D and 2000D), and
the PowerShot G5 X and G7 X in 3:2 (found as the G3 X). The two left,
AEE's "DV" and Sony's NEX-F3, failed the same way before and are not
order: "AEE DV" loses both tokens to the maker's name, and the NEX-F3's
`f` is read as an aperture's.

Over the 1606 names rawler reports, the review found the same: the
Nikon 1 and EOS bodies above set right, and, before the repeat rule,
the Stylus 1s the one lost.
