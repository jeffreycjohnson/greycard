# §913. The Navigator holds the zooms

Part of the interface rework in discussion 303. Previously, zoom controls were split between keyboard shortcuts, clicking the canvas, and a Fit button with a level menu at the bottom of the right panel, while the Navigator only showed a passive zoom readout in its header. This change moves the zoom controls into the Navigator, animates discrete zoom transitions, and makes the Navigator preview work in Cull, while a camera JPEG placeholder is up, and during crop mode.

## Zoom row

Under the NAVIGATOR heading is a three-button row: **FIT** (or **FILL**), **100%**, and the user's custom zoom level. The active button is highlighted. Clicking a button's label applies that zoom, and the first and last buttons have chevrons that open `PopMenu` dropdowns:

- The first menu switches between **Fit** and **Fill** and sets which one the button applies.
- The last menu lists preset zoom levels (`6%` to `66%`, `100%`, and `200%` to `1600%`).
- The old readout in the Navigator header is removed because the highlighted button and custom level already show the current zoom.

Key behavior:

- **Mode reporting (`viewport::zoom_mode`).** Reports `fit` when the requested zoom is `0`, `fill` when it matches `zoom::fill` for the current cell, `100` at 1:1, and `custom` otherwise, along with the drawn zoom factor. `show_zoom_mode` pushes updates to the window each frame (in Develop and `draw_cull`) only when values change.
- **Fill.** Computes `max(cw / iw, ch / ih)` centered on the frame so the image covers both axes of the cell, enlarging small frames when requested. In Cull Compare, `zoom_cell` uses the compare tile size.
- **Custom level.** Whenever `zoom_mode` is `custom`, the Navigator updates its stored custom level to match. Zooming with the wheel or keyboard to `140%` makes `140%` the third button's target for future clicks on that button or on the Navigator preview.
- **Clicking the Navigator preview.** At Fit or Fill, clicking the preview zooms to the custom level centered on the clicked point (`zoom-at`). When already zoomed in, clicking or dragging pans as before. Double-clicking resets to Fit or Fill only if both presses happened while already zoomed, so zooming in and immediately panning does not trigger a reset.
- **Panel footer cleanup.** The right panel's Fit button is removed, leaving Export full-width. Its zoom levels now live in the Navigator, and Full screen remains available via `F11` (or the green window button on macOS).

The dropdowns use `PopMenu` (`kit/menu.slint`) with checkable items positioned directly under each button. The snapshot flag (`zoom-menu-shown`) opens the levels menu.

The Navigator preview box scales up to a 300 px wide 3:2 box (increased from 260 px) while keeping a fixed height across aspect ratios so switching between landscape and portrait frames does not shift the sections below.

## Animated zoom transitions

Discrete zoom actions (clicking the image, `Space`, `Z`, Navigator zoom buttons, Fit, and Fill) glide smoothly over 180 ms (`zoom::GLIDE`) instead of jumping abruptly.

- **Interpolation (`zoom::between`).** Zoom scales exponentially as `z0 * (z1 / z0)^(1 - (1 - t)^2)` so perceived scale changes uniformly on a log scale with quadratic ease-out (`zoom::eased`). The center is interpolated so the image point fixed by both endpoints (the clicked point) stays under the pointer throughout the transition: `(p - c0) * z0 = (p - c1) * z1`. Same-zoom transitions pan along the same eased curve. `zoom::tests` verifies the endpoints, midpoint zoom, and anchor stability across 10 steps.
- **Lifecycle.** Zoom handlers compute the target view as usual, then `glide_from` records that target (preserving `asked = 0` for Fit) and restores the starting view. Each frame before layout, `glide_step` advances the view. On completion it writes the exact requested zoom so a glide to Fit settles on Fit rather than a fixed numeric scale.
- **Interruption.** The glide records the view it last wrote. If a wheel, pinch, drag, or frame switch changes the view in the meantime, the glide stops and leaves the user's new view intact.
- **Navigator clicks mid-glide.** Pressing the Navigator during an active glide retargets the glide's destination center to the pressed point while keeping its destination zoom. Without this, a quick second click after zooming in would interrupt the glide a few percent in.
- **Reported zoom during a glide.** While gliding, `zoom_mode` and the zoom readout report the destination rather than intermediate values. Otherwise, gliding back to Fit would pass through intermediate custom levels and overwrite the user's saved custom zoom.
- **Tests.** Gliding is disabled by default in tests (`viewport::GLIDES`) so existing tests can read the landing zoom immediately. Glide tests enable it explicitly and step the clock.

## What the Navigator previews

- **In Cull.** Previously the Navigator only showed its header in Cull because its preview came from Develop. It now renders the culling loupe frame from the cached screen-size camera preview (`cache.get` preferred over `cache.full` so full-resolution decodes do not trigger redundant rebuilds). The thumbnail is scaled to at most 512 px on the long edge directly from the borrowed pixel buffer (`imageops::thumbnail`) without cloning the full image on the UI thread, then flipped and rotated to match `Geometry::matrix`. `Cull::nav_shown` skips rebuilds when the file, preview ID, rotation, and flip are unchanged. The viewport box and clicks use the compare tile size when comparing.
- **Camera preview placeholder.** Previously the Navigator was hidden alongside the scopes while a camera JPEG stood in for a pending raw develop. Scopes still wait because a histogram of the camera JPEG would be misleading, but the Navigator now displays the same camera preview shown in the viewport (`draw_cull`) without a viewport box (since the box uses developed coordinates). When the developed preview arrives, the placeholder clears its cached Navigator key so returning to a placeholder redraws it. `placeholder::Overlays` no longer carries a `navigator` field.
- **Crop mode.** While dragging a crop, the Navigator clips its preview to the active crop rectangle. Because the viewport and Navigator share the same straightened developed image in crop mode, `show_crop_on_view` passes the crop rectangle as normalized fractions (`nav-crop-*`) and Slint clips the image directly (`source-clip-*`) without reallocating. The viewport box is hidden during crop preview, and clicks map through the clip back into full-frame coordinates.
