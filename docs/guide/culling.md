# Culling and rating

Culling is the first pass over a shoot: rate the frames, pick the
keepers, reject the rest, and clear the rejects out of the way. This
chapter covers ratings, flags and color labels, culling mode, the
lightbox, the rejects folder, and deleting frames.

## Ratings, flags and labels

Every frame can carry:

- **a rating**, 0 to 5 stars
- **a flag**: pick, reject, or none. A pick shows a flag on the frame's
  tile and in the loupe, a reject a red X
- **a color label**: red, yellow, green, blue or purple

Set them with the keys, from the frame menu, or in Cull. The keys
work in the loupe, the grid and Cull alike.

| Key | Does |
|---|---|
| 1 to 5 | Set the rating |
| 0 | Clear the rating |
| P | Pick |
| X | Reject |
| U | Unflag |
| 6, 7, 8, 9 | Red, yellow, green or blue label; press again to clear it |

Purple has no key; set it from the frame menu.

**Right-click** a frame in the filmstrip, the grid or the picture for
the frame menu. **Rating** and **Label** are submenus, and **Pick**,
**Reject** and **Unflag** are on the menu itself. A check mark shows
what the frames already have.
**Turn left** and **Turn right** turn a frame the camera recorded the
wrong way up, as **[** and **]** do.

### On several frames

The keys and the menu act on every selected frame (Ctrl+click or
Shift+click to select more than one, Ctrl+A for every frame shown).
A label key on a mixed selection sets the label on all of them; press
it again to clear it from all.

