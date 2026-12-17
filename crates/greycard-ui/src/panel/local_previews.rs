//! Make local previews... in a folder's menu in the tree: a sheet that
//! counts what the folder's frames would take in the previews' cache
//! as it stands open (`Previews::estimate_folder`), and the run it
//! starts, a row on the jobs list that its Stop ends
//! (`Previews::make_folder`). Both run on a thread of their own and
//! land on the window's thread; the notes' previews of a folder made
//! ahead say why the run goes round the thumbnails' pool.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(not(test))]
use std::time::{Duration, Instant};

use slint::{ComponentHandle, ModelRc, VecModel};

use crate::previews::{AheadCount, Estimate};
use crate::worker::Worker;
use crate::{App, Fact, Shared, State, tr};

/// How often a count or a run says how far it has got.
#[cfg(not(test))]
const BEAT: Duration = Duration::from_millis(150);

/// How long a run told to stop is waited on before its row ends all
/// the same: a file read on a share gone away can hang in the system,
/// where no stop reaches it, until the system gives up on the share.
#[cfg(not(test))]
const STOP_WAIT: Duration = Duration::from_secs(5);

/// The sheet and the run, as they stand.
#[derive(Debug, Default)]
pub(crate) struct LocalPreviews {
    /// The folder the sheet is open on.
    asked: Option<Asked>,
    /// The run under way: its stop.
    running: Option<Arc<AtomicBool>>,
    /// Counted up at each run begun, so a run whose row was ended
    /// while it hung (`no_answer`) lands nowhere when it wakes.
    run: u64,
    /// Counted up at each count begun, so a count of a folder or a
    /// switch since left lands nowhere.
    token: u64,
    /// What a test would have had run on a thread, in place of the
    /// thread: the folder, whether below, and whether a run (else a
    /// count).
    #[cfg(test)]
    pub(crate) sent: Vec<(PathBuf, bool, bool)>,
}

#[derive(Debug)]
struct Asked {
    folder: PathBuf,
    below: bool,
    /// The count's stop: set when the sheet closes or the switch
    /// changes, so a share is not read for a count nobody waits on.
    stop: Arc<AtomicBool>,
    /// The count as far as it has got, and whether it has ended.
    count: Option<Estimate>,
    counted: bool,
}

/// The sheet opened on the tree's row `row`, its switch as the tree's
/// own, and its count begun.
pub(crate) fn open(st: &mut State, app: &App, worker: &Worker, row: usize) {
    let Some(r) = st.views.tree.row(row) else {
        return;
    };
    let folder = PathBuf::from(r.path.as_str());
    let has_below = r.children;
    let below = has_below && st.views.tree.subfolders;
    app.set_local_previews_title(
        // Sheet title: making the local previews of a folder, by its name
        tr!("Make local previews of {name}", name = r.name.as_str()).into(),
    );
    app.set_local_previews_path(r.path.clone());
    app.set_local_previews_has_below(has_below);
    app.set_local_previews_below(below);
    begin_count(st, app, worker, folder, below);
    app.set_local_previews_open(true);
}

/// A count begun of `folder`, any count before it stopped.
fn begin_count(st: &mut State, app: &App, worker: &Worker, folder: PathBuf, below: bool) {
    stop_count(st);
    let lp = &mut st.sheets.local_previews;
    lp.token += 1;
    let stop = Arc::new(AtomicBool::new(false));
    lp.asked = Some(Asked {
        folder: folder.clone(),
        below,
        stop: stop.clone(),
        count: None,
        counted: false,
    });
    show(st, app);
    let token = st.sheets.local_previews.token;
    let apart = st.views.jpegs_apart;
    spawn_count(st, worker, folder, below, apart, stop, token);
}

fn stop_count(st: &mut State) {
    if let Some(a) = st.sheets.local_previews.asked.take() {
        a.stop.store(true, Ordering::Relaxed);
    }
}

/// The sheet's switch flipped: counted again.
pub(crate) fn below_changed(st: &mut State, app: &App, worker: &Worker) {
    let Some(folder) = st
        .sheets
        .local_previews
        .asked
        .as_ref()
        .map(|a| a.folder.clone())
    else {
        return;
    };
    let below = app.get_local_previews_below();
    begin_count(st, app, worker, folder, below);
}

/// How far count `token` has got; `ended` once it has.
pub(crate) fn counted(st: &mut State, app: &App, token: u64, est: Estimate, ended: bool) {
    if st.sheets.local_previews.token != token {
        return;
    }
    let Some(a) = st.sheets.local_previews.asked.as_mut() else {
        return;
    };
    a.count = Some(est);
    a.counted = ended;
    show(st, app);
}

