//! A paste onto many frames in the grid, as the window and the
//! thumbnails' pool take it (§452), and the marks a tile wears while
//! its picture is behind its edit.

use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use greycard_edit::Edit;
use greycard_edit::preset::{Choice, Section};
use greycard_engine::testing::edited::{mean, scratch};

use crate::edited_pictures::BIG;
use crate::worker::{Outcome, Worker};

/// The window, its own worker with the pool's threads, and `n` PNGs
/// in a scratch folder, every frame at the default edit and its
/// camera's picture in hand; no frame open in the editor, as in the
/// grid, and the rows `0..=3` on screen, the rows near them `0..8`.
struct Grid {
    app: crate::App,
    state: Rc<crate::Shared>,
    worker: Rc<Worker>,
    rx: std::sync::mpsc::Receiver<Outcome>,
    /// The frames whose edit's pictures the pool kept, by cell.
    kept: HashSet<usize>,
    /// How many develops of the open frame landed.
    developed: usize,
    dir: crate::testing::Scratch,
}

impl Grid {
    /// With `copies`, every frame the same picture (one content, as
    /// copies of a card or second links have it); else each its own.
    fn new(name: &str, n: usize, copies: bool) -> Self {
        let dir = scratch(name);
        let files: Vec<PathBuf> = (0..n)
            .map(|i| {
                let path = dir.join(format!("f{i:02}.png"));
                let blue = if copies { 50 } else { 40 + i as u8 };
                image::RgbImage::from_fn(300, 200, |x, y| {
                    image::Rgb([(30 + x / 6) as u8, (40 + y / 5) as u8, blue])
                })
                .save(&path)
                .unwrap();
                path
            })
            .collect();
        let app = crate::testing::window(n);
        let (tx, rx) = std::sync::mpsc::channel();
        let tx = Mutex::new(tx);
        let worker = Rc::new(Worker::new(move |o| {
            let _ = tx.lock().unwrap().send(o);
        }));
        worker.set_thumb_cache(Some(
            greycard_library::thumbs::Thumbs::at(
                dir.join("thumbs"),
                greycard_library::thumbs::DEFAULT_CAP,
            )
            .with_previews(BIG, greycard_library::thumbs::DEFAULT_PREVIEW_CAP),
        ));
        crate::WORKER.with(|w| *w.borrow_mut() = Some(worker.clone()));
        let state = crate::testing::state_with(&app, files, worker.clone());
        {
            let mut st = state.borrow_mut();
            st.window.write_sidecars = true;
            for s in &mut st.sidecars {
                s.record(Edit::for_picture());
            }
            crate::panel::browser::rebuild_browser(&mut st, &app);
            super::note_list(&st, &worker);
            worker.set_open_frame(None);
            // Every row near at first, so the camera's pictures are all
            // made, as a warm folder has them.
            crate::panel::browser::near_shown(&mut st, &worker, 0, n - 1);
            for i in 0..n {
                worker.send(crate::rows::thumb_job(&st, i));
            }
        }
        let mut grid = Self {
            app,
            state,
            worker,
            rx,
            dir,
            kept: HashSet::new(),
            developed: 0,
        };
        grid.pump(
            &|st| st.views.thumb_base.iter().all(Option::is_some),
            "the camera's pictures",
        );
        {
            let mut st = grid.state.borrow_mut();
            crate::panel::browser::near_shown(&mut st, &grid.worker, 0, 3);
        }
        grid
    }

    /// The window takes in what comes, as its event loop would, until
    /// `until` holds.
    fn pump(&mut self, until: &dyn Fn(&crate::State) -> bool, what: &str) {
        let deadline = Instant::now() + Duration::from_secs(120);
        while !until(&self.state.borrow()) {
            assert!(Instant::now() < deadline, "waiting for {what}");
            self.take(Duration::from_millis(100));
        }
    }

