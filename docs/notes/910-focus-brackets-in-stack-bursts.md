# §910. Focus brackets in Stack bursts

Stack bursts (§473) groups frames that were taken within two seconds of
each other and whose previews look alike. A handheld focus bracket
breaks the look check. As the focus moves through the subject and the
camera drifts, neighboring frames of one OM-1 bracket measured 8.2 to
16.6 against `NEAR` = 8, so a 48-frame bracket shot in five seconds
came out as eight stacks, with three frames left out of any stack.
Allowing a shift of one cell fixed one of the ten splits, so changing
the threshold will not fix this.

The camera already records which frames belong to a bracket. This
change reads that record for Olympus and OM System focus brackets,
keeps it in the index, and groups a bracket by its shot numbers alone.
Every other frame is grouped as it is today.

## What the camera writes

DriveMode (`0x0600`) is in the maker note's Camera Settings (`0x2020`).
It is a list of 16-bit numbers whose length varies. ExifTool reads it
as follows (`lib/Image/ExifTool/Olympus.pm`, version 2.94, the
`DriveMode` entry and its `PrintConv`):

- Element 0 is the mode. 5 means a bracket, and the kind of bracket is
  given by element 2. When element 0 is not 5 and element 5 is present,
  element 5 gives the shooting mode (bodies from the E-M1 Mark II on).
  Otherwise element 0 alone is read: 0 is a single shot, 1 continuous
  shooting, 2 an exposure bracket, 3 a white balance bracket, and 4
  both.
- Element 1 is the shot number. ExifTool prints it only when it is not
  zero.
- Element 2 holds the bracket bits: 0 AE, 1 WB, 2 FL (flash), 3 MF, 4
  ISO, 5 AE Auto, and 6 Focus. `0x40` is a focus bracket. ExifTool joins
  any bits that are set, so it would print "AE+Focus Bracketing".
- Element 3 is not described.
- Element 4 is the shutter: 0 mechanical, 2 anti-shock, and 4
  electronic.
- Element 5 is the shooting mode. The low nibble gives the drive (1
  single, 2 Sequential L, 3 Sequential H, 7 Sequential, 8 and 9 SH1
  and SH2), and the high nibble the shutter (0 mechanical, 1
  anti-shock, 2 electronic). `0x30` is High Res Shot, and `0x41` to
  `0x49` are Pro Capture.

Measured on one OM-1 card of 161 ORFs (2026-12-09). It held four
focus brackets of 63, 19, 52, and 7 frames, and 20 frames shot in
Sequential drive, singly or in pairs:

- Every bracket frame reads `5 n 64 0 4 39`: shot *n* of a focus
  bracket, taken with the electronic shutter (element 5 is `0x27`,
  the Sequential code that ExifTool's comment groups with the
  electronic shutter). Each bracket runs from shot 1 to its last shot
  with no gap. FocusBracketStepSize (`0x0308`) reads 2 on these frames
  and 0 on the others.
- Every other frame reads `1 1 0 0 0 7` or `1 2 0 0 0 7`. These are
  **not single shots**. Element 0 is 1 (continuous) and element 5 is
  `0x07` (Sequential, mechanical shutter): they are shots 1 and 2 of a
  sequential drive. So plain sequential shooting also writes shot
  numbers that count up, and a shot number alone does not make a
  bracket.
- Up to ten bracket frames share one second of capture time, and no
  file carries SubSecTimeOriginal. Within each second, the file
  counter's order is the shot order in all four brackets.

A second OM-1 card of 98 ORFs (2026-12-13), shot in one folder for
this change, gives each mode in turn:

- A single shot (drive set to Single) reads `0 0 0 0 0 1`: mode 0,
  shot 0, and shooting mode `0x01` (Single, mechanical shutter).
- Pro Capture reads `1 n 0 0 4 67`: continuous, shot *n* counting
  1 to 24 through the frames captured before and after the full
  press, with the electronic shutter, and shooting mode `0x43` (Pro
  Capture). Like a sequential drive, it numbers its shots, and the
  reader does not take it.
- Sequential drive reads `1 n 0 0 0 7` again, in runs of one to four
  shots.
- Two focus brackets eight seconds apart, of 24 and 37 shots, each
  read `5 n 64 0 4 39` from shot 1 with no gap. The second bracket's
  shot 1 follows the first bracket's shot 24 in time order, so the
  restart rule is what splits them.

