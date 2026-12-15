use super::*;

/// The pack the tests read: greycard-film's made pack, handed to the
/// engine for the process ([`use_made_pack`]), so these run everywhere.
fn test_pack() -> Arc<Pack> {
    use_made_pack()
}

/// The real pack, where `GREYCARD_FILM_DATA` names one: for the ignored
/// tests that check what only its stocks can say.
fn real_pack() -> Arc<Pack> {
    let dir = std::env::var_os(greycard_film::DATA_ENV)
        .unwrap_or_else(|| panic!("{} names no film pack", greycard_film::DATA_ENV));
    Arc::new(Pack::open(std::path::Path::new(&dir)).expect("the film pack reads"))
}

/// Called by [`model`] between taking the cache out and putting it
/// back: a thread named [`HELD_BUILDER`] waits there until let go.
pub(super) fn building() {
    if std::thread::current().name() != Some(HELD_BUILDER) {
        return;
    }
    let (lock, cv) = &*HOLD;
    let mut g = lock.lock().unwrap();
    g.0 = true;
    cv.notify_all();
    while !g.1 {
        g = cv.wait(g).unwrap();
    }
}

const HELD_BUILDER: &str = "film test: a build held";

/// The prints on a pool's thread running now: what the pool test reads.
static POOL_PRINTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// A print on a pool's thread, counted while it runs.
pub(super) struct PoolPrint;

impl PoolPrint {
    pub(super) fn begin() -> Self {
        POOL_PRINTS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        PoolPrint
    }
}

impl Drop for PoolPrint {
    fn drop(&mut self) {
        POOL_PRINTS.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}
/// Whether the held build has begun, and whether it is let go.
static HOLD: std::sync::LazyLock<(Mutex<(bool, bool)>, std::sync::Condvar)> =
    std::sync::LazyLock::new(|| (Mutex::new((false, false)), std::sync::Condvar::new()));

/// A frame of every color the tests need: a ramp across, the hue
/// turning down, and a light in one corner, linear Rec.2020.
fn frame(w: usize, h: usize) -> WorkingImage {
    let mut img = WorkingImage::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let t = x as f32 / w as f32;
            let s = y as f32 / h as f32;
            let i = (y * w + x) * 3;
            img.data[i] = 0.02 + 0.5 * t * (1.0 - s);
            img.data[i + 1] = 0.02 + 0.4 * t;
            img.data[i + 2] = 0.02 + 0.5 * t * s;
            if x < 3 && y < 3 {
                img.data[i..i + 3].copy_from_slice(&[8.0, 7.0, 5.0]);
            }
        }
    }
    img
}

fn film(pack: &Pack) -> greycard_edit::Film {
    let negative = default_negative(pack).unwrap();
    greycard_edit::Film {
        enabled: true,
        paper: default_paper(pack, &negative).unwrap(),
        negative,
        ..Default::default()
    }
}

/// The stage's print is greycard-film's own render of the frame for
/// the same settings, to the bit: the CPU reference the stage is held
/// to.
#[test]
fn the_stage_prints_as_greycard_film_renders() {
    let pack = test_pack();
    let mut f = film(&pack);
    f.exposure = 0.5;
    let stage = stage_with(&pack, &f, 1.25).unwrap();
    // Tall enough for several bands at its coarse pitch.
    let img = frame(40, 700);
    let Applied::Printed(out) = apply_with(&pack, img.clone(), &stage, &|| false).unwrap() else {
        panic!("gave way unasked")
    };
    // Directly: the model built afresh with the same settings.
    let base = stage.print_stops + 0.5;
    let p = Params {
        exposure_ev: 1.25,
        print_exposure: 2f64.powf((base - 0.5) as f64),
        ..Params::new()
    };
    let profile = pack.profile(&stage.negative).unwrap();
    let sp = SpatialParams::for_film(profile, pixel_um(FORMAT_MM, 40, 700), SEED);
    let direct = Film::new(&pack, &stage.negative, &stage.paper, &p, &sp)
        .unwrap()
        .render(
            &Image {
                w: 40,
                h: 700,
                data: img.data.clone(),
            },
            PATH,
            3,
        );
    assert_eq!(out.data, direct.data);
    assert!(out.data.iter().all(|v| v.is_finite()));
    // And it printed: not the scene back.
    assert_ne!(out.data, img.data);
}

