# The Noise section's mode row

The Noise section showed every control at once: the learned tiers with
an "off" among them, Luma and Chroma, a Denoise switch, and Strength.
The two denoisers do not run together (a learned tier stands in for the
demosaic and the profiled pass both), so half of them were always
dimmed, and which half depended on the tier row.

## What it shows now

A row at the top chooses the denoiser: Off, Profiled, or Learned. Below
it are that mode's controls alone:

- Off: nothing.
- Profiled: Strength.
- Learned: the tier (fast, balanced, best, with no "off", which is the
  row above's), then Luma and Chroma.

The mode is read from the edit, never stored: a tier set is Learned
whatever the profiled switch says, else the profiled switch decides.
The edit schema is unchanged, so an old sidecar opens in the mode it
rendered in. Choosing Learned comes back at the last tier chosen, and
at balanced the first time; choosing a mode sets the other denoiser
off, so the edit says one thing.

Where the learned tiers rest (an X-Trans raw without its network, or a
card on the off-card record), Learned is greyed with the reason as its
tip. A tier already set, from a sync, keeps the section in Learned with
that tier alone on its row, and the row above leaves it. Try again sits
under the row in every mode, since it is what brings Learned back.

On a merge of ours, the learned tier is the one the frames are denoised
at when it is made again, the window's and never the edit's (§541), so
Learned there shows that tier and the button that makes it, and the
mode reads it from that tier.

## History

Choosing a mode moves two fields in one step. Such a step is named for
where it lands, "Learned denoise best" or "Denoise on", rather than the
section's bare name.
