use super::*;
use crate::panel::edit::{read_edit, show_edit};
use crate::testing::window;

/// A film shown on the panel reads back as itself, to the bit: opening
/// a frame records nothing, the default writes nothing, and a stock the
/// data lacks is kept as its id.
#[test]
fn a_film_shown_reads_back_as_itself() {
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    let plain = state.borrow().develop.edit.clone();
    assert!(plain.film.is_default());
    show_edit(&state.borrow(), &plain, &app, None);
    assert_eq!(read_edit(&app, &plain, None).film, plain.film);
    let mut edit = plain.clone();
    edit.film = Film {
        enabled: true,
        negative: "agfa_vista_200".into(),
        paper: "kodak_portra_endura".into(),
        base: Some(-0.31),
        exposure: 0.45,
        halation: false,
        grain: true,
    };
    show_edit(&state.borrow(), &edit, &app, None);
    assert!(app.get_film_enabled() && !app.get_film_halation());
    assert_eq!(app.get_film_negative(), "agfa_vista_200");
    assert_eq!(read_edit(&app, &edit, None).film, edit.film);
    // A drag of the Exposure back to the step its value shows.
    app.set_film_exposure(0.4504);
    assert_eq!(read_edit(&app, &edit, None).film.exposure, 0.45);
    app.set_film_exposure(0.7);
    let moved = read_edit(&app, &edit, None).film;
    assert_eq!(moved.exposure, 0.7);
    // The recorded base stays through a move that is not the pair's.
    assert_eq!(moved.base, Some(-0.31));
}

/// The timers on until `done`, the match's thread given real time to
/// answer: false if it never came.
fn until(app: &App, done: impl Fn() -> bool) -> bool {
    for _ in 0..1500 {
        if done() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(40));
        slint::platform::update_timers_and_animations();
        let _ = app;
    }
    done()
}

/// The first change names the stocks a switch-on picks and takes the
/// grey match of the pair; a move of the Exposure keeps that base; a
/// paper picked takes the new pair's. The match is never made on the
/// window's thread: a pair not matched yet reads with no base, the
/// match is made on a thread of its own, and its base lands in the
/// step of the change that asked for it, one step and not two. On
/// greycard-film's made pack, handed to the window.
#[test]
fn the_first_change_records_the_stocks_and_the_base() {
    let pack = film::made_pack();
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    offer(&app, pack.clone());
    let plain = state.borrow().develop.edit.clone();
    show_edit(&state.borrow(), &plain, &app, None);
    let before = state.borrow().sidecars[0].states();
    app.set_film_enabled(true);
    app.invoke_develop_changed();
    let negative = film::default_negative(&pack).unwrap();
    let paper = film::default_paper(&pack, &negative).unwrap();
    {
        let on = &state.borrow().develop.edit.film;
        assert_eq!(
            (on.negative.as_str(), on.paper.as_str()),
            (negative.as_str(), paper.as_str())
        );
    }
    // The step lands once the match is back, with its base, alone.
    let recorded = || {
        let st = state.borrow();
        st.sidecars[0].states() > before && st.sidecars[0].current().film.base.is_some()
    };
    assert!(until(&app, recorded), "the match's step never landed");
    let matched = film::base_known(&pack, &negative, &paper)
        .expect("matched")
        .unwrap();
    {
        let st = state.borrow();
        assert_eq!(st.sidecars[0].states(), before + 1, "one step, not two");
        assert_eq!(st.sidecars[0].current().film.base, Some(matched));
    }
    assert!(
        !film::matched_on(std::thread::current().id()),
        "a match ran on the window's thread"
    );
    let mut edit = plain.clone();
    edit.film = state.borrow().develop.edit.film.clone();
    // A base recorded under other defaults is kept through a move of
    // the Exposure.
    edit.film.base = Some(matched + 1.0);
    show_edit(&state.borrow(), &edit, &app, None);
    app.set_film_exposure(-0.5);
    assert_eq!(read_edit(&app, &edit, None).film.base, Some(matched + 1.0));
    // Another paper is another pair: its match, once found, is taken.
    let other = film::papers(&pack)
        .into_iter()
        .find(|s| s.id != paper)
        .map(|s| s.id);
    if let Some(other) = other {
        show_edit(&state.borrow(), &edit, &app, None);
        app.set_film_paper(other.as_str().into());
        let read = read_edit(&app, &edit, None).film;
        assert_eq!(read.paper, other);
        if read.base.is_none() {
            assert!(until(&app, || film::base_known(&pack, &negative, &other)
                .is_some()));
        }
        let again = read_edit(&app, &edit, None).film;
        assert_eq!(
            again.base,
            film::base_known(&pack, &negative, &other).and_then(Result::ok)
        );
    }
    assert!(!film::matched_on(std::thread::current().id()));
}

