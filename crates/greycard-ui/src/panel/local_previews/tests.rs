use std::path::PathBuf;

use slint::Model as _;

use super::*;
use crate::FolderRow;

/// A window whose tree shows a shoot with a folder under it.
fn window() -> (App, Rc<Shared>) {
    let app = crate::testing::window(0);
    let (state, _worker) = crate::testing::state_for(&app, Vec::new());
    let row = |name: &str, path: &str, depth: i32, children: bool| FolderRow {
        name: name.into(),
        path: path.into(),
        depth,
        count: 4,
        children,
        expanded: true,
        open: false,
    };
    state.borrow().views.tree.set_rows(vec![
        row("Shoot", "/nas/Shoot", 0, true),
        row("Day 2", "/nas/Shoot/Day 2", 1, false),
    ]);
    (app, state)
}

fn count(frames: usize, kept: usize, to_make: usize) -> Estimate {
    Estimate {
        frames,
        counted: frames,
        kept,
        to_make,
        per_frame: 500_000,
        bytes: to_make as u64 * 500_000,
        room_left: Some(100_000_000),
        fits: to_make,
        ..Estimate::default()
    }
}

fn values(app: &App) -> Vec<String> {
    app.get_local_previews_facts()
        .iter()
        .map(|f| f.value.to_string())
        .collect()
}

/// The menu's entry opens the sheet on its row's folder, the switch
/// offered where the folder has folders under it and set as the tree's
/// own, and a count begun of it.
#[test]
fn the_menu_opens_the_sheet_and_counts_the_folder() {
    let (app, state) = window();
    state.borrow_mut().views.tree.subfolders = true;
    app.invoke_folder_tree_make_previews(0);
    assert!(app.get_local_previews_open());
    assert_eq!(
        app.get_local_previews_title(),
        "Make local previews of Shoot"
    );
    assert_eq!(app.get_local_previews_path(), "/nas/Shoot");
    assert!(app.get_local_previews_has_below());
    assert!(app.get_local_previews_below());
    assert_eq!(app.get_local_previews_note(), "Counting the frames...");
    let st = state.borrow();
    assert_eq!(
        st.sheets.local_previews.sent,
        vec![(PathBuf::from("/nas/Shoot"), true, false)]
    );
    assert_eq!(asked_folder(&st), Some(std::path::Path::new("/nas/Shoot")));
}

/// A folder with none under it has no switch, and is counted alone.
#[test]
fn a_folder_with_none_under_it_has_no_switch() {
    let (app, state) = window();
    state.borrow_mut().views.tree.subfolders = true;
    app.invoke_folder_tree_make_previews(1);
    assert!(!app.get_local_previews_has_below());
    assert!(!app.get_local_previews_below());
    assert_eq!(
        state.borrow().sheets.local_previews.sent,
        vec![(PathBuf::from("/nas/Shoot/Day 2"), false, false)]
    );
}

/// The count lands in the figures as it goes; one from before the
/// switch changed lands nowhere; at its end the button says how many
/// it makes.
#[test]
fn the_count_fills_the_sheet_and_a_stale_one_is_dropped() {
    let (app, state) = window();
    app.invoke_folder_tree_make_previews(0);
    let first = state.borrow().sheets.local_previews.token;
    {
        let mut half = count(10, 2, 3);
        half.counted = 5;
        counted(&mut state.borrow_mut(), &app, first, half, false);
    }
    assert_eq!(values(&app), ["10", "2", "3", "~1.5 MB"]);
    assert_eq!(app.get_local_previews_note(), "Counting... 5 of 10");
    assert_eq!(app.get_local_previews_start(), "Make previews");

    app.set_local_previews_below(true);
    app.invoke_local_previews_below_changed();
    assert_eq!(
        state.borrow().sheets.local_previews.sent.last(),
        Some(&(PathBuf::from("/nas/Shoot"), true, false))
    );
    counted(&mut state.borrow_mut(), &app, first, count(99, 0, 99), true);
    assert!(values(&app).is_empty(), "the old count is dropped");

    let now = state.borrow().sheets.local_previews.token;
    counted(&mut state.borrow_mut(), &app, now, count(20, 8, 12), true);
    assert_eq!(values(&app), ["20", "8", "12", "~6.0 MB"]);
    assert_eq!(
        app.get_local_previews_note(),
        "They fit the room left in the previews' cache (100.0 MB)."
    );
    assert_eq!(app.get_local_previews_start(), "Make 12 previews");
}

