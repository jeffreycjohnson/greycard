# §905. The film's print matched at mid grey

The trial of the film simulation on real frames (§897) came out
between 0.6 stops under and a stop over our own render, frame by
frame. Upstream closes that gap with a meter: it reads the picture and
scales the frame before the film. We ported the meter and do not use
it.

## The meter, ported

`greycard-film`'s `exposure` module holds upstream's
`measure_autoexposure_ev` with its seven patterns (center weighted by
default: a Gaussian of 0.2 of the long edge, the reading placed at
0.184) and the 256-pixel preview it reads, which reproduces
scikit-image's resize: a Gaussian of (factor − 1)/2 with mirrored
edges cut at 4σ, then the nearest sample. It was checked against
upstream's source and the resize it calls, line by line; its test
values are worked by hand from the formulas. One departure: a reading
that is not a number gives 0 EV, where upstream's would black the
frame out.

## Why it is not the default

A frame in the editor has been metered already: the camera's baseline
and the user's Exposure place it. A meter on the picture would move
the brightness again whenever the crop or a mask moved, and Exposure
would no longer mean what it means everywhere else.

## The match

What differs between the two renders is where mid grey lands: upstream
prints a scene grey of 0.18 at a luminance of 0.174, about 0.6 stops
under our display curve's 0.2669. `match_grey` bisects the print
exposure (for a scanned slide, the film's exposure) until a neutral
0.18 renders at that value, on the path the caller renders with, and
returns the correction in stops as a `GreyFit`. The user's own
Exposure and print exposure are held out of the search and act on top
of it. A grey out of reach comes back at the limit, 8 stops, marked
not reached. The stock's curve and color are untouched. The target is
copied from `greycard-render`'s display curve, which this crate cannot
depend on; a test holds the copy to the formula.

On the trial's eight frames and four stocks the mean luminance against
our render went from −0.6 to +1.0 stops to −0.44 to +0.11, most within
0.15; the two dark outliers are night frames, where the film's toe is
darker.

## Two casts that are upstream's own

Yellow-greens go 15 to 26 degrees toward yellow on the negative
stocks, and Pro 400H's blacks print cyan on Crystal Archive. Both are
in upstream's reference renders, which the port meets. The first
follows the paper (13 degrees on Crystal Archive, 20 on Portra
Endura, 42 on Ultra Endura for the same patch); the second is Crystal
Archive's maximum density, and Portra Endura prints the same stock
near neutral. We decided Pro 400H prints on Portra Endura by default.

## The trial

`examples/trial.rs` renders a linear TIFF through a stock and writes a
JPEG; it is how the sheets were made. Its softness against our render
is the emulsion's scatter and the grain's last blur at upstream's
defaults, and its input has none of our capture sharpening.
