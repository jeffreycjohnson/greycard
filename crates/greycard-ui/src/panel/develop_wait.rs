//! A develop slow to land, said in the log. A reporter's "it hangs
//! generating a preview" comes with no capture of the screen: a line
//! naming the frame, its size, and what the worker was on tells us
//! whether the develop was stuck behind another job, running long, or
//! never taken. Log only; the window shows nothing new.
//!
//! The 1 s choices timer asks [`tick`]. The wait runs from the moment
//! the window says a develop is on its way (`busy`) with a frame open
//! in the editor, and ends when it is not. A develop landing starts it
//! again, by the generation landed: where one lands and the next is
//! sent at once (a held slider's, a timing run's) the timer never finds
//! the window at rest between them, and they are not one slow develop.
//! Asks alone do not: a slider stepped by key or wheel asks again at
//! every step, and a worker stuck under those asks is still said. Another
//! frame opened starts its own wait, so a line never names a frame asked
//! for less than [`SAY`] ago. One line a wait.

use std::cell::RefCell;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::{App, State};

/// How long a develop of the frame on screen is waited for before the
/// log says so.
pub(crate) const SAY: Duration = Duration::from_secs(10);

/// A wait for a develop: what it is keyed by (the frame and the
/// generation landed last), since when, and whether it has been said.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Waited<K> {
    key: K,
    since: Instant,
    said: bool,
}

thread_local! {
    static WAIT: RefCell<Option<Waited<(PathBuf, u64)>>> = const { RefCell::new(None) };
}

/// The wait after a look at `now`, `waiting` its key while a develop
/// is on its way: begun, kept, begun again for another key, or ended;
/// and whether this is the look that says it.
pub(crate) fn step<K: PartialEq>(
    was: Option<Waited<K>>,
    waiting: Option<K>,
    now: Instant,
) -> (Option<Waited<K>>, bool) {
    let Some(key) = waiting else {
        return (None, false);
    };
    let w = match was {
        Some(w) if w.key == key => w,
        _ => Waited {
            key,
            since: now,
            said: false,
        },
    };
    if !w.said && now.duration_since(w.since) >= SAY {
        return (Some(Waited { said: true, ..w }), true);
    }
    (Some(w), false)
}

/// The generation of the develop landed last: the one waiting to go
/// up on the next frame, else the one on the GPU.
fn landed(st: &State) -> u64 {
    st.develop
        .pending
        .as_ref()
        .map_or(st.develop.drawn_generation, |l| l.generation)
}

/// One look, from the timer: a frame open in the editor (not Cull)
/// with a develop on its way, waited for past [`SAY`], is said once.
/// Whether this look said it.
pub(crate) fn tick(st: &State, app: &App, now: Instant) -> bool {
    let waiting = st
        .current
        .filter(|_| app.get_busy() && st.culling.cull.is_none())
        .map(|c| (st.path_of(c).clone(), landed(st)));
    let was = WAIT.with(|w| w.borrow_mut().take());
    let (next, say) = step(was, waiting, now);
    WAIT.with(|w| *w.borrow_mut() = next);
    if !say {
        return false;
    }
    let Some(c) = st.current else {
        return false;
    };
    let name = st
        .path_of(c)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let (w, h) = st.develop.image_size;
    let size = if w == 0 || h == 0 {
        "its size not known yet".to_string()
    } else {
        format!("{w}x{h}")
    };
    let worker = crate::WORKER.with(|w| w.borrow().clone());
    let (doing, slot) = worker.map_or((None, None), |w| w.doing());
    let doing = match doing {
        Some((what, long)) => format!("on {what} for {:.1} s", long.as_secs_f64()),
        None => "waiting for work".to_string(),
    };
    let slot = match slot {
        Some(g) => format!("generation {g} waiting in its slot"),
        None => "nothing waiting in its slot".to_string(),
    };
    tracing::warn!(
        "develop: {name} ({size}) had nothing land for {} s, asked last as generation {} \
         (on screen {}); the worker is {doing}, {slot}",
        SAY.as_secs(),
        st.develop.generation,
        st.develop.drawn_generation,
    );
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A wait is said once, at ten seconds, and only while it lasts:
    /// a develop that lands in time says nothing, and the next wait
    /// is timed from its own start.
    #[test]
    fn a_develop_waited_for_ten_seconds_is_said_once() {
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let (w, say) = step(None, Some(1), at(0));
        assert!(!say);
        let (w, say) = step(w, Some(1), at(9));
        assert!(!say, "at 9 s");
        let (w, say) = step(w, Some(1), at(10));
        assert!(say, "at 10 s");
        let (w, say) = step(w, Some(1), at(30));
        assert!(!say, "once a wait");
        let (w, say) = step(w, None, at(31));
        assert!(!say && w.is_none(), "landed");
        let (w, _) = step(w, Some(1), at(40));
        let (w, say) = step(w, Some(1), at(49));
        assert!(!say, "a new wait timed from its start");
        let (_, say) = step(w, Some(1), at(50));
        assert!(say);
        let (w, say) = step::<u64>(None, None, at(100));
        assert!(!say && w.is_none(), "nothing waited for");
    }

    /// A develop landing while another is on its way, or another frame
    /// opened, starts a wait of its own: no line names it before it has
    /// waited ten seconds itself, and a slow second one gets its own
    /// line.
    #[test]
    fn a_landing_starts_the_wait_again() {
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let (w, _) = step(None, Some(1), at(0));
        let (w, say) = step(w, Some(2), at(5));
        assert!(!say);
        let (w, say) = step(w, Some(2), at(10));
        assert!(!say, "the second asked 5 s ago");
        let (w, say) = step(w, Some(2), at(15));
        assert!(say, "the second at its own 10 s");
        let (w, say) = step(w, Some(3), at(16));
        assert!(!say);
        let (_, say) = step(w, Some(3), at(26));
        assert!(say, "the third has its own line");
    }
}