/// The sheet's figures, note and button from the count as it stands.
fn show(st: &State, app: &App) {
    let Some(a) = &st.sheets.local_previews.asked else {
        return;
    };
    let (facts, note, start) = words(a.count.as_ref(), a.counted);
    app.set_local_previews_facts(ModelRc::new(VecModel::from(facts)));
    app.set_local_previews_note(note.into());
    app.set_local_previews_start(start.into());
}

fn fact(value: String, label: String, quiet: bool, warn: bool) -> Fact {
    Fact {
        value: value.into(),
        label: label.into(),
        quiet,
        warn,
    }
}

/// The figures, the note under them, and the button's words (empty
/// for none) for a count as it stands.
fn words(est: Option<&Estimate>, counted: bool) -> (Vec<Fact>, String, String) {
    let Some(e) = est else {
        // Sheet: before the first frame is counted
        return (
            Vec::new(),
            tr!("Counting the frames..."),
            tr!("Make previews"),
        );
    };
    let facts = vec![
        // Sheet figure: the frames in the folder
        fact(e.frames.to_string(), tr!("Frames"), false, false),
        // Sheet figure: the frames whose local preview is kept already
        fact(e.kept.to_string(), tr!("Kept already"), true, false),
        // Sheet figure: the previews a run would make
        fact(e.to_make.to_string(), tr!("To make"), false, false),
        fact(
            format!("~{}", crate::archive::size_words(e.bytes)),
            // Sheet figure: the cache the previews to make would take
            tr!("Size"),
            false,
            e.fits < e.to_make,
        ),
    ];
    if e.gone {
        return (
            facts,
            tr!("The folder can no longer be read. Is the share still there?"),
            String::new(),
        );
    }
    if !counted {
        let note = tr!(
            // Sheet: the count under way, by frames looked at
            "Counting... {done} of {total}",
            done = e.counted,
            total = e.frames
        );
        return (facts, note, tr!("Make previews"));
    }
    let mut note = if e.frames == 0 {
        tr!("There are no frames here.")
    } else if e.to_make == 0 && e.thumbs_owed == 0 {
        tr!("Every frame here has its local preview already.")
    } else if e.to_make == 0 {
        tr!(
            "Every preview is kept; {n} frame is owed its thumbnails, made from it."
                | "Every preview is kept; {n} frames are owed their thumbnails, made from them."
                    % e.thumbs_owed
        )
    } else if e.cache_counting {
        tr!(
            "The cache is still being counted after the start, so the room left is not known yet; the run waits for the count."
        )
    } else if e.room_left == Some(0) {
        tr!("The previews' cache is full, or off in Settings: nothing would be kept.")
    } else if e.fits < e.to_make {
        tr!(
            "The previews' cache has room for {fits} of them ({room} left); the run stops when it is full.",
            fits = e.fits,
            room = crate::archive::size_words(e.room_left.unwrap_or(0))
        )
    } else {
        match e.room_left {
            Some(room) => tr!(
                "They fit the room left in the previews' cache ({room}).",
                room = crate::archive::size_words(room)
            ),
            None => String::new(),
        }
    };
    if e.outside > 0 {
        let outside = tr!(
            "{n} frame is under no root that is there now, and gets none."
                | "{n} frames are under no root that is there now, and get none." % e.outside
        );
        note = if note.is_empty() {
            outside
        } else {
            format!("{note} {outside}")
        };
    }
    let start = if e.to_make > 0 {
        // Sheet button: make the previews counted, by how many
        tr!("Make {n} preview" | "Make {n} previews" % e.to_make)
    } else if e.thumbs_owed > 0 {
        // Sheet button: make the thumbnails owed from the previews kept
        tr!("Make the thumbnails")
    } else {
        String::new()
    };
    (facts, note, start)
}

/// The sheet answered: closed, and with a yes the run begun.
pub(crate) fn answered(st: &mut State, app: &App, worker: &Worker, ok: bool) {
    app.set_local_previews_open(false);
    let asked = st.sheets.local_previews.asked.take();
    let Some(a) = asked else {
        return;
    };
    a.stop.store(true, Ordering::Relaxed);
    if !ok {
        return;
    }
    if st.sheets.local_previews.running.is_some() {
        app.set_status(tr!("Local previews are being made already; stop that run first.").into());
        return;
    }
    let stop = Arc::new(AtomicBool::new(false));
    st.sheets.local_previews.running = Some(stop.clone());
    st.sheets.local_previews.run += 1;
    let run = st.sheets.local_previews.run;
    let name = a
        .folder
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| a.folder.to_string_lossy().into_owned());
    st.work.jobs.start_work(
        // Jobs list: making the local previews of a folder, by its name
        tr!("Local previews of {name}", name = name),
        a.count.as_ref().map_or(0, |e| e.frames),
        crate::jobs::Kind::Previews,
        true,
    );
    st.work.jobs.show(app);
    let apart = st.views.jpegs_apart;
    spawn_run(st, worker, a.folder, a.below, apart, stop, run);
}

