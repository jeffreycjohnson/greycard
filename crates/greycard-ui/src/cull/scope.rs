//! The scopes of the picture Cull's loupe shows on the camera's JPEG:
//! the same binning the develop's scopes are (`scope::bins`), over a
//! reduced copy of the picture already decoded for the loupe, on a
//! thread of its own so the arrow never waits on it.
//!
//! The develop's scopes bin the picture as it will be written: the
//! export space's primaries under the sRGB curve. The loupe takes the
//! camera's picture as sRGB: a raw's embedded preview as it stands,
//! and a picture file or a companion JPEG with its own profile applied
//! as it is decoded. So for an sRGB export its bytes are binned as they
//! are, and for another space they are taken through linear light to
//! its primaries and encoded with the sRGB curve again, as the
//! develop's are. The same picture then reads the same in both.
//!
//! The picture is binned as the loupe shows it, turned and mirrored,
//! so a waveform's columns are the screen's.

use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

use greycard_core::color::{srgb_decode, srgb_encode};
use greycard_viewport::scope::{self, Scope};

use crate::cull::Preview;

/// The reduced copy's long edge: the develop's analysis is 512 wide,
/// and a scope draws nothing finer.
pub const LONG_EDGE: u32 = 512;

/// A 3×3 matrix, rows: linear sRGB to the export space's primaries.
pub type ToOutput = [[f32; 3]; 3];

/// How the loupe shows the picture: the matrix taking a point of the
/// picture as shown, about its center, to the stored picture about its
/// center, as `Geometry::matrix` makes it of the frame's quarter turns
/// and mirror alone. Rows; every entry 0 or ±1.
pub type Orient = [[f32; 2]; 2];

/// The picture as it is stored.
pub const UPRIGHT: Orient = [[1.0, 0.0], [0.0, 1.0]];

/// What a scope was made of: the frame (by cell), the copy of its
/// picture (by number, unique for the process), how it is shown, the
/// scope, and the space it is binned in. A result is shown only while
/// it is the one last asked for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Key {
    pub cell: usize,
    pub picture: u64,
    pub orient: Orient,
    pub scope: Scope,
    pub to_output: Option<ToOutput>,
}

/// The pixels of `rgba` (`width` by `height`, encoded sRGB) as the
/// scopes take them: as shown through `orient`, point-sampled down to at
/// most [`LONG_EDGE`] on the long edge, and in the export space
/// `to_output` takes linear sRGB to, encoded with the sRGB curve, or as
/// they are for none. With the reduced copy's size.
pub fn pixels(
    rgba: &[u8],
    width: u32,
    height: u32,
    orient: &Orient,
    to_output: Option<&ToOutput>,
) -> (Vec<[f32; 3]>, usize, usize) {
    let (w, h) = (width.max(1) as usize, height.max(1) as usize);
    // An odd quarter turn lays the picture on its side.
    let (dw, dh) = if orient[0][0] == 0.0 { (h, w) } else { (w, h) };
    let step = dw.max(dh).div_ceil(LONG_EDGE as usize).max(1);
    let (ow, oh) = (dw.div_ceil(step), dh.div_ceil(step));
    // The stored pixel under a shown one, through the pixels' centers.
    let source = |x: usize, y: usize| {
        let (px, py) = (
            x as f32 + 0.5 - dw as f32 / 2.0,
            y as f32 + 0.5 - dh as f32 / 2.0,
        );
        let sx = (orient[0][0] * px + orient[0][1] * py + w as f32 / 2.0).floor();
        let sy = (orient[1][0] * px + orient[1][1] * py + h as f32 / 2.0).floor();
        (
            (sx.max(0.0) as usize).min(w - 1),
            (sy.max(0.0) as usize).min(h - 1),
        )
    };
    let linear: Option<Vec<f32>> =
        to_output.map(|_| (0..=255).map(|v| srgb_decode(v as f32 / 255.0)).collect());
    let mut out = Vec::with_capacity(ow * oh);
    for y in 0..oh {
        let dy = (y * step + step / 2).min(dh - 1);
        for x in 0..ow {
            let dx = (x * step + step / 2).min(dw - 1);
            let (sx, sy) = source(dx, dy);
            let i = (sy * w + sx) * 4;
            let Some(px) = rgba.get(i..i + 3) else {
                out.push([0.0; 3]);
                continue;
            };
            out.push(match (to_output, linear.as_deref()) {
                (Some(m), Some(lin)) => {
                    let l = [
                        lin[px[0] as usize],
                        lin[px[1] as usize],
                        lin[px[2] as usize],
                    ];
                    m.map(|row| {
                        srgb_encode((row[0] * l[0] + row[1] * l[1] + row[2] * l[2]).clamp(0.0, 1.0))
                    })
                }
                _ => [
                    px[0] as f32 / 255.0,
                    px[1] as f32 / 255.0,
                    px[2] as f32 / 255.0,
                ],
            });
        }
    }
    (out, ow, oh)
}

