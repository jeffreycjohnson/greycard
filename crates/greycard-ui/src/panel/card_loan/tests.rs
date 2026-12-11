use std::rc::Rc;
use std::sync::mpsc::{Receiver, channel};
use std::thread::JoinHandle;

use greycard_engine::ai::WindowCard;

use super::*;
use crate::Shared;

/// A window loop of a test's own: what the worker posts waits on `now`,
/// what the window puts off on `later`, each run on the test's thread
/// as the event loop runs them on the window's.
struct Loop {
    now: Receiver<Task>,
    later: Receiver<Task>,
    lender: Arc<Lender>,
    leaving: &'static AtomicBool,
}

impl Loop {
    fn new(app: &App, wait: Duration) -> Self {
        let (now_tx, now) = channel::<Task>();
        let (later_tx, later) = channel::<Task>();
        let now_tx = std::sync::Mutex::new(now_tx);
        let later_tx = std::sync::Mutex::new(later_tx);
        let leaving: &'static AtomicBool = Box::leak(Box::new(AtomicBool::new(false)));
        let lender = Arc::new(Lender::through(
            app.as_weak(),
            Arc::new(move |task| now_tx.lock().unwrap().send(task).is_ok()),
            Arc::new(move |task| later_tx.lock().unwrap().send(task).is_ok()),
            wait,
            leaving,
        ));
        Self {
            now,
            later,
            lender,
            leaving,
        }
    }

    /// The next task posted, run, waiting for it a while.
    fn run_next(&self) {
        let task = self
            .now
            .recv_timeout(Duration::from_secs(30))
            .expect("a task posted");
        task();
    }

    /// The tasks put off so far, run.
    fn run_later(&self) {
        for task in self.later.try_iter() {
            task();
        }
    }

    /// The worker's lend, on a thread of its own: what it lent.
    fn lend(&self) -> JoinHandle<Vec<(&'static str, u64)>> {
        let lender = self.lender.clone();
        std::thread::spawn(move || lender.lend().lent)
    }

    /// The worker's take back, on a thread of its own.
    fn take_back(&self) -> JoinHandle<()> {
        let lender = self.lender.clone();
        std::thread::spawn(move || lender.take_back())
    }

    /// The wait of an ask the window will not answer, ended as a wait
    /// that ran out ends, with no answer, and without a length of time
    /// the window's other answers would have to beat. For an ask whose
    /// task `run_next` has already run, so the worker is past the look
    /// at `leaving` it starts with.
    fn give_up<T>(&self, waiting: JoinHandle<T>) -> T {
        self.leaving.store(true, Ordering::Relaxed);
        let answered = waiting.join().unwrap();
        self.leaving.store(false, Ordering::Relaxed);
        answered
    }
}

/// A window with its state where the event loop's tasks find it, a
/// developed picture wider than its stand-in up; the state let go of
/// as the test ends.
fn window_with_picture() -> Option<(App, Rc<Shared>, impl Drop)> {
    use crate::testing::{folder, state_for, window};
    let (device, queue) = greycard_viewport::testing::device("the window's lend")?;
    let app = window(1);
    let (state, _worker) = state_for(&app, folder(1));
    let (w, h) = (
        greycard_viewport::render::STAND_IN_SIDE as usize + 40,
        32usize,
    );
    let image = greycard_core::image::WorkingImage {
        width: w,
        height: h,
        data: (0..w * h * 3).map(|i| (i % 97) as f32 / 97.0).collect(),
    };
    {
        let mut st = state.borrow_mut();
        let mut renderer = crate::render::Renderer::new(&device, &queue);
        renderer.upload(&greycard_render::halves::Halves::from_image(&image, None));
        st.develop.renderer = Some(renderer);
    }
    STATE.with(|s| *s.borrow_mut() = Some(state.clone()));
    struct Unset(Rc<Shared>);
    impl Drop for Unset {
        fn drop(&mut self) {
            STATE.with(|s| *s.borrow_mut() = None);
            if let Ok(mut st) = self.0.try_borrow_mut() {
                st.develop.renderer = None;
            }
        }
    }
    let unset = Unset(state.clone());
    Some((app, state, unset))
}

fn lent(state: &Rc<Shared>) -> bool {
    state
        .borrow()
        .develop
        .renderer
        .as_ref()
        .is_some_and(|r| r.lent())
}

