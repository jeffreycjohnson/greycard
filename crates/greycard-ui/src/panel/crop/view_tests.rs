//! The view across a change of the picture's geometry: a frame zoomed
//! in keeps the picture point under the viewport's center and its zoom
//! while the Angle, the level, a keystone, the aspect, a quarter turn,
//! or a mirror changes the frame it is drawn in.

use std::rc::Rc;

use crate::App;
use crate::panel::viewport::OnShow;
use slint::ComponentHandle;

/// The frame's develop, as wide as a 24 MP raw's.
const SIZE: (u32, u32) = (6000, 4000);

/// A frame open and developed in a window the size of a laptop's,
/// laid out as the render lays it.
fn developed() -> (App, Rc<crate::Shared>, Rc<crate::worker::Worker>) {
    let app = crate::testing::window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    land(&app, &state, SIZE);
    state.borrow_mut().develop.base_white = Some(crate::worker::WhiteBase::IDENTITY);
    lay_out(&app, &state);
    (app, state, worker)
}

/// The open frame's develop of `size` landing.
fn land(app: &App, state: &Rc<crate::Shared>, size: (u32, u32)) {
    land_at(app, state, size, 0);
}

/// The open frame's develop of `size` landing, made at the frame's
/// own `turn`.
fn land_at(app: &App, state: &Rc<crate::Shared>, size: (u32, u32), turn: u8) {
    let generation = state.borrow().develop.generation;
    crate::panel::deliver::deliver(
        app,
        crate::worker::Outcome::Developed {
            generation,
            turn,
            kind: crate::finish::Source::SCENE,
            image: crate::worker::Developed::Halves(std::sync::Arc::new(crate::worker::Halves {
                width: size.0,
                height: size.1,
                pixels: Vec::new(),
            })),
            guide: std::sync::Arc::new(crate::finish::Guide::NONE),
            planes: None,
            white: crate::worker::WhiteBase::IDENTITY,
            seconds: 0.1,
            sharpen: None,
            sources: Vec::new(),
            learned: crate::worker::LearnedReport::Off,
            fills: crate::worker::FillReport::default(),
            settles: false,
        },
    );
}

/// The render's own layout of the frame on show, as each frame draws
/// it, without a GPU.
fn lay_out(app: &App, state: &Rc<crate::Shared>) -> OnShow {
    let mut st = state.borrow_mut();
    crate::panel::startup::land_pending(&mut st, app);
    let panel = crate::panel::edit::read_edit(app, &st.develop.edit, st.develop.target);
    let edit = crate::panel::startup::view_edit(&st, &panel);
    crate::panel::viewport::frame_on_show(&mut st, app, &edit, &panel)
}

/// The zoom, and the source pixel under the viewport's center, once
/// the render has laid the frame out.
fn view(app: &App, state: &Rc<crate::Shared>) -> (f32, (f32, f32)) {
    let shown = lay_out(app, state);
    let st = state.borrow();
    let panel = crate::panel::edit::read_edit(app, &st.develop.edit, st.develop.target);
    let geometry = crate::panel::startup::view_edit(&st, &panel).geometry;
    let (cx, cy) = st.develop.center;
    let plane = (shown.frame.origin.0 + cx, shown.frame.origin.1 + cy);
    let (sw, sh) = shown.source;
    (st.develop.zoom, geometry.to_source(plane, sw, sh))
}

/// Zoomed to `zoom` and panned to the source pixel `at`, which lies
/// off the middle, as a pan leaves the view.
fn zoom_to(app: &App, state: &Rc<crate::Shared>, zoom: f32, at: (f32, f32)) {
    let shown = lay_out(app, state);
    let mut st = state.borrow_mut();
    let panel = crate::panel::edit::read_edit(app, &st.develop.edit, st.develop.target);
    let geometry = crate::panel::startup::view_edit(&st, &panel).geometry;
    let (sw, sh) = shown.source;
    let plane = geometry.to_plane(at, sw, sh);
    st.develop.zoom = zoom;
    st.develop.center = (
        plane.0 - shown.frame.origin.0,
        plane.1 - shown.frame.origin.1,
    );
}

/// The panel slider with the element id `id`, at its handle's middle.
fn slider_middle(app: &App, id: &str) -> (f32, f32, f32) {
    let (at, size) = crate::testing::by_id(app, id);
    let from = at.x + app.global::<crate::LabelColumn>().get_width();
    let to = at.x + size.width - 60.0;
    ((from + to) / 2.0, at.y + size.height / 2.0, to - from)
}

/// The slider pressed at its handle and dragged right a few steps,
/// each step laid out as the render would, as a hand drags it.
fn drag_slider(app: &App, state: &Rc<crate::Shared>, id: &str, value: fn(&App) -> f32) {
    use slint::platform::{PointerEventButton, WindowEvent};
    let (x, y, track) = slider_middle(app, id);
    let before = value(app);
    let at = |x: f32| slint::LogicalPosition::new(x, y);
    let button = PointerEventButton::Left;
    app.window()
        .dispatch_event(WindowEvent::PointerMoved { position: at(x) });
    app.window().dispatch_event(WindowEvent::PointerPressed {
        position: at(x),
        button,
    });
    for step in 1..=6 {
        let x = x + step as f32 * track / 150.0;
        app.window()
            .dispatch_event(WindowEvent::PointerMoved { position: at(x) });
        lay_out(app, state);
    }
    app.window().dispatch_event(WindowEvent::PointerReleased {
        position: at(x + 6.0 * track / 150.0),
        button,
    });
    assert!(value(app) > before, "{id}: the drag set it");
}

/// The Angle's value field, typed into: `text` and Enter.
fn type_angle(app: &App, text: &str) {
    use i_slint_backend_testing::ElementHandle;
    let (at, size) = crate::testing::by_id(app, "RotateSection::angle");
    let field = ElementHandle::find_by_element_id(app, "EditSlider::field")
        .find(|f| {
            let p = f.absolute_position();
            p.y >= at.y && p.y <= at.y + size.height && p.x >= at.x && p.x <= at.x + size.width
        })
        .expect("the Angle's value field");
    let (p, s) = (field.absolute_position(), field.size());
    crate::testing::click(app, p.x + s.width / 2.0, p.y + s.height / 2.0);
    for _ in 0..8 {
        crate::testing::press(app, slint::platform::Key::Backspace);
    }
    crate::testing::type_text(app, text);
    crate::testing::press(app, slint::platform::Key::Return);
}

/// Each way a geometry is changed on the Crop tab.
#[derive(Clone, Copy, Debug)]
enum Act {
    Drag,
    Typed,
    Level,
    Vertical,
    Horizontal,
    Aspect,
    Turn,
    Flip,
}

const ACTS: [Act; 8] = [
    Act::Drag,
    Act::Typed,
    Act::Level,
    Act::Vertical,
    Act::Horizontal,
    Act::Aspect,
    Act::Turn,
    Act::Flip,
];