/// The run's row's Stop: heard between files, and a run that has not
/// landed [`STOP_WAIT`] later is let go (`no_answer`).
pub(crate) fn stop(st: &mut State, app: &App) {
    let Some(stop) = &st.sheets.local_previews.running else {
        return;
    };
    stop.store(true, Ordering::Relaxed);
    if let Some(id) = st.work.jobs.running_of(crate::jobs::Kind::Previews) {
        st.work.jobs.stopping(id);
        st.work.jobs.show(app);
    }
    let run = st.sheets.local_previews.run;
    wait_on_stop(st, run);
}

#[cfg(not(test))]
fn wait_on_stop(st: &State, run: u64) {
    let app = st.window.app.clone();
    slint::Timer::single_shot(STOP_WAIT, move || {
        let (Some(app), Some(state)) = (app.upgrade(), crate::STATE.with(|s| s.borrow().clone()))
        else {
            return;
        };
        if let Ok(mut st) = state.try_borrow_mut() {
            no_answer(&mut st, &app, run);
        };
    });
}

#[cfg(test)]
fn wait_on_stop(_st: &State, _run: u64) {}

/// Run `run`, told to stop, has not landed: its file read hangs on a
/// share gone away. Its row ends, said so, and a new run may begin;
/// the thread, once the system wakes it, lands nowhere.
pub(crate) fn no_answer(st: &mut State, app: &App, run: u64) {
    let lp = &mut st.sheets.local_previews;
    if lp.run != run || lp.running.is_none() {
        return;
    }
    lp.running = None;
    lp.run += 1;
    if let Some(id) = st.work.jobs.running_of(crate::jobs::Kind::Previews) {
        let line = tr!("stopped: the folder does not answer");
        st.work.jobs.finish(id, true, line.clone());
        st.work.jobs.show(app);
        app.set_status(line.into());
    }
}

/// How far run `run` has got.
pub(crate) fn progress(st: &mut State, app: &App, run: u64, c: &AheadCount) {
    if st.sheets.local_previews.run != run {
        return;
    }
    if let Some(id) = st.work.jobs.running_of(crate::jobs::Kind::Previews) {
        if c.waiting {
            let line = tr!("waiting for the cache to be counted");
            st.work.jobs.progress_of(id, 0, c.total, line);
            st.work.jobs.show(app);
            return;
        }
        let line = tr!(
            // Jobs list: the local previews' run, by frames looked at
            "{done} of {total}: {made} made, {kept} kept already",
            done = c.done,
            total = c.total,
            made = c.made,
            kept = c.kept
        );
        st.work.jobs.progress_of(id, c.done, c.total, line);
        st.work.jobs.show(app);
    }
}

/// Run `run` over, however it went.
pub(crate) fn landed(st: &mut State, app: &App, run: u64, c: &AheadCount) {
    if st.sheets.local_previews.run != run {
        return;
    }
    st.sheets.local_previews.running = None;
    let Some(id) = st.work.jobs.running_of(crate::jobs::Kind::Previews) else {
        return;
    };
    let line = end_line(c);
    if c.failed > 0 {
        st.work.jobs.mark_failed(id);
    }
    st.work.jobs.finish(id, c.stopped || c.gone, line.clone());
    st.work.jobs.show(app);
    app.set_status(line.into());
}

/// What the run's row says at its end.
fn end_line(c: &AheadCount) -> String {
    let mut line = tr!(
        // Jobs list: a local previews' run ended, by previews made and their size
        "{made} made ({size}), {kept} kept already",
        made = c.made,
        size = crate::archive::size_words(c.bytes),
        kept = c.kept
    );
    if c.failed > 0 {
        let failed = tr!("{n} could not be read" | "{n} could not be read" % c.failed);
        line = format!("{line}; {failed}");
    }
    if c.off {
        return tr!("The previews' cache is off in Settings; nothing was made.");
    }
    if c.gone {
        line = format!(
            "{line}; {}",
            tr!("stopped: the folder can no longer be read")
        );
    } else if c.full {
        line = format!("{line}; {}", tr!("stopped: the previews' cache is full"));
    } else if c.stopped {
        line = format!("{line}; {}", tr!("stopped"));
    }
    line
}