/// The grey match lands mid grey where our display curve puts it: a
/// flat 0.18 frame, at no exposure, prints at that luminance, the
/// grain and the halation off.
#[test]
fn a_grey_prints_at_our_display_grey() {
    let pack = test_pack();
    let mut f = film(&pack);
    f.grain = false;
    f.halation = false;
    let stage = stage_with(&pack, &f, 0.0).unwrap();
    let mut img = WorkingImage::new(16, 16);
    img.data.fill(0.18);
    let Applied::Printed(out) = apply_with(&pack, img, &stage, &|| false).unwrap() else {
        panic!()
    };
    let px = &out.data[(8 * 16 + 8) * 3..][..3];
    let y = 0.2627 * px[0] + 0.6780 * px[1] + 0.0593 * px[2];
    assert!(
        (y as f64 - exposure::GREYCARD_GREY_DISPLAY).abs() < 0.01,
        "{px:?}: {y}"
    );
}

/// A base recorded in the edit wins over the match this build would
/// make: an edit made under other defaults prints as it did. None
/// takes the match.
#[test]
fn a_recorded_base_wins_over_the_match() {
    let pack = test_pack();
    let mut f = film(&pack);
    let matched = base_for(&pack, &f.negative, &f.paper).unwrap();
    assert_eq!(stage_with(&pack, &f, 0.0).unwrap().print_stops, matched);
    f.base = Some(matched + 0.75);
    f.exposure = 0.25;
    let s = stage_with(&pack, &f, 0.0).unwrap();
    assert_eq!(s.print_stops, matched + 0.5);
    // The same base, found again, is the one kept.
    assert_eq!(base_for(&pack, &f.negative, &f.paper).unwrap(), matched);
}

/// A stock the pack lacks is no stage, with why; the edit keeps it.
#[test]
fn an_unknown_stock_is_no_stage() {
    let pack = test_pack();
    let mut f = film(&pack);
    f.paper = "agfa_signum".into();
    let why = stage_with(&pack, &f, 0.0).unwrap_err();
    assert!(why.contains("agfa_signum"), "{why}");
    f.paper = String::new();
    assert!(stage(&f, 0.0).is_none(), "not acting at all");
}

/// Asked to give way before it starts, the stage stops there.
#[test]
fn the_stage_gives_way_before_it_starts() {
    let pack = test_pack();
    let stage = stage_with(&pack, &film(&pack), 0.0).unwrap();
    let asked = std::cell::Cell::new(0);
    let give_way = || {
        asked.set(asked.get() + 1);
        true
    };
    let r = apply_with(&pack, frame(40, 70), &stage, &give_way).unwrap();
    assert!(matches!(r, Applied::GaveWay));
    assert_eq!(asked.get(), 1);
}

/// The menus: Pro 400H prints on Portra Endura, Portra 400 on its
/// target, and every negative offered is a negative.
#[test]
#[ignore = "needs the real film pack in GREYCARD_FILM_DATA"]
fn the_menus_and_their_defaults() {
    let pack = real_pack();
    let negs = negatives(&pack);
    assert!(negs.iter().any(|s| s.id == DEFAULT_NEGATIVE));
    assert!(negs.iter().all(|s| pack.profile(&s.id).unwrap().is_film()));
    assert!(
        papers(&pack)
            .iter()
            .all(|s| pack.profile(&s.id).unwrap().is_print())
    );
    assert_eq!(
        default_paper(&pack, PRO_400H).as_deref(),
        Some(DEFAULT_PAPER)
    );
    assert_eq!(
        default_paper(&pack, DEFAULT_NEGATIVE),
        pack.profile(DEFAULT_NEGATIVE).unwrap().target_print
    );
}