**The rule the reader takes:** a frame is a focus bracket's shot *n*
when DriveMode has at least three elements, element 0 is 5, element 2
is exactly `0x40`, and element 1 is *n*, with *n* at least 1. A
bracket that combines focus with another kind (`0x40` with other bits
set) is not taken. No body has been seen to write one, and a frame
that is not taken is grouped by today's rule, so the result for it is
no worse than before. Pro Capture, sequential shooting, and High Res
Shot do not write 5 in element 0, so the reader never takes them.

**Shots count from 1.** The first frame of each of the four brackets
reads 1. The grouping rule does not depend on it in any case: a run
counts up by one from any number.

**In-camera Focus Stacking** (Focus BKT with stacking on) saves the
merged picture as a JPEG. Its StackedImage (`0x0804`) reads `9 n`. The
reader reads raws only, so the JPEG gets no sequence and is grouped by
today's rule. What DriveMode the source frames carry has not been
measured. If they read as a focus bracket, they form one stack, which
is the right result.

**Bodies.** ExifTool gives no list of bodies for the focus bit. Its
notes say that the six-element form comes from the E-M1 Mark II and
later models. Only the OM-1 has been measured. The reader keeps no
list of bodies: it takes the layout wherever an Olympus or OM System
note carries it. Older bodies that write the 3- or 5-element form are
read the same way, since only elements 0 to 2 are used.

## The reader

The reader goes in `greycard-core`, `decode/sequence.rs`. It picks a
reader by maker, as `decode/focus.rs` does, and credits ExifTool in its
header in the same words that `focus/olympus.rs` uses.

    /// What the camera says of a frame's place in a sequence it shot.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Sequence {
        pub bracket: Bracket,
        /// The shot's number in the sequence, as the camera counts.
        pub shot: u16,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    #[non_exhaustive]
    pub enum Bracket {
        Focus,
    }

    pub(crate) fn sequence_stream(file: impl Read + Seek) -> Result<Option<Sequence>>;
    pub fn sequence_path(path: impl AsRef<Path>) -> Result<Option<Sequence>>;  // decode/mod.rs

- `sequence_stream` reads a TIFF raw's IFD0 and takes no DNG, as
  `focus::tiff_raw` does, then dispatches on `Maker::from_make`.
  `Olympus` and `OmDigital` go to `sequence/olympus.rs`, and every
  other maker returns `None`.
- `sequence/olympus.rs` has `read(tiff, ifd0, endian)` and a pure
  `from_drive_mode(&[i64]) -> Option<Sequence>`. `read` follows the
  same steps as `focus::olympus::read`: `maker_note`, then
  `olympus_note`, then `olympus_sub(OLYMPUS_CAMERA_SETTINGS)`, then
  `find(cs, 0x0600)`, then `tiff.ints`.

Core knows nothing of the index or of stacks. `Sequence` only says what
the camera wrote, and `Bracket` gains a case when a later reader learns
another kind. The words stored in the index column belong to the
library, not to core.

**Where it is read.** The sequence is read in the same places as the
maker's tags, and on the same reader:

- **A new or changed file:** `rawler_backend::index_read_with` already
  reads the style and the camera's frame from the one `Sparse` reader
  over the file's head. `sequence_stream(&mut sparse)` is a third read
  inside `guarded`, after `frame_stream`. It needs no second open and
  no decode: Camera Settings is in the maker note that the frame read
  has just walked. `IndexRead` gains the sequence as a sixth element.
  The fallback that runs when the file cannot be read in pieces opens
  the file again for each read already, and adds `sequence_path` there.
- **A row whose maker's tags are marked unread:** `index::read_style`
  adds `sequence_path` beside `camera_frame_path` and
  `CameraStyle::read`. That is one more small read of the head, made
  only for the rows that a step marks, and only once.

**Errors.** An I/O error makes the whole read of the maker's tags fail
as `Read::Io`, so the row stays unread and is read again later, as the
camera's frame does. Any other error gives the frame no sequence and is
logged at debug. A damaged DriveMode must not stop the style from being
stored, so the sequence is not tied to the style's failure the way the
frame is.

## In the index

**Two columns on `files`, not a table.** `bracket` (TEXT: `focus`, NULL
for none) and `shot` (INTEGER, NULL for none). The `looks` table is a
table for three reasons (§473):

- Stack bursts makes looks, not the pass.
- A look is tied to the file's mtime.
- A table left the pass and the tests of older schemas untouched.

