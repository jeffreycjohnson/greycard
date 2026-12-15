# §901. Named Fujifilm recipe groups in Camera Match

Unlike Canon (`User Def. 1–3`) or Nikon (named custom Picture
Controls), Fujifilm cameras do not record the `C1`–`C7` custom slot
name in `.RAF` maker notes — only the individual parameters (`FilmMode`,
`Color`, `ColorChromeEffect`, `ColorChromeFXBlue`, `HighlightTone`,
`ShadowTone`).

With `Color`, `ColorChromeEffect`, and `ColorChromeFXBlue` marked not
fixed alongside `HighlightTone` and `ShadowTone`, plain film-simulation
groups stay strictly neutral (safe for cross-body borrowing and stable
over time). However, a Fujifilm shooter who consistently shoots one or
more custom recipes at DR100 would otherwise have those frames lumped
together as unfixed under the plain simulation name.

## The rule

- `CameraStyle::recipe` formats a canonical, human-readable string of
  the nonzero deterministic settings on a Fujifilm **DR100** frame
  (`Color`, `Color Chrome Effect`, `Color Chrome FX Blue`, `Highlight
  Tone`, `Shadow Tone`), e.g.
  `Color +2, Chrome Weak, Chrome Blue Weak, Highlight -0.5, Shadow -0.5`. Neutral
  frames, DR > 100%, D-Range Priority, unrecognized nonzero codes, and
  all other makers keep `recipe = None`.
- `greycard-library` bumps `SCHEMA_VERSION` from 32 to 33, adding
  nullable `style_recipe TEXT` to `files` and resetting `style_read = 0`
  on unfixed `.raf` rows so existing libraries populate `style_recipe`
  on the next pass without touching `lift` or already-fixed rows.
- `camera_match::survey_library` and `survey_files` split any DR100
  recipe with at least `MIN_FRAMES` (20) frames out of its base group
  into its own fixed group named `"{style}, {recipe}"` (e.g.
  `Fujifilm X-H2 Astia, Color +2, Chrome Weak, Chrome Blue Weak, Highlight -0.5, Shadow -0.5`).
  Recipes under 20 frames, neutral frames, and DR > 100% frames remain
  in the base group.