A rating, flag and label belong to the file, so a frame and its
[versions](presets-and-history.md#versions-of-a-frame) share them: set
one on a version and every cell of that file follows.

### Shift capture time

When a second camera's clock was off, its frames sort in the wrong
place among the first camera's. Select every frame from that camera
(the **Camera** column in the [filter](library.md#metadata) does it in one
click), right-click one, and choose **Shift capture time...**. Type
the difference, such as `+0:05:00` for a clock five minutes slow, or
`5m`, `-1h`, `30s`; or switch to **Set this frame to** and type the
time the named frame was really taken, and the others move by the
same difference. **Apply** shifts them; **Clear shift** takes every
selected frame back to the time its camera wrote.

The raw is never changed: the shift is saved beside the rating, and
the camera's own time is kept. The capture time under the frame's
name in the panel shows the shifted time, marked "(shifted +5:00)".
An export's EXIF carries the shifted time, and so does the `.xmp`
with **Write XMP sidecars** on. Ctrl+Z takes a shift back, as it does
a rating.

Sorting and the Date column need the library index, so they follow a
shift for frames under one of your
[roots](library.md#roots-your-library): there a list sorted by capture
time puts the frames in their new places, and the Date column counts
them on their new day. Frames the index does not hold keep their
place.

### How they show

Small badges over each thumbnail show the flag, the stars and the
label. A labeled frame's tile in the grid is also tinted toward its
label's color, so a run of red frames stands out. In the filmstrip,
which sits beside the picture you are judging, the label shows as a
thin colored line under the thumbnail instead of a tint. In the
develop view the badge also shows over the picture for a moment after
a key, and stays while the strip is hidden.

A star rating given in the camera shows on the frame and goes into its
first sidecar. A rating in an XMP beside the raw stands over the
camera's, and a rating you give stands over both.

Ratings, flags and labels are saved in the frame's `.gcd`. With
**Write XMP sidecars** on in Settings, ratings and labels go into the
XMP too, for Lightroom or darktable; picks and rejects stay in the
`.gcd`.

## Keywords, a title, and a place

The **METADATA** section holds the frame's **Title**, **Caption**,
**Keywords**, and place: **Sublocation**, **City**, **State/Province**,
and **Country**. It lives under **CULLING** in Library's loupe, in
Library's right Info sidebar beside the grid (**I**), and in Develop's
**Info** tab at the bottom of the right tool strip. Info starts with the
frame's card: its name, when it was taken (with an asterisk if you
shifted the time), and the exposure. Click it for the camera, the size,
and the full time.

Type a title and press **Enter** or **Tab**, or click a frame, to keep it;
**Esc** puts back what was there. In the Keywords field a comma or
**Enter** ends a word, which goes on at once and shows as a chip under
the field's label; the **x** on a chip takes it off. As you type,
words already in your library that start with the same letters are
offered under the field: **Up** and **Down** move through them, and
**Tab**, **Enter** or a click takes one. **Esc** leaves the field, and
the keys are rating keys again.

Both act on every selected frame, as a rating does. With several
selected, a keyword only some of them carry is dimmed (click its word
to put it on the rest), and titles that differ show as **Mixed**; a
title typed there replaces all of them. **Ctrl+Z** takes back a
keyword or a title like a rating.

The caption and the place fields work as the title does. All of them
are written into the frame's [exports](export.md#metadata) too.

Keywords and the title are saved in the `.gcd`, and with **Write XMP
sidecars** on they go into the XMP as well. The filter's **Keyword**
column and its `keyword:` term find the words you add.

## Culling mode

In Library, double-click a tile or press **E** (or **Enter**) to open
Library's loupe in culling mode. Press **Esc** or **G** to return to
the grid, or **D** (or **Enter** in Cull) to open the frame in Develop.
Cull shows each frame's own embedded camera JPEG instead of developing
the raw, so moving from frame to frame is instant. A frame you have
edited shows its edit instead, as it does in the grid. The right
panel shows the **CULLING** section in place of the develop tools.
The **Cull** icon at the right edge hides or shows the Culling panel,
just as **F8** does. Its open/closed state is saved separately from
the Info sidebar in the grid.

Go back to the grid (**G** or **Esc**) and come back (**E**, **Enter**,
or a double-click), and the loupe is still in Cull; greycard remembers
the mode, and the frame you were on, for the next session too. **D**
goes straight to Develop, from the grid or the loupe.

The grid has no culling mode of its own. The rating, flag and label
keys work there as everywhere, and with **Move on** turned on in the
CULLING section a key moves to the next frame in the grid too.

### The developed picture

**Picture** at the top of the CULLING section switches between
**Camera JPEG** and **Developed**. Developed shows each frame as
greycard develops it, still without the edit panel and with the same
keys: **Move on**, the word over the picture and Ctrl+Z for your
ratings. Use it to check your edits at full size, or for a second pass
over a shoot you have edited. Each frame takes a moment to develop, as
in Develop, and the camera's JPEG stands in until it does. greycard
remembers the switch.

The scopes at the top of the panel read whichever picture is on
screen, so they stay in place as you switch
([The histogram and the scopes](scopes-and-color.md#the-histogram-and-the-scopes)).

Compare (**V**, and the **Compare** buttons) is the camera JPEG's
alone, and is not offered while Developed is on: switch back to
**Camera JPEG** to compare frames side by side.

Under the file name at the top of the panel, culling shows the body
and lens, then the focal length, aperture, shutter and ISO, as
editing does. In compare, they are the chosen frame's.
They fill in once greycard has indexed the folder.

- **← →** move between frames. A mouse's back and forward side
  buttons do the same, wherever the pointer is.
- **Space** zooms to 1:1 to check focus, and back. On a CR3, CR2,
  NEF, ARW, RAF, RW2, ORF, or ORI raw it
  zooms where the camera focused, when the file says where; **Z**
  does the same at 3:1. At 1:1 you always
  see the camera's full JPEG, even on an edited frame, and in compare
  every frame shows its own, versions of one frame excepted.
- On the camera's JPEG the zoom stays as you move between frames, and
  a frame of another size opens centered; **Developed** opens each
  frame fitted. With **Settings > Interface > Keep the zoom between
  frames** on, both keep the zoom, on the same spot of a frame of any
  size, or where you left it on a frame you zoomed or panned on
  earlier.
- **Shift+J** paints the sharpest parts of each frame green, to see
  at a glance where the focus landed
  ([Focus peaking](scopes-and-color.md#focus-peaking)).
- **V** cycles through comparing 1, 2 or 4 frames side by side. The
  **Compare** buttons (**1**, **2**, **4**) do the same. Click a frame
  in the compare view to choose it.
- **C**, or the pin beside the **Compare** buttons, keeps the open
  frame on the left while you go through the others beside it
  ([Keeping one frame](#keeping-one-frame)).
- **Ctrl+Z** and **Ctrl+Shift+Z** undo and redo your rating, flag, and
  label changes from this session. They don't touch any edit. In
  the library the same keys take back a rating, flag, or label too
  when it was the last thing you did, and bring back a frame the
  filter hid. In Develop they reach only the open frame's rating,
  flag, and label changes, plus the one that hid a frame and moved
  you here (in Develop, the library, or Cull), as long as you have not
  moved since; undoing it brings that frame back. A change over
  several frames is undone whole, or for the open frame alone when
  another of them changed since.
- **Enter** or **D**, or **Develop** at the CULLING section's foot,
  go to Develop on the frame you are on, on the tab you were on
  before Cull. So does **Develop** in the strip at the window's left
  edge (**Ctrl+2**). **Esc** goes back to the grid.

A word over the picture confirms each key, such as the new rating.
When the key makes the frame fall outside the filter, the word says
so too ("No stars; hidden by the filter").

### Keeping one frame

To find the best of a burst, keep the best so far in place and go
through the rest beside it. Press **C**, or click the pin beside the
**Compare** buttons: the open frame goes to the left, marked **Kept**,
and compare goes to two frames if it was not there already. Then:

- **← →** change only the frame on the right, through the frames the
  filter shows.
- **↓** swaps the two.
- **↑** keeps the frame on the right in place of the left one, and
  brings in the next. At the last frame the one it replaces comes in
  beside it.

The frame on the right is the open one, so ratings, flags, labels,
and **Move on** are its own. To rate the kept frame, click it: it stays
on the left, and the next arrow goes back to the frames on the right.
**Space** and **Z** zoom both to the same spot, and the status line
names the kept frame.

**C** or the pin again lets the frame go, and compare goes back to
frames next to each other. So do **V**, the **1** and **4** buttons,
leaving Cull, and a filter that hides the kept frame.

### Comparing versions

To choose between a frame's
[versions](presets-and-history.md#versions-of-a-frame), right-click it
or one of its versions and choose **Compare versions**. Culling opens
on the original and its versions alone, side by side, each tile its
own edit: two up for one version, three up for two, four up for three
or more. With more than three versions, the first three are shown and
the status line says how many were left out. Each tile's name reads
like "IMG_0001 (Warm)", and the status line names the chosen version.

Press **Delete** on a version's tile to delete that version, after a
confirmation; the view closes up on the rest. To keep a version as
the frame's own edit, use **Swap with the original** on it. An arrow
or a click past the file's cells, or **V**, ends the comparison.

The status line says what you are looking at: "the camera JPEG",
"a small camera preview" when the camera stored only a small one,
"the camera's JPEG beside the raw" for a
[raw and its JPEG](library.md#a-raw-and-its-camera-jpeg), or "the
edit" for an edited frame.
For a frame on a drive that is offline or on the network, culling
shows "the local preview" greycard keeps of it, so you can cull frames
that aren't reachable right now, or are slow to read.

### The CULLING section

- **Turn** with its **Left** and **Right** buttons turns the selected
  frames a quarter left or right, for a shot the camera recorded the
  wrong way up. The **[** and **]** keys do the same, in culling, the
  grid, and the loupe, unless a brush or a repair tool is in hand,
  when they size it. In culling nothing is developed.
- **Show** is the filter, the same one as the grid's header: its
  **Text**, **Attribute**, and **Metadata** sections stacked to fit the
  panel. See [the filter](library.md#the-filter).
- **Move on after a rating, flag or label** steps to the next frame
  after each key, so rating a shoot is one key a frame. It is off
  until you turn it on, and acts only when one frame is selected. It
  acts in Cull, either picture, and in the grid, but not in Develop.
  In the lightbox it acts only while the loupe is in Cull.
- The rejects buttons and **Delete selection...**, described below.

## The lightbox

The lightbox is for judging a set as a whole: whether a run of frames
holds together in color and tone, before you send it out. It shows
each frame large and as edited, on the canvas you chose under
**MONITOR** (black unless you changed it), with nothing else drawn
at rest: no names, no badges, no marks, no header. A
[stack](#stacks)'s badge is the one exception, so a closed stack is
not taken for a single frame.

Press **L** in the grid, the loupe, or culling, or click **Lightbox**
in the grid's header. The lightbox lays out whatever the grid shows,
as the filter leaves it and in the grid's
[order](library.md#sort-order): a folder, a root, a
[collection](library.md#collections), or only your picks (the
**Pick** chip, then **L**).

Move the mouse and a bar comes up over the top of the frames; leave
the mouse still and it fades after two seconds. It stays while the
pointer is on it. On a touch screen or with a pen, a tap brings it
up. It holds:

- at the left, **×**, which closes the lightbox, as **L** does;
- in the middle, the frame you are on (or it and how many others are
  selected) and how many frames there are;
- at the right, the **Tile size** slider.

In the lightbox:

- The **Tile size** slider, **+** and **−**, or **Ctrl+wheel** while
  [Resize with the wheel](settings.md#resize-with-the-wheel) is on,
  set how many frames go across, from two to six: right is fewer and
  larger. It starts at four, and greycard keeps your choice for the
  next session. The lightbox's count across is kept separately from
  the grid's cell size: changing one leaves the other as it was.
- The arrow keys, **Home**, and **End** move through the frames. A ring
  marks the frame you are on, and a thinner one the rest of the
  selection.
- **Return**, or a double-click, opens the frame in the loupe.
  **Return**, **Esc**, or **L** there bring you back to the lightbox
  where you were.
- The rating, flag, and label keys work as everywhere.
- **Ctrl+Shift+S** syncs the frame you are on onto the rest of the
  selection: choose the frame that is right, Ctrl+click the ones that
  stand out, and sync. The frame menu has the same as **Sync settings
  of** *frame* **onto 3 other frames...**.
- In a collection in its hand order, a drag still reorders it.
- **Tab** shows or hides the left pane.
- **Esc**, **G**, or **L** leave for the grid, as do the bar's **×**
  and **Leave lightbox** on the frame menu. With several frames
  selected, the first **Esc** goes back to one.
- **E** leaves for the loupe on the frame you are on, in the mode you
  left it in, and **D** for the loupe in Develop.

A frame you have edited shows its edit; one you haven't shows the
camera's JPEG. While a new picture of an edit is being made, after a
sync for example, the tile keeps its last picture dimmed. A tile with
no picture yet says "Developing".

## Stacks

A stack puts several frames of one folder behind one: a burst, a
bracket, five tries at one expression. The grid, the filmstrip,
culling, the lightbox and the filter then see one frame, the stack's
top, until you open it.

- **Make one:** select the frames (Ctrl+click, Shift+click) and press
  **Ctrl+G**, or choose **Stack 3 frames** on the frame menu. The frame
  you are on goes on top. The frames must be in one folder, and a
  collection's view makes none.
- **The badge:** a closed stack's top carries a layers mark and how
  many frames it holds, at its picture's bottom right. Click it, or
  press **S** in the grid, to open the stack: its frames follow the top,
  marked "2/5" and so on, on a band of their own in the grid. Click or
  **S** again to close it. In culling and the loupe **S** is the soft
  proof, so open a stack there by its badge on the filmstrip.
- **Stack bursts** on the frame menu finds the bursts in the folders
  you are looking at, frames taken up to two seconds apart that look
  alike, and stacks each one, closed, with its sharpest frame on top,
  by the same focus score the Sort menu's **Focus** sorts by.
  A focus bracket from an Olympus or OM System camera is stacked by
  the shot numbers the camera wrote, however far apart its frames
  were taken and however much they differ, in shot order with the
  first shot on top.
  Frames already in a stack are left as they are. The first time it
  reads each frame's embedded preview, which takes about a minute for
  a card of raws, longer for Fuji's large previews; the index keeps
  what it learned, so the next time is quick.
- **Set as top of stack** on the frame menu, or **Shift+S** in the
  grid, puts a frame on top. **Shift+[** and **Shift+]** in the grid
  move the frame you are on up or down in its stack; moved to the first
  place, it is the top. **Remove from stack** takes the selected
  frames out; a stack left with one frame is no stack. **Unstack**, or
  **Ctrl+Shift+G**, undoes it.
- **Compare stack** on the frame menu opens culling on the stack's
  frames side by side, two, three or four up.
- What you do to a closed stack, a rating, a flag, an export, a
  delete, Add to collection, is done to its top alone. A closed stack
  passes the filter when its top does, and the filter's counts leave
  out the frames behind it.
- **Move rejects** moves every rejected frame of the folder, including
  rejected frames behind a closed top. A frame moved out, or deleted,
  leaves its stack; Move back brings it back as a frame of its own.
- Stacks are kept with your collections, and travel with them
  ([Where collections are kept](library.md#where-collections-are-kept)).
  A stack whose frame you rename in its folder follows it, and so does
  one whose folder you rename under a root of the library, open or
  closed; a frame moved to another folder leaves its stack.

`greycard library list` shows a closed stack's top alone, marked
"stack of 3"; `--stacks expanded` lists every frame.

## The rejects folder

Rejecting a frame only flags it. To get rejects out of the way, move
them into a `rejects` folder inside their shoot's folder. Nothing is
deleted.

The same actions are in two places:

- the **CULLING** section, in Cull
- the **Rejects** menu in the grid's header. The button shows the
  count, such as "12 rejects", or just "Rejects" when there are none.

### Move rejects

**Move 12 rejects...** moves every frame flagged reject in what you are
viewing, whatever is selected. It asks first: "Move the rejects?",
with the count and where they go. **Move** (or Enter) moves them;
**Cancel** (or Esc) doesn't.

- Each frame takes its `.gcd` and its XMP with it.
- In a view of several folders (all roots, or a root or folder with
  **With subfolders** on), each reject goes into the `rejects` folder
  of its own folder.
- A frame on a drive that is offline is left alone.
- A file is never written over. If the `rejects` folder already has a
  file of that name, the frame stays where it is, and the status line
  says so.

With no rejects the item reads **No rejects to move** and is greyed out.

### Move back

Open the `rejects` folder, select the frames you want back, and use
**Move back to** *folder* (or **Move 3 frames back to** *folder*). It
is on the frame menu, in the **CULLING** section and in the
**Rejects** menu, whenever part of the selection is in a `rejects`
folder. The frames go back into the folder above with their sidecars,
and their reject flag is taken off so the next Move rejects won't send
them out again. There is no sheet: nothing is written over.

### Delete rejects folder

**Delete rejects folder...** deletes the frames in the rejects folder,
and the folder itself once it is empty. It always asks first (see
[Deleting frames](#deleting-frames)).

What it covers depends on the view:

- **One folder:** that folder's `rejects` folder.
- **All roots, or a root or folder with With subfolders on:** every
  `rejects` folder that view lists frames in. The sheet says how many
  frames and folders, such as "Delete 30 frames from 3 rejects
  folders?".

Frames on an archive are left out unless you are viewing that archive
itself, and the sheet says how many it left alone. Delete those from
the archive's own view.

### Remove rejects from an archive

When you have an archive, the menu also offers **Remove rejects from**
*archive*... for each one. It finds the archive's copies of this
folder's rejects and moves them into a rejects folder on the archive,
or deletes them. It works on one folder at a time. See
[Archives](archives.md).

## Deleting frames

**Delete selection...** in the **CULLING** section, or the **Delete**
key in the grid, culling or the loupe, deletes the selected frames from
disk. On a Mac, the key marked delete (⌫) does the same.

Both deletes ask first. The sheet names how many frames and sidecars,
and from which folder. If you have an archive, it also says whether
the frames have a copy there.

Deleting a frame takes its versions with it. To delete one version
and keep the frame, see
[Versions of a frame](presets-and-history.md#versions-of-a-frame).

- A frame's `.gcd` and its XMP go with it. Nothing else in the folder
  is touched. An XMP a raw shares with its JPEG (`IMG.xmp` beside
  `IMG.CR3` and `IMG.JPG`) is kept.
- **Move to the trash** is the default, and Enter presses it. You can
  restore the frames from the system trash.
- The delete runs in the background, and the status line says when it
  is done. A frame on another drive may be copied into your home
  trash, which takes a while for a large set.

If the trash refuses a frame, the delete stops there. The frames
before it are in the trash; that frame and the ones after it stay
where they were, and the status line says which files went. The next
time, the sheet also offers **Delete permanently**, which can't be
undone. Enter never presses that one. Where there is no trash at all,
the sheet says "No trash here: this is permanent."

## Back and forward

In the grid, **Alt+←** and **Alt+→**, or a mouse's back and forward
side buttons, go to the folders visited, as a browser's do; ← and →
step the frames.
