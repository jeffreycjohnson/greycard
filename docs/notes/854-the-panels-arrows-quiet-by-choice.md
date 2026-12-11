# §854. The panels' arrows quiet by choice

A panel put away by its own key (F6, F7, F8) leaves its arrow on the
picture's edge, and a showing panel has one against its own edge;
with all three away, after Tab, the arrows are quiet: drawn only while
the pointer is over them (`EdgeArrow`'s `quiet`). Asked for: the same
at all times, so the picture is as clear with the panels out or one of
them away as with all three away.

## The setting

**Hide panel arrows until hovered**, in Settings, Interface, under
WORKSPACE, off by default so nothing changes for who does not ask for
it. On, every arrow is quiet, its panel showing or put away; the old
rule, all three away, still holds besides it. Each arrow's `quiet`
binding takes one more term, `quiet-arrows`, so the quiet look is
still `EdgeArrow`'s alone and there is no second way of hiding an
arrow.

First made for a put-away panel's arrow alone, on the thought that a
showing panel's arrow is how a user learns the panel can be put away;
widened before it shipped, at the asker's word, to every arrow. Who
turns it on has found the arrows already, and the keys and the View
menu still put the panels away.

Being a binding on the switch and the panes' state, it has no order to
get wrong: F6 then Tab, Tab then F8 to bring one back, or the switch
flipped with panels away, each shows the arrows the state calls for on
the next frame. Full screen does not touch the panes, so it does not
touch the arrows. Over the grid the left pane's arrow follows the
switch too; the lightbox already had it quiet.

A quiet arrow keeps its place and its pointer area (`TipArea`), so the
pointer over it draws it and a click puts its panel away or brings it
back: a panel cannot be lost behind its own arrow.

Kept as `quiet_arrows` in settings.json, written as the switch is
flipped, as One section open at a time is.

## No key for it

darktable toggles its panels' arrows with B, which greycard gives to
collections. None is bound: the switch is a standing preference, not
something flipped while working.