fn act(app: &App, state: &Rc<crate::Shared>, act: Act) {
    match act {
        Act::Drag => drag_slider(app, state, "RotateSection::angle", App::get_geo_angle),
        Act::Typed => {
            type_angle(app, "4");
            assert_eq!(app.get_geo_angle(), 4.0, "the angle typed");
        }
        // A line drawn 3° up from the left, leveled.
        Act::Level => {
            app.invoke_level_end(0.0, 0.0, 500.0, -500.0 * 3f32.to_radians().tan());
            assert!((app.get_geo_angle() + 3.0).abs() < 1e-3, "leveled");
        }
        Act::Vertical => drag_slider(
            app,
            state,
            "PerspectiveSection::vertical",
            App::get_geo_vertical,
        ),
        Act::Horizontal => drag_slider(
            app,
            state,
            "PerspectiveSection::horizontal",
            App::get_geo_horizontal,
        ),
        Act::Aspect => {
            app.set_aspect_name("1:1".into());
            app.invoke_geometry_changed();
        }
        Act::Turn => app.invoke_geometry_turned(1),
        Act::Flip => app.invoke_geometry_flipped(false),
    }
}

/// A source pixel well off the middle, and well inside the picture
/// under every act's geometry.
const AT: (f32, f32) = (3900.0, 1500.0);

fn close(a: (f32, f32), b: (f32, f32)) -> bool {
    (a.0 - b.0).abs() < 1.0 && (a.1 - b.1).abs() < 1.0
}

/// The Crop tab, zoomed in and panned off the middle: each act keeps
/// the zoom and the picture point under the viewport's center, at
/// 1:1, 2:1 and 4:1, with the crop shown as the edit frames it and
/// with the Crop button's whole frame. It went back to the middle at
/// every change of the frame's size.
#[test]
fn a_geometry_changed_while_zoomed_keeps_the_point_in_the_middle() {
    for cropping in [false, true] {
        for zoom in [1.0, 2.0, 4.0] {
            for which in ACTS {
                let (app, state, _worker) = developed();
                app.set_panel_tab("Crop".into());
                if cropping {
                    app.set_crop_mode(true);
                    app.invoke_crop_toggled();
                }
                zoom_to(&app, &state, zoom, AT);
                let before = view(&app, &state);
                assert!(close(before.1, AT), "zoomed to {AT:?}: {before:?}");
                act(&app, &state, which);
                let after = view(&app, &state);
                assert_eq!(
                    after.0, zoom,
                    "{which:?} at {zoom} (cropping {cropping}): the zoom"
                );
                assert!(
                    close(after.1, AT),
                    "{which:?} at {zoom} (cropping {cropping}): {:?} under the middle, not {AT:?}",
                    after.1
                );
            }
        }
    }
}

/// Clicking the Crop tab changes nothing of the view; the Crop button
/// shows the whole frame, fitted, as the guide says.
#[test]
fn the_crop_tab_keeps_the_view_and_the_crop_button_fits() {
    let (app, state, _worker) = developed();
    zoom_to(&app, &state, 2.0, AT);
    app.set_panel_tab("Crop".into());
    app.invoke_tab_changed("Crop".into());
    let (zoom, at) = view(&app, &state);
    assert_eq!(zoom, 2.0);
    assert!(close(at, AT), "{at:?}");
    app.set_crop_mode(true);
    app.invoke_crop_toggled();
    assert_eq!(view(&app, &state).0, 0.0, "the Crop button fits");
}

/// A point the new frame no longer holds stays at its edge, not the
/// middle: a point at the right edge of a crop of the whole frame,
/// turned until the refit pulls the crop in past it.
#[test]
fn a_point_the_new_frame_leaves_out_is_held_at_its_edge() {
    let (app, state, _worker) = developed();
    app.set_panel_tab("Crop".into());
    // The whole frame cropped, as a drag of a corner to the edge
    // leaves it: a refit at any angle pulls it in from every side.
    crate::panel::crop::set_crop(
        &app,
        Some(crate::Crop {
            x: 0.0,
            y: 0.0,
            w: 1.0,
            h: 1.0,
        }),
    );
    app.invoke_view_changed();
    let near_edge = (5990.0, 2000.0);
    zoom_to(&app, &state, 2.0, near_edge);
    app.set_geo_angle(10.0);
    app.invoke_geometry_changed();
    let shown = lay_out(&app, &state);
    let st = state.borrow();
    let (cx, cy) = st.develop.center;
    assert_eq!(st.develop.zoom, 2.0);
    assert!(
        (cx - shown.frame.size.0).abs() < 1.0,
        "held at the right edge: {cx} of {}",
        shown.frame.size.0
    );
    assert!((0.0..=shown.frame.size.1).contains(&cy), "{cy}");
}

/// At fit nothing moves: a geometry changed on a fitted frame leaves
/// it fitted and in the middle.
#[test]
fn a_geometry_changed_at_fit_stays_fitted_in_the_middle() {
    for which in ACTS {
        let (app, state, _worker) = developed();
        app.set_panel_tab("Crop".into());
        act(&app, &state, which);
        let shown = lay_out(&app, &state);
        let st = state.borrow();
        assert_eq!(st.develop.zoom, 0.0, "{which:?}");
        let (cx, cy) = st.develop.center;
        assert!(
            (cx - shown.frame.size.0 / 2.0).abs() < 0.5
                && (cy - shown.frame.size.1 / 2.0).abs() < 0.5,
            "{which:?}: ({cx}, {cy}) in a frame of {:?}",
            shown.frame.size
        );
    }
}

/// A history row hovered while zoomed shows its own geometry about
/// the same point, and the view after it is the view before: the
/// frame laid out under the row's geometry is not read as a change of
/// the panel's.
#[test]
fn a_peek_at_another_geometry_gives_the_view_back() {
    let (app, state, _worker) = developed();
    zoom_to(&app, &state, 2.0, AT);
    let before = view(&app, &state);
    let mut turned = {
        let st = state.borrow();
        crate::panel::edit::read_edit(&app, &st.develop.edit, st.develop.target)
    };
    turned.geometry.angle = 8.0;
    crate::panel::history::peek(&mut state.borrow_mut(), &app, Some(turned), "a step");
    let peeked = view(&app, &state);
    assert!(
        close(peeked.1, AT),
        "the row about the same point: {peeked:?}"
    );
    crate::panel::history::peek(&mut state.borrow_mut(), &app, None, "");
    let after = view(&app, &state);
    assert_eq!(after.0, before.0);
    assert!(close(after.1, AT), "the view back: {after:?}");
}

