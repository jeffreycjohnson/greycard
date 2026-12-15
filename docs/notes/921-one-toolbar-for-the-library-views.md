# §921. One toolbar for the Library views

Part of the interface rework in discussion 303. Library's Grid, Loupe, Compare, and Lightbox views now share one top toolbar (`LibraryBar`), one right-panel fold state, and a `VIEW` section in the right panel replacing the old `CULLING` section.

## Shared toolbar (`LibraryBar`)

`LibraryBar` sits above Grid, Loupe, Compare, and Lightbox (hidden only in the export queue's lightbox, which keeps its own fading bar). Both `Theme.top-bar` and `Theme.library-bar` are 40 px.

- **Layout.** Filter tabs (`Text`, `Attribute`, `Metadata`), saved filters, and Clear sit on the left. Status or import progress sits in the middle (shrinking to 0 px in narrow windows). Archive, Rejects, Sort, Tile size (hidden below 580 px so the view switch stays reachable), and `ViewSwitch` (`Grid`, `Loupe`, `Compare`, `Lightbox`) sit on the right.
- **No reflow jump.** `LibraryBar.high` computes the exact height (header row plus open filter drawers) upfront so `GridSheet` and the viewport reserve `head-room` cleanly.
- **View switching.** `ViewSwitch` and keyboard shortcuts (`G`, `E`, `C`, `L`) route through `library-view-to`: `E` opens 1-up Loupe on the active photo (even when multiple photos are selected), `C` opens Compare with the active photo pinned (`open_compare`), and `L` toggles Lightbox. The switch's tips name each view's key as bound now (`view-keys`, from `sidebars::show`), so a key moved in Settings shows there. `V` in Compare steps between 2 and 4 up with the pin kept (3 goes to 4), and is Develop's black and white elsewhere. On master V also opened Compare from the Library's Loupe and went back to one frame from Compare; C and E do that now. `C` in Compare pins or unpins as before. `R`, crop's other key, opens Compare in Library too, since the key table resolves an alternate to its action's first chord.
- **Compare from a selection.** The other chosen frames go beside the pinned one in grid order, kept in `Cull::others` while the candidate is one of them. Two chosen open at 2 up, three at 3, four or more at 4, the extra ones left out. With none chosen, the next frame goes beside it. `2` and `4` in VIEW also open Compare pinned.

## VIEW section and right panel

- **VIEW (`panel/view-section.slint`).** Replaces `CullSection` above `METADATA` in Library's right panel. Contains **Picture** (`Camera JPEG` or `Developed`), **Side by side** (`2` or `4`, plus `3` while Compare versions is active) with the **Pin** button framed to match the segmented row height, and **Move on** (shared with Settings).
- **Scopes preserved.** `PanelHead` with scopes stays at the top of the right panel in Loupe and Compare on both `Camera JPEG` and `Developed`, so switching Picture does not shift the panel. Only Grid's Info view swaps it for `PhotoCard`.
- **Unified fold state.** Grid, Loupe, and Compare share one right-panel fold (`library` in `sidebars`). It starts closed in Grid and opens automatically the first time the user enters Loupe or Compare (`library_right_set`), then stays wherever the user leaves it across all Library views and restarts.

## Compare on Developed and Pinning

- **Compare on Developed.** Entering Compare from Developed Loupe keeps the tiled culling loupe with `Cull::edits = true`, drawing each tile from its cached edit preview while keeping VIEW's Picture row on `Developed`. An edited tile whose picture is not kept yet is made by the thumbnail pool's reduced develop, as the grid's are, with its memory, hold, network roots, stored fills, and lens database: the tiles count as near wherever they stand (`browser::near_cells`, also before the strip or the grid has said what it shows), and each new tile's thumbnail is asked for once (`ask_tile_edits`). The camera JPEG stands in until `EditedKept` lets the tile's copy go and the edit's picture is read. A tile never edited is developed at the edit the Develop view would open it with, under that edit's key, and nothing is written beside the file; its thumbnail in the grid and the strip stays the camera JPEG. Every tile shows the camera JPEG at 1:1.
- **Pinning.** The frame held on the left by `C` or the Pin button is called **Pinned**. `\` in Compare opens the pinned frame or the candidate without swapping them (`switch_pinned`).
- **Shift unlocks the sync.** The tiles follow the open frame's center as a fraction of each frame. `follow_view` compares the open frame's view with the last draw: with `shift-held` the other tiles keep the view they had (`Cull::held_views`), and without it a held tile moves by the same pan and zoom factor. A fit, or a zoom from one, clears them. When another tile opens, the one left is held at its view and the one opened takes up its own. Pinning works from Developed Loupe as well as Camera-JPEG Loupe/Compare, stays pinned when switching between 2-up and 4-up (`cull::pinned_rows` and `pin_anchor`), and clears when returning to 1-up, leaving Loupe/Compare, or filtering out the pinned frame.

## Double-click, Back to Library, and session restore

- **Double-click.** In Grid (and Lightbox, which leaves Lightbox cleanly), double-clicking opens Loupe by default, and holding `Alt` (`Option` on macOS) opens Develop. **Settings > Library > Double-click opens** (`double_click`: `Loupe` or `Develop`) swaps the two. Double-clicking is ignored in the export queue (`frozen`).
- **Back to Library.** **Settings > Library > Back to Library** (`library_return`: `Last view` or `Grid`) chooses whether returning to Library from Develop restores the last Library view (including Loupe, Compare, or Lightbox) or always opens Grid.
- **Session restore.** Replaces the old `Start in` setting with `last_grid` saved on window close (when in Grid and not Lightbox), unless CLI flags or a named file override it. An old `start_view` of `Library` seeds `last_grid` when the file is read, and is not written again (`Settings::carry_start_view`). A key rebound under V's old action name, `compare`, is read as `black-white`.
