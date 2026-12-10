# Kept fills at half precision, served shared (2026-12-09)

A Fill's replacement comes from a model, LaMa or the generative
remove. Once made it is kept in memory (`Ai::fills`) and on disk, so a
later develop only looks it up and blends it in. `keep_fill` already
rounded every value to half precision before keeping it, so the copy
in memory and the one read back from disk are the same fill, but
memory kept it as `Vec<f32>`: twice the bytes for values that hold
nothing f16 cannot. And every serve copied it whole
(`fill_in_memory` and `stand_in` returned `data.clone()`) for the
retouch to blend once and drop.

## What changed

- **The cache keeps `Arc<[half::f16]>`** (`FillData` in `ai/fill.rs`).
  `keep_fill` rounds straight into it; `read_fill` decodes the slot's
  little-endian halves straight into it, never through f32; `write_fill`
  writes the halves it is given as they are.
- **A serve shares it.** `Ai::fill`, `fill_or_run` and `stand_in`
  answer with the `Arc`, a count raised, not a copy.
- **The blend reads the halves where they are kept.**
  `greycard_core::develop::retouch::apply_replacement` is generic over
  any element that widens to f32 exactly (`T: Copy, f32: From<T>`),
  so core takes no dependency on `half` and knows nothing of the
  engine. A small trait beside it, `Replacement`, blends whatever a
  replacement is kept in (a slice, `Vec` or `Arc` of such an element),
  and `Retouch::apply_with` takes a callback answering any
  `Replacement`.
- **The walk's `Models` answer a `FillValues`**: `Kept` (the shared
  halves) or `Reduced` (a `Vec<f32>`, the reduced develop's fill read
  from disk and taken down by its box filter, whose means are not
  halves and stay f32 as before). The `Stage::Retouch` arm is
  unchanged: it hands on what the models answer.

## Why the picture is the same to the bit

Every kept value was already a half widened to f32. Widening a half
to f32 is exact, and the blend now does that widening per value where
it used to read the widened copy, the arithmetic after it unchanged.
So each pixel is the same f32 operations on the same f32 operands.
Two tests pin it: `a_replacement_kept_narrower_blends_as_widened` in
core (with `u16`, which also widens exactly, since core has no `half`)
and `a_kept_fill_blends_to_the_bit_as_widened` in the engine, which
develops a fill whose value (0.3) is not a half, as made, as served
from memory, and as read from disk, and compares each picture's bits
with the one blended from the rounded values as f32. It also checks
that two serves are the same allocation. Core's blend has its own CPU
reference test now (`a_replacement_is_blended_under_its_coverage`).

## Measured

`the_kept_fills_timed` (a measurement kept out of the repo): a
45 MP frame (8256x5504) with four Fills already kept, the best of
three, release build, master's binary and this change's run in turn
twice on an otherwise idle machine (the frame's copy took 0.18 to
0.20 s in all four runs). Each pair of figures is the two runs:

| ms                          | before      | after     |
|-----------------------------|------------:|----------:|
| whole step, no crop         | 1217, 1096  | 898, 930  |
| whole step, crop near edges | 1937, 1961  | 1768, 1804 |
| fill 2 (7.9 MP) served      | 71, 69      | 35, 35    |
| fill 4 (39.9 MP) served     | 339, 342    | 169, 149  |
| the four copies, no crop    | 189, 244    | 0, 0      |
| the four blends, no crop    | 54, 38      | 48, 54    |

A serve now costs what its window's print costs and nothing more;
the copy it made took about as long as that print. The step is about
0.2 s quicker with no crop and 0.15 s with the crop, which is the
copies. The blend widens each half as it reads it: fill 2's blend
went from 8 ms to 14 ms and fill 4's from 25 to 28, about 10 ms over
the four, small beside the copies it replaces.

Memory: the four patches' regions are 53.5 MP, three values each:
642 MB kept as f32, 321 MB as f16. The serve's copy also raised the
develop's peak by the largest fill served, 479 MB for the long
stroke; that is gone.

## Not changed

The print of the picture under the window and the crop's key, built
on each lookup, and the frame's copy at the start of the step, are
the other costs in the same measurement; they are a separate change,
[Kept fills looked up quicker](kept-fills-looked-up-quicker.md).