/// A develop of the same size landing, as a lens correction switched
/// on or off lands, leaves a zoomed view where it was.
#[test]
fn a_develop_of_the_same_size_keeps_the_view() {
    let (app, state, _worker) = developed();
    zoom_to(&app, &state, 4.0, AT);
    let center = {
        lay_out(&app, &state);
        state.borrow().develop.center
    };
    land(&app, &state, SIZE);
    lay_out(&app, &state);
    let st = state.borrow();
    assert_eq!((st.develop.zoom, st.develop.center), (4.0, center));
}

/// Whether the view's center is the middle of the frame laid out.
fn in_the_middle(state: &Rc<crate::Shared>, shown: &OnShow) -> bool {
    let (cx, cy) = state.borrow().develop.center;
    (cx - shown.frame.size.0 / 2.0).abs() < 0.5 && (cy - shown.frame.size.1 / 2.0).abs() < 0.5
}

/// At fit, a crop in a corner turned until it refits: the picture
/// fitted stays in the middle of the new frame, not carried to the
/// corner's point.
#[test]
fn a_corner_crop_turned_at_fit_stays_in_the_middle() {
    let (app, state, _worker) = developed();
    app.set_panel_tab("Crop".into());
    crate::panel::crop::set_crop(
        &app,
        Some(crate::Crop {
            x: 0.0,
            y: 0.0,
            w: 0.3,
            h: 0.3,
        }),
    );
    app.invoke_view_changed();
    lay_out(&app, &state);
    app.set_geo_angle(20.0);
    app.invoke_geometry_changed();
    let shown = lay_out(&app, &state);
    assert_eq!(state.borrow().develop.zoom, 0.0);
    assert!(
        in_the_middle(&state, &shown),
        "{:?} in {:?}",
        state.borrow().develop.center,
        shown.frame.size
    );
}

/// Mocked time past the save's interval, so the next change is a step
/// of its own in the history.
fn past_the_save() {
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(
        crate::panel::edit::SAVE_MS + 100,
    ));
}

/// Undo and redo across an angle change, zoomed in: the same point
/// stays in the middle both ways.
#[test]
fn undo_and_redo_of_an_angle_keep_the_point() {
    let (app, state, _worker) = developed();
    app.set_panel_tab("Crop".into());
    past_the_save();
    app.set_geo_angle(10.0);
    app.invoke_geometry_changed();
    past_the_save();
    lay_out(&app, &state);
    zoom_to(&app, &state, 2.0, AT);
    assert!(close(view(&app, &state).1, AT));
    app.invoke_undo();
    assert_eq!(app.get_geo_angle(), 0.0, "undone");
    let after = view(&app, &state);
    assert_eq!(after.0, 2.0);
    assert!(close(after.1, AT), "undo: {after:?}");
    app.invoke_redo();
    assert_eq!(app.get_geo_angle(), 10.0, "redone");
    let after = view(&app, &state);
    assert!(close(after.1, AT), "redo: {after:?}");
}

/// Two frames of one size, the second under another geometry, shown
/// with the zoom and the view's size left as they were: the view is
/// laid out as a new frame's, never carried through the first frame's
/// geometry.
#[test]
fn another_frame_is_never_carried_through_the_last_ones_geometry() {
    let app = crate::testing::window(2);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    app.invoke_select(0);
    land(&app, &state, SIZE);
    state.borrow_mut().develop.base_white = Some(crate::worker::WhiteBase::IDENTITY);
    lay_out(&app, &state);
    zoom_to(&app, &state, 2.0, AT);
    lay_out(&app, &state);
    let kept = {
        let st = state.borrow();
        (st.develop.image_size, st.develop.center)
    };
    app.invoke_select(1);
    land(&app, &state, SIZE);
    app.set_geo_angle(10.0);
    app.invoke_geometry_changed();
    {
        // A way to the frame that leaves the zoom and the size set.
        let mut st = state.borrow_mut();
        st.develop.zoom = 2.0;
        (st.develop.image_size, st.develop.center) = kept;
    }
    let shown = lay_out(&app, &state);
    assert_eq!(
        state.borrow().develop.shown_turn.map(|s| s.0),
        Some(1),
        "the second's develop is drawn"
    );
    assert!(
        in_the_middle(&state, &shown),
        "centered as a new frame: {:?} in {:?}",
        state.borrow().develop.center,
        shown.frame.size
    );
}

/// `p`, a point of the develop at no turn of its own, on the develop
/// turned `quarters` quarter turns clockwise, as the frame's own Turn
/// right turns it.
fn turned_at((x, y): (f32, f32), quarters: i32) -> (f32, f32) {
    let (w, h) = (SIZE.0 as f32, SIZE.1 as f32);
    match quarters.rem_euclid(4) {
        1 => (h - y, x),
        2 => (w - x, h - y),
        3 => (y, w - x),
        _ => (x, y),
    }
}

/// What the frame carries before it is zoomed into and turned.
#[derive(Clone, Copy, Debug)]
enum Under {
    Nothing,
    /// A crop about the point, small enough that a turn the wrong way
    /// round would leave the point out of it.
    Crop,
    Angle,
    /// Mirrored, with a keystone: an odd turn of the frame takes the
    /// mirrored edit a half turn more (`under_turned_source`).
    MirrorKeystone,
    /// The edit's own quarter turn under the frame's.
    EditTurn,
}

const UNDER: [Under; 5] = [
    Under::Nothing,
    Under::Crop,
    Under::Angle,
    Under::MirrorKeystone,
    Under::EditTurn,
];

fn put_under(app: &App, state: &Rc<crate::Shared>, under: Under) {
    match under {
        Under::Nothing => {}
        Under::Crop => {
            crate::panel::crop::set_crop(
                app,
                Some(crate::Crop {
                    x: 0.55,
                    y: 0.25,
                    w: 0.2,
                    h: 0.25,
                }),
            );
            app.invoke_view_changed();
        }
        Under::Angle => {
            app.set_geo_angle(10.0);
            app.invoke_geometry_changed();
        }
        Under::MirrorKeystone => {
            app.invoke_geometry_flipped(false);
            app.set_geo_vertical(20.0);
            app.invoke_geometry_changed();
            assert!(app.get_geo_flip(), "mirrored");
        }
        Under::EditTurn => {
            app.invoke_geometry_turned(1);
            assert_eq!(app.get_geo_turns(), 1, "the edit turned");
        }
    }
    lay_out(app, state);
}

