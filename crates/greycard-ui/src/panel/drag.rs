//! A slider's drag, timed for the log. While a slider moves the
//! window draws its preview on the card the worker shares, or, for one
//! the engine develops, draws each develop as it lands
//! (`edit::develop_held`), so a slow drag is slow frames: each waits on
//! the card behind whatever was submitted ahead of it, or on its develop.
//! A report of sliders gone slow comes with no capture of the screen;
//! one line at the end of each drag gives its render times, their count,
//! median, and worst, which tells a slow card from one held by other
//! work. Log only; the window shows nothing new.
//!
//! A frame is timed from the oldest move it is the first to show to the
//! card having run it. Which moves those are is the move's to say
//! ([`Shown`]): one the viewport draws is on the next frame, and one the
//! engine develops only on a frame of a develop asked for after it. So a
//! move made while a develop runs waits through that develop's frame for
//! its own, and is timed from when it was made. A frame that shows no
//! move for the first time (a settle's, a pan's) is not counted.
//!
//! [`moved`] is told of each move of a control on the frame, [`drawn`]
//! of each frame that drew the viewport anew, and the 1 s choices timer
//! asks [`tick`], which says the drag once the controls have rested for
//! [`REST`], the last move's develop is drawn, and every frame's time is
//! in (or [`GIVE_UP`] has passed).

use std::cell::RefCell;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long the controls rest before a drag is over: the save's own
/// rest (`edit::SAVE_MS`).
pub(crate) const REST: Duration = Duration::from_millis(crate::panel::edit::SAVE_MS);

/// How long past the rest a develop's frame, or a frame's time, is
/// waited for before the drag is said without it.
pub(crate) const GIVE_UP: Duration = Duration::from_secs(5);

/// The render times come in from whichever thread polls the device.
type Times = Arc<Mutex<Vec<f64>>>;

/// The first frame to show a move.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Shown {
    /// The next one: the viewport draws it.
    Next,
    /// The first of a develop of a later generation than this, the
    /// window's as the move was made: each develop of the edit is sent
    /// with it as it stands.
    After(u64),
    /// None: it changed nothing.
    Never,
}

/// A drag under way, or at rest and not yet said.
#[derive(Debug)]
pub(crate) struct Drag {
    began: Instant,
    last_move: Instant,
    moves: u32,
    /// The moves no frame has shown yet: the oldest of each [`Shown`].
    waiting: Vec<(Shown, Instant)>,
    /// Frames that showed a move, whose time is asked of the card.
    asked: usize,
    times: Times,
}

impl Drag {
    fn new(now: Instant) -> Self {
        Self {
            began: now,
            last_move: now,
            moves: 0,
            waiting: Vec::new(),
            asked: 0,
            times: Times::default(),
        }
    }

    /// A move at `now`, first on the frame `shown` says.
    pub(crate) fn moved(&mut self, now: Instant, shown: Shown) {
        self.moves += 1;
        self.last_move = now;
        if shown != Shown::Never && !self.waiting.iter().any(|(s, _)| *s == shown) {
            self.waiting.push((shown, now));
        }
    }

    /// The oldest move a frame of the develop of `generation` is the
    /// first to show, if it is of any: none of those wait after it.
    fn shows(&mut self, generation: u64) -> Option<Instant> {
        let on_it = |shown: &Shown| match shown {
            Shown::Next => true,
            Shown::After(sent) => *sent < generation,
            Shown::Never => false,
        };
        self.waiting
            .extract_if(.., |(shown, _)| on_it(shown))
            .map(|(_, at)| at)
            .min()
    }

    /// A frame drew the viewport anew, its picture the develop of
    /// `generation`; `ask` hands the card a call for when it has run it.
    pub(crate) fn drawn(&mut self, generation: u64, ask: impl FnOnce(Box<dyn FnOnce() + Send>)) {
        let Some(from) = self.shows(generation) else {
            return;
        };
        self.asked += 1;
        let times = self.times.clone();
        ask(Box::new(move || {
            if let Ok(mut t) = times.lock() {
                t.push(from.elapsed().as_secs_f64() * 1e3);
            }
        }));
    }

    /// Whether the drag is over at `now`: at rest, its last move's
    /// develop drawn and every frame's time in, or given up on.
    pub(crate) fn over(&self, now: Instant) -> bool {
        let rest = now.saturating_duration_since(self.last_move);
        let developing = (self.waiting.iter()).any(|(shown, _)| matches!(shown, Shown::After(_)));
        rest >= REST && ((!developing && self.times_in() >= self.asked) || rest >= REST + GIVE_UP)
    }