/// What the note says for a folder with nothing to make, one that
/// only owes thumbnails, one larger than the room, and one partly
/// under no root there now.
#[test]
fn the_note_says_what_a_run_would_come_to() {
    let (_, note, start) = words(Some(&count(5, 5, 0)), true);
    assert_eq!(note, "Every frame here has its local preview already.");
    assert_eq!(start, "", "nothing to press");

    let mut owed = count(5, 5, 0);
    owed.thumbs_owed = 2;
    let (_, note, start) = words(Some(&owed), true);
    assert_eq!(
        note,
        "Every preview is kept; 2 frames are owed their thumbnails, made from them."
    );
    assert_eq!(start, "Make the thumbnails");

    let mut big = count(900, 0, 900);
    big.room_left = Some(200_000_000);
    big.fits = 400;
    let (facts, note, start) = words(Some(&big), true);
    assert_eq!(
        note,
        "The previews' cache has room for 400 of them (200.0 MB left); the run stops when it is full."
    );
    assert!(facts[3].warn, "the size in red");
    assert_eq!(start, "Make 900 previews");

    let mut full = count(3, 0, 3);
    full.room_left = Some(0);
    full.fits = 0;
    let (_, note, _) = words(Some(&full), true);
    assert_eq!(
        note,
        "The previews' cache is full, or off in Settings: nothing would be kept."
    );

    let mut away = count(4, 0, 3);
    away.outside = 1;
    let (_, note, _) = words(Some(&away), true);
    assert!(
        note.ends_with("1 frame is under no root that is there now, and gets none."),
        "{note}"
    );
}

/// Cancel closes the sheet, stops its count, and starts nothing.
#[test]
fn cancel_starts_nothing() {
    let (app, state) = window();
    app.invoke_folder_tree_make_previews(0);
    app.invoke_local_previews_answered(false);
    assert!(!app.get_local_previews_open());
    let st = state.borrow();
    assert!(asked_folder(&st).is_none());
    assert_eq!(st.sheets.local_previews.sent.len(), 1, "the count alone");
    assert_eq!(app.get_jobs().row_count(), 0);
}

/// The yes puts a row on the jobs list with a Stop, and starts the
/// run; the row moves as it goes, its Stop stops the run, and its end
/// says what was made.
#[test]
fn a_run_is_a_row_on_the_jobs_list_that_stops() {
    let (app, state) = window();
    app.invoke_folder_tree_make_previews(1);
    let token = state.borrow().sheets.local_previews.token;
    counted(&mut state.borrow_mut(), &app, token, count(4, 1, 3), true);
    app.invoke_local_previews_answered(true);
    assert!(!app.get_local_previews_open());
    assert_eq!(
        state.borrow().sheets.local_previews.sent.last(),
        Some(&(PathBuf::from("/nas/Shoot/Day 2"), false, true))
    );
    let row = |app: &App| app.get_jobs().row_data(0).expect("a row");
    assert_eq!(row(&app).name, "Local previews of Day 2");
    assert_eq!(row(&app).phase, "running");
    assert!(row(&app).can_stop);

    let mut c = AheadCount {
        total: 4,
        done: 2,
        made: 1,
        kept: 1,
        bytes: 500_000,
        ..AheadCount::default()
    };
    let run = state.borrow().sheets.local_previews.run;
    progress(&mut state.borrow_mut(), &app, run, &c);
    assert_eq!(row(&app).line, "2 of 4: 1 made, 1 kept already");
    assert_eq!(row(&app).progress, 0.5);

    // A second yes while it runs starts no second run.
    app.invoke_folder_tree_make_previews(0);
    app.invoke_local_previews_answered(true);
    assert_eq!(app.get_jobs().row_count(), 1);
    assert!(app.get_status().contains("being made already"));

    let id = row(&app).id;
    app.invoke_job_stopped(id);
    let stop = state
        .borrow()
        .sheets
        .local_previews
        .running
        .clone()
        .expect("still running until it lands");
    assert!(stop.load(Ordering::Relaxed));
    assert_eq!(row(&app).phase, "stopping");

    c.stopped = true;
    landed(&mut state.borrow_mut(), &app, run, &c);
    assert_eq!(row(&app).phase, "stopped");
    assert_eq!(row(&app).line, "1 made (500 KB), 1 kept already; stopped");
    assert!(state.borrow().sheets.local_previews.running.is_none());
}

