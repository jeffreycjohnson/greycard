# §903. The next frame of a walk begun sooner

The prefetch (§379, §601) begins once the window has been quiet for
1.5 s. A step that finds no base on the shelf costs a whole develop,
and then the next frame's base waits out the quiet and is made: about
0.7 + 1.5 + 0.6 s on an M5 Max at 40 MP before the next key is
served. Someone who looks at each frame for a second never gets
there, so every step of such a walk is a miss.

## The wait after a step

The nearest frame ahead now waits 0.2 s (`prefetch::AFTER_A_STEP`)
when all of these hold:

- a step that way opened the open frame (the heading's streak is not
  none), so not after a jump or a step back;
- nothing has touched the open frame since: no develop asked for, no
  control moved;
- it has not given way once already;
- a slider taken up then would meet little (below).

Anything else waits the whole quiet as before: the frame behind, the
second and third ahead, and every neighbor once the open frame is
touched. The nearest is the one the next key needs; the others are
not urgent once it is made, and beginning them early would only put
more stages in the way of a slider.

A develop's end is itself a touch, so the worker keeps when the
open's develop ended, if nothing else had touched the editor while it
ran (`Edited::touch_at_rest`), and the frame is untouched while that
is still the last touch. The fills the worker queues behind an open
are its own work and do not count as a touch. A frame whose masks
are settling keeps the 1.5 s: they are made once the develops have
been quiet for 1 s, ahead of any neighbor, and a develop follows them.

The wait is of the list the window sends: a list built again on the
same frame (a filter or a sort changed, a neighbor's edit) is a fresh
one and arms the short wait again, the giving way of the last
forgotten.

0.2 s and not none, so that keys pressed faster than that start no
decode to be thrown away or waited on.

## Where the stages are long

The engine cannot stop inside a stage, so a slider taken up within
about a second of a step can wait for the one in hand to end. That is
fine at 0.3 s and not at two, so the whole quiet stays where the wait
would be long:

- with no graphics card lent to the worker (none, a software adapter,
  or `--cpu-ops`), known before any stage runs;
- for a frame on a network share, by the check that keeps the worker
  from reading sidecars there (`mounts::not_to_peek`): the read alone
  can take seconds, and it is one stage. Asked once a list, with the
  queue free: the window sends to it, and the system can be slow to
  say what a Windows drive letter is on while its mapping is restored.
  Asked only once the 0.2 s is out, so a job sent before then is not
  held behind a slow answer either;
- where the last prefetch's longest stage ran over 0.5 s
  (`prefetch::STAGE_MOST`), and until one has been made in the
  session. What is timed is the longest between two asks whether to
  give way. A prefetch that gave way did not run all its stages, so it
  can say a machine is slow, never that it is quick.

Until one has been made means a look of 1.5 s at some frame first.
Someone who never stops that long, from the first frame on, walks as
before.

## What it costs

Where the short wait holds, a slider taken up right after a step can
meet a stage of up to 0.5 s; here the longest is the demosaic's, 0.28 s.
It is met once: the prefetch gives way, and its doubled quiet (3 s) and
the touch both hold the next one back. Before, the same slider met it
only after a look longer than 1.5 s.

A step to any frame but the next within that second waits for the
stage in hand in the same way. The reduced develops are held while
the prefetch runs, as before, so they begin that much later on a walk.

## Measured

`walk_timing` over twelve 40 MP X-Trans raws on an M5 Max, a release
build with the two waits at their real lengths, each open from its
send to its develop delivered. Means of 11 steps, two runs each, the
pause counted from the last develop's landing and the first frame
looked at for 3 s, so a prefetch has been made:

| Pause after each frame | Before, ms | After, ms |
|---|---|---|
| 0.3 s | 648, 640 | 624, 631 |
| 0.7 s | 639, 639 | 291, 294 |
| 1.0 s | 642, 642 | 233, 232 |
| 1.5 s | 713, 711 | 243, 241 |
| 3.0 s | 242, 240 | 245, 243 |

At 1.5 s the old wait was at its worst: each key landed just as the
prefetch began. At 1.0 s with no look at the first frame either, none
is made and the mean is 719 and 718 ms.

## Not verified

- A local folder that is a link into a share: the check goes by the
  name and does not follow links, so such a frame can begin after
  0.2 s, until its read has been measured as a long stage.
- A card slow enough for the third rule: the rule is tested, the card
  was not at hand.
- The first move of a slider right after a step, timed: the 0.28 s is
  the longest stage's, from the log.