/// The bins of `scope` over a picture, as [`pixels`] takes it.
pub fn bins(
    scope: Scope,
    rgba: &[u8],
    width: u32,
    height: u32,
    orient: &Orient,
    to_output: Option<&ToOutput>,
) -> Vec<u32> {
    let (px, w, h) = pixels(rgba, width, height, orient, to_output);
    scope::bins(scope, &px, w, h)
}

/// One scope to make: what of, and when it was asked, for the log.
pub struct Job {
    pub key: Key,
    pub picture: Arc<Preview>,
    pub asked: Instant,
}

type Deliver = Arc<dyn Fn(Key, Vec<u32>, Instant) + Send + Sync>;

#[derive(Default)]
struct Slot {
    job: Option<Job>,
    closed: bool,
    running: bool,
    /// The thread could not be made: no scope is asked of it again.
    gave_up: bool,
}

/// The scopes' thread: one, made at the first ask, holding one job
/// waiting at most. An ask replaces the one waiting, so a run of arrows
/// bins the frame it stops on and not each it passed; the one in hand
/// is finished and delivered, and the window drops it as not the last
/// asked for.
pub struct Binner {
    slot: Arc<(Mutex<Slot>, Condvar)>,
    deliver: Deliver,
}

impl Binner {
    pub fn new(deliver: impl Fn(Key, Vec<u32>, Instant) + Send + Sync + 'static) -> Self {
        Self {
            slot: Arc::new((Mutex::new(Slot::default()), Condvar::new())),
            deliver: Arc::new(deliver),
        }
    }

    /// Make `job`'s scope, in place of any still waiting.
    pub fn ask(&self, job: Job) {
        let (lock, cv) = &*self.slot;
        let mut slot = lock.lock().unwrap_or_else(|e| e.into_inner());
        if slot.gave_up {
            return;
        }
        slot.job = Some(job);
        if !slot.running {
            let (s, d) = (self.slot.clone(), self.deliver.clone());
            match std::thread::Builder::new()
                .name("greycard cull scope".into())
                .spawn(move || run(s, d))
            {
                Ok(_) => slot.running = true,
                Err(e) => {
                    tracing::error!("culling: no thread for the scopes, none are made: {e}");
                    slot.gave_up = true;
                    slot.job = None;
                    return;
                }
            }
        }
        cv.notify_one();
    }

    /// The job waiting is let go: the head folded, or the mode left.
    pub fn forget(&self) {
        let (lock, _) = &*self.slot;
        lock.lock().unwrap_or_else(|e| e.into_inner()).job = None;
    }
}

/// Dropped, the thread finishes the job in hand and ends.
impl Drop for Binner {
    fn drop(&mut self) {
        let (lock, cv) = &*self.slot;
        let mut slot = lock.lock().unwrap_or_else(|e| e.into_inner());
        slot.closed = true;
        slot.job = None;
        cv.notify_all();
    }
}

/// Marks the thread gone however it ends, so the next ask makes one.
struct Running(Arc<(Mutex<Slot>, Condvar)>);

impl Drop for Running {
    fn drop(&mut self) {
        let (lock, _) = &*self.0;
        lock.lock().unwrap_or_else(|e| e.into_inner()).running = false;
    }
}

