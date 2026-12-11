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

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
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

/// The card's last shortage, and the test's seam.
#[derive(Default)]
pub(crate) struct Short {
    held: Shortage,
    /// The pixels of the picture an op last asked room for: what a
    /// shortage the test makes is weighed against.
    asked: AtomicU64,
    /// A test's limit, in pixels: an op on a picture at least this
    /// large fails as a card out of memory does; none at zero.
    fail_from: AtomicU64,
    /// How many ops that limit failed.
    failed: AtomicU64,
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
pub struct Shortage(Mutex<Option<Held>>);

impl Shortage {
    /// How much longer a `pixels` picture is not to be asked of the
    /// card: none where it may be.
    pub fn left(&self, pixels: u64) -> Option<Duration> {
        let held = *self.0.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        held.filter(|h| pixels >= h.pixels && now < h.until)
            .map(|h| h.until - now)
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
        let mut held = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(h) = held.as_mut() {
            h.until = Instant::now();
        }
    }

    fn note_at(&self, pixels: u64, now: Instant) -> Duration {
        let mut held = self.0.lock().unwrap_or_else(|e| e.into_inner());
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

    /// The test's shortage, inside an op's scope: what `what` made
    /// fails as the card out of memory fails it, where the picture
    /// last asked for is at the test's limit or past it.
    pub(crate) fn injected(&self, what: &'static str) -> Result<()> {
        let from = self.fail_from.load(Ordering::Relaxed);
        if from > 0 && self.asked.load(Ordering::Relaxed) >= from {
            self.failed.fetch_add(1, Ordering::Relaxed);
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

    /// How many ops [`Context::fail_memory_from`] has failed.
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
