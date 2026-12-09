# A picture's capture data at the pointer

*2026-12-08*

A tester asked for a frame's capture data in a tooltip over it in the
Library (2026-12-02). Resting the pointer on a picture in the grid or
the strip now puts up, under it:

    IMG_0412.CR3 · Warm
    2024-08-24 15:32:39
    Canon EOS R5 · RF35mm F1.4 L VCM
    35 mm · f/2 · 1/2500 s · ISO 100

The file's name with the version's after it, the capture time as the
info line says it (moved by a time shift, and marked so), the body and
lens, and the exposure as the edit panel words them
(`raw::Shot::summary`). A line the index cannot fill is left out, so a
frame it has not reached, or one under a root that is offline, says its
name alone, which is still the whole of a name its cell may cut short.

The words are read when the tip goes up, never when a cell is drawn.
The grid lays out a few hundred cells and makes new ones as it
scrolls; a binding per cell would read the index for every one of
them, and hold what it read past a time shift or a re-index. So
`NameTip` gained `ask`: at the end of the rest it calls `asked()` for
its words instead of showing `name`. The rest, the press, the scroll,
and the re-flow behave as they do for every other tip in the window
(`NameTip` in `kit/tip.slint`), and empty words put up nothing
until the pointer leaves the cell. Rust answers from the index by the
id the window holds (`panel::cull::shot_text`, the read culling makes
for its info lines), so the disk is not asked for the frame itself.

The tip is kept off the edited, exported, and collected marks, which
have their own, and off the name under the picture, which has its own
when cut short. In the lightbox, where the tile is the picture and the
view is for looking, there is none.

Left for later, with the backlog's item on them: the metering mode
and the exposure compensation, which the index does not keep yet, and
the picture's pixel size, which it does not keep either.
