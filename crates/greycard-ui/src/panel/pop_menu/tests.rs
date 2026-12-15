use i_slint_backend_testing::ElementHandle;
use slint::ComponentHandle;
use slint::platform::Key;

use std::rc::Rc;

use slint::platform::PointerEventButton;

use crate::filter::Saved;
use crate::i18n::text;
use crate::testing::{click_with, folder, press, settle, state_for, window};
use crate::{App, Shared};

/// The rows of the menus up, in order: the window's own, not a
/// system menu's, so they are found as any element is.
fn rows(app: &App) -> Vec<ElementHandle> {
    ElementHandle::find_by_element_type_name(app, "PopItem").collect()
}

fn row_words(app: &App) -> Vec<String> {
    rows(app)
        .iter()
        .map(|r| r.accessible_label().unwrap_or_default().to_string())
        .collect()
}

/// The Library filter's saved filters dropdown open over the grid,
/// with one filter saved beside No filter, which is on.
fn preset_menu() -> (App, Rc<Shared>) {
    let app = window(3);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = state_for(&app, folder(3));
    {
        let mut st = state.borrow_mut();
        let night = Saved {
            text: "night".into(),
            ..Saved::default()
        };
        crate::panel::filter_presets::saved(&mut st, &app, "Night shots", night);
    }
    app.set_grid_open(true);
    settle(&app);
    open_presets(&app);
    (app, state)
}

fn open_presets(app: &App) {
    ElementHandle::find_by_element_id(app, "FilterPresets::preset-drop")
        .next()
        .expect("the saved filters' dropdown")
        .invoke_accessible_default_action();
    settle(app);
}

#[test]
fn a_dropdown_opens_a_menu_drawn_in_the_window_with_its_choice_checked() {
    let (app, _state) = preset_menu();
    let words = row_words(&app);
    assert_eq!(words, [text("No filter"), "Night shots".into()]);
    let checked: Vec<bool> = rows(&app)
        .iter()
        .map(|r| r.accessible_checked().unwrap_or(false))
        .collect();
    assert_eq!(checked, [true, false], "the filter on show");
}

#[test]
fn a_rows_click_chooses_and_shuts_the_menu() {
    let (app, state) = preset_menu();
    let night = rows(&app)
        .into_iter()
        .find(|r| r.accessible_label().as_deref() == Some("Night shots"))
        .expect("Night shots");
    night.invoke_accessible_default_action();
    settle(&app);
    assert_eq!(state.borrow().views.filter.text, "night");
    assert!(rows(&app).is_empty(), "shut");
}

#[test]
fn down_and_return_choose_by_the_keys_and_esc_shuts() {
    let (app, state) = preset_menu();
    // Down to the first row, then to the second.
    press(&app, Key::DownArrow);
    settle(&app);
    press(&app, Key::DownArrow);
    settle(&app);
    press(&app, Key::Return);
    settle(&app);
    assert_eq!(state.borrow().views.filter.text, "night");
    assert!(rows(&app).is_empty(), "shut by the choice");

    open_presets(&app);
    assert_eq!(
        row_words(&app)[..2],
        [text("No filter"), "Night shots".into()],
        "open again"
    );
    press(&app, Key::Escape);
    settle(&app);
    assert!(rows(&app).is_empty(), "shut by Esc");
    assert_eq!(state.borrow().views.filter.text, "night", "nothing chosen");

    // UpArrow from initial menu focus jumps straight to the last row.
    open_presets(&app);
    press(&app, Key::UpArrow);
    settle(&app);
    press(&app, Key::Return);
    settle(&app);
    assert!(rows(&app).is_empty(), "shut by Up+Return");
    assert_eq!(state.borrow().views.filter.text, "night");
}

