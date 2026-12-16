//! The film data in Settings' Models category: its line as a model's
//! (what it is, its licenses, its source, its size, and where it
//! stands), its Download, and its download's row on the jobs list,
//! which its Stop ends (`greycard_engine::film_fetch`). Nothing fetches
//! it but that button. Once it lands the pack is read again on the
//! worker's side, and the FILM section is offered as at a start with
//! it there (`panel::film::install`).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use greycard_engine::film_fetch;
use greycard_engine::film_fetch::FileLicense;

use crate::panel::models::{brief, not_fetched, size_words};
use crate::{App, ModelLine, State, tr};

/// The film data's download, as it stands.
#[derive(Debug, Default)]
pub(crate) struct FilmFetch {
    /// The download under way: its stop, and how far, in percent.
    pub(crate) coming: Option<(Arc<AtomicBool>, u8)>,
    /// The last download's failure, in brief.
    pub(crate) failed: Option<String>,
    /// A download landed this session.
    pub(crate) landed: bool,
    /// What a test sent the worker, in place of the worker.
    #[cfg(test)]
    pub(crate) sent: usize,
}

/// The name the line and the jobs list give the data: its own, less
/// its author's.
fn short() -> &'static str {
    film_fetch::ENTRY
        .name
        .split(" (")
        .next()
        .unwrap_or(film_fetch::ENTRY.name)
}

/// The licenses for the line: the profiles', then the rest's, saying
/// when it is the repository's rather than the files' own.
fn licenses() -> String {
    match film_fetch::ENTRY.licenses() {
        (Some(FileLicense::Known(profiles)), Some(FileLicense::Repository(rest))) => {
            // Settings, Models: the film data's licenses. The first is
            // the film and paper profiles' own; the second is the
            // license of the repository the other files sit in, which
            // state none of their own
            tr!(
                "Profiles {profiles}; the rest under the repository's {rest}",
                profiles = profiles.name,
                rest = rest.name
            )
        }
        (a, b) => [a, b]
            .into_iter()
            .flatten()
            .filter_map(|l| l.license())
            .map(|l| l.name)
            .collect::<Vec<_>>()
            .join("; "),
    }
}

/// Where the data stands, in the words a model's line uses.
fn status(st: &State) -> String {
    let f = &st.sheets.film;
    if let Some((_, pct)) = &f.coming {
        return tr!("downloading {pct}%", pct = pct);
    }
    if f.landed || greycard_engine::film::pack_if_loaded().is_some() {
        return tr!("in the store");
    }
    match &f.failed {
        Some(why) => tr!("failed: {why}", why = why),
        None => not_fetched(),
    }
}

/// The film data's line and its Download as they stand: shown with the
/// models' (`models::show`). No line for data that is not offered.
pub(crate) fn show(st: &State, app: &App) {
    if !film_fetch::ENTRY.offerable() {
        app.set_film_data_line(ModelLine::default());
        return;
    }
    let host = film_fetch::host().unwrap_or_default();
    app.set_film_data_line(ModelLine {
        section: String::new().into(),
        name: film_fetch::ENTRY.name.into(),
        // Settings, Models: what the film data is, and the site it
        // comes from
        purpose: tr!(
            "Film and paper stocks for the Film section, from {host}",
            host = host
        )
        .into(),
        license: licenses().into(),
        size: size_words(film_fetch::bytes()).into(),
        status: status(st).into(),
    });
    app.set_film_data_fetch_label(tr!("Download").into());
    let had = st.sheets.film.landed || greycard_engine::film::pack_if_loaded().is_some();
    // Not before the start's read of the store has answered, which may
    // find the data there.
    let read = greycard_engine::film::pack_read();
    app.set_film_data_fetch_enabled(read && !had && st.sheets.film.coming.is_none());
}

/// The Download pressed: the data fetched on the worker's side, its
/// row on the jobs list as soon as it is asked for.
pub(crate) fn fetch(st: &mut State, app: &App) {
    if st.sheets.film.coming.is_some() || !film_fetch::ENTRY.offerable() {
        return;
    }
    let stop = Arc::new(AtomicBool::new(false));
    st.sheets.film.coming = Some((stop.clone(), 0));
    st.sheets.film.failed = None;
    tracing::info!(
        "film: downloading {} ({}) from {}",
        film_fetch::ENTRY.id,
        size_words(film_fetch::bytes()),
        film_fetch::host().unwrap_or_default()
    );
    if st.work.jobs.running_of(crate::jobs::Kind::Film).is_none() {
        st.work.jobs.start_work(
            // Jobs list: a model or runtime's download, by its name
            tr!("Download {}", short()),
            0,
            crate::jobs::Kind::Film,
            true,
        );
    }
    st.work.jobs.show(app);
    send(st, stop);
    show(st, app);
}

