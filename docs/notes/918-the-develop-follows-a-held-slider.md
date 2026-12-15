# §918. The develop follows a held slider

A slider the engine develops (Clarity, Texture, Structure, Dehaze, and
the rest of what goes through `develop-changed`) started its 300 ms
rest over at every move, so nothing was developed until it stopped: the
picture stood still through the drag and one frame came after it (issue
506). The rest was there for a develop that took seconds. It takes a
few tenths at 24 MP now, and about one second at 102 MP (§480, §745,
§850).

**One at a time, the newest next.** While a slider is held its first
move is sent at once. Moves made while that develop runs are not sent:
one flag says the edit has moved on, and the develop's answer sends the
edit as it stands then. So nothing queues behind a slow develop, and
the rate of frames is the develop's own.

**The release does not wait.** Let go with a move still waiting, the
last value is sent over the develop in flight, which gives way as any
does to a newer one. Let go with nothing newer, nothing is sent.

The last value is not always in hand when the window hears the release.
Slint keeps pointer moves back and hands on the last of them with the
next event, so the order is the window's hook (`side_buttons`), that
move, then the slider's release. The hook ended the hold first, and the
drag's last move came as a move of no drag: developed again 300 ms
later, the value let go of or the same one twice. It now ends the hold
once the release has gone through Slint, or at the window's next event
if that is sooner, so it ends only one whose slider is gone.

**What in flight means.** `Develop::live` holds the generation last
sent and whether a move waits on it, and counts only while that is the
generation the window waits on. A develop that gave way answers
nothing, so it must never be the one waited for: the release's send
moves the mark to its own generation, and the older one's answer, if it
was already on its way, is dropped by the generation as it always was.
Each way a generation sent can end:

| End | What clears the mark |
|---|---|
| The first round lands | its answer; the settle is not waited for, and gives way to the next move |
| The settle, a zoom's round, a fill's, the depth's or the highlight fill's lands | already clear: the same generation, after its first round |
| It fails, panics, or its frame's open failed | `Failed` under its generation |
| It is folded into the open of its frame | that open's develop, under its generation |
| It gives way, or is replaced in the worker's slot | a newer generation was sent, so the mark is that one's, or is no longer the one waited on |
| Another frame, Cull, an undo, the Original | the generation moved on: the mark is stale at once |
| It is dropped, its frame not the one in hand | nothing answers; the window does not send one (`develops_here`). Were it to, the moves of that drag would wait, the release would send all the same, and opening the frame again clears it |

The worker's thread ending answers nothing either, and then nothing
develops at all.

`App::busy` is not this mark, though it reads like it: the Original put
away by a move (`original::off` with `follows`) moves the generation on
and leaves `busy` as it was, with nothing in flight yet.

**What still waits for the rest.** Temperature and Tint, which the
viewport draws as they move; a key, the wheel, a typed number, a
switch; and what calls `develop_soon` (the Retouch sliders, a mask's
Detail when it wants a plane, a drag on the picture). A move that
puts the Original away waits too, since the edit is developed again
whether or not it moved. A held slider dragged on past its track's end
changes nothing and is not developed again for it.

**The save is as it was.** Its rest does not run out while a slider is
held, so the drag is one step, and the edit's pictures, which follow
the save, are not made along it. One case is left: the pictures of the
last save, still waiting for the editor to be quiet when the next drag
begins, are made beside that drag's first develop, since the worker
takes them before the picture they are of is replaced. They were made
beside the drag's one develop before.

A slider that goes mid-drag, with its tab, is let go without a release.
The move it left waiting is sent by the answer of the develop in
flight.

## What the log says of a drag

**The `slider drag:` line** (`panel/drag.rs`) timed a frame from the
first move since the frame before it. That holds where a frame shows
every move made before it, as a slider the viewport draws has it, and
as one develop after the drag had it. With develops along the drag it
does not: a develop carries the moves made before it was sent, and by
the time its frame is drawn there are newer ones it does not show. The
frame was timed from one of those, too short by up to a develop, and
the last develop's frame, with no move after it, was not counted.

Each move now says which frame shows it first. One the viewport draws
is on the next frame. One the engine develops is on the first frame of
a develop of a later generation than the window's when the move was
made, since every develop of the edit is sent with it as it stands. A
frame is timed from the oldest move it is the first to show. One that
shows no move for the first time, a settle's or a pan's, is still not
counted. The line waits for the last move's develop to be drawn, up to
the 5 s it already gave the card, and its format is as it was. A drag
with one develop after it gives the number it always gave.

