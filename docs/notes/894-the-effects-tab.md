# §894. The Effects tab

Develop's Edit tab had grown to hold everything that is not a mask or a
retouch, and its tail was a run of sections that do not correct a
picture but dress it: the Vignette, the Grain, the three ways light
spreads (§874), and the Lens blur (§875). They are now a tool of their
own, **Effects**, after Retouch in the tool strip and on Shift+E, with
the sections VIGNETTE, GRAIN, BLOOM, HALATION, DIFFUSION, and LENS BLUR.
The Edit tab ends at Detail and the output sharpening, which is where a
correction ends.

**One switch an effect.** The EFFECTS section had one switch over
Bloom, Halation, and Diffusion, and three sliders' worth of each under
it. As three sections each needs its own, so each effect carries its own
`enabled` and the one over all three is gone. An edit written while
the one switch stood is read as it rendered: where the switch was off,
each of the three is off and keeps its settings. The one switch never
shipped in a release, so the step is taken within the current schema
version and the old field is not written back.

**History, presets, and copy.** The history names Bloom, Halation, and
Diffusion as sections of their own, and a preset or a copied set of
settings picks each alone. A preset that names the old `effects`
section still loads: the name stands for the three.

**The keys.** Shift+E opens the tab and goes back, as the other tools'
keys do, and the period key's walk down the Edit tab now ends at the
output sharpening's Threshold.

The tab's name, its key, and the sections' words are provisional until
they are signed off with the rest of §874's and §875's.