/// The frame's own Turn left and Turn right (`Sidecar::turn`, not the
/// edit's), zoomed in: the picture turns about the view's center, so
/// the same picture point stays there at the same zoom, while the
/// develop at the old turn is drawn turned and once the develop at the
/// new one lands; and so across two turns, over a crop and an angle.
/// It went back to the middle of the frame.
#[test]
fn the_frames_own_turn_while_zoomed_keeps_the_point_in_the_middle() {
    // Each case: the turns pressed, and whether the develop lands
    // after each or only after the last.
    let cases: [(&[i32], bool); 5] = [
        (&[1], false),
        (&[-1], false),
        (&[1, 1], false),
        (&[1, 1], true),
        (&[-1, 1, 1], false),
    ];
    for under in UNDER {
        for (turns, each) in cases {
            let (app, state, _worker) = developed();
            put_under(&app, &state, under);
            zoom_to(&app, &state, 2.0, AT);
            assert!(close(view(&app, &state).1, AT), "{under:?}: zoomed");
            let mut total = 0;
            for (i, &q) in turns.iter().enumerate() {
                app.invoke_frame_turned(q);
                total += q;
                let turn = total.rem_euclid(4) as u8;
                assert_eq!(state.borrow().sidecars[0].turn, turn, "turned");
                let want = turned_at(AT, total);
                let what = format!("{under:?}, {turns:?} to {i}");
                let drawn = view(&app, &state);
                assert_eq!(drawn.0, 2.0, "{what}: the zoom");
                assert!(
                    close(drawn.1, want),
                    "{what}: {:?} under the middle, not {want:?}",
                    drawn.1
                );
                if each || i + 1 == turns.len() {
                    let size = if turn % 2 == 1 {
                        (SIZE.1, SIZE.0)
                    } else {
                        SIZE
                    };
                    land_at(&app, &state, size, turn);
                    let landed = view(&app, &state);
                    assert_eq!(landed.0, 2.0, "{what}, landed: the zoom");
                    assert!(
                        close(landed.1, want),
                        "{what}, landed: {:?} under the middle, not {want:?}",
                        landed.1
                    );
                }
            }
        }
    }
}

/// A point near the frame's edge, turned: held where it is as usual,
/// not thrown to the middle.
#[test]
fn the_frames_own_turn_near_an_edge_keeps_the_point() {
    let (app, state, _worker) = developed();
    let near_edge = (5990.0, 2000.0);
    zoom_to(&app, &state, 2.0, near_edge);
    app.invoke_frame_turned(1);
    let want = turned_at(near_edge, 1);
    let shown = lay_out(&app, &state);
    let st = state.borrow();
    assert_eq!(st.develop.zoom, 2.0);
    let (cx, cy) = st.develop.center;
    // The right edge turned clockwise is the bottom.
    assert!(
        (cx - want.0).abs() < 1.0 && (cy - want.1).abs() < 1.0,
        "({cx}, {cy}), not {want:?}, in {:?}",
        shown.frame.size
    );
}

/// An angle undone after the frame's own turn, zoomed in, keeps the
/// point too: the history's states turned with the frame.
#[test]
fn undo_after_the_frames_own_turn_keeps_the_point() {
    let (app, state, _worker) = developed();
    app.set_panel_tab("Crop".into());
    past_the_save();
    app.set_geo_angle(10.0);
    app.invoke_geometry_changed();
    past_the_save();
    lay_out(&app, &state);
    zoom_to(&app, &state, 2.0, AT);
    app.invoke_frame_turned(1);
    let want = turned_at(AT, 1);
    assert!(close(view(&app, &state).1, want), "turned");
    app.invoke_undo();
    assert_eq!(app.get_geo_angle(), 0.0, "undone");
    let after = view(&app, &state);
    assert_eq!(after.0, 2.0);
    assert!(close(after.1, want), "undo: {after:?}, not {want:?}");
}

/// At fit, the frame's own turn leaves the frame fitted and in the
/// middle.
#[test]
fn the_frames_own_turn_at_fit_stays_fitted_in_the_middle() {
    for under in UNDER {
        for q in [1, -1] {
            let (app, state, _worker) = developed();
            put_under(&app, &state, under);
            app.invoke_frame_turned(q);
            let shown = lay_out(&app, &state);
            assert_eq!(state.borrow().develop.zoom, 0.0, "{under:?} {q}");
            assert!(
                in_the_middle(&state, &shown),
                "{under:?} {q}: {:?} in {:?}",
                state.borrow().develop.center,
                shown.frame.size
            );
        }
    }
}

/// The guide's first stroke is on show from its release: the stroke
/// fills the kept line itself, rather than leaving it to the next
/// frame's callback, which not every platform draws without another
/// event (issue 307).
#[test]
fn the_guides_first_stroke_is_kept_on_its_release() {
    let (app, state, _worker) = developed();
    app.set_panel_tab("Crop".into());
    app.set_crop_mode(true);
    app.invoke_crop_toggled();
    lay_out(&app, &state);
    app.set_guide_mode("Vertical".into());
    let (from, to) = ((600.0, 200.0), (640.0, 700.0));
    app.invoke_guide_stroke(from.0, from.1, to.0, to.1);
    let kept: Vec<crate::Pt> = slint::Model::iter(&*state.borrow().develop.guide_kept).collect();
    assert_eq!(kept.len(), 2, "kept with no frame drawn: {kept:?}");
    for (got, want) in kept.iter().zip([from, to]) {
        assert!(
            (got.x - want.0).abs() < 0.5 && (got.y - want.1).abs() < 0.5,
            "{got:?}, not {want:?}"
        );
    }
    assert_eq!(app.get_guide_mode(), "Vertical", "the tool still in hand");
}

/// Four lines: each stroke before the last is kept and on show, and
/// the last sets the turn, both tilts, and the shear, with all four
/// lines then true on the view.
#[test]
fn four_guide_strokes_straighten_both_ways() {
    // The uprights then the levels, and round the frame side by side.
    let sets = [[0, 1, 2, 3], [0, 2, 1, 3]].map(four_strokes_drawn);
    for (a, b) in sets[0].into_iter().zip(sets[1]) {
        assert!((a - b).abs() < 1e-3, "{sets:?}");
    }
}

/// Two uprights and two levels drawn in `order`, checked as they go:
/// what they set.
fn four_strokes_drawn(order: [usize; 4]) -> [f32; 4] {
    let (app, state, _worker) = developed();
    app.set_panel_tab("Crop".into());
    app.set_crop_mode(true);
    app.invoke_crop_toggled();
    lay_out(&app, &state);
    app.set_guide_mode("Four".into());
    let strokes = [
        [(450.0, 250.0), (420.0, 650.0)],
        [(800.0, 300.0), (850.0, 620.0)],
        [(450.0, 260.0), (800.0, 310.0)],
        [(430.0, 640.0), (840.0, 600.0)],
    ];
    // The ends in the masks' units, which the edit does not move.
    let source = strokes.map(|s| {
        s.map(|(x, y): (f32, f32)| {
            crate::panel::viewport::view_to_source(&state.borrow(), &app, x, y)
        })
    });
    for (n, [from, to]) in order.map(|i| strokes[i]).into_iter().enumerate() {
        assert_eq!(app.get_guide_mode(), "Four", "in hand before stroke {n}");
        app.invoke_guide_stroke(from.0, from.1, to.0, to.1);
        let kept = slint::Model::row_count(&*state.borrow().develop.guide_kept);
        assert_eq!(kept, if n < 3 { 2 * (n + 1) } else { 0 }, "stroke {n}");
    }
    assert_eq!(app.get_guide_mode(), "", "the tool let go");
    let set = [
        app.get_geo_angle(),
        app.get_geo_vertical(),
        app.get_geo_horizontal(),
        app.get_geo_shear(),
    ];
    assert!(set[1..].iter().all(|&v| v != 0.0), "{set:?}");
    lay_out(&app, &state);
    for (n, ends) in source.into_iter().enumerate() {
        let [a, b] =
            ends.map(|(u, v)| crate::panel::viewport::source_to_view(&state.borrow(), &app, u, v));
        let off = if n < 2 { a.0 - b.0 } else { a.1 - b.1 };
        assert!(off.abs() < 0.5, "line {n} is {off} px out: {a:?} {b:?}");
    }
    set
}