None of these hold for a sequence. The pass reads it from the head
along with the maker's tags. It is a fact about the capture that
changes only when the file does, and it lives where the other per-frame
shot data already lives: `camera_frame` and `lift` are columns, and
they were added in the same way. Two columns rather than one encoded
string, so that a later filter or a bracket finder (§523) can ask the
index directly.

**It travels with the maker's tags.** `StyleTags` gains `sequence:
Option<Sequence>`, as it took `camera_frame` at schema 17.
`write_style`, `write_exif`, `update_file`, and the pass's `INSERT`
write both columns wherever they write `camera_frame`. "Not read yet"
is then `style_read = 0`, which the pass already tracks along with its
I/O waits and `style_failed`. "Read, and found nothing" is
`style_read = 1` with `bracket` NULL. The pass does not read a row
again and again, because a completed read sets `style_read`, as it
already does.

**Schema 34.** The schema adds two columns and nothing else, so the
step goes in `MIGRATIONS` and the library is brought up to date in
place:

- `COLUMNS_ADDED` gains `(31, "bracket", "TEXT")` and
  `(31, "shot", "INTEGER")`.
- `MIGRATIONS` gains `(31, "UPDATE files SET style_read = 0 WHERE make
  LIKE 'OLYMPUS%' OR make LIKE 'OM Digital%';")`. This is schema 17's
  step word for word: each Olympus and OM System row has its maker note
  read once more by the next pass over its folder, and nothing else of
  the file is read. A JPEG row of those makers is marked too. It costs
  nothing, because `read_style` returns at once for a file that is not
  a raw.
- `SCHEMA_VERSION` becomes 32, and the history of steps above it gains
  a paragraph. If another step merges first, this one takes the next
  number.

**An index built before the bump, on its first Stack bursts.** The
step runs when the library opens, so the Olympus rows come up unread
with `bracket` NULL. The background pass fills them, but Stack bursts
can run first. So `bursts_in` reads the sequence itself, with
`sequence_path`, for each row that is unread and not left out:

- This is the same file-head read that the pass would make, and it is
  much cheaper than the previews `bursts_in` already reads.
- It does not keep what it read. The pass stays the one writer of the
  columns, and fills them at its next visit.
- It opens only an `.orf` or an `.ori`
  (`decode::may_have_sequence`). For every other name, `sequence_path`
  itself returns `None` at once, without opening the file. Rows of
  other makes are marked unread too (a new file, another maker's
  step), and opening every one of those on a share would cost reads
  that can say nothing.
- It calls `beat` after each read, as the preview reads do, so a run
  on a slow share is not taken for a stalled one.

Falling back to today's rule for unread rows would be simpler. But a
tester's first run after upgrading would then split brackets as before,
and the stacks it made would stay, because a frame already in a stack
is left out of later runs.

## The rule

`Frame` gains one field, and `group` stays a pure function over plain
values:

    pub struct Frame {
        pub taken: Option<i64>,
        pub look: Option<Look>,
        /// The camera's word that this is a shot of a bracket, and
        /// the body that shot it; none for every other frame.
        pub shot: Option<Shot>,
        /// The name a raw and the camera's JPEG beside it share
        /// (`pairs::stem_key`); none for any other file.
        pub stem: Option<String>,
    }

    pub struct Shot {
        /// `files.camera`, the make and model.
        pub body: String,
        pub sequence: greycard_core::decode::Sequence,
    }

`group` still sorts the frames by time, and frames of the same second
keep the order they were given in. The test for whether frame *b*
joins the run that ends with frame *a* becomes:

| *a* | *b* | *b* joins when |
|---|---|---|
| a shot | a shot | same body, same kind of bracket, and *b*'s number is *a*'s plus one |
| not a shot | not a shot | today's rule: within `GAP_SECONDS` and `near` |
| a shot | not a shot | never |
| not a shot | a shot | never |

So:

- **No time limit and no look check inside a bracket.** A bracket shot
  with flash or with an interval set in the camera stays one stack.
- **A gap splits a bracket.** A frame deleted in the camera leaves a
  gap in the shot numbers, and the stack ends there.
- **A restart splits.** When the numbers drop back to 1, or to any
  number that is not the next one, a new stack starts, even within one
  second.
- **A frame in a stack splits.** `bursts_in` clears both `look` and
  `shot` for a frame that `leave` says yes to. That frame has a time,
  no shot, and no look, so it joins nothing and nothing joins it.
- **The frames on either side of a bracket.** A frame that is not a
  shot never shares a stack with one. Nothing more is needed: because
  the scan is linear, a burst of other frames on either side of a
  bracket is grouped by today's rule, and the bracket itself is
  grouped by its numbers.
- **A shot's JPEG, shown apart.** With JPEGs shown as frames of their
  own, a bracket shot raw and JPEG comes in name order as P1.JPG,
  P1.ORF, P2.JPG, and so on, so a JPEG stands between every two
  shots, and by the table above nothing would stack (where today's
  rule at least stacks each pair by look). So a frame that is not a
  shot but has the stem of a shot in the folder is passed over: it is
  in no stack and splits no run, and `bursts_in` makes it no look. A
  JPEG of another name still splits the run, and a shot left out
  (already in a stack) is no shot, so its JPEG is not passed over
  either. The JPEGs are not grouped into a bracket of their own: the
  reader reads raws (see "Left for later").
- **A bracket whose first shots were deleted** still makes a stack. A
  run can start at any number and needs two frames, as every run does.
- **A frame with a shot but no time** is in no stack and splits none,
  as §473 says for a frame with no time. The frame after it then
  follows a gap in the numbers, so the bracket splits there anyway. An
  ORF always carries a capture time, so this happens only with a
  damaged file.
- **Two bodies in one folder.** The body check stops one camera's shot
  *n* from joining another camera's shot *n* + 1. If two bodies shot
  brackets during the same seconds, their frames alternate in time
  order and neither bracket groups. Nothing is stacked wrongly; the
  frames stay as plain frames. The index keeps no serial number, so two
  bodies of the same model look like one body. This is a stated limit
  (see "Left for later").

**The order within one second.** `burst_rows` orders by `files.name`,
and `group` sorts by time with a stable sort. Frames of the same second
therefore come in name order, which is the camera's file counter. The
order stays as it is. The other choice, the shot number within a
second, breaks when one bracket ends and the next starts in the same
second: the next bracket's shots 1, 2, and so on would be sorted ahead
of the last shot of the one before, and both brackets would split.
Name order is wrong only when the camera's file counter wraps from 9999
to 0001 inside one second of a bracket. That splits the bracket in two
at the wrap, and no frame lands in the wrong stack.

## The top and the order

A bracket's stack keeps its shots in order, with the first shot present
on top: shot 1, or the lowest shot left after deletions. `close_run`
moves the sharpest frame to the front only for a run that is not a
bracket. The top is the first frame, as Jess asked. The merge does not
need a particular end first (it works outward from the middle frame),
and it sorts its frames itself (`capture_order`: by time, then
fraction of a second, then name).

The order survives every step after `group`, as the code reads:

1. `bursts_in` maps each `Burst`'s indices to rows in order.
2. `panel::bursts::Job::run` maps each row to a `(hint, hash)` pair in
   order.
3. `land` filters out frames that are no longer listed or have been
   stacked meanwhile, and keeps the order of those left.
4. `Store::make` hands the references to `Stack::new` unchanged.
5. A stack's first reference is its top (§334).

The doc comments that promise "the sharpest first" change to "the top
first: the sharpest frame of a burst, the first shot of a bracket" on
`Burst`, `Found::bursts`, `group`, `close_run`, the module doc of
`bursts.rs`, and `panel/bursts.rs`'s module doc and `Done`.

## What is not read

`bursts_in` asks for a look only for rows with no shot. A bracket's
previews are never read, and the run's count of looks made leaves them
out.

Nothing else depends on Stack bursts having made a look:

- The `looks` table is read only by `burst_rows` and written only by
  `keep_looks`.
- The Focus sort, the `focus` search term, and `library list --sort
  focus` read `files.focus`, which the scorer (`score.rs`) fills after
  each pass, separately from the looks (§559).
- `burst_rows` reads `coalesce(FOCUS_SQL, looks.focus)` only to choose
  a burst's top, and a bracket does not choose its top by focus.

So skipping the looks costs nothing. One small difference remains: on
a network mount, where the scorer leaves an ORF's score NULL, a
bracket frame's look would have been the only place its score was
kept. Its score is still NULL, as it would be for any ORF there that
Stack bursts never looked at.

## The window

There are no new words and no changed ones. The menu item is still
Stack bursts, the status is still "{n} frames stacked", and a
collection's refusal uses the existing words. The `count > 1` gate on
the merge items is not touched. The log line may add how many brackets
were found; log lines are free (CONTRIBUTING).

The guide's Stack bursts entry (`docs/guide/culling.md`) gains a
sentence after the first:

> A focus bracket from an Olympus or OM System camera is stacked by
> the shot numbers the camera wrote, however far apart its frames
> were taken and however much they differ, in shot order with the
> first shot on top.

The changelog line, for the pull request's description:

> Stack bursts keeps an Olympus or OM System focus bracket together
> as one stack, in shot order with the first shot on top, by the shot
> numbers the camera writes. A bracket an earlier run split stays
> split: unstack it and run Stack bursts again.

## Left for later

- Other makers, and other kinds of bracket: exposure, white balance,
  ISO, and flash. Exposure brackets feed the roadmap's bracket finder
  (§523).
- Merge to Focus stack offered on a closed stack.
- A JPEG-only focus bracket, and the JPEGs of a raw+JPEG bracket shown
  apart as a stack of their own. The reader reads raws, so a body
  shooting JPEG alone is grouped by today's rule, and a raw's JPEG is
  passed over. Olympus also writes its maker
  note into the JPEG, so this is a matter of reading the JPEG's Exif,
  not of the layout.
- Two bodies of one model shooting brackets during the same seconds,
  which would need the body's serial number in the index.
- A bracket that runs on into the next one when exactly the right
  frames are deleted: shots 6 to 10 deleted from one bracket and shots
  1 to 5 from the next, so that the first bracket's shot 5 is followed
  by the next bracket's shot 6. DriveMode does not say which bracket a
  shot belongs to, and the rule has no time limit.
- The camera's merged Focus Stacking JPEG standing beside the stack of
  its sources rather than in it.

## Sites

- `greycard-core`:
  - `decode/sequence.rs` and `decode/sequence/olympus.rs` (new).
  - `decode/mod.rs`: `mod sequence`, `sequence_path`,
    `may_have_sequence` (with `may_have_camera_frame`, over the one
    list of Olympus extensions), and the re-exports of `Sequence` and
    `Bracket`.
  - `decode/rawler_backend.rs`: `IndexRead`, and `index_read_with`
    with its fallback.
  - `testing.rs`: `olympus_head_with`, `olympus_head` with an optional
    DriveMode (below).
- `greycard-library`:
  - `lib.rs`: `SCHEMA_VERSION`, the history of steps, `SCHEMA`,
    `MIGRATIONS`, `COLUMNS_ADDED`, `StyleTags` and `from_style`, and
    `COLUMNS`, so an `Entry` reads the sequence back.
  - `index.rs`: `probe_now`, `read_style`, `style_tags`,
    `write_style`, `write_exif`, `update_file`, and the `INSERT`.
  - `bursts.rs`: `Frame`, `Shot`, `group`, `close_run`, `Row`,
    `burst_rows`, `bursts_in`, and the docs.
- `greycard-ui`: `panel/bursts.rs`, its docs and a test.
- `greycard-engine`: `export_name.rs` takes `(probe, ..)` and needs no
  change.
- Docs: this note, and the guide's sentence above.

## Tests

**The synthetic ORF.** `greycard_core::testing::olympus_head`, behind
core's `testing` feature, already writes an OM System head that the
library's, engine's, and UI's tests index (schema 17's migration test
among them). It gains a variant, `olympus_head_with`, that adds a
Camera Settings sub-IFD holding a DriveMode. `orf_with` stays in
`style.rs`'s tests: it is
built on that module's private TIFF writer (`raw_file`, `ifd_bytes`,
`long`, `short`), which several thousand lines of style tests use, so
moving it would mean moving the writer. Putting the writer behind
`testing` would not help either, since the library's tests need a head
on disk, which `olympus_head` already writes. This differs from point 4
of the issue's plan.