/// A submenu opens with Right, closes back to its parent row with Left,
/// and closes together with its parent on Esc.
#[test]
fn submenu_opens_with_right_closes_with_left_and_esc_closes_all() {
    let app = window(3);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (_state, _worker) = state_for(&app, folder(3));
    app.invoke_select(0);
    settle(&app);
    let (x, y) = crate::testing::strip_cell(&app, 1);
    click_with(&app, PointerEventButton::Right, x, y);
    settle(&app);
    let parent_count = rows(&app).len();
    assert!(parent_count > 0);
    let first_sub = ElementHandle::find_by_element_type_name(&app, "PopSub")
        .next()
        .expect("frame menu has a submenu");
    first_sub.invoke_accessible_default_action();
    settle(&app);
    assert!(
        rows(&app).len() > parent_count,
        "submenu rows added beside parent menu"
    );
    // Left closes the submenu while keeping the parent menu open.
    press(&app, Key::LeftArrow);
    settle(&app);
    assert_eq!(rows(&app).len(), parent_count, "submenu closed by Left");
    // Right reopens it from the focused parent submenu row, and Esc closes both.
    press(&app, Key::RightArrow);
    settle(&app);
    assert!(rows(&app).len() > parent_count, "submenu reopened by Right");
    press(&app, Key::Escape);
    settle(&app);
    assert!(rows(&app).is_empty(), "Esc closes submenu and parent menu");
}

/// A text field's right-click menu is drawn in the window too, and
/// the selection the field had is still there for Copy after a pick:
/// the menu's taking the keys does not clear it.
#[test]
fn a_text_fields_right_click_menu_keeps_its_selection() {
    let app = window(3);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (_state, _worker) = state_for(&app, folder(3));
    app.set_grid_open(true);
    app.set_filter_text_open(true);
    app.global::<crate::FilterState>().set_text("harbor".into());
    settle(&app);
    let field = ElementHandle::find_by_element_id(&app, "FilterBar::field")
        .find(|e| e.size().height > 0.0)
        .expect("the filter's field");
    let (at, size) = (field.absolute_position(), field.size());
    let right_click = || {
        click_with(
            &app,
            PointerEventButton::Right,
            at.x + size.width / 2.0,
            at.y + size.height / 2.0,
        );
        settle(&app);
    };
    right_click();
    let words = row_words(&app);
    assert_eq!(
        words,
        ["Undo", "Redo", "Cut", "Copy", "Paste", "Select All"].map(text),
        "the field's menu"
    );
    let copy_on = |app: &App| {
        rows(app)
            .iter()
            .find(|r| r.accessible_label().as_deref() == Some(text("Copy").as_str()))
            .and_then(|r| r.accessible_enabled())
            .expect("Copy")
    };
    assert!(!copy_on(&app), "nothing selected");
    // Select All, the sixth row, by the keys.
    for _ in 0..6 {
        press(&app, Key::DownArrow);
    }
    press(&app, Key::Return);
    settle(&app);
    assert!(rows(&app).is_empty(), "shut by the pick");
    right_click();
    assert!(copy_on(&app), "the field's words still selected");
    press(&app, Key::Escape);
    settle(&app);
    assert!(rows(&app).is_empty(), "shut by Esc");
}

fn point(app: &App, x: f32, y: f32) {
    app.window()
        .dispatch_event(slint::platform::WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(x, y),
        });
    slint::platform::update_timers_and_animations();
}

/// The menus' cards up, bottom first: their places in the window and
/// sizes. A menu's popup covers the window, so an element's place in
/// it is its place in the window.
fn cards(app: &App) -> Vec<(slint::LogicalPosition, slint::LogicalSize)> {
    ElementHandle::find_by_element_id(app, "PopMenu::card")
        .map(|c| (c.absolute_position(), c.size()))
        .collect()
}

fn row_middle(app: &App, label: &str) -> (f32, f32) {
    let row = ElementHandle::find_by_accessible_label(app, label)
        .find(|e| matches!(e.type_name().as_deref(), Some("PopItem" | "PopSub")))
        .unwrap_or_else(|| panic!("no {label:?} row"));
    let (at, size) = (row.absolute_position(), row.size());
    (at.x + size.width / 2.0, at.y + size.height / 2.0)
}

fn frame_menu(width: f32) -> (App, Rc<Shared>, Rc<crate::worker::Worker>) {
    let app = window(3);
    app.window().set_size(slint::LogicalSize::new(width, 950.0));
    let (state, worker) = state_for(&app, folder(3));
    app.invoke_select(0);
    settle(&app);
    let (x, y) = crate::testing::strip_cell(&app, 1);
    click_with(&app, PointerEventButton::Right, x, y);
    settle(&app);
    (app, state, worker)
}