    /// One outcome, if one comes within `wait`, taken in.
    fn take(&mut self, wait: Duration) -> bool {
        let Ok(outcome) = self.rx.recv_timeout(wait) else {
            return false;
        };
        if let Outcome::EditedKept { frame } = &outcome
            && let Some(c) = self.state.borrow().find_cell(frame)
        {
            self.kept.insert(c);
        }
        if matches!(outcome, Outcome::Developed { .. }) {
            self.developed += 1;
        }
        if matches!(
            outcome,
            Outcome::Thumbnail { .. }
                | Outcome::NoThumbnail { .. }
                | Outcome::Thumbnails(_)
                | Outcome::EditedKept { .. }
        ) {
            crate::panel::deliver::deliver(&self.app, outcome);
        }
        true
    }

    /// Everything that comes until nothing has for `quiet`.
    fn settle(&mut self, quiet: Duration) {
        while self.take(quiet) {}
    }

    /// The mean of the picture cell `c` holds.
    fn brightness(&self, c: usize) -> f64 {
        let st = self.state.borrow();
        let (_, _, rgb) = st.views.thumb_base[c].as_ref().expect("a picture held");
        mean(rgb)
    }

    /// Cell `c`'s row as the strip and the grid draw it.
    fn tile(&self, c: usize) -> crate::Thumb {
        use slint::Model;
        let st = self.state.borrow();
        let row = crate::panel::browser::row_of(&st, c).expect("a row");
        self.app.get_thumbs().row_data(row).expect("its row")
    }

    /// How many of the element `id` the window draws.
    fn count(&self, id: &str) -> usize {
        crate::testing::count_id(&self.app, id)
    }

    /// The pointer resting on the `nth` element `id`: the window's tip
    /// then.
    fn tip_over(&self, id: &str, nth: usize) -> String {
        use slint::ComponentHandle;
        use slint::platform::WindowEvent;
        crate::testing::settle(&self.app);
        let element = i_slint_backend_testing::ElementHandle::find_by_element_id(&self.app, id)
            .nth(nth)
            .unwrap_or_else(|| panic!("no {id}"));
        let (at, size) = (element.absolute_position(), element.size());
        let middle = slint::LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0);
        self.app
            .window()
            .dispatch_event(WindowEvent::PointerMoved { position: middle });
        slint::platform::update_timers_and_animations();
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(800));
        slint::platform::update_timers_and_animations();
        let tip = self.app.get_tip_text().to_string();
        // Away again, for the next.
        self.app.window().dispatch_event(WindowEvent::PointerMoved {
            position: slint::LogicalPosition::new(0.0, 0.0),
        });
        slint::platform::update_timers_and_animations();
        tip
    }

    /// Frame 0 brightened a stop, copied, and pasted onto `targets`.
    fn paste_bright_onto(&self, targets: &[usize]) {
        let mut st = self.state.borrow_mut();
        let mut bright = Edit::for_picture();
        bright.light.exposure = 1.0;
        st.sidecars[0].record(bright);
        crate::panel::sync::copy_settings_of(&mut st, &self.app, 0);
        assert_eq!(
            st.sheets.clipboard.as_ref().map(|c| c.edit.light.exposure),
            Some(1.0),
            "the copy is frame 0's"
        );
        let synced = crate::panel::sync::paste_onto(
            &mut st,
            &self.app,
            &self.worker,
            targets,
            &Choice::whole(&[Section::Light]),
            &[],
            |_, _| None,
        );
        assert_eq!(synced.moved, targets, "every target moved");
    }

    fn end(self) {
        crate::WORKER.with(|w| *w.borrow_mut() = None);
        crate::STATE.with(|s| *s.borrow_mut() = None);
        // The pool's makings too, or a thumbnail written after the
        // removal makes the folder again.
        assert!(
            self.worker.stop_all(Duration::from_secs(20)),
            "the worker stops"
        );
        crate::testing::remove_scratch(self.state, &self.dir);
    }
}

