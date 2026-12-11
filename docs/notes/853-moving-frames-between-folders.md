# §853. Moving frames between folders and roots

Frames can be moved between folders and roots from inside the library,
carrying their `.gcd` sidecars, saved asides, XMPs, and camera companion
JPEGs while keeping their catalog rows, versions, keywords, and
collections intact (issue 99). Whole-folder moves stay separate.

Two entry points feed one move path (`move_frames` and
`panel::move_frames`), both restricted to folders inside non-archive
library roots so moved frames never leave the library with their catalog
rows:

- `Move to folder...` in the frame menu opens the native folder chooser,
  so frames can go to newly created or empty folders inside the library
  roots.
- Dragging from the grid or the filmstrip drops onto any folder row in
  **FOLDERS** or any online, non-archive root row in **ROOTS**
  (`FrameDrag` in `kit/globals.slint`). Resting on another root row for
  500 ms previews its subfolders in **FOLDERS** (`tree::spring_root`)
  without leaving the current view, and restores **FOLDERS** when the
  drag ends or is canceled with `Esc`. Inside a collection in manual
  order, dragging keeps reordering the grid until the pointer enters a
  folder or root row. Drops that cross drives (`import::same_device`)
  open a confirmation sheet (`MoveConfirmSheet`) before starting a
  cross-drive copy; same-drive drops move immediately.

Each frame moves as a whole bundle so an interruption midway (disk full,
drive unplugged, permission error) leaves the frame whole on one side or
the other:

- Destination collisions are checked with `symlink_metadata` (catching
  broken symlinks) against the raw, companions, `.gcd` under either
  placement, asides, and short XMPs (with the destination folder read
  once per batch rather than per frame). Any clash skips the frame whole.
- On the same filesystem, every file in the bundle moves via
  `import::rename_noreplace`. If a later file in the bundle fails,
  earlier renames for that frame are rolled back to the source folder.
- Across filesystems (`EXDEV`), the bundle first checks that its source
  files can be removed before copying, then copies and BLAKE3-verifies
  every file through `import::land_with` (preserving mtime and pacing
  syncs with `Landing::far` on network mounts) before removing any
  source file. If any copy fails — or if removing the raw's source fails
  before any source is deleted — the partial destination copies are
  deleted and the source frame stays untouched. If a rollback itself
  fails partway or a later source file cannot be removed, the stranded
  paths are reported explicitly on the status line (`rollback_left` /
  `sources_left`).

The move runs off the window's thread (`greycard move`), recording each
completed frame in the catalog via `indexer.moved` as it finishes, with
periodic progress on the status line and an orderly wait on window close
(`close_asked` cancels remaining frames and waits for the frame in hand
to land before closing, without a fixed timeout). Concurrent deletes,
rejects moves, look renames, and version deletes are refused while a
move is running. Edits made to a frame in flight — ratings, flags,
develop sliders, retouch sources, history jumps, or syncs — snapshot the
updated `Sidecar` inside `InFlight::dirty` via
`sidecars::save_sidecar_if_writable` (with any pending `save_timer`
flushed at both `start_move` and the start of `land`), so `land` flushes
them to the landed path even if the user switched to another folder
while the move was running.

On landing, any moves not already recorded per-frame are sent to
`indexer.moved` (keeping catalog row IDs so versions, keywords, and
looks follow), both touched folders are queued for a pass, and frames
either leave the current list via `drop_files` or stay updated in place
when the destination is still inside the open view (collections, all
roots, or a parent folder with subfolders).

Left: moving whole folders (with destination merge prompt) is deferred
to a follow-up PR; canceling a move mid-batch is currently wired to
window close rather than a dedicated Cancel button on the status line.

## After the review

Before the release we tightened five things. A raw copied across
drives whose copy cannot be removed again is reported as left at the
destination, never as moved: its source was not touched. On one drive
a rollback puts the raw back first, and when that fails the sidecars
stay at the destination with it and the frame counts as moved, so an
edit is never parted from its raw unsaid. Frames in an archive root
are refused as sources, by drag and by **Move to folder...**: a move
out would take them from the backup. **Move to folder...** asks before
crossing drives, as a drop does. And a panic in the move's thread is
caught: what was recorded before it is still reported, the status says
the move stopped on an error, every folder touched is read again, a
half-written temporary is removed as the panic unwinds, and the window
can close. After a panic a frame leaves the list only when its file is
not found; any other error, a share gone quiet among them, keeps it
with its edits.

Left: the catalog row of the frame in hand at a panic is not carried
over, so the next pass finds it as a new file at the destination.