/// Asked to give way while it prints, the render stops within its
/// next ask and hands nothing back; never asked, it prints to the bit
/// what a print that never asks makes.
#[test]
fn a_print_stops_part_way_when_asked() {
    let pack = test_pack();
    let stage = stage_with(&pack, &film(&pack), 0.0).unwrap();
    let img = frame(300, 450);
    let whole = match apply_with(&pack, img.clone(), &stage, &|| false).unwrap() {
        Applied::Printed(p) => p,
        Applied::GaveWay => panic!("gave way unasked"),
    };
    // Yes from the third ask on: the first is before it starts.
    let asked = std::cell::Cell::new(0);
    let raised = std::cell::Cell::new(None);
    let give_way = || {
        asked.set(asked.get() + 1);
        if asked.get() >= 3 && raised.get().is_none() {
            raised.set(Some(Instant::now()));
        }
        asked.get() >= 3
    };
    let r = apply_with(&pack, img.clone(), &stage, &give_way).unwrap();
    let stopped = raised.get().map(|t| t.elapsed());
    assert!(matches!(r, Applied::GaveWay), "asked {}", asked.get());
    // Within a row of each thread's: well under the whole print.
    assert!(
        stopped.unwrap() < Duration::from_millis(500),
        "{stopped:?} after the yes"
    );
    // And a print after it is the print, to the bit.
    let Applied::Printed(again) = apply_with(&pack, img, &stage, &|| false).unwrap() else {
        panic!()
    };
    assert_eq!(again.data, whole.data);
}

/// A model built on one thread never holds another that wants the
/// cache or a match found: the build runs with the lock let go.
#[test]
fn a_build_holds_nobody_else() {
    let pack = test_pack();
    let f = film(&pack);
    // A match found already, which another thread reads meanwhile.
    let known = base_for(&pack, &f.negative, &f.paper).unwrap();
    let p2 = pack.clone();
    let builder = std::thread::Builder::new()
        .name(HELD_BUILDER.into())
        .spawn(move || {
            let p = params(0.3, -0.2);
            model(&p2, "test_film", "test_paper", &p).is_ok()
        })
        .unwrap();
    {
        let (lock, cv) = &*HOLD;
        let mut g = lock.lock().unwrap();
        while !g.0 {
            g = cv.wait(g).unwrap();
        }
    }
    // The build is held mid-way: another model and the match, on a
    // thread of their own, come back at once.
    let (tx, rx) = std::sync::mpsc::channel();
    let p3 = pack.clone();
    std::thread::spawn(move || {
        let m = model(&p3, "test_film", "test_paper", &params(0.0, 0.0)).is_ok();
        let b = base_known(&p3, "test_film", "test_paper");
        let _ = tx.send((m, b));
    });
    let got = rx.recv_timeout(Duration::from_secs(20));
    {
        let (lock, cv) = &*HOLD;
        lock.lock().unwrap().1 = true;
        cv.notify_all();
    }
    assert!(builder.join().unwrap());
    let (m, b) = got.expect("another's build held the cache");
    assert!(m);
    assert_eq!(b, Some(Ok(known)));
}

/// A match that cannot be found is kept as one found is: asked again,
/// it answers from what it kept, and runs no second match.
#[test]
fn a_failed_match_is_kept() {
    let pack = test_pack();
    let me = std::thread::current().id();
    let before = matches_on(me);
    let a = base_for(&pack, "no_such_negative", "test_paper");
    assert!(a.is_err());
    assert_eq!(matches_on(me), before + 1);
    assert_eq!(base_for(&pack, "no_such_negative", "test_paper"), a);
    assert_eq!(matches_on(me), before + 1, "matched again");
    assert_eq!(base_known(&pack, "no_such_negative", "test_paper"), Some(a));
}

/// Without waiting, a stage takes a match found or failed, and one not
/// yet found makes the answer none: it never makes one.
#[test]
fn without_waiting_no_match_is_made() {
    let pack = test_pack();
    let mut f = film(&pack);
    f.paper = "test_paper".into();
    // A pairing nobody matched: the made pack's slide on its paper.
    f.negative = "test_slide".into();
    let me = std::thread::current().id();
    let before = matches_on(me);
    if base_known(&pack, &f.negative, &f.paper).is_none() {
        assert!(without_waiting(|| stage_with(&pack, &f, 0.0)).is_none());
    }
    assert_eq!(matches_on(me), before);
    // Waiting is this thread's again after it.
    assert!(waits());
    // A base recorded needs no match: resolved.
    f.base = Some(0.0);
    assert!(without_waiting(|| stage_with(&pack, &f, 0.0)).is_some());
}