#[cfg(not(test))]
fn send(_st: &mut State, stop: Arc<AtomicBool>) {
    crate::WORKER.with(|w| {
        if let Some(w) = &*w.borrow() {
            w.send(crate::worker::Job::FetchFilm { stop });
        }
    });
}

/// A test has no business with the network: the fetch is noted.
#[cfg(test)]
fn send(st: &mut State, _stop: Arc<AtomicBool>) {
    st.sheets.film.sent += 1;
}

/// The row's Stop: the download ends within a read, and says so as it
/// lands.
pub(crate) fn stop(st: &mut State, app: &App) {
    if let Some((stop, _)) = &st.sheets.film.coming {
        stop.store(true, Ordering::Relaxed);
        if let Some(id) = st.work.jobs.running_of(crate::jobs::Kind::Film) {
            st.work.jobs.stopping(id);
            st.work.jobs.show(app);
        }
    }
}

/// The data coming: its line and its row by percent, and the status
/// line in MB as a model's.
pub(crate) fn progress(st: &mut State, app: &App, done: u64, total: u64) {
    let Some((_, was)) = &mut st.sheets.film.coming else {
        return;
    };
    let pct = ((done * 100 + total.max(1) / 2) / total.max(1)).min(99) as u8;
    if pct != *was {
        *was = pct;
        if let Some(id) = st.work.jobs.running_of(crate::jobs::Kind::Film) {
            st.work
                .jobs
                .progress_of(id, pct as usize, 100, format!("{pct}%"));
            st.work.jobs.show(app);
        }
        show(st, app);
    }
    app.set_status(
        tr!(
            "downloading {name}: {done} of {total} MB",
            name = short(),
            done = done / 1_000_000,
            total = total / 1_000_000
        )
        .into(),
    );
}