/// Land `f` on the window's thread, with the state, the window and the
/// worker.
#[cfg(not(test))]
fn land(app: slint::Weak<App>, f: impl FnOnce(&mut State, &App) + Send + 'static) {
    let _ = slint::invoke_from_event_loop(move || {
        let (Some(app), Some(state)) = (app.upgrade(), crate::STATE.with(|s| s.borrow().clone()))
        else {
            return;
        };
        f(&mut state.borrow_mut(), &app);
    });
}

/// The count on a thread of its own, landing as it goes.
#[cfg(not(test))]
fn spawn_count(
    st: &mut State,
    worker: &Worker,
    folder: PathBuf,
    below: bool,
    apart: bool,
    stop: Arc<AtomicBool>,
    token: u64,
) {
    let previews = worker.previews();
    let app = st.window.app.clone();
    let spawned = std::thread::Builder::new()
        .name("local previews count".into())
        .spawn(move || {
            let mut beat = Instant::now();
            let est = previews.estimate_folder(&folder, below, apart, &stop, |e| {
                if beat.elapsed() >= BEAT {
                    beat = Instant::now();
                    let e = *e;
                    land(app.clone(), move |st, app| {
                        counted(st, app, token, e, false)
                    });
                }
            });
            land(app, move |st, app| counted(st, app, token, est, true));
        });
    if let Err(e) = spawned {
        tracing::warn!("local previews: no thread for the count: {e}");
    }
}

/// The run on a thread of its own, landing as it goes.
#[cfg(not(test))]
fn spawn_run(
    st: &mut State,
    worker: &Worker,
    folder: PathBuf,
    below: bool,
    apart: bool,
    stop: Arc<AtomicBool>,
    run: u64,
) {
    let previews = worker.previews();
    let app = st.window.app.clone();
    let spawned = std::thread::Builder::new()
        .name("local previews".into())
        .spawn(move || {
            let mut beat = Instant::now();
            let mut waiting = false;
            let count = previews.make_folder(&folder, below, apart, &stop, |c| {
                // A wait for the cache's count said at once, as its end.
                if beat.elapsed() >= BEAT || c.waiting != waiting {
                    beat = Instant::now();
                    waiting = c.waiting;
                    let c = *c;
                    land(app.clone(), move |st, app| progress(st, app, run, &c));
                }
            });
            land(app, move |st, app| landed(st, app, run, &count));
        });
    if let Err(e) = spawned {
        tracing::warn!("local previews: no thread for the run: {e}");
        let ended = AheadCount {
            stopped: true,
            ..AheadCount::default()
        };
        if let Some(app) = st.window.app.upgrade() {
            landed(st, &app, run, &ended);
        }
    }
}

#[cfg(test)]
fn spawn_count(
    st: &mut State,
    _worker: &Worker,
    folder: PathBuf,
    below: bool,
    _apart: bool,
    _stop: Arc<AtomicBool>,
    _token: u64,
) {
    st.sheets.local_previews.sent.push((folder, below, false));
}

#[cfg(test)]
fn spawn_run(
    st: &mut State,
    _worker: &Worker,
    folder: PathBuf,
    below: bool,
    _apart: bool,
    _stop: Arc<AtomicBool>,
    _run: u64,
) {
    st.sheets.local_previews.sent.push((folder, below, true));
}

/// The tree's menu entry and the sheet's switch and answer.
pub(crate) fn install(app: &App, state: &Rc<Shared>, worker: &Rc<Worker>) {
    {
        let (state, worker, app_weak) = (state.clone(), worker.clone(), app.as_weak());
        app.on_folder_tree_make_previews(move |row| {
            if let (Some(app), Ok(row)) = (app_weak.upgrade(), usize::try_from(row)) {
                open(&mut state.borrow_mut(), &app, &worker, row);
            }
        });
    }
    {
        let (state, worker, app_weak) = (state.clone(), worker.clone(), app.as_weak());
        app.on_local_previews_below_changed(move || {
            if let Some(app) = app_weak.upgrade() {
                below_changed(&mut state.borrow_mut(), &app, &worker);
            }
        });
    }
    {
        let (state, worker, app_weak) = (state.clone(), worker.clone(), app.as_weak());
        app.on_local_previews_answered(move |ok| {
            if let Some(app) = app_weak.upgrade() {
                answered(&mut state.borrow_mut(), &app, &worker, ok);
            }
        });
    }
}

/// The folder a test's sheet is open on.
#[cfg(test)]
pub(crate) fn asked_folder(st: &State) -> Option<&std::path::Path> {
    st.sheets
        .local_previews
        .asked
        .as_ref()
        .map(|a| a.folder.as_path())
}

#[cfg(test)]
mod tests;
