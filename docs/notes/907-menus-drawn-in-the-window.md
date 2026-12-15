# §907. Menus drawn in the window

Every dropdown and right-click menu is drawn by greycard in its own
window, in the style of its panels and popovers. Slint's
`ContextMenuArea` is the system's own menu on macOS and Windows, with
the system's font, colors, and check marks, and beside the dark panels
it looks out of place. This is part of the interface
rework in discussion 303.

**The parts** (`kit/menu.slint`). `PopMenu` is a card in the popovers'
manner (`Theme.surface`, `border-strong`, `radius-md`, a soft shadow).
Its rows are its children: `PopItem` (words, a check or an icon
before them, a muted key hint after them), `PopLine` (a rule between
groups), and `PopSub` (a row that opens a menu beside it). A menu is
written as Slint's `Menu` is, with rows behind `if` and `for`, and
opened with `menu.open(x, y)`. Every menu uses them: the frame menu and
its submenus, the tiles', roots', collections', and presets' menus,
recent folders, help, import, the Fit button's zooms, the white balance
presets, the masks' menus and the People parts, the filter's sort,
type, and column menus, the grid's archive and rejects menus, a text
field's Undo to Select All, and every `DropdownButton`.

Rows are 24 px (`MenuFit.row`), in the panel's `font-sm`. List-fed menus
are trimmed to the window height, and any menu still taller than the
window is capped to `MenuFit.window-height` minus top and bottom insets
inside a `Flickable` that scrolls with the wheel or keyboard focus
(`MenuState.see`).

**The keys.** A menu takes focus when it opens. Down reaches its first
enabled row, Up and Down move along enabled rows (skipping disabled ones
and stopping at the ends), Right or Return opens a submenu, Left closes
it, Return or Space activates an item, and Esc closes all menus.
Disabled rows also disable their `TouchArea` so hovering them does not
take focus. Because Slint gives a `FocusScope` no call to focus another,
rows locate neighbors by geometry (`MenuState.ask`), forwarding the
request in the same direction when a matched row is disabled. A row
records its menu ID (`MenuState.building`) so submenu rows stay separate
from their parent. A submenu opens after hovering its row for 200 ms,
and closes when keyboard navigation moves to another row in its parent.

**The pointer under a submenu.** Slint gives the pointer to the topmost
popup alone, so a menu's rows see nothing while one of its submenus is
up. Each menu's popup therefore covers the window, with its card drawn
inside, and the popup's backdrop catches what the menus under it would
have. A press outside every card shuts all the menus at once. A click
on a menu underneath goes to the row there (`MenuState.point`): a plain
row is picked, and a submenu row opens its submenu in place of the one
up. The pointer resting on a row underneath for 250 ms after its last
move does the same as hovering it, so a diagonal pass across rows on
the way into a submenu leaves it alone. To find the menu under the
pointer, each card records its place in the window by depth
(`MenuState.cards`). Before a row underneath takes the keys, Rust shuts
the menus above it at once (`MenuState.shut-above`): Slint gives a
closing popup's keys back to the row that opened it, and that row
would otherwise take them back from the new one.

**A pick shuts the menus first, from Rust** (`panel::pop_menu`). Slint
gives a closing popup's keys back to whatever had them when it opened.
A menu that shut after its pick would take the keys back from a sheet
the pick had opened (Move rejects, All archives...), and Return on the
sheet would answer nothing. So a pick asks Rust (`MenuState.shut-now`)
to close the menus at once, through Slint's popup list
(`WindowInner::close_popup`, the same list `side_buttons` reads for
`menu-up`), and only then does what it does. Rust closes the popups
opened from the first menu up, noted as each menu opens
(`MenuState.opening`), so a popover a menu sits in stays up. The closed
menus are held to the loop's next turn, since the row running its pick
may be one a `for` made, which goes with its menu. The window's 1 ms
hand-back of the keys after a pick (`menu-done`) leaves a menu opened
since alone (`MenuState.opened`).

**Placing.** A `PopMenu` has no size of its own. Outside a layout it
covers its parent, so `open`'s point is measured from the parent's top
left. Slint centers an element given a size and no place, which would
put the menu half its parent's size off. Inside a layout, where Slint
places it, the caller sizes it to nothing. Elements inside a popup
report `absolute-position` from the popup's corner, which for a popup
covering the window is the window's, so every card is placed in window
coordinates and kept inside the window. A submenu opens to the right of
its parent row when it fits within `MenuFit.window-width`, and to the
left of its parent menu otherwise. A menu inside a popover would be
placed from the popover's corner. None is today.

**A text field's menu.** `TextField` puts a `TouchArea` around its
`TextInput`. The text lets a right press go by, so the area takes it
and opens the field's menu at the pointer. The menu key, and Shift+F10
on Windows, open it at the field's corner, as they open a
`ContextMenuArea`. Slint takes the focus from the field for a popup
with a reason that keeps its selection, and gives it back the same
way, so Cut and Copy act on what was selected.

**Tests.** The rows are elements of ours, found by their type
(`PopItem`, `PopSub`) and said by their words: `testing::menu_entries`
and the menu walks read them so. A row is a list item in a list to a
screen reader, a checked one said as checked, as Slint 1.19's
`AccessibleRole` has no menu item. A test's key press runs what the key
put off (`testing::press`), and every test window installs the menus'
Rust (`testing::window`). `panel::pop_menu`'s tests open the saved
filters' dropdown and a text field's menu with pointer and keyboard
selection, tall-menu scrolling, left-flipping submenus at the right
edge, and skipping disabled rows with keyboard and pointer. The frame
menu's tests click and rest on rows under Rating's submenu, pass across
them without switching, and shut both menus with one click outside.
