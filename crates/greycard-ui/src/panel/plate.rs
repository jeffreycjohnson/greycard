//! The status plate's words for a finished action ("Muted Slide
//! applied", "export canceled", "copied the settings of IMG_0001")
//! go down on their own after a few seconds ([`WORD_UP`]), on a timer
//! as culling's word over the picture does; everything
//! else the plate says (progress, a warning of what an edit or an
//! action went without, a failure) stays until something replaces
//! it, as before.
//!
//! What a line is, is said where it is said, by the kind it is put
//! up as ([`Said`], [`say_done`]); never read off its text. A word
//! that carries a tail of what was left off, a count of failures, or
//! a path is a warning, and its call site puts it up to stay.
//!
//! Down, the plate goes back to the develop's standing line (what the
//! frame's last develop said it went without) while that develop is
//! still the one on screen, and to nothing otherwise: never to an
//! earlier word, nor to the progress line of the action the word
//! ends ("choosing a folder to open...").
//!
//! The timer takes its word down only while the plate still says it:
//! a later line, put up by any path, is never cleared by it. A later
//! finished word restarts the timer with its own word and clock.

use std::cell::RefCell;
use std::rc::Rc;

use slint::{ComponentHandle, SharedString};

use crate::{App, State};

/// A line for the status plate, of the kind its call site knows it
/// to be: one that stays until replaced, or a finished action's word
/// that goes down on its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Said {
    /// Progress, a warning, or a failure: up until replaced.
    Stays(String),
    /// A finished action's word: down after a moment.
    Done(String),
}

impl Said {
    /// The words.
    pub(crate) fn text(&self) -> &str {
        match self {
            Said::Stays(s) | Said::Done(s) => s,
        }
    }

    /// A finished action's word, unless `tail` (what the action left
    /// off, still true once it is done) is there to be read: then it
    /// stays.
    pub(crate) fn done_unless(text: String, tail: bool) -> Said {
        if tail {
            Said::Stays(text)
        } else {
            Said::Done(text)
        }
    }
}

/// How long a finished action's word stays up. Longer than a culling
/// key's word (`browser::NOTICE_UP`): a key's word answers a press the
/// eye is already on, while an action's word is read in the corner,
/// after the fact.
pub(crate) const WORD_UP: std::time::Duration = std::time::Duration::from_secs(4);

/// The finished word up and what goes back under it.
struct Up {
    word: SharedString,
    under: SharedString,
}

/// The last develop's own line, without any action's words, and the
/// develop and frame it is of.
struct Standing {
    line: SharedString,
    generation: u64,
    current: Option<usize>,
}

/// The plate's fading word and the line it stands on.
#[derive(Default)]
pub(crate) struct Plate {
    /// Takes the finished word down, as culling's `notice_timer` does
    /// its word.
    timer: slint::Timer,
    /// What the plate stands on between actions.
    standing: Option<Standing>,
    /// The word up, shared with the timer's callback.
    up: Rc<RefCell<Option<Up>>>,
}

/// The standing line, while its develop is the one on screen in the
/// editor (not culling, the grid, or the lightbox, where the fill's
/// round is paused and its words taken off); else nothing.
fn standing(st: &State, app: &App) -> SharedString {
    match &st.develop.plate.standing {
        Some(s)
            if s.generation == st.develop.generation
                && s.current == st.current
                && st.culling.cull.is_none()
                && !app.get_grid_open()
                && !app.get_lightbox() =>
        {
            s.line.clone()
        }
        _ => SharedString::default(),
    }
}

fn stand_on(st: &mut State, line: SharedString) {
    st.develop.plate.standing = Some(Standing {
        line,
        generation: st.develop.generation,
        current: st.current,
    });
}

/// Put `said` up: a finished word to fade, anything else to stay.
pub(crate) fn say(st: &mut State, app: &App, said: Said) {
    match said {
        Said::Stays(s) => app.set_status(s.into()),
        Said::Done(s) => say_done(st, app, s),
    }
}

/// Put a finished action's word up and start the timer that takes it
/// down again; a later line of any kind replaces it at once.
pub(crate) fn say_done(st: &mut State, app: &App, word: impl Into<String>) {
    let under = standing(st, app);
    fade(&st.develop.plate, app, word.into().into(), under);
}

/// The develop's landing: `line` up, and the line without the
/// action's words (`under`) what the plate stands on from now. With a
/// finished word in it the whole line goes back to `under` on the
/// timer; `hold` keeps the timer off, for a first round whose settle
/// lands the words again.
pub(crate) fn landed(
    st: &mut State,
    app: &App,
    line: String,
    under: String,
    fades: bool,
    hold: bool,
) {
    let line: SharedString = line.into();
    let under: SharedString = under.into();
    stand_on(st, under.clone());
    if fades && line != under && !hold {
        fade(&st.develop.plate, app, line, under);
    } else {
        // The landing's line replaces any word still fading, whose
        // timer must not take down a line that reads the same.
        let plate = &st.develop.plate;
        plate.timer.stop();
        plate.up.borrow_mut().take();
        app.set_status(line);
    }
}

/// The plate's line after the Original's landing: what it stands on.
pub(crate) fn stands(st: &mut State, app: &App) {
    stand_on(st, app.get_status());
}

/// Nothing stands under a word from now: the line was rewritten at
/// the same develop (a fill's progress, a failure) or is a tool's
/// hint, which putting the tool down takes off.
pub(crate) fn unstand(st: &mut State) {
    st.develop.plate.standing = None;
}

/// Any finished word up goes down now, its timer with it, whatever
/// action it reports: the edit just moved through its history (an
/// undo, a redo, a row clicked, a reset), and a step that needs no
/// develop would otherwise leave the word over a state it may no
/// longer describe. The plate goes back to the standing line as it is
/// now, never to an earlier word; a line that stays (a warning) is not
/// a fading word and is left up.
pub(crate) fn take_down(st: &mut State, app: &App) {
    let Some(up) = st.develop.plate.up.borrow_mut().take() else {
        return;
    };
    st.develop.plate.timer.stop();
    let under = standing(st, app);
    if app.get_status() == up.word {
        app.set_status(under.clone());
    }
    // A history row's preview holding the word gets the line under it.
    if st.develop.status_kept.as_ref() == Some(&up.word) {
        st.develop.status_kept = Some(under);
    }
}

/// `word` up now, `under` back after the culling word's time.
fn fade(plate: &Plate, app: &App, word: SharedString, under: SharedString) {
    app.set_status(word.clone());
    *plate.up.borrow_mut() = Some(Up { word, under });
    let app_weak = app.as_weak();
    let up = plate.up.clone();
    plate
        .timer
        .start(slint::TimerMode::SingleShot, WORD_UP, move || {
            let Some(up) = up.borrow_mut().take() else {
                return;
            };
            let Some(app) = app_weak.upgrade() else {
                return;
            };
            if app.get_status() == up.word {
                app.set_status(up.under.clone());
            }
            // A history row's preview holding the word to put back
            // when the pointer leaves gets the line under it instead.
            if let Some(state) = crate::STATE.with(|s| s.borrow().clone())
                && let Ok(mut st) = state.try_borrow_mut()
                && st.develop.status_kept.as_ref() == Some(&up.word)
            {
                st.develop.status_kept = Some(up.under);
            }
        });
}

/// Leave `said` for the develop generation `generation` is to land
/// with, its kind kept.
pub(crate) fn stash(st: &mut State, said: Said) {
    st.develop.status_after_develop = Some((st.develop.generation, said));
}

#[cfg(test)]
mod tests;