**The warning that a develop is slow** (`panel/develop_wait.rs`, "not
on screen 10 s after it was asked") took the window being busy with one
frame for one develop. Its timer looks once a second, and where one
develop lands and the next is sent at once it never finds the window at
rest: a drag of more than 10 s was warned of with every develop landing
in time. So was a timing run (`--time-clarity` and the others), which
sends its next move on the frame that shows the last, before this
change too. The wait is now one generation's.

## Measured

By hand on an M3 (Metal), at fit, before and after. Each row is one
drag, so the flicks, of 2 to 9 moves, say little more than their
direction. At 24 MP, a Z5 II raw, from the `slider drag:` lines: the
time is measured from the oldest move a frame is the first to show to
that frame being drawn.

| 24 MP | Before | After |
|---|---|---|
| Clarity, a flick | 1 frame, 701 ms | 1 frame, 400 ms |
| Dehaze, a flick | 1 frame, 778 ms | 1 frame, 594 ms |
| Clarity, 1.3 to 1.4 s before, 1.6 s after | 1 frame, 2100 ms | 9 frames, median 344 ms, worst 383 ms |
| Dehaze, 1.5 to 1.6 s before, 2.2 s after | 1 frame, 2267 ms | 8 frames, median 662 ms, worst 855 ms |

The Dehaze flick gained less than the 300 ms rest: the develop of its
first value ran to its end, 0.32 s, before the last value's 0.25 s.

Along the two longer drags a picture landed every 0.17 s (Clarity) and
every 0.29 s (Dehaze), a develop's own time. The median is about twice
that, as it should be: the oldest move a frame shows was made just after
the develop before it was sent, and waited for that one and then its
own. The Dehaze drag's worst is its last frame: at the release the
develop in flight was too far on to give way and finished unseen, the
ninth develop of eight frames, and the last value's came after it.

At 102 MP, a GFX100S DNG, the `slider drag:` line was mostly logged
before the develop landed when these were taken (it waits for it now),
so the times are worked out from the `developed` lines, which give each
develop's landing and its total. "From the first move" is to the landing
of the first develop, "from the last move" to the landing of the last.
The log does not give the moves themselves. Before the change the last
move is taken as 300 ms ahead of the develop's start, the rest. After it
the first move is the first develop's start, and the last move is the
drag's length later, good to 0.05 s.

| 102 MP, by drag | Develops, total | First picture, from the first move | Last value's, from the last move |
|---|---|---|---|
| Before, 1.7 s | 1.36 s | 3.4 s | 1.7 s |
| Before, 1.4 s | 1.19 s | 2.9 s | 1.5 s |
| Before, 1.5 s | 1.13 s | 2.9 s | 1.4 s |
| After, 1.8 s | 1.09 s, one given up, 0.99 s | 1.1 s | 1.3 s |
| After, 1.7 s | 0.99 s, one given up, 0.92 s | 1.0 s | 1.2 s |

What is gained there is a picture during the drag, about 1 s after it
begins where it was about 3 s. The last value comes about 0.3 s sooner,
but none of that is the rest. Its develop starts about 0.3 s after the
last move both before (the rest) and after (the develop given up, which
had run for nearly 1 s, lets go). The gain is the develop's own time,
0.92 to 0.99 s against 1.13 to 1.36 s. Why that is shorter, and why both
are longer than in the timed runs below, was not looked into.

The timed runs send their moves past the rest, through none of the code
changed, and are here to show that nothing else moved. One slow move
weighs on a mean of ten, in the 102 MP Dehaze 1900.6 ms before and
1166.3 ms after, so each is given without its slowest too:

| 10 moves | Mean before | Mean after | Without the slowest, before | after |
|---|---|---|---|---|
| `--time-clarity`, 24 MP | 175.5 ms | 175.6 ms | 173.6 ms | 172.4 ms |
| `--time-dehaze`, 24 MP | 251.5 ms | 242.2 ms | 240.7 ms | 241.2 ms |
| `--time-clarity`, 102 MP | 678.1 ms | 659.7 ms | 653.7 ms | 640.8 ms |
| `--time-dehaze`, 102 MP | 911.6 ms | 816.4 ms | 801.7 ms | 777.5 ms |

## What is left

- **The slider's handle is choppier while a develop runs.** At 102 MP it
  moves a few times a second, which shows; at 24 MP the loss is smaller.
  The window's frames wait on the card behind the develop's work. A
  settle submits its sharpen in pieces of 8 ms for that reason
  (`BACKGROUND_BUDGET`, §753), and a first round in pieces of up to 250
  ms (`SUBMIT_BUDGET`). Open: is one picture a second worth that at 102
  MP, or should a develop made during a drag use shorter pieces, which
  keep the slider smoother but likely make the develop longer? That is
  the engine's to change, and was not tried.
- **The release throws away a develop that may be nearly done.** In both
  long drags at 102 MP the one given up had run for over 0.9 s. At 24 MP
  it was often too far on to give way, and finished unseen ahead of the
  last value's.