/// A paste over 39 of 40 frames in the grid, none of them open, rows
/// `0..=3` on screen: the frames on and near them are made again from
/// the paste without being opened, and the far ones wait for a scroll,
/// a far one made once one brings it near.
fn a_paste_remakes_the_near_frames(name: &str, copies: bool) {
    const N: usize = 40;
    let mut grid = Grid::new(name, N, copies);
    let camera: Vec<f64> = (0..N).map(|c| grid.brightness(c)).collect();
    let brighter = |st: &crate::State, c: usize| {
        st.views.thumb_base[c]
            .as_ref()
            .is_some_and(|(_, _, rgb)| mean(rgb) > camera[c] + 20.0)
    };
    let targets: Vec<usize> = (1..N).collect();
    grid.paste_bright_onto(&targets);
    // The rows near those on screen are 0..8.
    let near: Vec<usize> = (1..8).collect();
    grid.pump(
        &|st| near.iter().all(|&c| brighter(st, c)),
        "the near frames' pictures from the paste",
    );
    grid.settle(Duration::from_millis(1500));
    for &c in &near {
        assert!(grid.kept.contains(&c), "frame {c}: the pool said it kept");
    }
    let far: Vec<usize> = grid.kept.iter().copied().filter(|&c| c >= 8).collect();
    assert!(far.is_empty(), "far frames waited for a scroll: {far:?}");
    assert!(
        (grid.brightness(30) - camera[30]).abs() < 1.0,
        "the camera's"
    );
    assert!(grid.tile(30).behind, "a far tile keeps its hourglass");
    for &c in &near {
        assert!(
            !grid.tile(c).behind,
            "frame {c}'s hourglass gone with its picture"
        );
    }
    // Scrolled to it: made, and its hourglass gone.
    {
        let mut st = grid.state.borrow_mut();
        crate::panel::browser::near_shown(&mut st, &grid.worker, 28, 31);
    }
    grid.pump(&|st| brighter(st, 30), "the far frame once near");
    grid.pump(
        &|st| !crate::panel::browser::picture_marks(st, 30).0,
        "the far frame's hourglass gone",
    );
    grid.end();
}

/// The check the roadmap asked for first (§452), on frames each of its
/// own content: it held before the change beside it.
#[test]
fn a_paste_in_the_grid_remakes_the_frames_near_the_screen_unopened() {
    a_paste_remakes_the_near_frames("paste-near", false);
}

/// The same over copies of one picture, whose edit's pictures are kept
/// by their content: the first making had the others find the picture
/// in hand and give up, and only its own cell heard of the pictures,
/// so the rest stayed on the camera's until each was opened.
#[test]
fn a_paste_onto_copies_of_one_picture_remakes_each_near_one() {
    a_paste_remakes_the_near_frames("paste-copies", true);
}