/// A run that ends on a full cache, or with frames it could not read,
/// says so; the second marks the row failed.
#[test]
fn a_run_says_when_the_cache_filled_or_a_frame_failed() {
    let full = AheadCount {
        total: 9,
        done: 5,
        made: 5,
        bytes: 2_500_000,
        full: true,
        ..AheadCount::default()
    };
    assert_eq!(
        end_line(&full),
        "5 made (2.5 MB), 0 kept already; stopped: the previews' cache is full"
    );

    let (app, state) = window();
    app.invoke_folder_tree_make_previews(1);
    app.invoke_local_previews_answered(true);
    let failed = AheadCount {
        total: 3,
        done: 3,
        made: 2,
        bytes: 1_000_000,
        failed: 1,
        ..AheadCount::default()
    };
    let run = state.borrow().sheets.local_previews.run;
    landed(&mut state.borrow_mut(), &app, run, &failed);
    let row = app.get_jobs().row_data(0).expect("a row");
    assert_eq!(row.phase, "failed");
    assert_eq!(
        row.line,
        "2 made (1.0 MB), 0 kept already; 1 could not be read"
    );
}

/// A folder that can no longer be read says so and offers nothing to
/// press; a cache not counted yet says the room is not known, and does
/// not say nothing fits.
#[test]
fn the_note_says_when_the_share_is_gone_or_the_cache_not_counted() {
    let gone = Estimate {
        gone: true,
        ..Estimate::default()
    };
    let (_, note, start) = words(Some(&gone), false);
    assert_eq!(
        note,
        "The folder can no longer be read. Is the share still there?"
    );
    assert_eq!(start, "");

    let mut counting = count(4, 0, 4);
    counting.room_left = None;
    counting.cache_counting = true;
    let (facts, note, start) = words(Some(&counting), true);
    assert!(
        note.starts_with("The cache is still being counted"),
        "{note}"
    );
    assert!(!facts[3].warn, "not said to be too large");
    assert_eq!(start, "Make 4 previews");
}

/// A run waiting for the cache's count says so on its row; one that
/// ends on a folder gone, or with the cache off, says that.
#[test]
fn a_run_says_when_it_waits_or_the_folder_went() {
    let (app, state) = window();
    app.invoke_folder_tree_make_previews(1);
    app.invoke_local_previews_answered(true);
    let run = state.borrow().sheets.local_previews.run;
    let waiting = AheadCount {
        total: 4,
        waiting: true,
        ..AheadCount::default()
    };
    progress(&mut state.borrow_mut(), &app, run, &waiting);
    let row = |app: &App| app.get_jobs().row_data(0).expect("a row");
    assert_eq!(row(&app).line, "Waiting for the cache to be counted");

    let gone = AheadCount {
        total: 4,
        done: 1,
        made: 1,
        bytes: 500_000,
        gone: true,
        ..AheadCount::default()
    };
    landed(&mut state.borrow_mut(), &app, run, &gone);
    assert_eq!(row(&app).phase, "stopped");
    assert_eq!(
        row(&app).line,
        "1 made (500 KB), 0 kept already; stopped: the folder can no longer be read"
    );

    let off = AheadCount {
        off: true,
        ..AheadCount::default()
    };
    assert_eq!(
        end_line(&off),
        "The previews' cache is off in Settings; nothing was made."
    );
}

/// A run told to stop that does not land (its read hangs on a share
/// gone away) has its row ended all the same, and a new run may begin;
/// when the hung run wakes and lands, it lands nowhere.
#[test]
fn a_stopped_run_that_hangs_is_let_go() {
    let (app, state) = window();
    app.invoke_folder_tree_make_previews(1);
    app.invoke_local_previews_answered(true);
    let run = state.borrow().sheets.local_previews.run;
    let id = app.get_jobs().row_data(0).expect("a row").id;
    app.invoke_job_stopped(id);
    no_answer(&mut state.borrow_mut(), &app, run);
    let row = app.get_jobs().row_data(0).expect("a row");
    assert_eq!(row.phase, "stopped");
    assert_eq!(row.line, "Stopped: the folder does not answer");
    assert!(state.borrow().sheets.local_previews.running.is_none());

    app.invoke_folder_tree_make_previews(0);
    app.invoke_local_previews_answered(true);
    assert!(
        state.borrow().sheets.local_previews.running.is_some(),
        "a new run"
    );
    let late = AheadCount {
        stopped: true,
        ..AheadCount::default()
    };
    landed(&mut state.borrow_mut(), &app, run, &late);
    assert!(
        state.borrow().sheets.local_previews.running.is_some(),
        "the late landing ended nothing"
    );
}