#[test]
fn a_menu_taller_than_the_window_scrolls_to_the_row_the_keys_reach() {
    let app = window(3);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = state_for(&app, folder(3));
    {
        let mut st = state.borrow_mut();
        for i in 0..15 {
            let saved = Saved {
                text: format!("f{i:02}"),
                ..Saved::default()
            };
            crate::panel::filter_presets::saved(&mut st, &app, &format!("Filter {i:02}"), saved);
        }
    }
    app.set_grid_open(true);
    settle(&app);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 250.0));
    settle(&app);
    open_presets(&app);
    let [(at, size)] = cards(&app)[..] else {
        panic!("one menu up");
    };
    assert!(size.height <= 250.0 - 10.0 + 0.5, "cut: {size:?}");
    assert!(
        at.y >= 0.0 && at.y + size.height <= 250.5,
        "in the window: {at:?}"
    );
    // The search leaves out a row its menu's scroller hides.
    let last = |app: &App| {
        ElementHandle::find_by_accessible_label(app, "Filter 14")
            .next()
            .map(|row| (row.absolute_position().y, row.size().height))
    };
    assert_eq!(last(&app), None, "the last row starts out of view");

    press(&app, Key::UpArrow);
    let (top, high) = last(&app).expect("the last row in view");
    assert!(
        top >= at.y && top + high <= at.y + size.height + 0.5,
        "the last row scrolled into view: {top} + {high} in {at:?} {size:?}"
    );
    press(&app, Key::Return);
    settle(&app);
    assert_eq!(state.borrow().views.filter.text, "f14");
}

#[test]
fn a_submenu_opens_to_the_left_at_the_windows_right_edge() {
    for (width, right) in [(1500.0, true), (560.0, false)] {
        let (app, _state, _worker) = frame_menu(width);
        ElementHandle::find_by_element_type_name(&app, "PopSub")
            .next()
            .expect("frame menu has a submenu")
            .invoke_accessible_default_action();
        settle(&app);
        let [(menu_at, menu), (sub_at, sub)] = cards(&app)[..] else {
            panic!("a menu and its submenu up");
        };
        assert!(sub_at.x + sub.width <= width + 0.5, "in the window");
        if right {
            assert!(
                (sub_at.x - (menu_at.x + menu.width - 2.0)).abs() < 0.5,
                "right of the menu at {width}: {menu_at:?} {menu:?}, {sub_at:?} {sub:?}"
            );
        } else {
            assert!(
                (sub_at.x + sub.width - (menu_at.x + 2.0)).abs() < 0.5,
                "left of the menu at {width}: {menu_at:?} {menu:?}, {sub_at:?} {sub:?}"
            );
        }
    }
}

fn field_menu() -> (App, Rc<Shared>, Rc<crate::worker::Worker>) {
    let app = window(3);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, worker) = state_for(&app, folder(3));
    app.set_grid_open(true);
    app.set_filter_text_open(true);
    app.global::<crate::FilterState>().set_text("harbor".into());
    settle(&app);
    open_field_menu(&app);
    (app, state, worker)
}

fn open_field_menu(app: &App) {
    let field = ElementHandle::find_by_element_id(app, "FilterBar::field")
        .find(|e| e.size().height > 0.0)
        .expect("the filter's field");
    let (at, size) = (field.absolute_position(), field.size());
    click_with(
        app,
        PointerEventButton::Right,
        at.x + size.width / 2.0,
        at.y + size.height / 2.0,
    );
    settle(app);
}

fn copy_on(app: &App) -> bool {
    rows(app)
        .iter()
        .find(|r| r.accessible_label().as_deref() == Some(text("Copy").as_str()))
        .and_then(|r| r.accessible_enabled())
        .expect("Copy")
}