    fn times_in(&self) -> usize {
        self.times.lock().map_or(0, |t| t.len())
    }

    /// The drag's line in the log.
    pub(crate) fn said(&self) -> String {
        let mut times = self.times.lock().map(|t| t.clone()).unwrap_or_default();
        times.sort_by(f64::total_cmp);
        let over = self
            .last_move
            .saturating_duration_since(self.began)
            .as_secs_f64();
        let mut line = format!(
            "slider drag: {} over {over:.1} s, {} drawn",
            counted(self.moves as usize, "move"),
            counted(self.asked, "frame")
        );
        match times.as_slice() {
            [] => line += ", no render time",
            t => {
                let median = if t.len() % 2 == 1 {
                    t[t.len() / 2]
                } else {
                    (t[t.len() / 2 - 1] + t[t.len() / 2]) / 2.0
                };
                line += &format!(
                    ", render times median {median:.0} ms, worst {:.0} ms",
                    t[t.len() - 1]
                );
            }
        }
        let missing = self.asked.saturating_sub(times.len());
        if missing > 0 {
            line += &format!(
                "; {missing} still on the card {:.0} s after the last move",
                (REST + GIVE_UP).as_secs_f64()
            );
        }
        line
    }
}

thread_local! {
    static DRAG: RefCell<Option<Drag>> = const { RefCell::new(None) };
}

/// A control on the frame moved at `now`, first on the frame `shown`
/// says: a drag begins, or goes on. One over and not yet said is said
/// first.
pub(crate) fn moved(now: Instant, shown: Shown) {
    DRAG.with(|d| {
        let mut d = d.borrow_mut();
        if d.as_ref()
            .is_some_and(|drag| now.saturating_duration_since(drag.last_move) >= REST)
            && let Some(done) = d.take()
        {
            say(&done);
        }
        d.get_or_insert_with(|| Drag::new(now)).moved(now, shown);
    });
}

/// A frame drew the viewport anew, its picture the develop of
/// `generation`; `ask` hands the card a call for when it has run the
/// frame (`Renderer::when_done`).
pub(crate) fn drawn(generation: u64, ask: impl FnOnce(Box<dyn FnOnce() + Send>)) {
    DRAG.with(|d| {
        if let Some(drag) = d.borrow_mut().as_mut() {
            drag.drawn(generation, ask);
        }
    });
}

/// Whether a frame of the develop of `generation`, drawn now, is the
/// first to show a move, for a test.
#[cfg(test)]
pub(crate) fn shows_by_test(generation: u64) -> bool {
    DRAG.with(|d| {
        let mut d = d.borrow_mut();
        d.as_mut()
            .is_some_and(|drag| drag.shows(generation).is_some())
    })
}

/// The timer's look: a drag at rest has the card asked what it has
/// finished (`poll`), and once over is said.
pub(crate) fn tick(now: Instant, poll: impl FnOnce()) {
    let at_rest = DRAG.with(|d| {
        d.borrow()
            .as_ref()
            .is_some_and(|drag| now.saturating_duration_since(drag.last_move) >= REST)
    });
    if !at_rest {
        return;
    }
    poll();
    DRAG.with(|d| {
        let mut d = d.borrow_mut();
        if d.as_ref().is_some_and(|drag| drag.over(now))
            && let Some(done) = d.take()
        {
            say(&done);
        }
    });
}

/// `n` of `what`, in the plural but for one.
fn counted(n: usize, what: &str) -> String {
    if n == 1 {
        format!("1 {what}")
    } else {
        format!("{n} {what}s")
    }
}

