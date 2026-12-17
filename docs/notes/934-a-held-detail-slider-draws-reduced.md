# §934. A held Detail slider draws reduced

A held slider is developed as it moves (§918), at the develop's own
rate: about six pictures a second for Clarity at 24 MP and one or two
at 102 MP. The Detail section's own sliders, Texture, Clarity,
Structure, and Dehaze, held on a view at fit, are now developed at about
the size the view shows, and the release brings the develop in full
(issue 660).

**The line that is kept.** What is on screen at rest is the develop it
always was, to the bit. The reduced picture is for the screen, while
the slider is held, and is nothing else: not the edit's thumbnails, not
a snapshot, not what an export starts from, not the Original's picture.

## The list

`Purpose::Held(k)` is one more purpose of the one stage list, not a
second pipeline. It is the viewport's list to the picture the Detail
section starts from (the base, with its retouch and its lens blur), that
picture reduced by `k`, then the tail the reduced develop already had:
the radii are fractions of the long edge, and the capture sharpen, which
is measured on the sensor's own pixels, is left out, with the guide it
reads. The denoise is in the picture it starts from, so no noise comes
or goes at the release.

Structure takes its filter's coefficients on a grid of 16 pixels in full
at these sizes and of 4 on the held picture, whose radius comes under
the 256 where the coarser one starts. It shows less than the others'
rounding does: with the sharpen off, at either end of the slider, the
held picture is within 0.009 stops of the full one at 24 MP and 0.026 at
102 MP, at the 99th percentile, where Clarity is within 0.06 and 0.16.

`reduced.rs` itself is not called: its walk decodes the file and bins
the mosaic. What is shared is its rules, in `stages`.

**The reduce** is `render::reduce::reduce_to_cover`. The `reduce` beside
it drops the pixels past the last whole block; the viewport reads a
reduced picture with its sides rounded up, as it takes one past the
device's textures, and would have drawn the other a little stretched
and shifted at a size `k` does not divide. The viewport's own
(`reduce::plane`) is the reference it is tested against.

**The factor** is the largest whole one that leaves the picture no
smaller than it is shown, so it is never magnified; under two, the
develop is in full. In the window measured in below, full screen at 1920
by 1080 points at 2x with the side panels open, a 24 MP frame is at
0.404 at fit and a 102 MP one at 0.210, so `k` is 2 and 4. A 24 MP frame
fitted wider than about 3,000 physical pixels gets 1, and gains nothing:
rounding up would serve it, with a picture a little soft until the
release. The log says `k` once a drag, at debug, where each move's
`developed` line goes too: there are dozens a second.

## Who makes it, and from what

The window sends `Job::DevelopHeld` in a develop's place where one of
the four moved, nothing else in the edit did, and the view is at fit.
In the worker it is a develop in everything but the walk
(`worker/held.rs`), which runs on a copy of what the frame keeps. The
first of a drag reduces the picture and keeps it in that copy; the rest
start from it. The first open or develop that is not a held slider's
lets the copy go.

