//! A card out of memory short of losing the device (issue 195).
//!
//! An allocation the card has no room for is caught in the op's
//! out-of-memory scope and comes back as [`Error::OutOfMemory`]. The
//! caller lets what it keeps on the card go ([`Context::free`]) and
//! tries once more; failing again, it runs the work on the CPU and
//! tells the context ([`Context::short_of_memory`]). From then on, for
//! a while, a picture at least that large is declined before anything
//! is made of it ([`Error::Unsupported`], the CPU's as a picture past
//! the device's textures is), so a slider's develops do not ask the
//! card again each frame; a smaller picture is the card's as before.
//! The while doubles each time the card is short again soon after,
//! up to [`MOST_WAIT`], and starts again at [`FIRST_WAIT`] once the
//! card has gone a while without.
//!
//! The lens blur keeps a shortage of its own
//! ([`Context::lens_blur_short_of_memory`]): its prepare holds about 69
//! bytes a pixel, several times most ops' working sets, so the card
//! running short for it says nothing of the rest. While it holds, the
//! lens blur alone is declined at that size; the other ops keep the
//! card. Mimizan's demosaic, at about 57 bytes a pixel, keeps its own
//! for the same reason ([`Context::mimizan_short_of_memory`]). Another, of
//! the same shape, is for the planes a caller keeps for an Amount drag
//! ([`Context::lens_blur_planes_dropped`]): a walk
//! that had to let them go to fit keeps none at that size for the
//! while, so a tight card does not make them, run short, and make them
//! again on every frame of a drag. The film's print keeps a fifth
//! ([`Context::film_short_of_memory`]), for the same reason as the lens
//! blur's: its peak is about eight pictures' worth
//! ([`Context::film_print_bytes`]).

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crate::{Context, Error, Result};

/// How long a picture as large as one the card had no room for goes
/// to the CPU without asking it, the first time.
pub const FIRST_WAIT: Duration = Duration::from_secs(30);

/// The longest that while grows to, when the card is short again as
/// soon as it is asked.
pub const MOST_WAIT: Duration = Duration::from_secs(300);

/// What a decline for the card's room begins with
/// ([`Error::declined_for_room`]).
const NO_ROOM_LATELY: &str = "the card had no room for a picture this large lately";

impl Error {
    /// Whether this is a picture declined while the card's shortage
    /// holds: the walk said so once as the card ran short, and says
    /// each decline after at debug, not once a frame of a drag.
    pub fn declined_for_room(&self) -> bool {
        matches!(self, Error::Unsupported(why) if declined_for_room(why))
    }
}

/// Whether `why`, an [`Error::Unsupported`]'s, is a decline for the
/// card's room ([`Error::declined_for_room`]).
pub fn declined_for_room(why: &str) -> bool {
    why.starts_with(NO_ROOM_LATELY)
}

/// `why`, a caller's own decline for the card's room said again (the
/// card's free memory short of an op's peak once more, frame after
/// frame of a drag), worded as the context's declines are, so it is
/// told apart as one ([`declined_for_room`]) and logged quietly.
pub fn no_room_lately(why: &str) -> String {
    format!("{NO_ROOM_LATELY}; {why}")
}

/// The card's last shortage, and the test's seam.
#[derive(Default)]
pub(crate) struct Short {
    held: Shortage,
    /// The lens blur's own.
    lens_blur: Shortage,
    /// Mimizan's own.
    mimizan: Shortage,
    /// The lens blur's kept planes'.
    lens_blur_keep: Shortage,
    /// The film's print's own: about eight pictures' working set at its
    /// peak, as the lens blur's is several times any other op's.
    film: Shortage,
    /// The pixels of the picture an op last asked room for: what a
    /// shortage the test makes is weighed against.
    asked: AtomicU64,
    /// A test's limit, in pixels: an op on a picture at least this
    /// large fails as a card out of memory does; none at zero.
    fail_from: AtomicU64,
    /// A test's count: the next this many ops fail as a card out of
    /// memory does, whatever their size.
    fail_next: AtomicU64,
    /// How many ops that limit or that count failed.
    failed: AtomicU64,
    /// What the last op they failed was making.
    last_failed: Mutex<Option<&'static str>>,
}

/// A picture size the card had no room for, and until when a picture
/// at least as large goes to the CPU.
#[derive(Clone, Copy)]
struct Held {
    pixels: u64,
    until: Instant,
    wait: Duration,
}

/// The last picture size the card had no room for, and the while a
/// picture at least as large is not asked of it: the engine's ops keep
/// one in their context, the viewport's upload one of its own.
#[derive(Default)]
pub struct Shortage {
    held: Mutex<Option<Held>>,
    /// A test's hold: the while does not run out until expired.
    open: AtomicBool,
}