/// A tile whose picture is behind its edit wears the hourglass from
/// the paste until the edit's picture shows, then the pencil alone and
/// a tip that says the edit is what it shows; one whose edit's picture
/// cannot be made (a look not in the look directory) wears the warning
/// in its place, and keeps the camera's. Each mark has its tip.
#[test]
fn a_tile_is_marked_while_its_picture_is_behind_its_edit_and_where_it_failed() {
    const BEHIND: &str = "ThumbMarks::behind-mark";
    const UNMADE: &str = "ThumbMarks::unmade-mark";
    let mut grid = Grid::new("marks", 6, false);
    assert_eq!((grid.count(BEHIND), grid.count(UNMADE)), (0, 0));
    let t = grid.tile(1);
    assert!(!t.behind && !t.unmade);
    assert_eq!(t.shows, 0, "a PNG shows itself: nothing to say");
    let camera = grid.brightness(1);
    let camera2 = grid.brightness(2);
    let camera4 = grid.brightness(4);
    // Pasted onto: behind at once, and drawn so.
    grid.paste_bright_onto(&[1, 4]);
    assert!(grid.tile(1).behind, "behind from the paste");
    assert_eq!(grid.count(BEHIND), 2, "the hourglass, on the two cells");
    let waiting = grid.tip_over(BEHIND, 0);
    assert!(!waiting.is_empty(), "the hourglass has its tip");
    // The edit's picture lands: the hourglass goes, the tile shows the edit.
    grid.pump(
        &|st| {
            let lit = |c: usize, was: f64| {
                let (_, _, rgb) = st.views.thumb_base[c].as_ref().unwrap();
                mean(rgb) > was + 20.0
            };
            lit(1, camera) && lit(4, camera4)
        },
        "the edit's picture",
    );
    grid.settle(Duration::from_millis(300));
    let t = grid.tile(1);
    assert!(!t.behind && !t.unmade, "the mark gone with its picture");
    assert_eq!(t.shows, 2, "the edit's picture");
    assert_eq!(grid.count(BEHIND), 0);
    let showing = grid.tip_over("ThumbMarks::edited-mark", 0);
    assert!(!showing.is_empty() && showing != waiting, "{showing:?}");
    // A rating and a label over the edited frames change no picture: no
    // hourglass.
    {
        let mut st = grid.state.borrow_mut();
        crate::panel::browser::set_meta(
            &mut st,
            &grid.app,
            &[1, 4],
            greycard_edit::meta::Change::Rating(3),
        );
        crate::panel::browser::set_meta(
            &mut st,
            &grid.app,
            &[1, 4],
            greycard_edit::meta::Change::Label(greycard_edit::meta::Label::Red),
        );
        assert_eq!(st.sidecars[1].meta.rating, 3, "rated");
    }
    assert_eq!(grid.count(BEHIND), 0, "no hourglass for a rating");
    grid.settle(Duration::from_millis(300));
    assert_eq!(grid.count(BEHIND), 0);
    assert_eq!(grid.tile(1).shows, 2);
    // A look the look directory does not have: never made.
    {
        let mut st = grid.state.borrow_mut();
        let mut e = Edit::for_picture();
        e.light.exposure = 1.0;
        e.look_lut = greycard_edit::LookLut {
            enabled: true,
            lut: greycard_edit::look::LutChoice::Named("Not here at all".into()),
            strength: 1.0,
        };
        st.sidecars[2].record(e);
        assert!(crate::sidecars::save_sidecar(&mut st, 2));
    }
    assert!(grid.tile(2).behind, "behind from the save");
    grid.pump(
        &|st| crate::panel::browser::picture_marks(st, 2).1,
        "the warning",
    );
    grid.settle(Duration::from_millis(300));
    let t = grid.tile(2);
    assert!(
        t.unmade && !t.behind,
        "the warning in the hourglass's place"
    );
    assert_eq!((grid.count(BEHIND), grid.count(UNMADE)), (0, 1));
    assert!((grid.brightness(2) - camera2).abs() < 1.0, "the camera's");
    let failed = grid.tip_over(UNMADE, 0);
    assert!(!failed.is_empty() && failed != waiting, "{failed:?}");
    // The grid draws the same marks on its cells.
    grid.app.set_grid_open(true);
    crate::testing::settle(&grid.app);
    assert_eq!(grid.count(UNMADE), 2, "the strip's and the grid's");
    let tips: Vec<String> = (0..2).map(|nth| grid.tip_over(UNMADE, nth)).collect();
    assert!(
        tips.contains(&failed),
        "the grid's cell has the tip too: {tips:?}"
    );
    grid.end();
}

/// Which picture a tile says it shows: a raw's camera preview, its
/// edit's picture once that came, and nothing for a cell with no
/// picture yet; a save marks it behind until the next picture comes.
#[test]
fn the_marks_say_which_picture_a_raw_s_tile_shows() {
    use crate::edited_pictures::Picture;
    use crate::panel::browser::picture_marks;
    let app = crate::testing::window(2);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    let mut st = state.borrow_mut();
    assert_eq!(picture_marks(&st, 0), (false, false, 0), "no picture yet");
    st.views.thumb_base[0] = Some((2, 2, vec![0; 12]));
    assert_eq!(
        picture_marks(&st, 0),
        (false, false, 1),
        "the camera preview"
    );
    let frame = st.key_of(0).unwrap();
    st.views.pictures.insert(frame.clone(), Picture::Behind);
    assert_eq!(picture_marks(&st, 0), (true, false, 1));
    st.views.pictures.insert(frame.clone(), Picture::Unmade);
    assert_eq!(picture_marks(&st, 0), (false, true, 1));
    st.views.saved_since.insert(frame.clone());
    assert_eq!(
        picture_marks(&st, 0),
        (true, false, 1),
        "a save is a new try"
    );
    st.views.saved_since.clear();
    st.views.pictures.insert(frame, Picture::Edit);
    assert_eq!(picture_marks(&st, 0), (false, false, 2), "the edit");
}