/// Four lines refused: the sliders stay, the tool stays in hand, and
/// what was good is kept. One upright edge twice is said at once, one
/// level edge twice leaves the first two, and lines past the limits
/// start over.
#[test]
fn four_guide_strokes_refused_change_nothing() {
    let (app, state, _worker) = developed();
    app.set_panel_tab("Crop".into());
    app.set_crop_mode(true);
    app.invoke_crop_toggled();
    lay_out(&app, &state);
    app.set_guide_mode("Four".into());
    let draw = |s: [(f32, f32); 2]| app.invoke_guide_stroke(s[0].0, s[0].1, s[1].0, s[1].1);
    let kept = || slint::Model::row_count(&*state.borrow().develop.guide_kept);
    let untouched = || {
        assert_eq!(app.get_guide_mode(), "Four", "the tool still in hand");
        let set = [
            app.get_geo_angle(),
            app.get_geo_vertical(),
            app.get_geo_horizontal(),
            app.get_geo_shear(),
        ];
        assert_eq!(set, [0.0; 4]);
    };
    let upright = [
        [(450.0, 250.0), (420.0, 650.0)],
        [(800.0, 300.0), (850.0, 620.0)],
    ];
    let level = [
        [(450.0, 260.0), (800.0, 310.0)],
        [(430.0, 640.0), (840.0, 600.0)],
    ];
    draw(upright[0]);
    draw(upright[0]);
    assert_eq!(kept(), 0, "one upright twice");
    untouched();
    // No level among them.
    for x in [450.0, 550.0, 700.0, 800.0] {
        draw([(x, 250.0), (x, 650.0)]);
    }
    assert_eq!(kept(), 0, "past the limits");
    untouched();
    for s in [upright[0], upright[1], level[0], level[0]] {
        draw(s);
    }
    assert_eq!(kept(), 4, "the uprights kept");
    untouched();
    level.into_iter().for_each(draw);
    assert_eq!(app.get_guide_mode(), "", "the tool let go");
    assert!(app.get_geo_vertical() != 0.0 && app.get_geo_horizontal() != 0.0);
}

/// The Crop tab in crop mode over a developed frame.
fn cropping() -> (App, Rc<crate::Shared>, Rc<crate::worker::Worker>) {
    let (app, state, worker) = developed();
    // The window's start hands it the model; these tests have none.
    let (kept, set) = {
        let st = state.borrow();
        (st.develop.guide_kept.clone(), st.develop.guide_set.clone())
    };
    app.set_guide_kept(slint::ModelRc::from(kept));
    app.set_guide_set(slint::ModelRc::from(set));
    app.set_panel_tab("Crop".into());
    app.set_crop_mode(true);
    app.invoke_crop_toggled();
    past_the_save();
    lay_out(&app, &state);
    (app, state, worker)
}

/// The ends of the lines followed, on the view as it is now.
fn line_ends(app: &App, state: &Rc<crate::Shared>) -> Vec<(f32, f32)> {
    lay_out(app, state);
    crate::panel::crop::show_guide_kept(&state.borrow(), app);
    crate::testing::settle(app);
    let set = state.borrow().develop.guide_set.clone();
    slint::Model::iter(&*set).map(|p| (p.x, p.y)).collect()
}

/// How many ends are shown, as the app last left them.
fn ends_shown(state: &Rc<crate::Shared>) -> usize {
    slint::Model::row_count(&*state.borrow().develop.guide_set)
}

/// The pointer takes the followed lines' end `i` and lets it go `by`
/// further on.
fn drag_end(app: &App, state: &Rc<crate::Shared>, i: usize, by: (f32, f32)) {
    line_ends(app, state);
    let handles = crate::testing::all_by_id(app, "Viewport::line-end");
    let (at, size) = (handles[i].absolute_position(), handles[i].size());
    let from = (at.x + size.width / 2.0, at.y + size.height / 2.0);
    let half = (from.0 + by.0 / 2.0, from.1 + by.1 / 2.0);
    crate::testing::drag(app, &[from, half, (from.0 + by.0, from.1 + by.1)]);
}

/// A pair's lines stay once they are followed: an end dragged sets the
/// correction by the lines as they then are, an undo brings back both,
/// and one Escape leaves the crop with the correction kept.
#[test]
fn a_followed_guides_end_dragged_sets_it_again() {
    let (app, state, _worker) = cropping();
    let set = || (app.get_geo_angle(), app.get_geo_vertical());
    app.set_guide_mode("Vertical".into());
    app.invoke_guide_stroke(450.0, 250.0, 420.0, 650.0);
    app.invoke_guide_stroke(800.0, 300.0, 850.0, 620.0);
    assert_eq!(app.get_guide_mode(), "", "the tool let go");
    let drawn = set();
    past_the_save();
    let ends = line_ends(&app, &state);
    assert_eq!(ends.len(), 4);
    assert!((ends[0].0 - ends[1].0).abs() < 0.5, "{ends:?}");
    assert!((ends[2].0 - ends[3].0).abs() < 0.5, "{ends:?}");

    drag_end(&app, &state, 3, (-30.0, 10.0));
    // Before any frame is drawn: the release shows them itself.
    let released: Vec<crate::Pt> = slint::Model::iter(&*state.borrow().develop.guide_set).collect();
    assert_eq!(released.len(), 4);
    assert!((released[2].x - released[3].x).abs() < 0.5, "{released:?}");
    past_the_save();
    let moved = set();
    assert_ne!(moved, drawn);
    let after = line_ends(&app, &state);
    assert_eq!(after.len(), 4, "still there to drag");
    assert!((after[0].0 - after[1].0).abs() < 0.5, "{after:?}");
    assert!((after[2].0 - after[3].0).abs() < 0.5, "{after:?}");

    // A click that shook is no change.
    drag_end(&app, &state, 0, (1.0, -1.0));
    assert_eq!(set(), moved);

    app.invoke_undo();
    assert_eq!(set(), drawn, "the move undone");
    for (got, want) in line_ends(&app, &state).iter().zip(&ends) {
        assert!((got.0 - want.0).hypot(got.1 - want.1) < 0.5, "{got:?}");
    }
    app.invoke_undo();
    assert_eq!(set(), (0.0, 0.0), "the guide undone");
    assert!(line_ends(&app, &state).is_empty(), "nothing to show");
    app.invoke_redo();
    app.invoke_redo();
    assert_eq!(set(), moved);
    assert_eq!(line_ends(&app, &state).len(), 4, "redone");

    // One Escape is enough: the lines are no tool in hand.
    crate::testing::press(&app, slint::platform::Key::Escape);
    assert!(!app.get_crop_mode(), "the crop left");
    assert_eq!(ends_shown(&state), 0, "the lines with it");
    assert_eq!(set(), moved, "the correction stays");
}