/// The download over: `failed` with why, or stopped, or not. Landed,
/// the FILM section is offered.
pub(crate) fn landed(st: &mut State, app: &App, failed: Option<&str>, stopped: bool) {
    st.sheets.film.coming = None;
    let id = st.work.jobs.running_of(crate::jobs::Kind::Film);
    let line = match failed {
        None => {
            tracing::info!("film: the data is here");
            st.sheets.film.landed = true;
            app.set_status(tr!("{name} is ready", name = short()).into());
            crate::panel::film::install(app);
            // Pictures kept under the film-off keys of films that now act.
            crate::edited::film_moved(st);
            // The open frame's film, developed without it, develops
            // again: once the state is let go.
            if st.develop.edit.film.acts() {
                let app = slint::ComponentHandle::as_weak(app);
                slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                    if let Some(app) = app.upgrade() {
                        app.invoke_develop_changed();
                    }
                });
            }
            tr!("{} downloaded", short())
        }
        Some(_) if stopped => {
            tracing::info!("film: the download was stopped; nothing kept");
            // The status bar's "downloading" ends with it.
            app.set_status("".into());
            not_fetched()
        }
        Some(message) => {
            tracing::error!("film: the data could not be fetched: {message}");
            st.sheets.film.failed = Some(brief(message));
            if let Some(id) = id {
                st.work.jobs.mark_failed(id);
            }
            let line = tr!("{} did not download: {}", short(), brief(message));
            app.set_status(line.clone().into());
            line
        }
    };
    if let Some(id) = id {
        st.work.jobs.finish(id, stopped && failed.is_some(), line);
        st.work.jobs.show(app);
    }
    show(st, app);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panel::deliver::deliver;
    use crate::worker::Outcome;
    use slint::Model as _;

    fn window() -> (App, std::rc::Rc<crate::Shared>) {
        // The start's read of the store, which a test's window does not
        // make: the test's cache holds no film data.
        greycard_engine::film::pack();
        let app = crate::testing::window(0);
        let (state, _worker) = crate::testing::state_for(&app, Vec::new());
        (app, state)
    }

    /// The line says what the data is, its two licenses (the
    /// repository's said as such), where it comes from, its size, and
    /// that it is not here; Download can be pressed.
    #[test]
    fn the_line_offers_the_data_with_its_licenses_and_source() {
        let (app, state) = window();
        show(&state.borrow(), &app);
        let line = app.get_film_data_line();
        assert_eq!(line.name, "spektrafilm (Andrea Volpato)");
        assert_eq!(
            line.license,
            "Profiles CC BY-SA 4.0; the rest under the repository's GPL-3.0-or-later"
        );
        assert!(
            line.purpose.ends_with("raw.githubusercontent.com"),
            "{}",
            line.purpose
        );
        assert_eq!(line.size, "12 MB");
        assert_eq!(line.status, not_fetched());
        assert_eq!(app.get_film_data_fetch_label(), tr!("Download"));
        assert!(app.get_film_data_fetch_enabled());
        // Shown with the models' lines.
        app.set_film_data_line(ModelLine::default());
        crate::panel::models::show(&mut state.borrow_mut(), &app);
        assert_eq!(app.get_film_data_line().size, "12 MB");
    }

    /// Download sends one fetch and puts a row on the jobs list with a
    /// Stop; the row and the line move by percent; landed, the row says
    /// so, the line says it is in the store, and Download is done with.
    #[test]
    fn a_download_is_a_row_that_lands() {
        let (app, state) = window();
        {
            let mut st = state.borrow_mut();
            fetch(&mut st, &app);
            fetch(&mut st, &app);
            assert_eq!(st.sheets.film.sent, 1, "one fetch at a time");
        }
        let row = |app: &App| app.get_jobs().row_data(0).expect("a row");
        assert_eq!(row(&app).phase, "running");
        assert!(row(&app).can_stop);
        assert_eq!(row(&app).progress, -1.0);
        assert!(!app.get_film_data_fetch_enabled());
        let total = film_fetch::bytes();
        deliver(
            &app,
            Outcome::FilmFetching {
                done: total / 2,
                total,
            },
        );
        assert!(row(&app).line.ends_with('%'), "{}", row(&app).line);
        assert_eq!(
            app.get_film_data_line().status,
            tr!("downloading {pct}%", pct = 50)
        );
        deliver(&app, Outcome::FilmFetched);
        assert_eq!(row(&app).phase, "done");
        assert_eq!(app.get_film_data_line().status, tr!("in the store"));
        assert!(!app.get_film_data_fetch_enabled());
        assert!(state.borrow().sheets.film.coming.is_none());
    }

    /// The data landed on an open raw whose edit carries a film: the
    /// open frame develops again (its last develop was without the
    /// film), and once the pack is offered to the window, as `install`
    /// offers the one the download read, the Film tab's button is there
    /// without a restart.
    #[test]
    fn a_film_waiting_on_the_data_develops_when_it_lands() {
        let app = crate::testing::window(1);
        let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
        app.invoke_select(0);
        app.set_raw_input(true);
        {
            let mut st = state.borrow_mut();
            st.develop.edit.film.enabled = true;
            st.develop.edit.film.negative = "test_film".into();
            st.develop.edit.film.paper = "test_paper".into();
            crate::panel::film::show(&app, &st.develop.edit.film);
        }
        let button = |app: &App| {
            crate::testing::settle(app);
            crate::testing::keyed(app, "StripIcon::root", "film").is_some()
        };
        assert!(!button(&app));
        let before = state.borrow().develop.generation;
        deliver(&app, Outcome::FilmFetched);
        for _ in 0..20 {
            i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(100));
            slint::platform::update_timers_and_animations();
        }
        assert!(
            state.borrow().develop.generation > before,
            "the open frame developed again"
        );
        crate::panel::film::offer(&app, greycard_engine::film::made_pack());
        assert!(button(&app), "the tab without a restart");
    }

    /// The row's Stop sets the download's stop; its landing, stopped,
    /// ends the row stopped, not failed, and Download can be pressed
    /// again.
    #[test]
    fn the_rows_stop_stops_the_download() {
        let (app, state) = window();
        fetch(&mut state.borrow_mut(), &app);
        let total = film_fetch::bytes();
        deliver(
            &app,
            Outcome::FilmFetching {
                done: total / 3,
                total,
            },
        );
        assert!(!app.get_status().is_empty());
        let id = app.get_jobs().row_data(0).unwrap().id;
        app.invoke_job_stopped(id);
        let stop = state
            .borrow()
            .sheets
            .film
            .coming
            .as_ref()
            .unwrap()
            .0
            .clone();
        assert!(stop.load(Ordering::Relaxed));
        deliver(
            &app,
            Outcome::FilmFetchFailed {
                message: "stopped".into(),
                stopped: true,
            },
        );
        let row = app.get_jobs().row_data(0).unwrap();
        assert_eq!(row.phase, "stopped");
        assert!(!app.get_jobs_failed());
        assert_eq!(app.get_film_data_line().status, not_fetched());
        assert_eq!(app.get_status(), "", "no download said once stopped");
        assert!(app.get_film_data_fetch_enabled());
    }

    /// A download that fails ends its row failed with why, and the
    /// line says it failed; Download can be pressed again.
    #[test]
    fn a_failed_download_says_why() {
        let (app, state) = window();
        fetch(&mut state.borrow_mut(), &app);
        deliver(
            &app,
            Outcome::FilmFetchFailed {
                message: "fetching x: no network".into(),
                stopped: false,
            },
        );
        let row = app.get_jobs().row_data(0).unwrap();
        assert_eq!(row.phase, "failed");
        assert!(row.line.contains("no network"), "{}", row.line);
        assert!(app.get_film_data_line().status.contains("no network"));
        assert!(app.get_film_data_fetch_enabled());
        fetch(&mut state.borrow_mut(), &app);
        assert_eq!(state.borrow().sheets.film.sent, 2);
    }

    /// The Models category's Download, found by its id and clicked,
    /// asks for the data once.
    #[test]
    fn the_settings_button_asks_for_the_data() {
        use slint::ComponentHandle as _;
        let (app, state) = window();
        app.window()
            .set_size(slint::LogicalSize::new(1500.0, 4000.0));
        app.set_settings_category("Models".into());
        app.invoke_settings_asked();
        crate::testing::settle(&app);
        assert_eq!(
            crate::testing::count_id(&app, "SettingsSheet::film-data-button"),
            1
        );
        crate::testing::click_id(&app, "SettingsSheet::film-data-button");
        crate::testing::settle(&app);
        assert_eq!(state.borrow().sheets.film.sent, 1);
        assert!(!app.get_film_data_fetch_enabled());
    }

    /// The offer in Settings, its download under way, and the Develop
    /// panel before and after the data lands, for the owner's eye,
    /// drawn by Slint's software renderer. Run with
    /// `GREYCARD_FILM_DATA_CAPTURES=DIR` and `--ignored`. No network:
    /// the landing is the worker's outcome, and the section's menus
    /// are filled as `panel::film::install` fills them from a pack.
    #[test]
    #[ignore]
    fn capture_the_film_data_offer() {
        use slint::ComponentHandle as _;
        let Some(dir) = std::env::var_os("GREYCARD_FILM_DATA_CAPTURES") else {
            return;
        };
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        crate::testing::drawing_backend();
        greycard_engine::film::pack();
        let app = crate::testing::window(1);
        let (_state, _worker) = crate::testing::state_for(&app, crate::testing::folder(1));
        app.invoke_select(0);
        let shot = |app: &App, name: &str, w: f32, h: f32| {
            app.window().set_size(slint::LogicalSize::new(w, h));
            for _ in 0..8 {
                i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(200));
                crate::testing::settle(app);
            }
            let s = app.window().take_snapshot().expect("a drawing backend");
            image::RgbaImage::from_raw(s.width(), s.height(), s.as_bytes().to_vec())
                .unwrap()
                .save(dir.join(format!("{name}.png")))
                .unwrap();
        };
        app.set_panel_tab("Develop".into());
        app.set_raw_input(true);
        app.set_collapsed_film(false);
        shot(&app, "3-develop-before", 1600.0, 1800.0);
        app.set_settings_category("Models".into());
        app.invoke_settings_asked();
        shot(&app, "1-settings-offer", 1600.0, 2600.0);
        app.invoke_film_data_fetch();
        let total = film_fetch::bytes();
        deliver(
            &app,
            Outcome::FilmFetching {
                done: total * 2 / 5,
                total,
            },
        );
        shot(&app, "2-settings-downloading", 1600.0, 2600.0);
        app.set_settings_open(false);
        app.set_jobs_shown(true);
        shot(&app, "2-jobs-downloading", 1600.0, 1000.0);
        app.set_jobs_shown(false);
        deliver(&app, Outcome::FilmFetched);
        app.invoke_settings_asked();
        shot(&app, "2-settings-landed", 1600.0, 2600.0);
        app.set_settings_open(false);
        let menu = |items: &[(&str, &str)]| {
            slint::ModelRc::new(slint::VecModel::from(
                items
                    .iter()
                    .map(|(k, l)| crate::MenuOption {
                        key: (*k).into(),
                        label: (*l).into(),
                    })
                    .collect::<Vec<_>>(),
            ))
        };
        app.set_film_negatives(menu(&[("kodak_portra_400", "Kodak Portra 400")]));
        app.set_film_papers(menu(&[("kodak_portra_endura", "Kodak Portra Endura")]));
        app.set_film_negative_name("Kodak Portra 400".into());
        app.set_film_paper_name("Kodak Portra Endura".into());
        app.set_film_known(true);
        app.set_film_available(true);
        shot(&app, "4-develop-after", 1600.0, 1800.0);
    }
}
