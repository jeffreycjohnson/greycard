# §916. The remove for a window of any size

A Best fill is the generative remove's, run at 1024 or 512 with the
window taken down to it (§414). Past four times 1024, a window over
4096 pixels, we had held that taking it down further cost too much
and gave the fill to LaMa instead. On a 102 MP frame that is most
large fills, and LaMa there runs at its own small scale, a twentieth
of the window: the result is a few hundred pixels enlarged twenty or
thirty times, and it showed as blotches.

**The trial.** One 102 MP frame, three wide fills with windows of
5,200 to 7,000 pixels (open sky, granite, two people against rock and
trees), exported three ways on a 16 GB card: as it was, the remove at
1024 whatever the window, and LaMa with the window's long side at
1024. The remove was plainly the best: real texture, a little soft,
where LaMa at its own scale gave blurred blocks. LaMa at 1024 was
worse than either, a blue blob in the sky and flat grey in the rock:
the hole sits deeper in the model's picture than it fills well. The
remove took about 20 s a fill and 9.1 GiB at the peak, the same as
any fill at 1024, since the card's work does not grow with the
window.

**The rule.** `greycard_ai::remove::takes` now asks one thing: the
remove makes the fill unless LaMa would see the window more than four
times finer than the remove does at 1024. Up to 4096 that is every
window, as before, and nothing there changes: the engine, the run
size, the step down to 512, the refusals and their words. Past 4096 a
wide hole is the remove's, since LaMa's scale falls with the hole's
depth and a wide hole is deep. A long thin stroke is still LaMa's: a
wire across the frame is a few pixels deep, LaMa works near the
picture's own pixels, and the remove would see a line a pixel or two
wide. There is no upper bound on the window; the remove always sees a
wide hole at least as finely as LaMa would, and the memory in the
machine is LaMa's too.

**Where the remove cannot run.** Past 4096 the fill was always made,
by LaMa, on any machine, and it still is. Where the card can never
hold a run at 1024, has no room when asked, lacks 16-bit floats in
shaders, where the model is not in the store, or where a run fails,
LaMa makes the fill and the status line says so, as it did for size.
A window past 2048 is never run at 512, so most 8 GB cards with a
desktop on them, shared-memory graphics on a small machine, and small
Macs keep LaMa's fill for these windows. A short covered this way
does not count against an export's patience. Up to 4096 a refusal is
still a refusal.

**The fill already made.** A fill kept on disk records its engine.
LaMa's, kept for a window the remove now takes and can hold here, is
made again by the remove, once; it stands in on screen until the
remove's replaces it, and it is dropped from memory then. Where the
remove cannot run it is kept and served, and never made twice. The
fill's version is not raised, so no other kept fill goes stale.

**Left.** The remove's fill of a very large window is softer than its
surround, made at 1024 and enlarged five to seven times with the
frame's noise put back over it; a sharper result wants the remove in
tiles or a detail pass, which is not built. The reduced develop may
show LaMa's kept fill until the full one has remade it. When the card
is short only at the moment of asking, the first status line reads as
an ordinary fill.