impl Shortage {
    /// How much longer a `pixels` picture is not to be asked of the
    /// card: none where it may be.
    pub fn left(&self, pixels: u64) -> Option<Duration> {
        let held = *self.held.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        let open = self.open.load(Ordering::Relaxed);
        held.filter(|h| pixels >= h.pixels && (open || now < h.until))
            .map(|h| h.until.saturating_duration_since(now))
    }

    /// Note a `pixels` picture the card had no room for: how long one
    /// at least as large is now not asked of it.
    pub fn note(&self, pixels: u64) -> Duration {
        self.note_at(pixels, Instant::now())
    }

    /// End the while now, as if it had run out, its length kept for the
    /// next shortage's: for the tests.
    #[doc(hidden)]
    pub fn expire(&self) {
        self.open.store(false, Ordering::Relaxed);
        let mut held = self.held.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(h) = held.as_mut() {
            h.until = Instant::now();
        }
    }

    /// Keep this shortage's while, and any noted after, from running
    /// out until [`Shortage::expire`], however slow the work between:
    /// for the tests.
    #[doc(hidden)]
    pub fn hold(&self) {
        self.open.store(true, Ordering::Relaxed);
    }

    fn note_at(&self, pixels: u64, now: Instant) -> Duration {
        let mut held = self.held.lock().unwrap_or_else(|e| e.into_inner());
        let (pixels, wait) = match *held {
            // Short again soon after the last while ran out: twice as
            // long, and as small as either.
            Some(h) if now < h.until + h.wait => {
                (h.pixels.min(pixels), (h.wait * 2).min(MOST_WAIT))
            }
            _ => (pixels, FIRST_WAIT),
        };
        *held = Some(Held {
            pixels,
            until: now + wait,
            wait,
        });
        wait
    }
}

impl Short {
    /// Whether a `width` by `height` picture may be asked of the card:
    /// [`Error::Unsupported`] while one at most as large was short of
    /// room, the CPU's then.
    pub(crate) fn room(&self, width: usize, height: usize) -> Result<()> {
        let pixels = width as u64 * height as u64;
        self.asked.store(pixels, Ordering::Relaxed);
        match self.held.left(pixels) {
            Some(left) => Err(Error::Unsupported(format!(
                "{NO_ROOM_LATELY}; a {width}x{height} one is the CPU's for {:.0} s more",
                left.as_secs_f64().ceil()
            ))),
            None => Ok(()),
        }
    }

    /// Whether a `width` by `height` picture's lens blur may be asked
    /// of the card: as [`Short::room`], by the lens blur's own shortage.
    pub(crate) fn lens_blur_room(&self, width: usize, height: usize) -> Result<()> {
        match self.lens_blur.left(width as u64 * height as u64) {
            Some(left) => Err(Error::Unsupported(format!(
                "{NO_ROOM_LATELY}; a {width}x{height} one's lens blur is the CPU's for {:.0} s \
                 more",
                left.as_secs_f64().ceil()
            ))),
            None => Ok(()),
        }
    }

    /// Whether a `width` by `height` picture's film print may be asked
    /// of the card: as [`Short::room`], by the film's own shortage.
    pub(crate) fn film_room(&self, width: usize, height: usize) -> Result<()> {
        match self.film.left(width as u64 * height as u64) {
            Some(left) => Err(Error::Unsupported(format!(
                "{NO_ROOM_LATELY}; a {width}x{height} one's film print is the CPU's for {:.0} s \
                 more",
                left.as_secs_f64().ceil()
            ))),
            None => Ok(()),
        }
    }

    /// Whether a `width` by `height` picture's Mimizan demosaic may be
    /// asked of the card: as [`Short::room`], by Mimizan's own shortage.
    pub(crate) fn mimizan_room(&self, width: usize, height: usize) -> Result<()> {
        match self.mimizan.left(width as u64 * height as u64) {
            Some(left) => Err(Error::Unsupported(format!(
                "{NO_ROOM_LATELY}; a {width}x{height} one's Mimizan demosaic is the CPU's for \
                 {:.0} s more",
                left.as_secs_f64().ceil()
            ))),
            None => Ok(()),
        }
    }

