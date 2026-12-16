# §917. The Film tab, and the first cut's leftovers

§911 put the film in as a section under Light and listed what it owed
before a release. This pays most of that list and moves the section.

**A tab of its own.** The film is a tool of the tool strip, after
Effects, on Shift+F, with the strip's dot lit while it is on. It
replaces the display curve and the Look together and brings its own
grain and halation, which is more than a section of the Edit tab
should do quietly. The button is left out, not dimmed, where there is
nothing to offer: no film data on the machine, or a frame that is not
a raw. A saved panel order that held the section in Develop loses it
there. While the film acts, the Look and the display curve show as
superseded in Edit, as before; and Effects' Grain and Halation show
superseded, and are left out of the develop, each while the film's
own switch for it is on, so a frame is never grained or haloed twice.
The viewport, the export, and the thumbnails take that from one place
(`finish::picture_grain`, the stage list for the halation).

**Nothing on the window's thread.** The grey match (§905) and the
pack's read never run there, and the window never waits on the
models' lock. The window keeps its own copy of the pack once read. A
change that needs a match not yet found starts it on a thread of its
own; the base is written into the step that asked, and the save waits
for it, so there is one history step. A failed match is kept, not
tried at each develop. Models are built with the lock released.
Asked whether two edits develop alike before a match or the pack's
read has answered, we say they do not, rather than compare a stand-in.

**A print that stops, and a quick one.** The print checks a stop flag
at every row, on a thread of its own that the worker polls, so a
newer edit ends it in about 25 ms where it ran out its half second or
more. While a slider moves, the window's first round prints at the
size the frame is shown, about a tenth of the time on a fit view, and
the settle prints the whole frame; a save never keeps the quick one.
Prints on the reduced develops' pool keep to that pool's thread count
and take turns, giving way while they wait.

**The key follows the film that acts here.** An edit whose film this
machine cannot print, for want of the pack or of one of its stocks,
is keyed as the film-off picture it is given, so a pack installed
later asks for a new picture. That is decided from the pack as read,
never from files on disk unread. Before the start's read has
answered, the window keys such a frame with a salt of the run, so
nothing kept then is served later as either picture, and reads those
keys again when the read lands; the thumbnail thread waits for the
read instead. An edit with the film off keys as it always did. When
the data is downloaded (§915), every held key is read again and the
open frame develops again.

**Tests.** The film's tests run on a made pack everywhere, where they
passed over themselves without the data. No test reads the user's
film store: in a test build `Store::user` is nothing unless a test
hands one in, since a pack on a developer's machine changed what four
tests saw. The feature that does it comes from dev-dependencies
alone, and the workspace's resolver keeps those out of a built
program. The tab's spoken names and keyboard walk are pinned.

**The log.** The film's lines go through `tracing`, and
`greycard_film` is among the crates whose lines the log keeps; they
had been dropped as a library's. A line says when the pack is read.

**Left.** A film an edit carries that this machine cannot print is
not flagged in the panel; that wants words. The library index's own
stored key still takes the film as written, which can only miss. A
base missing from a preset or a hand-written sidecar is still matched
at each develop. Masks, soft proof, and HDR output are untested with
the film on.