/// A file no picture can be made of, saved since its last one: its
/// answer is no picture at all, nothing of it is on its way, and the
/// mark goes with that answer.
#[test]
fn no_picture_at_all_takes_the_mark_down() {
    use crate::panel::browser::picture_marks;
    let app = crate::testing::window(2);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    let frame = state.borrow().key_of(0).unwrap();
    state.borrow_mut().views.saved_since.insert(frame.clone());
    assert!(picture_marks(&state.borrow(), 0).0, "behind from the save");
    crate::panel::deliver::deliver(
        &app,
        Outcome::NoThumbnail {
            index: 0,
            frame,
            began: std::time::Instant::now(),
        },
    );
    assert!(!picture_marks(&state.borrow(), 0).0, "the answer came");
}

/// The pool's answer for a frame that lands after a newer one, its
/// thread put off between its making and its delivery: dropped, the
/// newer one's picture and marks kept. Before, the older one stood for
/// good (the hourglass over a look that cannot be made, as CI saw).
#[test]
fn an_answer_older_than_the_one_taken_is_dropped() {
    use crate::edited_pictures::Picture;
    use crate::panel::browser::picture_marks;
    let app = crate::testing::window(2);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    let frame = state.borrow().key_of(0).unwrap();
    let answer = |began: Instant, shade: u8, picture: Picture| Outcome::Thumbnail {
        index: 0,
        frame: frame.clone(),
        size: crate::worker::THUMB_WIDTH,
        width: 2,
        height: 2,
        rgb: vec![shade; 12],
        cached: true,
        seconds: 0.0,
        began,
        picture,
    };
    let older = Instant::now();
    let newer = older + Duration::from_millis(1);
    let shade = |state: &crate::Shared| {
        let st = state.borrow();
        st.views.thumb_base[0].as_ref().map(|(_, _, rgb)| rgb[0])
    };
    crate::panel::deliver::deliver(&app, answer(newer, 200, Picture::Unmade));
    assert_eq!(picture_marks(&state.borrow(), 0), (false, true, 1));
    crate::panel::deliver::deliver(&app, answer(older, 100, Picture::Behind));
    assert_eq!(
        picture_marks(&state.borrow(), 0),
        (false, true, 1),
        "the warning stands, no hourglass"
    );
    assert_eq!(shade(&state), Some(200), "the newer picture stands");
    // No picture at all, begun before: dropped as well.
    crate::panel::deliver::deliver(
        &app,
        Outcome::NoThumbnail {
            index: 0,
            frame: frame.clone(),
            began: older,
        },
    );
    assert_eq!(shade(&state), Some(200));
    assert!(!state.borrow().views.thumb_failed[0], "not marked failed");
    // One begun later still is taken.
    crate::panel::deliver::deliver(
        &app,
        answer(newer + Duration::from_millis(1), 250, Picture::Edit),
    );
    assert_eq!(picture_marks(&state.borrow(), 0), (false, false, 2));
    assert_eq!(shade(&state), Some(250));
}