/// A match back by the time the save's rest is up, taken in the same
/// pass of the timers as the save: the look comes first (its time is
/// the earlier) and finds the save timer stopped though its callback is
/// still to come. The base still lands in the change's step. A loaded
/// runner met this by chance; one jump of the clock past the rest
/// meets it every time. On a pack of its own, so no other test in the
/// process has matched its pair before it (the matches are kept by the
/// pack's id).
#[test]
fn a_match_back_in_the_saves_own_pass_lands_in_its_step() {
    let mut own = (*film::made_pack()).clone();
    own.hashes
        .insert("a_match_back_in_the_saves_own_pass".into(), "0".into());
    let pack = std::sync::Arc::new(own);
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    offer(&app, pack.clone());
    let plain = state.borrow().develop.edit.clone();
    show_edit(&state.borrow(), &plain, &app, None);
    let before = state.borrow().sidecars[0].states();
    app.set_film_enabled(true);
    app.invoke_develop_changed();
    let (negative, paper) = {
        let f = &state.borrow().develop.edit.film;
        assert!(f.base.is_none(), "the match was known already: no race");
        (f.negative.clone(), f.paper.clone())
    };
    // The match's answer sent, with no timer run meanwhile.
    let key = (pack.id(), negative.clone(), paper.clone());
    let sent = || SENT.lock().unwrap().contains(&key);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    while !sent() {
        assert!(std::time::Instant::now() < deadline, "the match never came");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    // The look's time and the save's both up in the one pass this runs.
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(
        crate::panel::edit::SAVE_MS + 100,
    ));
    let matched = film::base_known(&pack, &negative, &paper)
        .expect("matched")
        .unwrap();
    let st = state.borrow();
    assert_eq!(st.sidecars[0].states(), before + 1, "one step");
    assert_eq!(st.sidecars[0].current().film.base, Some(matched));
}

/// A pair whose match failed does not print: the panel says so
/// (`film-known` off, so the Look and the display curve are not shown
/// superseded), and the match is not asked for again.
#[test]
fn a_failed_match_is_not_acting() {
    let pack = film::made_pack();
    let app = window(1);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    offer(&app, pack.clone());
    let mut edit = state.borrow().develop.edit.clone();
    // The slide is no negative the menus offer, so the paper is what
    // fails here: a film named as the paper.
    edit.film = Film {
        enabled: true,
        negative: "test_film".into(),
        paper: "test_slide".into(),
        ..Film::default()
    };
    show_edit(&state.borrow(), &edit, &app, None);
    assert!(app.get_film_known(), "not known to fail yet: it acts");
    // Its match fails (off the window's thread), and is kept failed.
    let p = pack.clone();
    let found = std::thread::spawn(move || film::base_for(&p, "test_film", "test_slide"))
        .join()
        .unwrap();
    assert!(found.is_err(), "{found:?}");
    show_edit(&state.borrow(), &edit, &app, None);
    assert!(!app.get_film_known());
    // A base recorded wins over the failure: it prints.
    edit.film.base = Some(0.0);
    show_edit(&state.borrow(), &edit, &app, None);
    assert!(app.get_film_known());
}

/// The Film tab, its strip button, and its section are there only with
/// the film data and a raw: the button absent (not disabled) without
/// them, the section's controls in order once there, found by their
/// element ids; and the tab left for Edit when a picture is opened.
#[test]
fn the_tab_shows_only_with_the_film_data_and_a_raw() {
    use i_slint_backend_testing::ElementHandle;
    let app = window(1);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 4000.0));
    let (_state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
    app.invoke_select(0);
    app.set_raw_input(true);
    app.set_collapsed_film(false);
    crate::testing::settle(&app);
    let button = |app: &App| {
        crate::testing::settle(app);
        crate::testing::keyed(app, "StripIcon::root", "film").is_some()
    };
    let find = |id: &str| {
        crate::testing::settle(&app);
        ElementHandle::find_by_element_id(&app, &format!("FilmSection::{id}")).next()
    };
    assert!(!button(&app), "no data, no button");
    app.set_panel_tab("Film".into());
    assert!(
        find("film-exposure-slider").is_none(),
        "no data, no section"
    );
    app.set_panel_tab("Develop".into());
    app.set_film_available(true);
    assert!(button(&app));
    crate::testing::keyed(&app, "StripIcon::root", "film")
        .unwrap()
        .invoke_accessible_default_action();
    assert_eq!(app.get_panel_tab(), "Film");
    assert_eq!(app.get_tool_lit(), "film");
    let mut last = f32::MIN;
    for id in [
        "film-negative-menu",
        "film-paper-menu",
        "film-exposure-slider",
        "film-halation-toggle",
        "film-grain-toggle",
    ] {
        let e = find(id).unwrap_or_else(|| panic!("{id} is drawn"));
        let y = e.absolute_position().y;
        assert!(y > last, "{id} under the one before");
        last = y;
    }
    // A picture: no button, and the tab goes back to Edit.
    app.set_raw_input(false);
    assert!(!button(&app));
    assert_eq!(app.get_panel_tab(), "Develop");
    app.set_raw_input(true);
    // Shift+F opens it, and again hides the panel.
    crate::testing::press_shift(&app, "F");
    assert_eq!(app.get_panel_tab(), "Film");
    crate::testing::press_shift(&app, "F");
    assert!(app.get_right_hidden());
}
