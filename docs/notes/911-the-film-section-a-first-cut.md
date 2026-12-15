# §911. The Film section, a first cut

The film simulation (§878, §886, §897, §905) had a model and no way
to use it. This is the first cut of the way: a section in the Develop
panel and a stage in the develop, built to be tried and changed.

## In the edit

`Edit.film` holds a switch, the negative's and the paper's ids, the
print exposure in stops over a recorded base, and switches for the
halation and the grain. The default is off with no stocks named, and
a default film writes nothing, so no sidecar changes until a film is
set. An edit with a film away from its default holds schema level 21:
a build that does not know the film opens it read-only and keeps it.

Presets, paste, sync, the section's reset, and history carry the film
whole. The fitted curve sections drop it, as they drop what reads the
picture, and an XMP or a Lightroom import says nothing of it.

## In the develop

The film is `Stage::Film`, the last step, after the kept developed
picture, on a raw alone. It renders through `greycard-film`'s folded
path on the CPU at the develop's own size, the spatial passes sized
in microns on a 35 mm frame, so a viewport at any zoom and an export
at any size see one print. A device run ahead of it is read back.

The stage hands the finish `Source::Film`: the display curve, AgX,
the profile's tone curve, and the look table do not run over a print.
The Exposure is spent once, on the negative, so the finish's baseline
is minus the Exposure. The other Light sliders, the masks, and black
and white act on the print, as they do on a camera's JPEG.

With the film off, or on with no stocks named, the step list, the
develop's key, and the output are what they were: the key gains
`film-1` only where the film acts.

## The pack

The pack is read once from the user's cache
(`greycard_film::Store::user`), every file checked against the build's
pinned entry. Nothing fetches it. Without it the section is not drawn,
and a develop of an edit that names a film leaves the film out and
says so in the log. A stock the pack lacks is kept by name and written
back.

Models come from one cache shared by the worker and the reduced
develops, and each pairing's grey match (§905) is kept beside it and
made on the render's own parts, so a slider builds neither again.

## The section

FILM sits after LIGHT: the switch, Negative (the color negatives the
pack has a light for), Paper, Exposure from three stops under to three
over, Halation, and Grain. The base is recorded at the first change
and at a change of either stock. The couplers, the glare, the
scanner's unsharp mask, the 33-point tables, and the 35 mm frame are
fixed. Slides are not offered.

## What it costs, and what is left

A 24 MP frame prints in about 3.3 s on 32 threads. The render cannot
be stopped once begun, so a newer edit waits on it, and the grid's
edited pictures each pay for a print at their own size. The grey
match of a newly picked pair runs on the window's thread. These, a
film carried by a preset to a machine with no pack, and the tests
that pass over themselves where there is no pack are on the backlog,
to be done before a release has the section.