It never makes a base. Where the frame keeps no picture to start from
(another white balance a moment before, a fill still to make), where
there is no device, where a film is on (its pass is the CPU's, over the
frame's own size), or where a mask reads the Detail section's bands or
the picture before it (both the whole picture's size), the develop is
in full, as before.

The frame's own points are left as they were but for one: the picture
before the sharpen on the card, made under the Detail section as it was,
which is of no use once one of its sliders moves.

|                                      | 24 MP, k 2 | 102 MP, k 4 |
| ------------------------------------ | ---------- | ----------- |
| Reduced picture, in memory           | 73 MB      | 76 MB       |
| The same on the card                 | 98 MB      | 102 MB      |
| Let go on the card at the first move | 390 MB     | 1.6 GB      |

Worked out from the sizes and formats, not measured.

## The release

§918 sends nothing at a release with no move waiting, since the last
develop is the picture. After a reduced one it is not, so the window
keeps the generation of the last reduced develop it sent as owed
(`Develop::held_reduced`), and the release sends the develop in full
whether or not a move waits. A drag that sent none is let go of as it
was. Like §918's mark, what is owed counts only while that generation is
the window's: anything else that moves it on develops the edit itself.

| What happens                                               | What brings the one in full                             |
| ---------------------------------------------------------- | ------------------------------------------------------- |
| Let go, the reduced one landed, failed, or still in flight | the release                                             |
| The reduced one lands after the release                    | nothing more: it is of an older generation, and dropped |
| The slider goes with its tab                               | the tab's change                                        |
| The hold ends some other way                               | the reduced one's answer, or the next frame drawn       |
| Zoomed in while held                                       | the next frame drawn                                    |
| The worker made it in full after all                       | it is not owed                                          |

A reduced picture lands with `settles` set, which already means "not the
edit's picture at rest" to everything that asks: a snapshot, the
Original, the before and after, the edit's thumbnails. The mark of what
is in flight clears at the first answer, the `slider drag:` line goes by
generation, and the watch on a slow develop by the window's busy, so
none of the three needed to know of it. Its size did: the picture is
`Developed::Reduced`, whose size is the develop's it stands for, and the
viewport draws it over that frame.

## Measured

On an M3 (Metal), a Z5 II raw and a GFX100S DNG, at the window above.
By the engine alone (`a_held_picture_measured`, ignored), a move to the
card having run it: the median of seven moves, and of three runs. In full
is the first round, as the window has it at fit:

|                   | In full | Held  | Held, the drag's first |
| ----------------- | ------- | ----- | ---------------------- |
| Texture, 24 MP    | 161 ms  | 13 ms | 50 ms                  |
| Clarity, 24 MP    | 150 ms  | 10 ms | 44 ms                  |
| Structure, 24 MP  | 159 ms  | 14 ms | 52 ms                  |
| Dehaze, 24 MP     | 167 ms  | 14 ms | 46 ms                  |
| Texture, 102 MP   | 632 ms  | 12 ms | 158 ms                 |
| Clarity, 102 MP   | 592 ms  | 9 ms  | 72 ms                  |
| Structure, 102 MP | 632 ms  | 14 ms | 67 ms                  |
| Dehaze, 102 MP    | 482 ms  | 14 ms | 83 ms                  |

The timing runs below come out longer for the same develop, since they
go on to the window drawing the frame and the engine's do not.

The develop in full is what it was. The timing runs, forty moves each
over four runs, before and after taking turns with a rest between:

| Median of 40 moves       | Before   | After    |
| ------------------------ | -------- | -------- |
| `--time-clarity`, 24 MP  | 183.4 ms | 183.2 ms |
| `--time-dehaze`, 24 MP   | 233.6 ms | 234.2 ms |
| `--time-clarity`, 102 MP | 650.9 ms | 660.0 ms |
| `--time-dehaze`, 102 MP  | 576.2 ms | 571.6 ms |

By hand, the `slider drag:` lines of one drag each, back and forth, in
the same window. The times are from the oldest move a frame is the first
to show to that frame being drawn, and the release's develop in full is
among them where a move waited for it. Clarity was left on for the
Dehaze drags at 102 MP before and after, and at 24 MP only after, which
makes that comparison a conservative one.

|                   | Before                                          | After                                    |
| ----------------- | ----------------------------------------------- | ---------------------------------------- |
| Clarity, 24 MP    | 12 frames in 2.0 s, median 423 ms, worst 519 ms | 110 in 3.0 s, median 30 ms, worst 101 ms |
| Structure, 24 MP  | 43 in 7.4 s, 521 ms, 553 ms                     | 148 in 4.1 s, 32 ms, 200 ms              |
| Dehaze, 24 MP     | 9 in 2.5 s, 636 ms, 843 ms                      | 69 in 2.9 s, 62 ms, 229 ms               |
| Clarity, 102 MP   | 6 in 4.6 s, 1907 ms, 2449 ms                    | 150 in 4.0 s, 31 ms, 227 ms              |
| Structure, 102 MP | 6 in 4.1 s, 1461 ms, 1917 ms                    | 152 in 3.8 s, 34 ms, 130 ms              |
| Dehaze, 102 MP    | 5 in 4.5 s, 2323 ms, 2883 ms                    | 72 in 3.2 s, 78 ms, 217 ms               |

**The held picture against the released one**, from captures of the
screen at 24 MP, Clarity at +52, Structure at +62, Dehaze at +64, and
Texture at +62. The brightness is the same and nothing moves. The held
picture is softer in the finest detail, which shows on hair-thin fibres
and a leaf's grain when the two are laid side by side, and less where
the picture is out of focus. Over the picture, in 8-bit levels of the
screen:

|           | Mean | 99th percentile | Finest contrast, held of released |
| --------- | ---- | --------------- | --------------------------------- |
| Clarity   | 1.0  | 6               | 0.68                              |
| Structure | 0.9  | 5               | 0.68                              |
| Dehaze    | 0.9  | 5               | 0.70                              |
| Texture   | 1.1  | 6               | 0.67                              |

The same frame at fit was captured with the slider held and again after
it was let go, at the same place on the screen, and the two compared
pixel by pixel. The finest contrast is how much a pixel of the screen
differs from the four beside it, on average: at 0.68, the held picture
has about two thirds of the released one's. Texture, whose radius rounds
differently, is no further off than the others.

## What is left

- A slider held still keeps the reduced picture until it is let go. A
  develop in full after a pause in the hold would show the final picture
  without letting go.