The decoder does not open such a head, so its probe fails and its
maker's tags are not read when its row is first added. The library's
tests therefore set `make` and `taken` by hand and mark the row unread,
as `a_schema_16_library_reads_the_cameras_frame_of_its_olympus_rows`
does, and the next pass reads the sequence through `read_style`. The
path for a new file (`index_read_with`) is wired as the camera's frame
is. Its only test is by hand on a card of real ORFs, unless scrubbed
heads of bracket frames are added as fixtures (CONTRIBUTING allows
scrubbed heads; the five OM-1 heads in `tests/fixtures` are cut before
DriveMode's value).

**Core, `sequence::olympus`:**

- `a_focus_bracket_says_its_shot`: `5 2 64 0 4 39` is focus, shot 2.
  `5 1 64 0 4 39` is shot 1. The three-element form `5 7 64` is shot 7.
- `other_drive_modes_say_no_bracket`: a sequential frame
  (`1 1 0 0 0 7`), a single shot (`0 0 0 0 0 1`), a Pro Capture frame
  (`1 3 0 0 4 67`), an exposure bracket (`5 2 1 …`), focus combined
  with exposure
  (`5 2 65 …`), shot 0, fewer than three elements, and an empty list
  all give `None`.

**Core, `sequence`:**

- `an_olympus_head_says_its_shot`: through `sequence_path`, an OM
  System head with a focus bracket's DriveMode gives its shot.
- `no_sequence_where_the_file_has_none`:
  - a head with no DriveMode;
  - a head with no Camera Settings;
  - another maker's head (`panasonic_lens_head`);
  - a DNG;
  - a JPEG;
  - a file too short to hold a TIFF.

  Each gives `Ok(None)`. A truncated note gives an error, not a panic.

**Library, `bursts::tests` (pure `group`):**

- `a_focus_bracket_is_one_stack_in_shot_order`: five shots ten seconds
  apart, each with a different look and a different focus score, form
  one burst in shot order with shot 1 first, whichever shot scores
  highest.
- `a_gap_a_restart_or_a_left_frame_splits_a_bracket`:
  - shots 1, 2, 4, 5 make two stacks;
  - 1, 2, 3, 1, 2 within one second make two stacks;
  - a left frame at shot 3 splits the run;
  - a bracket that starts at shot 3 is a stack;
  - a single shot is in none.
- `a_bracket_and_its_neighbors_never_share`: a frame that is alike and
  within the gap stands on each side of a bracket and joins neither
  end. Two bursts on either side still group by today's rule.
- `two_bodies_shots_do_not_join`: body A's shots 1 and 2, then body
  B's shot 3, make one stack of A's two shots.
- `a_shot_with_no_time_is_in_none`.
- `same_second_shots_keep_the_order_given`: frames in one second, given
  in name order, keep the camera's order.
- `a_shots_jpeg_shown_apart_neither_joins_nor_splits`: five shots,
  each after a JPEG of its stem that is alike and in the same second,
  make one stack of the five raws. A JPEG of another name between two
  shots splits them. Two frames alike in one second, with a shot's
  JPEG between them that is like neither, stack while the shot is a
  shot; with the shot left out, its JPEG splits them.
- The existing `a_burst_is_close_in_time_and_alike` and
  `a_frame_without_a_look_or_a_time_splits_or_stays_out` pass with
  their rules unchanged; their frames gain `shot: None` and `stem: None`.

**Library, index and `bursts_in`:**

- `bursts_in_passes_over_a_brackets_jpegs`: five bracket heads and a
  JPEG beside each, shown apart, all in one second and unread. The
  raws make one stack, no look is made, and `beat` is called five
  times: the JPEGs' heads are not read for a sequence.

- `a_schema_33_library_reads_the_sequence_of_its_olympus_rows`. The
  setup indexes two bracket heads, a head with no DriveMode, and a TIFF
  of another make. It drops the two columns and sets `user_version` to
  31. Then:
  - Opening the library brings it to the current schema with its rows
    kept.
  - The Olympus rows, and only they, are unread.
  - A pass fills `bracket` and `shot` for the two bracket heads and
    leaves NULL with `style_read = 1` for the head with no DriveMode.
  - A second pass reads nothing (`STYLE_READS`).
  - The step met again on a library that already has the columns adds
    nothing twice.
- `bursts_in_stacks_a_bracket_without_reading_its_previews`. The
  folder holds five bracket heads with times far apart; the heads have
  no previews, so today's rule would leave every frame alone. The test
  checks four things:
  - The five form one burst in shot order, with `looked` equal to 0.
  - Before the pass has filled the columns, `bursts_in` reads the
    sequence itself, gives the same burst, and the columns are still
    NULL afterwards.
  - With `leave` saying yes to shot 3, there are two runs: shots 1–2
    and shots 4–5.
  - A file rewritten as a non-bracket frame drops out of the bracket
    after the next pass.

**UI, `panel::bursts::tests`:**

- `a_bracket_lands_as_one_stack_with_its_first_shot_on_top`: on an
  indexed folder of bracket heads, Stack bursts makes one closed stack
  whose references are in shot order. A frame stacked by hand before
  the run splits it.

`cargo test`, `cargo clippy --all-targets`, and `cargo fmt` are run as
always. By hand, before the pull request: a card from the OM-1 with
the 48-frame bracket that split into eight stacks, run on a fresh index
and on one from before the step.