#[test]
fn the_keys_pass_over_rows_that_are_off() {
    let (app, _state, _worker) = field_menu();
    assert!(!copy_on(&app), "Cut and Copy off");
    // Undo, Redo, Paste, Select All.
    for _ in 0..4 {
        press(&app, Key::DownArrow);
    }
    press(&app, Key::Return);
    settle(&app);
    open_field_menu(&app);
    assert!(copy_on(&app), "Select All picked");
    press(&app, Key::Escape);
    settle(&app);

    let (app, _state, _worker) = field_menu();
    // Select All, Paste, Redo, Undo, and Undo again: none above it.
    for _ in 0..5 {
        press(&app, Key::UpArrow);
    }
    // Redo, Paste, Select All.
    for _ in 0..3 {
        press(&app, Key::DownArrow);
    }
    press(&app, Key::Return);
    settle(&app);
    open_field_menu(&app);
    assert!(copy_on(&app), "Select All picked");
}

#[test]
fn the_pointer_on_a_row_that_is_off_does_not_take_the_keys() {
    let (app, _state, _worker) = field_menu();
    press(&app, Key::DownArrow);
    let (x, y) = row_middle(&app, &text("Cut"));
    point(&app, x, y);
    // From Undo: Redo, then Paste, which with nothing copied does
    // nothing. From Cut it would be Paste, then Select All.
    press(&app, Key::DownArrow);
    press(&app, Key::DownArrow);
    press(&app, Key::Return);
    settle(&app);
    open_field_menu(&app);
    assert!(!copy_on(&app), "Select All not picked");
}

/// The `changed` handlers a pass-on sets off, each a turn of the loop:
/// the row's, then the shut submenu's.
fn turns() {
    for _ in 0..3 {
        slint::platform::update_timers_and_animations();
    }
}

fn left_click(app: &App, (x, y): (f32, f32)) {
    click_with(app, PointerEventButton::Left, x, y);
    turns();
}

fn wait(ms: u64) {
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(ms));
    turns();
}

fn has_row(app: &App, label: &str) -> bool {
    row_words(app).iter().any(|w| w == label)
}

/// The frame menu with Rating's submenu opened by a click.
fn rating_open() -> (App, Rc<Shared>, Rc<crate::worker::Worker>) {
    let (app, state, worker) = frame_menu(1500.0);
    left_click(&app, row_middle(&app, &text("Rating")));
    assert!(has_row(&app, &text("No stars")), "Rating's submenu up");
    (app, state, worker)
}

#[test]
fn a_click_on_another_row_under_a_submenu_opens_its_submenu() {
    let (app, _state, _worker) = rating_open();
    left_click(&app, row_middle(&app, &text("Label")));
    assert!(has_row(&app, &text("Red")), "Label's submenu up");
    assert!(!has_row(&app, &text("No stars")), "Rating's shut");
    assert_eq!(cards(&app).len(), 2);
}

#[test]
fn a_click_on_a_row_under_a_submenu_picks_it() {
    let (app, _state, _worker) = rating_open();
    left_click(&app, row_middle(&app, &text("Pick")));
    settle(&app);
    assert!(rows(&app).is_empty(), "picked and shut");
}

#[test]
fn a_rest_on_another_row_under_a_submenu_switches_and_a_pass_does_not() {
    let (app, _state, _worker) = rating_open();
    // On the way to the submenu, slowly across Pick.
    let pick = row_middle(&app, &text("Pick"));
    for step in 0..4 {
        point(&app, pick.0 + step as f32 * 10.0, pick.1);
        wait(100);
    }
    assert!(
        has_row(&app, &text("No stars")),
        "nothing switched on the way"
    );
    let star = row_middle(&app, &text("No stars"));
    point(&app, star.0, star.1);
    wait(400);
    assert!(has_row(&app, &text("No stars")), "Rating's still up");

    let label = row_middle(&app, &text("Label"));
    point(&app, label.0, label.1);
    wait(400);
    assert!(has_row(&app, &text("Red")), "Label's submenu up");
    assert!(!has_row(&app, &text("No stars")), "Rating's shut");
}

#[test]
fn a_click_outside_the_menus_shuts_them_all() {
    let (app, _state, _worker) = rating_open();
    let [(menu_at, menu), (sub_at, sub)] = cards(&app)[..] else {
        panic!("a menu and its submenu up");
    };
    let x = sub_at.x.max(menu_at.x) + sub.width.max(menu.width) + 20.0;
    let y = menu_at.y + 10.0;
    assert!(x < 1500.0, "room right of the menus");
    left_click(&app, (x, y));
    assert!(rows(&app).is_empty(), "both shut");
}