/// With the guide still in hand, an end of a line already drawn is
/// dragged there, by the pointer, and the next line is drawn as before,
/// from close by that end too. One laid on another line goes back.
#[test]
fn a_line_drawn_can_be_moved_before_the_next() {
    let (app, state, _worker) = cropping();
    let kept = || {
        let set = state.borrow().develop.guide_kept.clone();
        slint::Model::iter(&*set)
            .map(|p| (p.x, p.y))
            .collect::<Vec<_>>()
    };
    let near = |got: (f32, f32), want: (f32, f32)| {
        assert!(
            (got.0 - want.0).hypot(got.1 - want.1) < 0.5,
            "{got:?}, not {want:?}"
        );
    };
    app.set_guide_mode("Four".into());
    app.invoke_guide_stroke(450.0, 250.0, 420.0, 600.0);
    drag_end(&app, &state, 1, (20.0, -30.0));
    let after = kept();
    assert_eq!(after.len(), 2, "moved, not a second line");
    near(after[0], (450.0, 250.0));
    near(after[1], (440.0, 570.0));
    assert_eq!(app.get_geo_angle(), 0.0, "nothing set yet");

    // The next, with the pointer, from beside the end just moved.
    let (view, _) = crate::testing::by_id(&app, "App::view");
    let on = |x: f32, y: f32| (view.x + x, view.y + y);
    crate::testing::drag(
        &app,
        &[on(452.0, 570.0), on(550.0, 560.0), on(700.0, 550.0)],
    );
    let after = kept();
    assert_eq!(after.len(), 4, "a second line");
    near(after[2], (452.0, 570.0));

    // The second line's ends onto the first's line: its far one lands,
    // and the near one, which would lay it all there, does not.
    let (a, b) = (after[0], after[1]);
    let along = |t: f32| (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
    let to = along(0.5);
    drag_end(&app, &state, 3, (to.0 - after[3].0, to.1 - after[3].1));
    near(kept()[3], to);
    // By hand, so a pixel off it.
    let to = (along(0.9).0 + 1.0, along(0.9).1);
    app.set_status("".into());
    drag_end(&app, &state, 2, (to.0 - after[2].0, to.1 - after[2].1));
    near(kept()[2], after[2]);
    assert_eq!(app.get_status(), "the guide needs two different lines");

    // One Escape puts the guide down, its lines with it.
    crate::testing::press(&app, slint::platform::Key::Escape);
    assert_eq!(app.get_guide_mode(), "");
    assert!(kept().is_empty());
}

/// The level's line stays likewise, and an end dragged levels by it
/// again. Done puts it down.
#[test]
fn a_followed_levels_end_dragged_levels_again() {
    let (app, state, _worker) = cropping();
    app.set_level_mode(true);
    app.invoke_level_end(400.0, 400.0, 700.0, 380.0);
    let drawn = app.get_geo_angle();
    assert!(drawn != 0.0);
    let ends = line_ends(&app, &state);
    assert_eq!(ends.len(), 2);
    assert!((ends[0].1 - ends[1].1).abs() < 0.5, "{ends:?}");

    drag_end(&app, &state, 1, (0.0, 30.0));
    let across = ends[1].0 - ends[0].0;
    let want = drawn + (30.0 / across).atan().to_degrees();
    let got = app.get_geo_angle();
    assert!((got - want).abs() < 0.05, "{got}, not {want}");
    let ends = line_ends(&app, &state);
    assert!((ends[0].1 - ends[1].1).abs() < 0.5, "{ends:?}");

    // The angle set by hand since: the line is not what set it.
    app.set_geo_angle(0.0);
    app.invoke_geometry_changed();
    assert!(line_ends(&app, &state).is_empty());
    app.set_geo_angle(got);
    app.invoke_geometry_changed();
    assert_eq!(line_ends(&app, &state).len(), 2);

    crate::testing::press(&app, "r");
    assert!(!app.get_crop_mode());
    assert_eq!(ends_shown(&state), 0, "gone with the crop");
}

/// The lines are there again on a return to the crop, and to the tool
/// that drew them whatever has been set since; an end dragged then sets
/// the correction, and a new stroke takes their place.
#[test]
fn a_tool_taken_up_again_has_its_lines() {
    let (app, state, _worker) = cropping();
    let set = || (app.get_geo_angle(), app.get_geo_vertical());
    app.set_guide_mode("Vertical".into());
    app.invoke_guide_stroke(400.0, 250.0, 380.0, 600.0);
    app.invoke_guide_stroke(650.0, 300.0, 680.0, 600.0);
    let drawn = set();
    let ends = line_ends(&app, &state);
    let same = |what: &str| {
        let now = line_ends(&app, &state);
        assert_eq!(now.len(), 4, "{what}");
        for (got, want) in now.iter().zip(&ends) {
            let off = (got.0 - want.0).hypot(got.1 - want.1);
            assert!(off < 0.5, "{what}: {got:?}, not {want:?}");
        }
    };
    crate::testing::press(&app, "r");
    assert!(!app.get_crop_mode());
    assert_eq!(ends_shown(&state), 0, "gone with the crop");
    crate::testing::press(&app, "r");
    assert!(app.get_crop_mode());
    same("the crop again");
    crate::testing::press(&app, "r");

    // By the button, which brings the crop with it.
    let click_on = |id: &str| {
        let (at, size) = crate::testing::by_id(&app, id);
        crate::testing::click(&app, at.x + size.width / 2.0, at.y + size.height / 2.0);
    };
    click_on("PerspectiveSection::verticals-button");
    assert_eq!(app.get_guide_mode(), "Vertical");
    same("the guide again");
    // Nothing half drawn, so one Escape leaves the crop.
    crate::testing::press(&app, slint::platform::Key::Escape);
    assert_eq!(app.get_guide_mode(), "");
    assert!(!app.get_crop_mode(), "one Escape");
    assert_eq!(set(), drawn);

    // The angle set by hand since: the crop does not show them, and
    // their own tool does, another one not.
    click_on("PerspectiveSection::horizontals-button");
    assert!(line_ends(&app, &state).is_empty(), "not Horizontals' own");
    app.set_guide_mode("".into());
    app.set_geo_angle(drawn.0 + 2.0);
    app.invoke_geometry_changed();
    assert!(line_ends(&app, &state).is_empty(), "not in force");
    app.set_guide_mode("Vertical".into());
    assert_eq!(line_ends(&app, &state).len(), 4, "its own last ones");
    drag_end(&app, &state, 3, (-10.0, 0.0));
    assert_eq!(app.get_guide_mode(), "", "followed, and let go");
    let moved = set();
    assert_ne!(moved.0, drawn.0 + 2.0);
    let after = line_ends(&app, &state);
    assert!((after[2].0 - after[3].0).abs() < 0.5, "{after:?}");

    // A new stroke takes their place, and put down gives it back.
    app.set_guide_mode("Vertical".into());
    app.invoke_guide_stroke(500.0, 250.0, 500.0, 600.0);
    assert_eq!(ends_shown(&state), 0, "the new one alone");
    assert_eq!(state.borrow().develop.guiding.kept.len(), 1);
    crate::testing::press(&app, slint::platform::Key::Escape);
    assert!(app.get_crop_mode(), "a line half done takes an Escape");
    assert_eq!(line_ends(&app, &state).len(), 4, "still in force");

    // Under Draw there is nothing to catch its drag.
    app.set_crop_draw_armed(true);
    assert!(line_ends(&app, &state).is_empty());
}

/// The guides share their lines: a pair drawn is half of Four lines',
/// with two more to draw, and four drawn in any order are Verticals'
/// two and Horizontals' two.
#[test]
fn the_guides_share_their_lines() {
    let near = |got: &[(f32, f32)], want: &[(f32, f32)], what: &str| {
        assert_eq!(got.len(), want.len(), "{what}");
        for (g, w) in got.iter().zip(want) {
            assert!((g.0 - w.0).hypot(g.1 - w.1) < 0.5, "{what}: {g:?}, {w:?}");
        }
    };
    let (app, state, _worker) = cropping();
    app.set_guide_mode("Vertical".into());
    app.invoke_guide_stroke(400.0, 250.0, 390.0, 600.0);
    app.invoke_guide_stroke(650.0, 300.0, 670.0, 600.0);
    let uprights = line_ends(&app, &state);
    app.set_guide_mode("Four".into());
    near(&line_ends(&app, &state), &uprights, "half of four");

    // Nothing half drawn yet, so one Escape leaves.
    crate::testing::press(&app, slint::platform::Key::Escape);
    assert!(!app.get_crop_mode(), "one Escape");
    crate::testing::press(&app, "r");
    app.set_guide_mode("Four".into());

    // Two more, not four.
    app.invoke_guide_stroke(420.0, 280.0, 640.0, 300.0);
    assert_eq!(state.borrow().develop.guiding.kept.len(), 3);
    assert_eq!(app.get_guide_mode(), "Four");
    app.invoke_guide_stroke(420.0, 560.0, 640.0, 550.0);
    assert_eq!(app.get_guide_mode(), "", "followed: {}", app.get_status());
    let four = line_ends(&app, &state);
    assert_eq!(four.len(), 8);
    app.set_guide_mode("Vertical".into());
    near(&line_ends(&app, &state), &four[..4], "the uprights");
    app.set_guide_mode("Horizontal".into());
    near(&line_ends(&app, &state), &four[4..], "the levels");
    app.set_guide_mode("Four".into());
    near(&line_ends(&app, &state), &four, "all four again");
}

/// A pair Four lines shows is moved as its first two, and once its four
/// are refused the guide starts afresh, with four to draw; so it does
/// when something else has set the correction since.
#[test]
fn four_lines_can_start_over_from_a_pair() {
    let (app, state, _worker) = cropping();
    let kept = || state.borrow().develop.guiding.kept.len();
    app.set_guide_mode("Vertical".into());
    app.invoke_guide_stroke(400.0, 250.0, 390.0, 600.0);
    app.invoke_guide_stroke(650.0, 300.0, 670.0, 600.0);
    let set = app.get_geo_angle();

    app.set_guide_mode("Four".into());
    assert_eq!(line_ends(&app, &state).len(), 4);
    drag_end(&app, &state, 3, (-10.0, 0.0));
    assert_eq!(app.get_guide_mode(), "Four", "still in hand");
    assert_eq!(kept(), 2, "its first two");
    assert_eq!(app.get_geo_angle(), set, "nothing set yet");
    app.set_guide_mode("".into());
    app.invoke_guide_dropped();

    // Two more uprights: four one way are refused, once.
    app.set_guide_mode("Four".into());
    app.invoke_guide_stroke(480.0, 250.0, 480.0, 600.0);
    assert_eq!(kept(), 3);
    app.invoke_guide_stroke(560.0, 250.0, 560.0, 600.0);
    assert_eq!(kept(), 0, "refused");
    assert_eq!(app.get_guide_mode(), "Four");
    assert!(line_ends(&app, &state).is_empty(), "not joined to again");
    app.invoke_guide_stroke(420.0, 250.0, 415.0, 600.0);
    assert_eq!(kept(), 1, "the first of four");
    app.set_guide_mode("".into());
    app.invoke_guide_dropped();

    app.set_geo_angle(set + 3.0);
    app.invoke_geometry_changed();
    app.set_guide_mode("Four".into());
    assert!(line_ends(&app, &state).is_empty(), "overridden");
}

/// Reset all clears the lines, for the tool that drew them too, and
/// its undo has them again with the correction.
#[test]
fn reset_all_clears_the_lines() {
    let (app, state, _worker) = cropping();
    app.set_guide_mode("Vertical".into());
    app.invoke_guide_stroke(400.0, 250.0, 390.0, 600.0);
    app.invoke_guide_stroke(650.0, 300.0, 670.0, 600.0);
    assert_eq!(line_ends(&app, &state).len(), 4);
    past_the_save();
    let (at, size) = crate::testing::by_id(&app, "PerspectiveSection::reset-all-button");
    crate::testing::click(&app, at.x + size.width / 2.0, at.y + size.height / 2.0);
    assert_eq!(app.get_geo_angle(), 0.0, "reset");
    assert!(line_ends(&app, &state).is_empty());
    for tool in ["Vertical", "Four", ""] {
        app.set_guide_mode(tool.into());
        assert!(line_ends(&app, &state).is_empty(), "{tool}");
    }
    past_the_save();
    app.invoke_undo();
    assert!(app.get_geo_angle() != 0.0, "the reset undone");
    assert_eq!(line_ends(&app, &state).len(), 4);
}

/// Each frame has its own lines: another shows none of them, and the
/// first has them on a return to it.
#[test]
fn each_frame_keeps_its_own_lines() {
    let app = crate::testing::window(2);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    let open = |i: i32| {
        app.invoke_select(i);
        land(&app, &state, SIZE);
        state.borrow_mut().develop.base_white = Some(crate::worker::WhiteBase::IDENTITY);
        app.set_panel_tab("Crop".into());
        if !app.get_crop_mode() {
            app.set_crop_mode(true);
            app.invoke_crop_toggled();
        }
        past_the_save();
        line_ends(&app, &state).len()
    };
    assert_eq!(open(0), 0);
    app.set_level_mode(true);
    app.invoke_level_end(400.0, 400.0, 700.0, 380.0);
    assert_eq!(line_ends(&app, &state).len(), 2);
    past_the_save();
    assert_eq!(open(1), 0, "another frame");
    app.set_level_mode(true);
    assert_eq!(line_ends(&app, &state).len(), 0, "nor for its tool");
    app.set_level_mode(false);
    assert_eq!(open(0), 2, "the first again");
    // Its own turn puts the ends in other pixels.
    app.invoke_frame_turned(1);
    assert_eq!(line_ends(&app, &state).len(), 0, "turned");
}

/// Culling taken up from the crop leaves no line over its frames, which
/// the develop's own frame callback does not draw.
#[test]
fn followed_lines_do_not_stay_over_a_culled_frame() {
    let (app, state, _worker) = cropping();
    app.set_level_mode(true);
    app.invoke_level_end(400.0, 400.0, 700.0, 380.0);
    assert_eq!(ends_shown(&state), 2);
    app.invoke_cull_asked();
    assert!(!app.get_crop_mode(), "the crop left for culling");
    assert_eq!(ends_shown(&state), 0);
}

/// An end let go where the lines say nothing changes nothing, and goes
/// back to where it was.
#[test]
fn a_followed_end_refused_goes_back() {
    let (app, state, _worker) = cropping();
    let middle = || {
        let st = state.borrow();
        crate::panel::viewport::source_to_view(&st, &app, 0.5, 0.5 * 4000.0 / 6000.0)
    };
    // The first through the middle of the picture, the second off it.
    let (x, y) = middle();
    app.set_guide_mode("Vertical".into());
    app.invoke_guide_stroke(x, y - 200.0, x, y + 200.0);
    app.invoke_guide_stroke(x + 200.0, y - 150.0, x + 230.0, y + 150.0);
    let set = || (app.get_geo_angle(), app.get_geo_vertical());
    let (was, ends) = (set(), line_ends(&app, &state));
    assert_eq!(ends.len(), 4);
    let back = |what: &str| {
        assert_eq!(set(), was, "{what}");
        for (got, want) in line_ends(&app, &state).iter().zip(&ends) {
            let off = (got.0 - want.0).hypot(got.1 - want.1);
            assert!(off < 0.5, "{what}: {got:?}, not {want:?}");
        }
    };
    // A foot onto its own head: no line at all.
    drag_end(
        &app,
        &state,
        1,
        (ends[0].0 - ends[1].0, ends[0].1 - ends[1].1),
    );
    back("too short");
    // The second made to cross the first in the middle.
    let (x, y) = middle();
    let to = (x - (ends[2].0 - x) * 0.8, y - (ends[2].1 - y) * 0.8);
    app.set_status("".into());
    drag_end(&app, &state, 3, (to.0 - ends[3].0, to.1 - ends[3].1));
    back("crossing in the middle");
    assert_eq!(app.get_status(), "the guide needs two different lines");
}

/// A turn between two strokes, the frame's own or the edit's, drops
/// the kept one: it was drawn for the way up the picture was.
#[test]
fn a_turn_drops_the_guides_kept_stroke() {
    for frames in [true, false] {
        let (app, state, _worker) = developed();
        app.set_panel_tab("Crop".into());
        app.set_crop_mode(true);
        app.invoke_crop_toggled();
        lay_out(&app, &state);
        app.set_guide_mode("Vertical".into());
        app.invoke_guide_stroke(600.0, 200.0, 640.0, 700.0);
        assert_eq!(state.borrow().develop.guiding.kept.len(), 1);
        if frames {
            app.invoke_frame_turned(1);
        } else {
            app.invoke_geometry_turned(1);
        }
        assert!(state.borrow().develop.guiding.kept.is_empty(), "{frames}");
    }
}

/// Four lines stands beside Verticals and Horizontals where the panel
/// has room for the three, and under them where it has not.
#[test]
fn the_four_lines_button_joins_the_row_when_it_fits() {
    let (app, state, _worker) = developed();
    app.set_panel_tab("Crop".into());
    for (wide, one_row) in [(280.0, false), (480.0, true), (280.0, false)] {
        app.set_right_size(wide);
        lay_out(&app, &state);
        // Each lookup leaves the panel at a scroll of its own: taken
        // off, so the three are measured in the same place.
        let at = |id: &str| {
            let (mut at, size) = crate::testing::by_id(&app, &format!("PerspectiveSection::{id}"));
            at.y = (at.y - app.get_panel_scroll()).round();
            (at, size)
        };
        let (first, first_size) = at("verticals-button");
        let (second, second_size) = at("horizontals-button");
        let (four, four_size) = at("four-lines-button");
        assert_eq!(first.y, second.y, "{wide}");
        assert!(second.x >= first.x + first_size.width, "{wide}");
        if one_row {
            assert_eq!(four.y, first.y, "{wide}");
            assert!(four.x >= second.x + second_size.width, "{wide}");
        } else {
            assert!(four.y >= first.y + first_size.height, "{wide}");
            assert_eq!(four.x, first.x, "{wide}");
            let row = second.x + second_size.width - first.x;
            assert!((four_size.width - row).abs() < 1.0, "{wide}");
        }
    }
}

/// The frame's own turn is the frame menu's: Turn left and Turn right
/// there, each the turn [ and ] make.
#[test]
fn the_frame_menu_turns_the_frame() {
    use std::cell::RefCell;
    use std::rc::Rc;
    let app = crate::testing::window(2);
    let (_state, _worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    app.invoke_select(0);
    let turns = Rc::new(RefCell::new(Vec::new()));
    let seen = turns.clone();
    app.on_frame_turned(move |by| seen.borrow_mut().push(by));
    for (title, by) in [("Turn left", -1), ("Turn right", 1)] {
        app.set_menu_at(0);
        crate::testing::press(&app, slint::platform::Key::Shift);
        assert!(app.get_menu_up());
        let title = crate::i18n::text(title);
        let entry = crate::testing::menu_entries(&app)
            .into_iter()
            .find(|e| e.accessible_label().as_deref() == Some(title.as_str()))
            .expect("the entry");
        entry.mock_single_click(slint::platform::PointerEventButton::Left);
        crate::testing::press(&app, slint::platform::Key::Shift);
        assert_eq!(turns.borrow().last(), Some(&by), "{title}");
        app.set_menu_at(-1);
        crate::testing::press(&app, slint::platform::Key::Shift);
    }
}