/// The worker's lend and take back go through the window's loop and
/// wait for it: nothing is done off the window's thread, the lend's
/// answer is what the window let go, and the take back returns only
/// once the picture is up again.
#[test]
fn the_worker_waits_for_the_window_loop() {
    let Some((app, state, _unset)) = window_with_picture() else {
        return;
    };
    let looped = Loop::new(&app, Duration::from_secs(30));
    let lending = looped.lend();
    std::thread::sleep(Duration::from_millis(100));
    assert!(!lending.is_finished(), "the lend waits for the window");
    assert!(!lent(&state), "nothing done off the window's thread");
    looped.run_next();
    let freed = lending.join().unwrap();
    assert_eq!(freed.len(), 1);
    assert_eq!(freed[0].0, "the developed picture");
    assert!(freed[0].1 > 0);
    assert!(lent(&state));
    let back = looped.take_back();
    std::thread::sleep(Duration::from_millis(100));
    assert!(!back.is_finished(), "the take back waits for the window");
    assert!(lent(&state), "nothing done off the window's thread");
    looped.run_next();
    back.join().unwrap();
    assert!(!lent(&state), "up again by the time it returns");
}

/// A lend the window answers too late for the worker's wait is lent all
/// the same, and the take back after it puts it up again.
#[test]
fn a_lend_answered_late_is_taken_back() {
    let Some((app, state, _unset)) = window_with_picture() else {
        return;
    };
    let looped = Loop::new(&app, Duration::from_millis(100));
    assert!(
        looped.lend().join().unwrap().is_empty(),
        "not answered in time"
    );
    looped.run_next();
    assert!(lent(&state), "lent late");
    let back = looped.take_back();
    looped.run_next();
    back.join().unwrap();
    assert!(!lent(&state));
}

/// A take back put off while the window's state was held does nothing
/// once a newer loan has the pictures, and that loan's lend says what
/// is lent rather than nothing; its own take back puts them up.
#[test]
fn a_take_back_put_off_leaves_a_newer_loan_alone() {
    let Some((app, state, _unset)) = window_with_picture() else {
        return;
    };
    // A wait no busy machine outlasts: both lends below are to be
    // answered in time, and a lend answered late says nothing lent
    // (issue 492, where 100 ms ran out under load).
    let looped = Loop::new(&app, Duration::from_secs(30));
    let lending = looped.lend();
    looped.run_next();
    let first = lending.join().unwrap();
    assert!(lent(&state));
    // Its take back meets the state held, and is put off; the worker's
    // wait ends first.
    let back = looped.take_back();
    {
        let _held = state.borrow_mut();
        looped.run_next();
    }
    looped.give_up(back);
    assert!(lent(&state), "put off");
    // A newer loan before the put-off take back runs.
    let lending = looped.lend();
    looped.run_next();
    let second = lending.join().unwrap();
    assert_eq!(
        second,
        vec![("the developed picture, lent still", first[0].1)]
    );
    looped.run_later();
    assert!(lent(&state), "the older loan's take back did nothing");
    let back = looped.take_back();
    looped.run_next();
    back.join().unwrap();
    assert!(!lent(&state));
}

/// A lend put off while the window's state was held, past the worker's
/// wait and the take back of its loan, does nothing when it runs: no
/// stand-in is left up with no loan to end it.
#[test]
fn a_lend_put_off_past_its_take_back_does_nothing() {
    let Some((app, state, _unset)) = window_with_picture() else {
        return;
    };
    let looped = Loop::new(&app, Duration::from_millis(100));
    let lending = looped.lend();
    {
        let _held = state.borrow_mut();
        looped.run_next();
    }
    assert!(lending.join().unwrap().is_empty(), "not answered in time");
    let back = looped.take_back();
    looped.run_next();
    back.join().unwrap();
    looped.run_later();
    assert!(!lent(&state), "nothing lent after its take back");
}

/// Leaving, the worker's asks answer at once, with nothing waited for.
#[test]
fn a_leaving_editor_answers_at_once() {
    let Some((app, _state, _unset)) = window_with_picture() else {
        return;
    };
    let looped = Loop::new(&app, Duration::from_secs(30));
    looped.leaving.store(true, Ordering::Relaxed);
    let started = Instant::now();
    assert!(looped.lend().join().unwrap().is_empty());
    looped.take_back().join().unwrap();
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(looped.now.try_recv().is_err(), "nothing posted");
}

