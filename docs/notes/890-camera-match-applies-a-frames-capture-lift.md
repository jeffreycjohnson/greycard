# §890. Camera Match applies a frame's capture lift

When a Fujifilm frame carries a capture lift (`Shot::exposure_lift`:
+1 stop for DR200 / D-Range Priority Weak, +2 stops for DR400 / D-Range
Priority Strong), the editor opens it with `Edit::lift` set (§775).
`Source::lifted` adds the lift to both the exposure baseline and
`white_baseline`, so display white follows the lift and highlights roll
off into the shoulder.

Previously, `camera_match::measure()` (and `match_compare` /
`measure_baseline`) finished every frame under `fit_edit(curve)` with
`lift: None`. On a lifted frame, `lay()` rendered 1–2 stops dark and
`matched()` absorbed those stops into `edit.light.exposure`, which does
not shift `white_baseline` — fitting the look against a different
highlight shoulder than the editor uses when the frame opens.

## The change

- `FrameDevelop` records `lift = greycard_edit::baseline::lift(raw.shot.exposure_lift)`
  during `FrameDevelop::develop()` (already decoded by `timed_open`,
  zero extra I/O) and exposes `FrameDevelop::lift()`.
- `camera_match::lay()` and `pairs_at()` finish with
  `Edit { lift: developed.lift(), ..fit_edit(curve) }`, covering both
  `camera_match::measure()` and `match_compare`.
- `measure_baseline` sets `edit.lift = developed.lift()` and resolves
  `line.baseline` through `developed.source().lifted(&edit)`.
- Frames without a capture lift (`lift == None`: DR100 and all other
  makers) remain bit-for-bit identical.

**The fit version is 4.** A table fitted before this from lifted
frames was fitted against the unlifted render. Raising the fit
version lets a new fit replace such a table even from fewer frames;
no table is flagged for a refit, since only lifted frames changed.