    /// The test's shortage, inside an op's scope: what `what` made
    /// fails as the card out of memory fails it, where the picture
    /// last asked for is at the test's limit or past it.
    pub(crate) fn injected(&self, what: &'static str) -> Result<()> {
        let from = self.fail_from.load(Ordering::Relaxed);
        let next = self
            .fail_next
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1))
            .is_ok();
        if next || from > 0 && self.asked.load(Ordering::Relaxed) >= from {
            self.failed.fetch_add(1, Ordering::Relaxed);
            *self.last_failed.lock().unwrap_or_else(|e| e.into_inner()) = Some(what);
            return Err(Error::OutOfMemory {
                what,
                error: "Out of Memory, as a test asked".into(),
            });
        }
        Ok(())
    }

    /// Note a `pixels` picture the card had no room for, now: how long
    /// one at least as large now goes to the CPU.
    fn note(&self, pixels: u64, now: Instant) -> Duration {
        self.held.note_at(pixels, now)
    }
}

impl Context {
    /// The card had no room for a `width` by `height` picture's work,
    /// even after what was kept on it was let go: a picture at least as
    /// large is declined, the CPU's, for the while this returns.
    pub fn short_of_memory(&self, width: usize, height: usize) -> Duration {
        self.memory
            .note(width as u64 * height as u64, Instant::now())
    }

    /// The card had no room for the lens blur of a `width` by `height`
    /// picture, even after what was kept on it was let go: the lens
    /// blur of a picture at least as large is declined, the CPU's, for
    /// the while this returns, and the other ops are asked as before.
    pub fn lens_blur_short_of_memory(&self, width: usize, height: usize) -> Duration {
        self.memory
            .lens_blur
            .note_at(width as u64 * height as u64, Instant::now())
    }

    /// The card had no room for the film's print of a `width` by
    /// `height` picture, even after what was kept on it was let go: the
    /// print of a picture at least as large is declined, the CPU's, for
    /// the while this returns, and the other ops are asked as before.
    pub fn film_short_of_memory(&self, width: usize, height: usize) -> Duration {
        self.memory
            .film
            .note_at(width as u64 * height as u64, Instant::now())
    }

    /// The card had no room for the Mimizan demosaic of a `width` by
    /// `height` picture, even after what was kept on it was let go: the
    /// Mimizan demosaic of a picture at least as large is declined, the
    /// CPU's, for the while this returns, and the other ops are asked as
    /// before.
    pub fn mimizan_short_of_memory(&self, width: usize, height: usize) -> Duration {
        self.memory
            .mimizan
            .note_at(width as u64 * height as u64, Instant::now())
    }

    /// A walk had to let go of the lens blur's planes kept for a `width`
    /// by `height` picture to fit the rest of its work on the card: a
    /// caller keeps none for a picture at least as large for the while
    /// this returns ([`Context::may_keep_lens_blur_planes`]).
    pub fn lens_blur_planes_dropped(&self, width: usize, height: usize) -> Duration {
        self.memory
            .lens_blur_keep
            .note_at(width as u64 * height as u64, Instant::now())
    }

    /// Whether a caller may keep the lens blur's planes for a `width` by
    /// `height` picture: not while a walk lately had to let go of
    /// planes as large to fit ([`Context::lens_blur_planes_dropped`]).
    pub fn may_keep_lens_blur_planes(&self, width: usize, height: usize) -> bool {
        self.memory
            .lens_blur_keep
            .left(width as u64 * height as u64)
            .is_none()
    }

    /// Let go of the working sets the ops keep between runs and wait
    /// for the device, so what they and anything the caller dropped
    /// held is the driver's again when this returns: the bytes the
    /// sets held. For a caller about to try again what the card had no
    /// room for.
    pub fn free(&self) -> u64 {
        let kept = self.kept_bytes();
        self.release();
        if let Err(e) = self.wait() {
            log::warn!("greycard-gpu: after letting the working sets go: {e}");
        }
        kept.sharpen + kept.local_contrast
    }

    /// Fail every op on a picture of at least `pixels` as a card out of
    /// memory fails it, from inside its scope (none: as the card
    /// does): for the tests of what a walk does then.
    #[doc(hidden)]
    pub fn fail_memory_from(&self, pixels: Option<u64>) {
        self.memory
            .fail_from
            .store(pixels.unwrap_or(0), Ordering::Relaxed);
    }

    /// Fail the next `ops` ops as a card out of memory fails them, from
    /// inside their scopes, whatever their size: for the tests of a
    /// shortage that a retry gets past.
    #[doc(hidden)]
    pub fn fail_memory_next(&self, ops: u64) {
        self.memory.fail_next.store(ops, Ordering::Relaxed);
    }

    /// Keep the card's shortage, the lens blur's, Mimizan's, and the
    /// film's, from running out ([`Shortage::hold`]): for the tests of
    /// what a walk does while they hold.
    #[doc(hidden)]
    pub fn hold_shortage(&self) {
        self.memory.held.hold();
        self.memory.lens_blur.hold();
        self.memory.mimizan.hold();
        self.memory.lens_blur_keep.hold();
        self.memory.film.hold();
    }