/// The quick round's size: about the size shown, never under the
/// least, and none where it saves too little.
#[test]
fn the_quick_round_prints_at_the_size_shown() {
    assert_eq!(quick(6000, 4000, 0.25), Some((1500, 1000)));
    assert_eq!(quick(6000, 4000, 0.05), Some((512, 341)));
    assert_eq!(quick(6000, 4000, 0.6), None);
    assert_eq!(quick(800, 600, 0.25), None, "the least is over half");
    assert_eq!(quick(6000, 4000, f32::NAN), None);
}

/// A quick stage prints small and lays the print on the frame's size;
/// a flat frame stays flat through the taking down and the laying up.
#[test]
fn a_quick_print_comes_back_at_the_frames_size() {
    let pack = test_pack();
    let mut f = film(&pack);
    f.grain = false;
    f.halation = false;
    let mut stage = stage_with(&pack, &f, 0.0).unwrap();
    let mut img = WorkingImage::new(120, 80);
    img.data.fill(0.18);
    let Applied::Printed(full) = apply_with(&pack, img.clone(), &stage, &|| false).unwrap() else {
        panic!()
    };
    stage.size = Some((30, 20));
    let Applied::Printed(small) = apply_with(&pack, img, &stage, &|| false).unwrap() else {
        panic!()
    };
    assert_eq!((small.width, small.height), (120, 80));
    let mid = |p: &WorkingImage| p.data[(40 * 120 + 60) * 3];
    assert!(
        (mid(&small) - mid(&full)).abs() < 1e-3,
        "{} {}",
        mid(&small),
        mid(&full)
    );
}

#[test]
fn taking_down_and_laying_up_keep_a_flat_field() {
    let mut img = WorkingImage::new(37, 23);
    for (i, v) in img.data.iter_mut().enumerate() {
        *v = [0.2, 0.4, 0.6][i % 3];
    }
    let down = shrink(&img, (10, 7));
    assert!(down.data.chunks(3).all(|p| (p[0] - 0.2).abs() < 1e-5
        && (p[1] - 0.4).abs() < 1e-5
        && (p[2] - 0.6).abs() < 1e-5));
    let up = enlarge(&down, (37, 23));
    assert_eq!((up.width, up.height), (37, 23));
    assert!(up.data.chunks(3).all(|p| (p[1] - 0.4).abs() < 1e-5));
}

/// On a pool's thread the print takes that pool's threads, not the
/// machine's.
#[test]
fn a_pool_bounds_the_print_threads() {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(2)
        .build()
        .unwrap();
    assert_eq!(pool.install(threads), 2);
    assert!(threads() >= 1);
}

/// A print on a pool's thread waiting its turn asks its give-way while
/// it waits, and gives way unprinted when asked: it never sits out a
/// whole other print.
#[test]
fn a_print_waiting_its_turn_gives_way() {
    let pack = test_pack();
    let stage = stage_with(&pack, &film(&pack), 0.0).unwrap();
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap();
    // Another print's turn, held for the test's length.
    let held = POOL_TURN.lock().unwrap_or_else(|e| e.into_inner());
    let (tx, rx) = std::sync::mpsc::channel();
    let p = pack.clone();
    std::thread::spawn(move || {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        let asked = AtomicUsize::new(0);
        // No before it starts; yes while it waits.
        let give_way = || asked.fetch_add(1, SeqCst) >= 1;
        let r = pool.install(|| apply_with(&p, frame(40, 70), &stage, &give_way));
        let _ = tx.send((matches!(r, Ok(Applied::GaveWay)), asked.load(SeqCst)));
    });
    let got = rx.recv_timeout(Duration::from_secs(20));
    drop(held);
    let (gave_way, asked) = got.expect("it sat out the other print");
    assert!(gave_way);
    assert!(asked >= 2);
}