/// One frame in two cells (the queue's view lists a frame queued twice
/// as two tiles), the second cell's answer, begun after the first's,
/// taken first (on screen, it leaves the outbox first): the first cell
/// still takes its own, which is not older than anything it shows.
#[test]
fn a_frame_in_two_cells_takes_each_cell_s_answer() {
    let app = crate::testing::window(2);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    {
        let mut st = state.borrow_mut();
        let first = st.cells[0].clone();
        st.cells[1] = first;
    }
    let frame = state.borrow().key_of(0).unwrap();
    assert_eq!(state.borrow().key_of(1), Some(frame.clone()));
    let answer = |index: usize, began: Instant| Outcome::Thumbnail {
        index,
        frame: frame.clone(),
        size: crate::worker::THUMB_WIDTH,
        width: 2,
        height: 2,
        rgb: vec![7; 12],
        cached: true,
        seconds: 0.0,
        began,
        picture: crate::edited_pictures::Picture::Camera,
    };
    let first = Instant::now();
    let second = first + Duration::from_millis(1);
    crate::panel::deliver::deliver(&app, answer(1, second));
    assert!(state.borrow().views.thumb_base[1].is_some());
    crate::panel::deliver::deliver(&app, answer(0, first));
    assert!(
        state.borrow().views.thumb_base[0].is_some(),
        "cell 0 left with no picture"
    );
}