/// With the Original on show, its own picture the viewport's and the
/// edit's beside it, a lend lets both go and says the edit's, the
/// viewport's picture said once; one that cannot lend (a picture no
/// larger than its stand-in) keeps the Original's picture it shows and
/// lets go only the other.
#[test]
fn the_originals_pictures_are_let_go_and_said_once() {
    let Some((_app, state, _unset)) = window_with_picture() else {
        return;
    };
    let mut st = state.borrow_mut();
    let renderer = st.develop.renderer.as_ref().unwrap();
    let source = renderer.developed().cloned().unwrap();
    let edited = renderer.encoded_texture(64, 32, &[9; 64 * 32 * 4]);
    crate::panel::original::keep_by_test(&mut st, true, Some(source.clone()), Some(edited));
    drop(source);
    // The Original's let go for good, not the loan's: never put back.
    let freed = lend(&mut st, 1);
    assert_eq!(freed.let_go, vec![("the Original's pictures", 64 * 32 * 4)]);
    let names: Vec<_> = freed.lent.iter().map(|(n, _)| *n).collect();
    assert_eq!(names, ["the developed picture"]);
    assert_eq!(crate::panel::original::kept_by_test(&st), (false, false));
    assert!(take_back(&mut st, 1));
    // A picture no larger than its stand-in: nothing lent, the shown
    // picture kept.
    let small = greycard_core::image::WorkingImage::new(64, 32);
    let renderer = st.develop.renderer.as_mut().unwrap();
    renderer.upload(&greycard_render::halves::Halves::from_image(&small, None));
    let source = renderer.developed().cloned().unwrap();
    let other = renderer.encoded_texture(8, 8, &[9; 8 * 8 * 4]);
    crate::panel::original::keep_by_test(&mut st, true, Some(source), Some(other));
    let freed = lend(&mut st, 2);
    assert_eq!(
        freed,
        WindowLent {
            lent: Vec::new(),
            let_go: vec![("the Original's pictures", 8 * 8 * 4)],
        }
    );
    assert_eq!(crate::panel::original::kept_by_test(&st), (true, false));
    assert!(!st.develop.renderer.as_ref().unwrap().lent());
}

/// The Original's picture on its way up again, landed and not yet up,
/// is said once, as the landed picture read to memory, not again as the
/// Original's.
#[test]
fn an_originals_picture_landing_is_said_once() {
    let Some((_app, state, _unset)) = window_with_picture() else {
        return;
    };
    let mut st = state.borrow_mut();
    let renderer = st.develop.renderer.as_mut().unwrap();
    let landing = renderer.developed().cloned().unwrap();
    let (w, h) = (landing.width() as usize, landing.height() as usize);
    let newer = greycard_core::image::WorkingImage::new(w, h);
    renderer.upload(&greycard_render::halves::Halves::from_image(&newer, None));
    crate::panel::original::keep_by_test(&mut st, false, Some(landing.clone()), None);
    st.develop.pending = Some(crate::panel::deliver::Landed {
        image: Developed::Texture(landing),
        kind: st.develop.drawn_kind,
        guide: Arc::new(crate::finish::Guide::NONE),
        planes: None,
        white: crate::worker::WhiteBase::IDENTITY,
        generation: 0,
        full: None,
    });
    let freed = lend(&mut st, 1);
    assert!(freed.let_go.is_empty());
    let names: Vec<_> = freed.lent.iter().map(|(n, _)| *n).collect();
    assert_eq!(
        names,
        ["a picture landed, not yet up", "the developed picture"]
    );
    assert_eq!(freed.lent[0].1, (w * h * 8) as u64);
}

/// A develop landing on a card with no room for it even reduced to the
/// floor (issue 195), over a picture of another size up: nothing is
/// shown, and the new frame's guide and planes are not handed to a
/// picture they are not of. Before, the planes met the old picture,
/// which a debug build ends on and a release build draws the masks'
/// Detail wrong with.
#[test]
fn a_picture_the_card_has_no_room_for_hands_no_planes() {
    let Some((_app, state, _unset)) = window_with_picture() else {
        return;
    };
    let mut st = state.borrow_mut();
    let before = st.develop.renderer.as_ref().unwrap().developed_size();
    let (w, h) = (2560usize, 1600usize);
    assert_ne!(before, Some((w as u32, h as u32)));
    let image = greycard_core::image::WorkingImage::new(w, h);
    let planes = crate::detail::DetailPlanes {
        width: w,
        height: h,
        data: vec![half::f16::ZERO; w * h * 4].into(),
        sharpen: None,
        sample: None,
        meta: crate::detail::DetailMeta {
            airlight: [0.9, 0.86, 0.8],
            clip_level: 1.0,
            sharpened: false,
            pedestal: 0.0,
        },
        wants: greycard_edit::DetailWants {
            texture: true,
            ..Default::default()
        },
    };
    let landed = crate::panel::deliver::Landed {
        image: Developed::Halves(Arc::new(greycard_render::halves::Halves::from_image(
            &image, None,
        ))),
        kind: st.develop.drawn_kind,
        guide: Arc::new(crate::finish::Guide::NONE),
        planes: Some(Arc::new(planes)),
        white: crate::worker::WhiteBase::IDENTITY,
        generation: 7,
        full: None,
    };
    let renderer = st.develop.renderer.as_mut().unwrap();
    renderer.refuse_uploads_from(Some(1));
    crate::panel::viewport::picture_up(&mut st.develop, &landed);
    let renderer = st.develop.renderer.as_ref().unwrap();
    assert!(renderer.developed().is_none(), "nothing shown");
    assert!(!renderer.detail_up(), "no planes handed");
    assert_eq!(st.develop.drawn_generation, 7);
}