fn run(slot: Arc<(Mutex<Slot>, Condvar)>, deliver: Deliver) {
    let _running = Running(slot.clone());
    let (lock, cv) = &*slot;
    loop {
        let job = {
            let mut s = lock.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if s.closed {
                    return;
                }
                if let Some(job) = s.job.take() {
                    break job;
                }
                s = cv.wait(s).unwrap_or_else(|e| e.into_inner());
            }
        };
        // A panic in one scope is that scope's: logged, and the thread
        // goes on to the next.
        let went = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let p = &job.picture;
            let made = bins(
                job.key.scope,
                &p.rgba,
                p.width,
                p.height,
                &job.key.orient,
                job.key.to_output.as_ref(),
            );
            deliver(job.key, made, job.asked);
        }));
        if went.is_err() {
            tracing::error!(
                "culling: the scope of frame {} failed; the next is made",
                job.key.cell
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small picture's bins are the reference's on its own pixels,
    /// for every scope; reduced, the copy is no longer than the edge.
    #[test]
    fn a_small_pictures_bins_are_the_references() {
        let (w, h) = (7u32, 5u32);
        let rgba: Vec<u8> = (0..w * h)
            .flat_map(|i| {
                [
                    (i * 37 % 256) as u8,
                    (i * 91 % 256) as u8,
                    (i * 13 % 256) as u8,
                    255,
                ]
            })
            .collect();
        let px: Vec<[f32; 3]> = rgba
            .chunks(4)
            .map(|c| {
                [
                    c[0] as f32 / 255.0,
                    c[1] as f32 / 255.0,
                    c[2] as f32 / 255.0,
                ]
            })
            .collect();
        for s in Scope::ALL {
            assert_eq!(
                bins(s, &rgba, w, h, &UPRIGHT, None),
                scope::bins(s, &px, w as usize, h as usize),
                "{s:?}"
            );
        }
        let big = vec![128u8; 2000 * 1000 * 4];
        let (px, w, h) = pixels(&big, 2000, 1000, &UPRIGHT, None);
        assert!(w <= LONG_EDGE as usize && h <= LONG_EDGE as usize);
        assert_eq!(px.len(), w * h);
    }

    /// The identity takes a picture to itself, within a level; a wider
    /// space's primaries pull a pure red in.
    #[test]
    fn the_export_space_is_reached_through_linear_light() {
        let rgba = [255u8, 0, 0, 255, 10, 128, 240, 255];
        let id = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let (plain, ..) = pixels(&rgba, 2, 1, &UPRIGHT, None);
        let (same, ..) = pixels(&rgba, 2, 1, &UPRIGHT, Some(&id));
        for (a, b) in plain.iter().zip(&same) {
            for k in 0..3 {
                assert!((a[k] - b[k]).abs() < 0.5 / 255.0, "{a:?} {b:?}");
            }
        }
        // Linear sRGB to Rec.2020 (rounded from the standard's).
        let to_2020 = [
            [0.6274, 0.3293, 0.0433],
            [0.0691, 0.9195, 0.0114],
            [0.0164, 0.0880, 0.8956],
        ];
        let (wide, ..) = pixels(&rgba, 2, 1, &UPRIGHT, Some(&to_2020));
        assert!(wide[0][0] < 0.9 && wide[0][1] > 0.2, "{:?}", wide[0]);
    }

    /// Asks made faster than the thread bins deliver the last; every
    /// delivery is of a job asked.
    #[test]
    fn the_last_ask_is_delivered() {
        let got = Arc::new(Mutex::new(Vec::<Key>::new()));
        let g = got.clone();
        let binner = Binner::new(move |key, _, _| g.lock().unwrap().push(key));
        let picture = Arc::new(Preview::new(4, 4, vec![200; 64], (4, 4), false));
        let key = |cell| Key {
            cell,
            picture: picture.id,
            orient: UPRIGHT,
            scope: Scope::Rgb,
            to_output: None,
        };
        for cell in 0..20 {
            binner.ask(Job {
                key: key(cell),
                picture: picture.clone(),
                asked: Instant::now(),
            });
        }
        let start = Instant::now();
        while got.lock().unwrap().last() != Some(&key(19)) {
            assert!(start.elapsed().as_secs() < 30, "the last ask never landed");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(got.lock().unwrap().iter().all(|k| k.cell < 20));
    }

    /// Turned a quarter and mirrored, the pixels are the stored ones
    /// laid out as shown: the shown pixel's center taken through the
    /// matrix lands on the stored pixel binned.
    #[test]
    fn a_turned_picture_is_binned_as_shown() {
        let (w, h) = (5u32, 3u32);
        let rgba: Vec<u8> = (0..w * h).flat_map(|i| [i as u8, 0, 0, 255]).collect();
        // A quarter turn: the shown picture is 3 wide and 5 high.
        let quarter = [[0.0, -1.0], [1.0, 0.0]];
        let (px, sw, sh) = pixels(&rgba, w, h, &quarter, None);
        assert_eq!((sw, sh), (3, 5));
        for y in 0..sh {
            for x in 0..sw {
                let (dx, dy) = (x as f32 + 0.5 - 1.5, y as f32 + 0.5 - 2.5);
                let (sx, sy) = ((2.5 - dy) as usize, (1.5 + dx) as usize);
                let want = (sy * w as usize + sx) as f32 / 255.0;
                assert_eq!(px[y * sw + x][0], want, "({x}, {y})");
            }
        }
        // A mirror alone: each row read right to left.
        let mirror = [[-1.0, 0.0], [0.0, 1.0]];
        let (px, ..) = pixels(&rgba, w, h, &mirror, None);
        assert_eq!(px[0][0], 4.0 / 255.0);
        assert_eq!(px[4][0], 0.0);
    }

    /// A panic while a scope is made is logged and the thread lives:
    /// the next ask is delivered.
    #[test]
    fn a_panic_on_the_thread_leaves_it_working() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let got = Arc::new(Mutex::new(Vec::<usize>::new()));
        let failed = Arc::new(AtomicBool::new(false));
        let (g, f) = (got.clone(), failed.clone());
        let binner = Binner::new(move |key, _, _| {
            if key.cell == 0 {
                f.store(true, Ordering::SeqCst);
                panic!("the first scope fails");
            }
            g.lock().unwrap().push(key.cell);
        });
        let picture = Arc::new(Preview::new(2, 2, vec![9; 16], (2, 2), false));
        let ask = |cell| {
            binner.ask(Job {
                key: Key {
                    cell,
                    picture: picture.id,
                    orient: UPRIGHT,
                    scope: Scope::Rgb,
                    to_output: None,
                },
                picture: picture.clone(),
                asked: Instant::now(),
            })
        };
        let start = Instant::now();
        let wait = |done: &dyn Fn() -> bool, ask_again: &dyn Fn()| {
            while !done() {
                ask_again();
                assert!(start.elapsed().as_secs() < 30, "the thread died");
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        wait(&|| failed.load(Ordering::SeqCst), &|| ask(0));
        wait(&|| !got.lock().unwrap().is_empty(), &|| ask(1));
    }
}