/// The drag's line, for a drag: a single move (a click on a slider's
/// track, a switch) is none.
fn say(drag: &Drag) {
    if drag.moves > 1 {
        tracing::info!("{}", drag.said());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: fn(u64) -> Duration = Duration::from_millis;

    /// Each frame that draws a move the viewport draws is timed from the
    /// first move not yet drawn to the card having run it; a frame with
    /// no move since the last is not timed; the line gives the count,
    /// the median, and the worst.
    #[test]
    fn a_drag_says_its_render_times() {
        let t0 = Instant::now();
        let mut drag = Drag::new(t0);
        let calls: RefCell<Vec<Box<dyn FnOnce() + Send>>> = RefCell::default();
        let ask = |f: Box<dyn FnOnce() + Send>| calls.borrow_mut().push(f);
        drag.moved(t0, Shown::Next);
        drag.moved(t0 + MS(5), Shown::Next);
        drag.drawn(1, ask);
        drag.drawn(1, ask);
        assert_eq!(calls.borrow().len(), 1, "no move since: not timed");
        drag.moved(t0 + MS(20), Shown::Next);
        drag.drawn(1, ask);
        drag.moved(t0 + MS(40), Shown::Next);
        drag.drawn(1, ask);
        assert_eq!(drag.asked, 3);
        assert!(!drag.over(t0 + MS(40) + REST), "times still to come");
        for f in calls.borrow_mut().drain(..) {
            f();
        }
        assert!(drag.over(t0 + MS(40) + REST));
        assert!(!drag.over(t0 + MS(40) + REST - MS(1)), "not at rest");
        let line = drag.said();
        assert!(
            line.starts_with(
                "slider drag: 4 moves over 0.0 s, 3 frames drawn, render times median "
            ),
            "{line}"
        );
        assert!(line.contains(" ms, worst "), "{line}");
        assert!(!line.contains("still on the card"), "{line}");
    }

    /// A develop slider's drag: moves before the develop of generation 2
    /// is sent, moves while it runs (on the develop of 3), and more while
    /// that one runs (on 4, sent at the release). Each develop's frame is
    /// timed from the oldest move it carries, not from one made since it
    /// was sent; a frame before any of them landed, and a settle's, are
    /// timed from none; and the last is counted though no move follows.
    #[test]
    fn a_develop_s_frame_is_timed_from_the_oldest_move_it_carries() {
        // Back from now, so each time to come out is far from the others.
        let end = Instant::now();
        let ago = |s: u64| end - Duration::from_secs(s);
        let mut drag = Drag::new(ago(90));
        let ran = |f: Box<dyn FnOnce() + Send>| f();
        // The first sends the develop of 2 at once.
        drag.moved(ago(90), Shown::After(1));
        drag.drawn(1, ran);
        assert_eq!(drag.asked, 0, "the picture before the drag");
        drag.moved(ago(70), Shown::After(2));
        drag.moved(ago(60), Shown::After(2));
        drag.drawn(2, ran);
        drag.moved(ago(40), Shown::After(3));
        drag.drawn(2, ran);
        assert_eq!(drag.asked, 1, "a settle of 2 shows no move");
        drag.drawn(3, ran);
        drag.moved(ago(30), Shown::After(3));
        drag.moved(ago(20), Shown::Never);
        let rested = ago(20) + REST;
        assert!(!drag.over(rested), "the release's develop to come");
        assert!(drag.over(rested + GIVE_UP), "waited for no longer");
        drag.drawn(4, ran);
        assert!(drag.over(rested));
        let times: Vec<u64> = (drag.times.lock().unwrap().iter())
            .map(|ms| (ms / 1e4).round() as u64 * 10)
            .collect();
        assert_eq!(times, [90, 70, 40], "seconds, each from its oldest move");
        let line = drag.said();
        assert!(
            line.starts_with(
                "slider drag: 6 moves over 70.0 s, 3 frames drawn, render times median 70"
            ),
            "{line}"
        );
    }

    /// A develop that gave way is on no frame: its moves are first on
    /// the newer one's, timed from the oldest of both.
    #[test]
    fn moves_of_a_develop_given_up_are_on_the_next_one_s_frame() {
        let t0 = Instant::now();
        let mut drag = Drag::new(t0);
        drag.moved(t0, Shown::After(1));
        drag.moved(t0 + MS(10), Shown::After(2));
        assert_eq!(drag.shows(3), Some(t0));
        assert_eq!(drag.shows(3), None);
    }

    /// A frame the card has not run by the give-up is said as still on
    /// it; a drag with no frame says so.
    #[test]
    fn a_frame_not_run_is_said_as_still_on_the_card() {
        let t0 = Instant::now();
        let mut drag = Drag::new(t0);
        drag.moved(t0, Shown::Next);
        drag.drawn(1, |_| {});
        assert!(!drag.over(t0 + REST));
        assert!(drag.over(t0 + REST + GIVE_UP));
        assert_eq!(
            drag.said(),
            "slider drag: 1 move over 0.0 s, 1 frame drawn, no render time; \
             1 still on the card 6 s after the last move"
        );
    }

    /// The median and the worst, by known times.
    #[test]
    fn the_median_and_the_worst() {
        let t0 = Instant::now();
        let mut drag = Drag::new(t0);
        drag.moved(t0, Shown::Next);
        drag.asked = 4;
        *drag.times.lock().unwrap() = vec![40.0, 10.0, 1630.0, 20.0];
        assert_eq!(
            drag.said(),
            "slider drag: 1 move over 0.0 s, 4 frames drawn, render times median 30 ms, \
             worst 1630 ms"
        );
    }
}