/// Two prints on one pool's threads run one after the other, so the
/// pool's develops keep to its count of threads between them.
#[test]
fn prints_on_a_pool_run_one_at_a_time() {
    use std::sync::atomic::Ordering::SeqCst;
    let pack = test_pack();
    let stage = stage_with(&pack, &film(&pack), 0.0).unwrap();
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(2)
        .build()
        .unwrap();
    let both = std::sync::Barrier::new(2);
    let overlap = std::sync::atomic::AtomicBool::new(false);
    pool.scope(|s| {
        for _ in 0..2 {
            s.spawn(|_| {
                both.wait();
                // Asked while this print runs: another of the pool's
                // running at the same moment?
                let give_way = || {
                    if POOL_PRINTS.load(SeqCst) > 1 {
                        overlap.store(true, SeqCst);
                    }
                    false
                };
                let r = apply_with(&pack, frame(300, 450), &stage, &give_way);
                assert!(matches!(r, Ok(Applied::Printed(_))));
            });
        }
    });
    assert!(!overlap.load(SeqCst), "two of the pool's prints at once");
}

/// The key takes the film in only where it acts here: with the pack
/// read and both stocks. A stock the pack lacks, or no pack, keys as no
/// film; before the read answers, neither, with this process's salt.
#[test]
fn the_key_takes_the_film_where_it_acts_here() {
    let pack = test_pack();
    let mut edit = greycard_edit::Edit {
        film: film(&pack),
        ..Default::default()
    };
    let read = Some(pack.clone());
    with_read(Some(read.clone()), || {
        assert_eq!(acts_here(&edit.film), Some(true));
        assert!(matches!(keyed(&edit), (Cow::Borrowed(_), None)));
    });
    with_read(Some(None), || {
        assert_eq!(acts_here(&edit.film), Some(false));
        let (k, salt) = keyed(&edit);
        assert!(!k.film.enabled && salt.is_none());
    });
    with_read(None, || {
        assert_eq!(acts_here(&edit.film), None);
        assert_eq!(keyed(&edit).1, Some(unread_salt()));
    });
    edit.film.paper = "agfa_signum".into();
    with_read(Some(read), || {
        assert_eq!(acts_here(&edit.film), Some(false));
        let (k, _) = keyed(&edit);
        assert!(!k.film.enabled && k.film.paper == "agfa_signum");
        edit.film.enabled = false;
        assert!(matches!(keyed(&edit), (Cow::Borrowed(_), None)));
    });
}

/// The timings the notes quote, on the real pack at 24 MP (6000 by
/// 4000): the whole print, the quick round at a fit view's zoom (0.25,
/// the print at 1500 by 1000 laid on the frame), and how long a print
/// takes to stop once asked. Run in release with `--ignored
/// --nocapture`.
#[test]
#[ignore = "a timing, on the real film pack in GREYCARD_FILM_DATA"]
fn time_the_print() {
    let pack = real_pack();
    let f = film(&pack);
    let mut stage = stage_with(&pack, &f, 0.0).unwrap();
    let img = frame(6000, 4000);
    let t = Instant::now();
    assert!(matches!(
        apply_with(&pack, img.clone(), &stage, &|| false).unwrap(),
        Applied::Printed(_)
    ));
    let full = t.elapsed();
    stage.size = quick(6000, 4000, 0.25);
    let t = Instant::now();
    assert!(matches!(
        apply_with(&pack, img.clone(), &stage, &|| false).unwrap(),
        Applied::Printed(_)
    ));
    let quick_round = t.elapsed();
    stage.size = None;
    let mut worst = Duration::ZERO;
    let mut each = Vec::new();
    for after in (1..=9).map(|i| i * 400u64) {
        let start = Instant::now();
        let raised = std::cell::Cell::new(None);
        let give_way = || {
            let yes = start.elapsed() > Duration::from_millis(after);
            if yes && raised.get().is_none() {
                raised.set(Some(Instant::now()));
            }
            yes
        };
        let r = apply_with(&pack, img.clone(), &stage, &give_way).unwrap();
        assert!(matches!(r, Applied::GaveWay));
        let took = raised.get().unwrap().elapsed();
        each.push((after, took.as_millis()));
        worst = worst.max(took);
    }
    eprintln!("film stop latency (raised after ms, stopped in ms): {each:?}");
    eprintln!(
        "film timing at 6000x4000 on {} threads: full print {:.2} s, quick round {:.3} s, \
         stop within {:.0} ms",
        threads(),
        full.as_secs_f64(),
        quick_round.as_secs_f64(),
        worst.as_secs_f64() * 1e3
    );
}
