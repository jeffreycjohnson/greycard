# §924. Hot pixel repair strength

The hot pixel repair (§229) is a choice in the Demosaic section, stored
in the edit as `hot_pixels`: `off`, `normal` or `aggressive`.

**Normal** is the repair as it was: six sigmas on every frame, a
neighbor of another color lit by any share, each site judged against its
brightest same-color neighbor. It is the default and is not written to a
sidecar, so no sidecar, develop key or kept picture moves, and
`DEVELOP_RECIPE` is not raised. Four frames (two with few defects, two
long night exposures dense with them) developed by master's CLI and by
this build at normal are the same in every pixel.

**Aggressive** adds three rules, each below. **Off** develops with no
repair, as the CLI's `--no-hot-pixels` does.

**Why a choice and not a new default.** Each rule takes what it was
built for, and each also takes a little the normal repair left: on the
62-frame sample below, 3 of the 49 frames with few defects (under two a
megapixel) gain repairs, one of them four specks of shadow noise clamped
at black; on synthetic 2x2 texture, one more speck in 30 frames; and on
a star field with the CA correction on, any change to the set of repairs
moves the lateral CA fit, which reads the mosaic after the repair, and
with it every star's fringe a little (§229 found the same). A long
exposure is where the aggressive repair pays, and the person who made it
knows it is one.

**The sample.** 62 frames, all X-Trans: 12 night-sky frames and 30
others from 26 MP Fujifilm bodies, and 20 frames of a 40 MP one. A
defect sits at one sensor position in every frame of a body and the
noise's tail does not, so a site is judged by recurrence: whether other
frames of the body take the same position past four sigmas. By chance,
0.08 to 0.13% of positions do.

## A defect's bleed no longer spares it

A defect bleeds a little of its signal into the photosite beside it, and
on a dark background that little is many times the background: the
lanterns' defect of §229, 15.7 times its same-color neighbors, was
spared because its neighbor read 4.67 times a background of 0.00021, an
excess about 3% of the defect's own. Aggressive counts a position as lit
only when its excess is also more than `OTHERS_SHARE` (0.08) of the
candidate's own excess over its brightest same-color neighbor.

A point the lens draws spreads more: a Gaussian of 0.40 photosites'
deviation, about the sharpest star, puts 0.13 of the center's excess on
each site beside it (`a_sharp_point_on_one_site_stays`), and a point
split between two sites puts nearly all of it on the other. Of the 3,430
candidates the normal rule spares on the sample, 6 have a share under
0.08 and 1,465 over 0.2; aggressive takes those 6, and 5 of them recur
in other frames of the body (in 13, 10, 5, 2 and 1). The lowest real
star measured shares 0.119. There is no Bayer frame in the sample.

## A gate that follows the frame's defects

Six sigmas leaves warm photosites in a night frame's dark ground: a
13-second frame at ISO 800 of stars over a dark ground (26 MP; the night
landscape below) keeps about 1,750 sites on its ground three times their
brightest same-color neighbor and only three to six sigmas out, which
its edit's five stops, learned denoise and sharpen render as colored
dots. On 43 frames of one body whose defects line up, the share of the
repairs in each band that recur:

| | 6σ and up | 5–6σ | 4–5σ | 3–4σ |
|---|---|---|---|---|
| night frames (5.4 to 209 repairs a megapixel) | 47–94% | 35–88% | 33–84% | 15–56% |
| the night landscape's ground | 42% | 36% | 35% | 29% |
| the night landscape's sky | 62% | 27% | 18% | 8% |

Past four sigmas a night frame's sites are defects nearly as often as
past six; in the sky, three to four is mostly faint stars and noise.

What decides it is how common defects are on the frame, not the exposure
time: a warm sensor or the body makes them common too, and a merge has
no one exposure. So aggressive scans down to a floor of four sigmas
(`DEFAULT_FLOOR`), counts the repairs past six that the others test
keeps, and sets the gate by their density (`gate`): six up to two a
megapixel (`DENSE_FROM`), four from five (`DENSE_AT`), between them by
the density's logarithm, and six whenever fewer than twenty
(`DENSE_LEAST`) say anything. The frames measured split cleanly: none
falls between 1.2 a megapixel (a 40 MP body at 1/85 s) and 5.4, and
every one at 5.4 or more is a long night exposure. On the night
landscape the gate falls to four and takes 760 more sites.

## Defects of several photosites

A defect of several photosites of one color hides behind itself: each
site has the others among its same-color neighbors, and against the
brightest none stands out. The night landscape's ground shows three
bright dashes, each three greens of one row at x, x+2 and x+3 with a
dark site between, 8 to 156 times the median of their 9x9 neighborhood;
the same positions read 47 to 1,550 times in three other frames of the
same body.

When the plain test spares a hot site, aggressive judges it again: if
the site and its brightest same-color neighbor both stand above the
median of its same-color neighbors by `CLUSTER_RATIO` (five) and by the
gate's six sigmas, that neighbor is part of the defect, and so is the
next if it stands out too; the site is then judged against the brightest
neighbor left. The sigmas are the full gate's, not the floor the scan is
taken down to, so a neighbor four or five sigmas out is never set aside
(`a_cluster_partner_counts_only_past_the_gate`). The median, not the
third brightest, since texture lifts the third.

Five, because a speck of 2x2-cell texture stands three times its median
(at three the rule took it) and the weakest dash's middle site eight (at
eight it was missed). All three dashes go. On the sample, against the
two rules above alone: 46 of the 49 frames with few defects are
unchanged; a moonlit star field under a roof's eave gains the same
three-green defect, a dim forest creek one site, and a backlit forest
four red and blue specks in its deep shadow, at black (6 sigmas,
recurring nowhere); the dense night frames gain 15 to 233 sites. A star
lights the other colors round its sites, so the others test spares it
however its greens fall, and a line one photosite tall, which would look
like the defect, is not something a lens draws
(`three_greens_in_a_row_go_and_a_line_stays`).

## The file and the window

Off and aggressive hold feature level 22: a build at 21 would run the
normal repair and drop the choice, so it opens such a file read-only. An
aggressive edit takes `HOT_PIXELS_AGGRESSIVE` into its develop key, so a
later change to the rules makes its pictures again and no others. The
choice goes with the Demosaic section in a preset, a paste and a sync,
and into the masks' base, since the repair runs before their tap. The
row stands down, its choice kept, on a frame with no repair to set: a
linear file, a merge, or a mosaic the repair does not read
(`Facts::repairs_hot_pixels` in the engine).

The CLI's `--aggressive-hot-pixels` runs the aggressive repair. With
`--hot-sigmas` set, its floor is the lower of four and two thirds of the
sigmas, the ratio of four to six, so a gate asked for below four sigmas
still falls where defects are dense rather than standing still.

**What is left.** In the night landscape's darkest corner, of 51 sites
1.2 times their brightest neighbor and two sigmas out, aggressive takes
6: 17 are under the floor, 22 fail the ratio of three, 6 are spared by
the others test. A per-camera defect map, built from the positions that
recur across a shoot (§13), is the cure for those.