    /// What the last op [`Context::fail_memory_from`] or
    /// [`Context::fail_memory_next`] failed was making: its scope's
    /// name.
    #[doc(hidden)]
    pub fn memory_failed_last(&self) -> Option<&'static str> {
        *self
            .memory
            .last_failed
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    /// How many ops [`Context::fail_memory_from`] and
    /// [`Context::fail_memory_next`] have failed.
    #[doc(hidden)]
    pub fn memory_failures(&self) -> u64 {
        self.memory.failed.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_declines_as_large_a_picture_for_a_while() {
        let short = Short::default();
        let now = Instant::now();
        assert_eq!(short.note(100 * 100, now), FIRST_WAIT);
        assert!(matches!(short.room(100, 100), Err(Error::Unsupported(_))));
        assert!(matches!(short.room(200, 100), Err(Error::Unsupported(_))));
        assert!(
            short.room(99, 100).is_ok(),
            "a smaller picture is the card's"
        );
        assert!(short.room(100, 100).unwrap_err().declined_for_room());
        assert!(!Error::Unsupported("another".into()).declined_for_room());
        // Short again within the while: twice as long, up to the most.
        assert_eq!(short.note(100 * 100, now), FIRST_WAIT * 2);
        for _ in 0..8 {
            short.note(100 * 100, now);
        }
        assert_eq!(short.note(100 * 100, now), MOST_WAIT);
        // Long after the last while: the first again.
        let later = now + MOST_WAIT * 3;
        assert_eq!(short.note(100 * 100, later), FIRST_WAIT);
    }

    /// The film's shortage declines its print alone: the card's other
    /// ops and the lens blur keep the card.
    #[test]
    fn the_films_shortage_is_its_own() {
        let short = Short::default();
        let now = Instant::now();
        assert_eq!(short.film.note_at(100 * 100, now), FIRST_WAIT);
        let declined = short.film_room(100, 100).unwrap_err();
        assert!(declined.declined_for_room());
        assert!(short.film_room(99, 100).is_ok());
        assert!(short.room(100, 100).is_ok(), "the other ops keep the card");
        assert!(short.lens_blur_room(100, 100).is_ok());
    }

    /// The lens blur's shortage declines its lens blur alone, the
    /// card's declines both.
    #[test]
    fn the_lens_blurs_shortage_is_its_own() {
        let short = Short::default();
        let now = Instant::now();
        assert_eq!(short.lens_blur.note_at(100 * 100, now), FIRST_WAIT);
        let declined = short.lens_blur_room(100, 100).unwrap_err();
        assert!(declined.declined_for_room());
        assert!(short.lens_blur_room(99, 100).is_ok());
        assert!(short.room(100, 100).is_ok(), "the other ops keep the card");
        short.note(100 * 100, now);
        assert!(short.room(100, 100).is_err());
    }

    /// Mimizan's shortage declines its demosaic alone, not the lens
    /// blur or any other op.
    #[test]
    fn mimizans_shortage_is_its_own() {
        let short = Short::default();
        assert_eq!(short.mimizan.note(100 * 100), FIRST_WAIT);
        let declined = short.mimizan_room(100, 100).unwrap_err();
        assert!(declined.declined_for_room());
        assert!(short.mimizan_room(99, 100).is_ok());
        assert!(short.room(100, 100).is_ok(), "the other ops keep the card");
        assert!(short.lens_blur_room(100, 100).is_ok());
    }

    /// Planes let go to fit are not kept at that size or larger for a
    /// while; smaller ones are.
    #[test]
    fn planes_let_go_to_fit_are_not_kept_for_a_while() {
        let short = Short::default();
        assert!(short.lens_blur_keep.left(100 * 100).is_none());
        assert_eq!(short.lens_blur_keep.note(100 * 100), FIRST_WAIT);
        assert!(short.lens_blur_keep.left(100 * 100).is_some());
        assert!(short.lens_blur_keep.left(99 * 100).is_none());
        assert!(short.room(100, 100).is_ok() && short.lens_blur_room(100, 100).is_ok());
    }

    #[test]
    fn a_scope_tells_out_of_memory_from_the_rest() {
        let source = || -> Box<dyn std::error::Error + Send + Sync + 'static> { "no room".into() };
        let memory = wgpu::Error::OutOfMemory { source: source() };
        assert!(matches!(
            crate::caught_error("making", memory),
            Error::OutOfMemory { what: "making", .. }
        ));
        let internal = wgpu::Error::Internal {
            source: source(),
            description: "a driver's".into(),
        };
        assert!(matches!(
            crate::caught_error("making", internal),
            Error::Gpu { .. }
        ));
    }
}
