# §809. Switches on the label column (2026-12-04)

**Goal.** A develop section's rows read as two columns, labels and
controls, whatever the control is. Sliders already did: they share the
panel's label column (`LabelColumn`). Switches did not: each sat a gap
after its own label (§642), so a section mixing the two was ragged.
Sharpen showed it worst, its three switches at three different places
between sliders that lined up.

**Rule.** In a develop section that has sliders too, a switch starts
where the sliders' tracks start, and its label keeps the label column.
§642 stays the rule everywhere else.

**How.**

- `Toggle` gains `column`, a length (0 for none). With one, the label
  keeps to the column less the gap and wraps onto a second line rather
  than lose its words, the row as tall as its lines, and the switch
  starts where the column ends. `switch-at-end` and a switch with
  no label take no column.
- The sections pass `LabelColumn.width`, the width their sliders use, so
  the switches follow the column as the panel is dragged wider.

| Section | Switches |
|---|---|
| Light | Highlight fill |
| Noise | Denoise |
| Sharpen | Auto radius, Auto threshold, Show mask |
| Lens | Profile, Distortion, Chromatic aberration, Vignetting, Auto scale, Defringe |

White balance keeps §642's placement: "As shot" and "Follow global" at
the row's right edge, the words against the switch. Every other use of
`Toggle` is as §642 left it: the Masks tab's "Show mask" and "Invert"
half row, Soft proof's "Gamut warning", Cull, Folders, Export, and the
sheets, whose labels are sentences no column holds.

**Limits.** A label longer than the column is cut with an ellipsis and
comes up whole at the pointer, as `Toggle` already did for a label too
long for its row. At the default panel, 334 px, the column is 82 px and
holds 74 px of words: "Auto threshold", "Highlight fill", and "Chromatic
aberration" are cut there. The first two are whole once the panel is
dragged wider; "Chromatic aberration" is cut at every width, the
column's cap being 116 px. `LabelColumn`'s widths were set for the
slider labels and are left as they were.

The click's target still runs from the label to the switch, so on a
column the run between a short label and its switch flips it too; the
row past the switch does nothing, as before.