/// A frame's root gone offline while the pool made its picture from the
/// file, and the cache missed for an ask after: the miss, though begun
/// later and taken first, does not outrank the picture, which is taken.
#[test]
fn an_offline_miss_does_not_outrank_a_picture_begun_before_it() {
    let app = crate::testing::window(2);
    let (state, _worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    let frame = state.borrow().key_of(0).unwrap();
    let root = frame.path.parent().unwrap().to_path_buf();
    state.borrow_mut().views.library.offline.insert(root);
    let made = Instant::now();
    let missed = made + Duration::from_millis(1);
    crate::panel::deliver::deliver(
        &app,
        Outcome::NoThumbnail {
            index: 0,
            frame: frame.clone(),
            began: missed,
        },
    );
    assert!(state.borrow().views.thumb_failed[0]);
    crate::panel::deliver::deliver(
        &app,
        Outcome::Thumbnail {
            index: 0,
            frame,
            size: crate::worker::THUMB_WIDTH,
            width: 2,
            height: 2,
            rgb: vec![7; 12],
            cached: false,
            seconds: 0.0,
            began: made,
            picture: crate::edited_pictures::Picture::Camera,
        },
    );
    let st = state.borrow();
    assert!(st.views.thumb_base[0].is_some(), "the picture was dropped");
    assert!(!st.views.thumb_failed[0]);
}

/// The list renumbered under a frame's picture: the stamp of the answer
/// it is goes with it to its new cell, so an older answer for that cell
/// landing late is still dropped, and no stamp is left behind.
#[test]
fn a_stamp_goes_with_its_picture_when_the_list_is_renumbered() {
    let app = crate::testing::window(2);
    let (state, worker) = crate::testing::state_for(&app, crate::testing::folder(2));
    let frame = state.borrow().key_of(0).unwrap();
    let answer = |index: usize, began: Instant, shade: u8| Outcome::Thumbnail {
        index,
        frame: frame.clone(),
        size: crate::worker::THUMB_WIDTH,
        width: 2,
        height: 2,
        rgb: vec![shade; 12],
        cached: true,
        seconds: 0.0,
        began,
        picture: crate::edited_pictures::Picture::Camera,
    };
    let older = Instant::now();
    let newer = older + Duration::from_millis(1);
    crate::panel::deliver::deliver(&app, answer(0, newer, 200));
    {
        let mut st = state.borrow_mut();
        let cells: Vec<_> = st.cells.iter().rev().cloned().collect();
        crate::versions::carry(&mut st, &app, &worker, cells, &[Some(1), Some(0)]);
    }
    assert_eq!(state.borrow().key_of(1), Some(frame.clone()));
    crate::panel::deliver::deliver(&app, answer(1, older, 100));
    let st = state.borrow();
    let shade = st.views.thumb_base[1].as_ref().map(|(_, _, rgb)| rgb[0]);
    assert_eq!(shade, Some(200), "the older answer was taken");
    assert_eq!(st.views.answer_began.len(), 1);
}

/// An edited frame whose sidecar another machine changed, with no key
/// from the index yet to tell what moved: marked behind (a late mark is
/// worse than a brief one) until its picture comes again.
#[test]
fn an_edited_frame_changed_on_disk_with_no_row_key_is_marked_until_its_picture() {
    let mut grid = Grid::new("changed", 4, false);
    let camera = grid.brightness(1);
    grid.paste_bright_onto(&[1]);
    grid.pump(
        &|st| {
            let (_, _, rgb) = st.views.thumb_base[1].as_ref().unwrap();
            mean(rgb) > camera + 20.0 && !crate::panel::browser::picture_marks(st, 1).0
        },
        "the edit's picture",
    );
    grid.settle(Duration::from_millis(300));
    assert!(!grid.tile(1).behind);
    {
        let mut st = grid.state.borrow_mut();
        assert!(super::held_edited(&st, 1), "edited before and after");
        assert_eq!(super::key_of(&st, 1), None, "no key from a row");
        super::changed(&mut st, 1);
    }
    assert!(grid.tile(1).behind, "behind at once");
    grid.pump(
        &|st| !crate::panel::browser::picture_marks(st, 1).0,
        "the mark gone with the picture",
    );
    assert_eq!(grid.tile(1).shows, 2);
    grid.end();
}

/// The open frame's pictures are the worker's keep's, not the pool's:
/// one whose look is not in the look directory ends on the warning, not
/// on the hourglass; and a keep that goes takes the mark down.
#[test]
fn the_open_frame_s_keep_that_cannot_be_made_wears_the_warning() {
    const BEHIND: &str = "ThumbMarks::behind-mark";
    const UNMADE: &str = "ThumbMarks::unmade-mark";
    let mut grid = Grid::new("open-keep", 2, false);
    let mut bright = Edit::for_picture();
    bright.light.exposure = 1.0;
    let mut lost = bright.clone();
    lost.look_lut = greycard_edit::LookLut {
        enabled: true,
        lut: greycard_edit::look::LutChoice::Named("Not here at all".into()),
        strength: 1.0,
    };
    // Opened under `edit`, its develop landed, then saved: the keep
    // finds the develop of the edit saved in hand.
    let open_and_save = |grid: &mut Grid, edit: &Edit, generation: u64| {
        let frame = {
            let mut st = grid.state.borrow_mut();
            st.current = Some(0);
            st.key_of(0).unwrap()
        };
        let landed = grid.developed;
        grid.worker.set_open_frame(Some(frame.clone()));
        grid.worker.send(crate::worker::Job::Open {
            path: frame.path.clone(),
            version: None,
            edit: edit.clone(),
            generation,
            seed_blend: false,
            turn: 0,
            stance_known: false,
            learned: Vec::new(),
        });
        let deadline = Instant::now() + Duration::from_secs(120);
        while grid.developed == landed {
            assert!(Instant::now() < deadline, "waiting for the develop");
            grid.take(Duration::from_millis(100));
        }
        let mut st = grid.state.borrow_mut();
        st.sidecars[0].record(edit.clone());
        assert!(crate::sidecars::save_sidecar(&mut st, 0));
    };
    open_and_save(&mut grid, &lost, 1);
    grid.pump(
        &|st| crate::panel::browser::picture_marks(st, 0).1,
        "the warning",
    );
    grid.settle(Duration::from_millis(300));
    let t = grid.tile(0);
    assert!(t.unmade && !t.behind, "the warning, not the hourglass");
    assert_eq!((grid.count(BEHIND), grid.count(UNMADE)), (0, 1));
    // Without the look: kept, and the mark goes.
    open_and_save(&mut grid, &bright, 2);
    grid.pump(
        &|st| {
            let (behind, unmade, shows) = crate::panel::browser::picture_marks(st, 0);
            !behind && !unmade && shows == 2
        },
        "the edit's picture",
    );
    grid.settle(Duration::from_millis(300));
    assert_eq!((grid.count(BEHIND), grid.count(UNMADE)), (0, 0));
    assert_eq!(grid.tile(0).shows, 2);
    grid.end();
}
