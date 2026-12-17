# A switch on the Look section

LOOK was the one Develop section with an effect and no switch in its
header. It has one now, `look.enabled` in the edit, on by default, and
it works as Tint's does: off, the picture is as if no look were named,
and the table and its strength stay for when it goes on again.

**One question, asked in one place.** `LookLut::acting` names the table
the picture reads, or none while the section is off. `look_under`, which
the viewport and the export both resolve through, asks it first, so
neither can draw a look the other skips. The develop key, the reduced
develop's missing-look check, and a job's needs ask it too: a look
switched off is never reported missing, and a refit of its table remakes
no picture. A rename or a removal still reaches it, since the edit names
it.

**The sidecar.** The field is written only when off, so every sidecar,
preset, and develop key from before it is unchanged. An older build would
draw the look and drop the switch, so a look named and switched off holds
write level 28 (§724). Off with no look named holds none: there is
nothing to draw.

**The list while off.** It dims with the body, and its rows neither pick
nor preview; its groups still fold, which is the list's view and not the
picture's. What the section says of the chosen table (missing, made for
another curve, worth a refit) is not shown either: the look is off
because of the switch.

The list is put up again for its own reasons: unfolded, a group folded,
the curve changed, a develop or a fit landed. The edit in hand has the
switch and the strength only once the panel has rested, so
`show_looks_again` takes those two from the panel, and a switch flipped
just before is not put back.

**The resets.** The header's (§710) and the labelled button at the foot
of the body both put back no look, full strength, and the switch on.
