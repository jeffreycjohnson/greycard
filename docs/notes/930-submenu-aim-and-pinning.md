# §930. Submenu aiming corridor, delays, and pinning

§907 handled pointer movement under an open submenu with a single rule:
rows in the parent menu ignored the pointer until it rested for 250 ms.
That kept diagonal moves toward a submenu from switching rows on the
way, but it delayed parent-row highlighting on every other move, ignored
continuous movement along the parent menu, and closed the submenu with
no grace period once another row took over.

This note replaces the flat 250 ms rest with three rules, as part of the
interface rework in discussion 303. The §907 popup structure is
unchanged: each menu popup covers the window, and a submenu's backdrop
intercepts pointer events over underlying menus.

**Aiming corridor.** The submenu backdrop records the previous pointer
position. A move is considered aimed at the submenu when it moves closer
to the submenu card's near vertical edge and lands inside the triangle
from the previous point to that edge's top and bottom corners, padded by
half a row height on each end (`MenuSizes.aims`). Computing the triangle
from the previous sample on every move tolerates curved paths without
tracking which row the pointer left. Reading the submenu card's window
rectangle (`MenuState.cards`) handles both right-opening and
left-flipped submenus automatically. Aiming moves ignore crossed rows;
pausing inside the corridor for 300 ms falls through and highlights the
row underneath.

**Immediate highlight.** Non-aiming moves over an underlying menu
highlight the hovered row immediately (`MenuState.warm`, `hot`) without
taking keyboard focus yet: Slint returns focus to the opening row when a
popup closes, so focus transfers only when the submenu actually closes,
as in §907. Moving onto the submenu card, moving outside every menu, or
closing the submenu clears the highlight (`MenuState.cool`).

**Open and close delays.** Hovering a submenu row still opens its
submenu after 200 ms, including under another open submenu, where it
replaces the previous one. Moving to a sibling row starts a 300 ms close
grace period on the open submenu's row; moving back onto the submenu
card or its parent row cancels the close. The grace timer fires once per
hovered position so resting on a disabled row or separator does not
loop, and a close-grace handoff onto a sibling submenu row focuses that
row without bypassing its 200 ms hover delay. Moving outside every menu
clears the highlight and leaves the submenu open.

**Click-to-pin.** Opening a submenu by click, Right, or Return pins it,
and clicking the row of a hover-opened submenu pins it as well. A pinned
submenu stays open on hover-out and blocks hover-opening sibling
submenus. Parent rows still highlight on hover, and clicking another row
ends the pin (activating a plain row or opening and pinning another
submenu). Clicking the pinned row again leaves it open so a double-click
does not toggle it shut. Left, Esc, and selecting an item behave as
before. Pins are stored per depth by submenu ID (`MenuState.pins`) so a
closing submenu does not clear a replacement's pin, and are reset when a
root menu opens.

**Unchanged.** Disabled rows under an open submenu are ignored on hover
and click. Clicking an enabled parent row under a submenu acts
immediately.

**Tests.** `panel::pop_menu` tests drive simulated pointer moves and the
mock clock to verify: diagonal/horizontal passes toward right- and
left-flipped submenus (and away from them); pausing mid-corridor (300 ms
aim timeout plus 300 ms close grace); close grace cancellation on
returning to the submenu or its parent row; close-grace handoff onto a
sibling submenu row without bypassing its 200 ms open delay; click,
hover-then-click, and keyboard pinning; double-clicking a pinned row;
transferring the pin by clicking another submenu row; and resetting pin
state after closing a pinned menu with Esc.
