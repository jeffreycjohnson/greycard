use std::cell::RefCell;

use super::*;
use greycard_edit::{Sidecar, meta};
use greycard_library::fixture::{A7, R5, R6, write_frame, write_mosaic_dng};
use slint::Model;

/// The window's folder pass says what the library found in it, a
/// folder's rename among it: the second half of a rename whose
/// first the watcher's pass over the old folder saw, which the
/// library pairs once and forgets.
#[test]
fn the_window_pass_says_a_rename_it_completes() {
    let dir = crate::testing::scratch_dir("window-pass-rename");
    let (shoot, renamed) = (dir.join("shoot"), dir.join("renamed"));
    std::fs::create_dir_all(&shoot).unwrap();
    for (i, frame) in [&R5, &R6, &A7].into_iter().enumerate() {
        write_frame(&shoot.join(format!("x{i}.tif")), frame, i as u16 + 1);
    }
    let mut lib = Library::open(&dir.join("library.sqlite")).unwrap();
    lib.index_tree(&dir, &mut |_| {}).unwrap();
    let was = greycard_library::key_folder(&shoot);
    greycard_core::testing::rename_retry(&shoot, &renamed);
    let report = lib.index_tree(&shoot, &mut |_| {}).unwrap();
    assert!(report.moved_folders.is_empty(), "{report:?}");
    let waits = Waits {
        wanted: Arc::new(AtomicU64::new(1)),
        files: Arc::new(AtomicUsize::new(0)),
        folders: Arc::new(AtomicBool::new(false)),
        added: Arc::new(AtomicUsize::new(0)),
        lightroom: Arc::new(Mutex::new(None)),
        busy: Arc::new(Busy::default()),
        score: mpsc::channel().0,
    };
    let pass = Pass {
        dirs: vec![renamed.clone()],
        generation: 1,
        started: Instant::now(),
        given_up: Vec::new(),
    };
    let said = std::cell::RefCell::new(None);
    let told = |t: Told| {
        if let Told::Indexed { report, .. } = t {
            *said.borrow_mut() = Some(report);
        }
    };
    assert!(window_pass(&mut lib, pass, &dir, &told, &|_| {}, &waits).is_none());
    let report = said.into_inner().expect("the pass said its report");
    assert_eq!(
        report.moved_folders,
        [(was, greycard_library::key_folder(&renamed))],
        "{report:?}"
    );
    assert_eq!(report.added, 3, "{report:?}");
    drop(lib);
    crate::testing::remove_dir_retry(&dir);
}

fn scratch(what: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "greycard-ui-library-{what}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    // Canonical, as the indexer makes a root before it walks it:
    // on macOS the temp dir is a symlink, and a hang hook's prefix
    // check on the uncanonical path would never match.
    dunce::canonicalize(&dir).unwrap()
}

/// A folder of five frames on a library of the test's own: two
/// R6s, an R5, an A7, and a JPEG-like frame the index has not
/// reached. The index is written through a connection of its
/// own, as the indexer's thread would, and read through a
/// read-only one, as the window does.
fn folder(dir: &Path) -> (Vec<PathBuf>, Vec<Sidecar>, Library) {
    let files: Vec<PathBuf> = ["a.tif", "b.tif", "c.tif", "d.tif", "e.tif"]
        .iter()
        .map(|n| dir.join(n))
        .collect();
    write_frame(&files[0], &R6, 1);
    write_frame(&files[1], &R6, 2);
    write_frame(&files[2], &R5, 3);
    write_frame(&files[3], &A7, 4);
    let mut sidecars = vec![Sidecar::default(); files.len()];
    sidecars[0].meta.rating = 3;
    sidecars[0].meta.set_keywords(vec!["Harbor".into()]);
    sidecars[2].meta.rating = 4;
    sidecars[2]
        .meta
        .set_keywords(vec!["harbor".into(), "dusk".into()]);
    sidecars[3].meta.flag = meta::Flag::Pick;
    for (f, s) in files.iter().zip(&mut sidecars).take(4) {
        s.save(f).unwrap();
    }
    let db = dir.join("index").join("library.sqlite");
    let mut writer = Library::open(&db).unwrap();
    writer.index_folder(dir, &mut |_| {}).unwrap();
    greycard_library::score::score(&mut writer, 2, &|| false, &mut |_| {}).unwrap();
    // The fifth arrives after the pass: no row yet.
    write_frame(&files[4], &R6, 5);
    drop(writer);
    let reader = Library::open_read_only(&db).unwrap();
    (files, sidecars, reader)
}

/// A state over a folder of three, all indexed: an R5 at 23.9 mm
/// and ISO 100, an R6 at ISO 6400, and a mosaic DNG whose EXIF has
/// neither an ISO nor a focal length.
fn odd_state(app: &App, dir: &Path) -> State {
    let files: Vec<PathBuf> = ["a.tif", "b.tif", "c.dng"]
        .iter()
        .map(|n| dir.join(n))
        .collect();
    write_frame(
        &files[0],
        &greycard_library::fixture::Frame {
            focal: (239, 10),
            ..R5
        },
        1,
    );
    write_frame(&files[1], &R6, 2);
    write_mosaic_dng(&files[2], "RGGB");
    let db = dir.join("index").join("library.sqlite");
    let mut writer = Library::open(&db).unwrap();
    writer.index_folder(dir, &mut |_| {}).unwrap();
    drop(writer);
    let mut st = State::empty(files, app);
    st.sidecars = vec![Sidecar::default(); 3];
    st.views.index_reader = Some(Library::open_read_only(&db).unwrap());
    refresh_ids(&mut st);
    assert!(
        st.views.index_ids.iter().all(Option::is_some),
        "all indexed"
    );
    st
}

/// An older build's held-out ISO chip let a frame with no ISO
/// through; loaded now it is dropped, rather than turned into an
/// `iso!=` that would hide that frame.
#[test]
fn a_held_out_iso_chip_kept_by_an_older_build_hides_no_frame_without_one() {
    use crate::filter::SavedBar;
    let dir = scratch("held-out");
    let app = crate::testing::window(3);
    let mut st = odd_state(&app, &dir);
    let kept: filter::Saved = serde_json::from_str(
        r#"{"stars": 0, "exact": false, "flags": [], "labels": [], "text": "",
                "not_facets": {"iso": ["6400"], "focal": ["50"]}}"#,
    )
    .unwrap();
    st.views.filter = kept.filter();
    assert_eq!(st.views.filter.text, "");
    assert_eq!(shown(&st), [0, 1, 2], "the frame with no ISO stays");
    drop(st);
    crate::testing::remove_dir_retry(&dir);
}

/// A focal length off the whole millimeter is a stop of its own, and
/// the terms the range writes for it pass it at either end, through
/// the index's own SQL.
#[test]
fn a_focal_stop_off_the_whole_millimeter_passes_its_own_terms() {
    let dir = scratch("focal-tenth");
    let app = crate::testing::window(3);
    let mut st = odd_state(&app, &dir);
    let counts = folder_values(&st)
        .into_iter()
        .find(|(f, _)| *f == Facet::Focal)
        .map(|(_, c)| c)
        .unwrap();
    let focal = range_of(Facet::Focal, &counts, "");
    let keys: Vec<String> = focal.keys.iter().map(|k| k.to_string()).collect();
    assert_eq!(keys, ["23.9", "50"]);
    for text in ["focal>=23.9", "focal<=23.9", "focal>=23.9 focal<=23.9"] {
        st.views.filter.text = text.into();
        st.views.index_passed = index_pass(&st);
        let shown = shown(&st);
        assert!(shown.contains(&0), "{text}: {shown:?}");
        assert!(!shown.contains(&2), "{text}: no focal length, no pass");
    }
    st.views.filter.text = "focal>=23.9 focal<=23.9".into();
    assert_eq!(shown(&st), [0]);
    drop(st);
    crate::testing::remove_dir_retry(&dir);
}

/// A state with the folder's files, sidecars and index, as the
/// window would have them after the first pass.
fn state(app: &App, dir: &Path) -> State {
    let (files, sidecars, reader) = folder(dir);
    let mut st = State::empty(files, app);
    st.sidecars = sidecars;
    st.views.index_reader = Some(reader);
    refresh_ids(&mut st);
    st
}

fn shown(st: &State) -> Vec<usize> {
    let pass = index_pass(st);
    let frames: Vec<filter::Frame> = st
        .files
        .iter()
        .zip(&st.sidecars)
        .zip(&pass)
        .map(|((path, s), &index)| filter::Frame {
            path,
            meta: &s.meta,
            index,
        })
        .collect();
    st.views.filter.apply(&frames)
}

/// A facet's counts, the index's answer brought up to the filter
/// first, as `rebuild_browser` brings it before the chips are
/// shown.
fn counts(st: &mut State, facet: Facet) -> Vec<(String, usize)> {
    st.views.index_passed = index_pass(st);
    facet_counts(st)
        .into_iter()
        .find(|(f, _)| *f == facet)
        .map(|(_, c)| c.into_iter().map(|c| (c.value, c.count)).collect())
        .unwrap_or_default()
}

fn pairs(want: &[(&str, usize)]) -> Vec<(String, usize)> {
    want.iter().map(|(v, n)| (v.to_string(), *n)).collect()
}

/// A camera chip is answered from the index, and a frame the
/// index has not reached yet stays until it has.
#[test]
fn a_facet_chip_filters_by_the_index_and_a_frame_without_a_row_stays() {
    let dir = scratch("chip");
    let app = crate::testing::window(5);
    let mut st = state(&app, &dir);
    assert_eq!(st.views.index_ids.iter().filter(|i| i.is_some()).count(), 4);
    assert_eq!(st.views.index_ids[4], None, "the fifth has no row");
    assert_eq!(shown(&st), [0, 1, 2, 3, 4]);

    st.views
        .filter
        .toggle_facet(Facet::Camera, "Canon EOS R6m2");
    // The two R6s, and the fifth, which the index cannot yet say
    // is an R6 or not.
    assert_eq!(shown(&st), [0, 1, 4]);
    // Two chips of a facet are either.
    st.views.filter.toggle_facet(Facet::Camera, "Canon EOS R5");
    assert_eq!(shown(&st), [0, 1, 2, 4]);
    // A second facet narrows.
    st.views.filter.toggle_facet(Facet::Iso, "100");
    assert_eq!(shown(&st), [2, 4]);

    // Once the fifth has a row the index's word stands.
    let db = st.views.index_reader.as_ref().unwrap().path().to_path_buf();
    Library::open(&db)
        .unwrap()
        .index_file(&st.files[4])
        .unwrap();
    refresh_ids(&mut st);
    assert!(st.views.index_ids[4].is_some());
    assert_eq!(shown(&st), [2]);
    st.views.filter.toggle_facet(Facet::Iso, "100");
    assert_eq!(shown(&st), [0, 1, 2, 4]);
    drop(st);
    crate::testing::remove_dir_retry(&dir);
}

/// A facet's count is how many frames hold each value among the
/// frames the other groups leave, its own set aside: the meta
/// rows' rule, and what one chip pressed alone would list.
#[test]
fn a_facet_counts_what_the_other_tests_leave_and_its_own_is_set_aside() {
    let dir = scratch("counts");
    let app = crate::testing::window(5);
    let mut st = state(&app, &dir);
    let sony = st
        .views
        .index_reader
        .as_ref()
        .unwrap()
        .by_path(&st.files[3])
        .unwrap()
        .unwrap()
        .exif
        .camera;
    assert_eq!(
        counts(&mut st, Facet::Camera),
        pairs(&[("Canon EOS R6m2", 2), ("Canon EOS R5", 1), (&sony, 1)])
    );
    assert_eq!(
        counts(&mut st, Facet::Lens),
        pairs(&[
            ("RF50mm F1.8 STM", 2),
            ("FE 24-70mm F2.8 GM II", 1),
            ("RF35mm F1.4 L VCM", 1)
        ])
    );
    // ISO and the focal length are ranges, and are not counted.
    assert!(counts(&mut st, Facet::Iso).is_empty());
    assert!(counts(&mut st, Facet::Focal).is_empty());
    assert_eq!(
        counts(&mut st, Facet::Keyword),
        pairs(&[("harbor", 2), ("dusk", 1)])
    );

    // Three stars or more: the meta test narrows every facet.
    st.views.filter.stars = filter::Stars::AtLeast(3);
    assert_eq!(
        counts(&mut st, Facet::Camera),
        pairs(&[("Canon EOS R5", 1), ("Canon EOS R6m2", 1)])
    );
    st.views.filter.stars = filter::Stars::default();

    // An R6 chip on: the camera row is unmoved, since its own
    // group is set aside; the others narrow to the R6s.
    st.views
        .filter
        .toggle_facet(Facet::Camera, "Canon EOS R6m2");
    assert_eq!(
        counts(&mut st, Facet::Camera),
        pairs(&[("Canon EOS R6m2", 2), ("Canon EOS R5", 1), (&sony, 1)])
    );
    assert_eq!(
        counts(&mut st, Facet::Lens),
        pairs(&[("RF50mm F1.8 STM", 2)])
    );
    assert_eq!(counts(&mut st, Facet::Keyword), pairs(&[("harbor", 1)]));

    // And the rule itself, chip by chip: a count is what that
    // chip alone, the other groups as they stand, would list of
    // the frames the index has rows for.
    st.views.filter.stars = filter::Stars::AtLeast(1);
    st.views.index_passed = index_pass(&st);
    for facet in Facet::ALL
        .into_iter()
        .filter(|f| filter::ranged(*f).is_none())
    {
        let rows = facet_counts(&st);
        let (_, chips) = rows.iter().find(|(f, _)| *f == facet).unwrap();
        for chip in chips {
            let mut alone = st.views.filter.clone();
            alone.facets[filter::facet_slot(facet)] = vec![chip.value.clone()];
            let saved = std::mem::replace(&mut st.views.filter, alone);
            let listed = shown(&st)
                .into_iter()
                .filter(|&i| st.views.index_ids[i].is_some())
                .count();
            st.views.filter = saved;
            assert_eq!(listed, chip.count, "{facet:?} {}", chip.value);
        }
    }

    // The keyword is counted from the sidecars in hand: a keyword
    // taken off in memory is off the count before any row knows,
    // which is also what `--no-sidecars` needs.
    st.views.filter = filter::Filter::default();
    st.sidecars[2].meta.set_keywords(Vec::new());
    assert_eq!(counts(&mut st, Facet::Keyword), pairs(&[("harbor", 1)]));
    // And it needs no index at all.
    st.views.index_reader = None;
    refresh_ids(&mut st);
    assert_eq!(counts(&mut st, Facet::Keyword), pairs(&[("harbor", 1)]));
    drop(st);
    crate::testing::remove_dir_retry(&dir);
}

/// The text field takes the §160 grammar: an EXIF term goes to
/// the index, a meta term is answered from the sidecar, and a
/// word is the word it always was.
#[test]
fn a_typed_term_is_answered_where_it_can_be() {
    let dir = scratch("typed");
    let app = crate::testing::window(5);
    let mut st = state(&app, &dir);
    st.views.filter.text = "camera:R6".into();
    assert_eq!(shown(&st), [0, 1, 4]);
    st.views.filter.text = "camera:R6 rating>=3".into();
    assert_eq!(shown(&st), [0]);
    st.views.filter.text = "iso>=3200 harbor".into();
    assert_eq!(shown(&st), [0]);
    // The focus score is the index's: every frame it scored, and
    // the one it has no row for, as for every term of the index.
    st.views.filter.text = "focus>=0".into();
    assert_eq!(shown(&st), [0, 1, 2, 3, 4]);
    st.views.filter.text = "focus>=0 rating>=3".into();
    assert_eq!(shown(&st), [0, 2]);
    // The sidecar's word, not the row's: a rating set in memory
    // counts before any index_file has run.
    st.sidecars[1].meta.rating = 5;
    st.views.filter.text = "rating=5".into();
    assert_eq!(shown(&st), [1]);
    // A term that does not parse is the word it was, and says so.
    st.views.filter.text = "rating>=9".into();
    assert_eq!(st.views.filter.typed().errors.len(), 1);
    assert_eq!(shown(&st), Vec::<usize>::new());
    drop(st);
    crate::testing::remove_dir_retry(&dir);
}

/// A facet row's key, its `code`: the facet's slot.
fn slot(facet: Facet) -> i32 {
    crate::filter::facet_slot(facet) as i32
}

/// The kind's row: counted from the paths, shown disabled in a folder
/// of one kind until its chip is on, first in the short row of a
/// folder of more. Its chip, or `--filter kind:raw`, holds every
/// frame to it from the start: one the index has no row for, and
/// every one with no index at all.
#[test]
fn the_kind_row_is_counted_from_the_paths_and_holds_a_frame_with_no_row() {
    let kind_row = |rows: &[FacetRow]| rows.iter().find(|r| r.code == slot(Facet::Kind)).cloned();
    let chips = |row: &FacetRow| -> Vec<(String, i32, bool)> {
        (0..row.chips.row_count())
            .map(|i| {
                let c = row.chips.row_data(i).unwrap();
                (c.text.to_string(), c.count, c.on)
            })
            .collect()
    };
    // All TIFFs: a row of one chip asks nothing, and is shown
    // disabled; with that chip on it is live, to be pressed off.
    let dir = scratch("onekind");
    let app = crate::testing::window(5);
    let mut st = state(&app, &dir);
    let rows = facet_rows(&st);
    assert!(
        rows.iter()
            .any(|r| r.code == slot(Facet::Camera) && !r.inert)
    );
    let row = kind_row(&rows).expect("the kind shown");
    assert!(row.inert, "one kind: disabled");
    assert_eq!(chips(&row), [("TIFF".to_string(), 5, false)]);
    st.views.filter.toggle_facet(Facet::Kind, "tiff");
    let row = kind_row(&facet_rows(&st)).expect("a kind on");
    assert!(!row.inert, "on, it can be pressed off");
    // The fifth, which the index has not reached, among them.
    assert_eq!(chips(&row), [("TIFF".to_string(), 5, true)]);
    drop(st);
    crate::testing::remove_dir_retry(&dir);

    // A synthetic raw beside two pictures, and a JPEG that
    // arrives after the pass: no row.
    let dir = scratch("twokinds");
    let files = vec![
        dir.join("a.dng"),
        dir.join("b.tif"),
        dir.join("c.tif"),
        dir.join("d.jpg"),
    ];
    write_mosaic_dng(&files[0], "RGGB");
    write_frame(&files[1], &R6, 1);
    write_frame(&files[2], &R5, 2);
    let db = dir.join("index").join("library.sqlite");
    Library::open(&db)
        .unwrap()
        .index_folder(&dir, &mut |_| {})
        .unwrap();
    image::RgbImage::from_pixel(4, 3, image::Rgb([90, 120, 150]))
        .save(&files[3])
        .unwrap();
    let app = crate::testing::window(4);
    let mut st = State::empty(files, &app);
    st.sidecars = vec![Sidecar::default(); 4];
    st.views.index_reader = Some(Library::open_read_only(&db).unwrap());
    refresh_ids(&mut st);
    assert_eq!(st.views.index_ids[3], None, "the JPEG has no row");
    let rows = facet_rows(&st);
    let (long, short) = split_facet_rows(&rows);
    assert!(kind_row(&long).is_none());
    assert_eq!(short[0].name, "Kind", "first in the short row");
    assert!(!short[0].inert, "more than one kind: live");
    assert_eq!(short[0].code, filter::facet_slot(Facet::Kind) as i32);
    assert_eq!(
        chips(&short[0]),
        [
            ("TIFF".to_string(), 2, false),
            ("JPEG".to_string(), 1, false),
            ("Raw".to_string(), 1, false)
        ]
    );
    // While the index is at work its progress stays up beside the
    // kind's row, which a mixed folder has from the start; with
    // rows and the index done, there is nothing to say.
    st.views.index_progress = Some((1, 4));
    crate::panel::cull::show_filter(&st, &app);
    assert!(
        app.get_filter_facets()
            .iter()
            .any(|r| r.code == slot(Facet::Kind))
    );
    assert_eq!(app.get_filter_facet_note(), "Indexing the folder: 1 of 4");
    st.views.index_progress = None;
    crate::panel::cull::show_filter(&st, &app);
    assert_eq!(app.get_filter_facet_note(), "");
    assert_eq!(
        facet_note(&st, false),
        "No camera, lens or date in these files' EXIF"
    );

    // `--filter kind:raw` has the chip on before any frame is read,
    // and the JPEG the index has not reached is not shown.
    let (text, wanted) = filter::from_cli("kind:raw");
    assert!(text.is_empty());
    st.views.filter = filter::Filter::default();
    assert!(st.views.filter.choose_at_once(wanted).is_empty());
    assert_eq!(st.views.filter.chosen(Facet::Kind), ["raw".to_string()]);
    assert_eq!(shown(&st), [0]);
    // The JPEG chip the bar hands back, the same.
    st.views.filter.toggle_facet(Facet::Kind, "raw");
    st.views.filter.toggle_facet(Facet::Kind, "jpeg");
    assert_eq!(shown(&st), [3]);

    // With no index at all the row is there and the chip holds.
    st.views.index_reader = None;
    refresh_ids(&mut st);
    let row = kind_row(&facet_rows(&st)).expect("a kind row with no index");
    assert_eq!(row.chips.row_count(), 3);
    assert_eq!(shown(&st), [3]);
    drop(st);
    crate::testing::remove_dir_retry(&dir);

    // One kind and an index with no rows: the disabled kind does not
    // hide the note that says why there is nothing else.
    let dir = scratch("onekind-norows");
    let files = vec![dir.join("a.tif"), dir.join("b.tif")];
    write_frame(&files[0], &R6, 1);
    write_frame(&files[1], &R5, 2);
    let db = dir.join("index").join("library.sqlite");
    drop(Library::open(&db).unwrap());
    let app = crate::testing::window(2);
    let mut st = State::empty(files, &app);
    st.sidecars = vec![Sidecar::default(); 2];
    st.views.index_reader = Some(Library::open_read_only(&db).unwrap());
    refresh_ids(&mut st);
    crate::panel::cull::show_filter(&st, &app);
    assert_eq!(
        app.get_filter_facet_note(),
        "No camera, lens or date in these files' EXIF"
    );
    assert!(app.get_filter_facets().iter().any(|r| r.inert));
    drop(st);
    crate::testing::remove_dir_retry(&dir);
}

/// The window's side: a facet chip pressed on the bar narrows the
/// browser, and the bar shows the chip on with its count.
#[test]
fn a_chip_pressed_on_the_bar_narrows_the_browser() {
    use crate::testing::{state_for, window};
    let dir = scratch("bar");
    let app = window(0);
    let (files, sidecars, reader) = folder(&dir);
    let (state, _worker) = state_for(&app, files);
    {
        let mut st = state.borrow_mut();
        st.sidecars = sidecars;
        st.views.index_reader = Some(reader);
        refresh_ids(&mut st);
        crate::panel::browser::rebuild_browser(&mut st, &app);
    }
    assert_eq!(app.get_filter_shown(), 5);
    let camera = app.get_filter_facets().row_data(0).expect("a camera row");
    assert_eq!(camera.name, "Camera");
    assert_eq!(camera.chips.row_count(), 3);
    app.invoke_filter_facet_toggled(
        filter::facet_slot(Facet::Camera) as i32,
        "Canon EOS R6m2".into(),
        false,
    );
    assert_eq!(state.borrow().views.shown, [0, 1, 4]);
    assert_eq!(app.get_filter_shown(), 3);
    assert!(app.get_filter_on());
    let camera = app.get_filter_facets().row_data(0).unwrap();
    let chip = camera.chips.row_data(0).unwrap();
    assert_eq!(
        (chip.key.as_str(), chip.count, chip.on),
        ("Canon EOS R6m2", 2, true)
    );
    // Clear lets it go with the rest.
    app.invoke_filter_cleared();
    assert_eq!(state.borrow().views.shown, [0, 1, 2, 3, 4]);
    // The callbacks hold the state too; its connection goes here.
    state.borrow_mut().views.index_reader = None;
    drop(state);
    crate::testing::remove_dir_retry(&dir);
}

/// The indexer says it is busy from its start until it has nothing
/// in hand, and goes idle again after a pass it is asked for: what
/// keeps Forget missing from taking a frame a pass still to come
/// would find moved.
#[test]
fn the_indexer_is_busy_from_an_ask_until_its_pass_is_done() {
    let dir = scratch("busy");
    let shoot = dir.join("shoot");
    std::fs::create_dir_all(&shoot).unwrap();
    write_frame(&shoot.join("a.tif"), &R6, 1);
    let db = dir.join("library.sqlite");
    let (tx, rx) = std::sync::mpsc::channel();
    let indexer = Indexer::start(db, move |told| {
        let _ = tx.send(told);
    })
    .expect("the indexer starts");
    let idle = |indexer: &Indexer| {
        let since = Instant::now();
        while indexer.busy(&HashSet::new(), &[]) {
            assert!(since.elapsed() < Duration::from_secs(20), "never idle");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    idle(&indexer);
    indexer.roots(vec![dir.clone()]);
    loop {
        match rx.recv_timeout(Duration::from_secs(20)) {
            Ok(Told::Background { launch: true, .. }) => break,
            Ok(_) => {}
            Err(e) => panic!("{e}"),
        }
    }
    idle(&indexer);
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// A panic on the indexer's thread is said to the window as a
/// failure, not left as a pass that never ends.
#[test]
fn a_panic_on_the_indexer_thread_is_a_failure_the_window_hears() {
    let dir = scratch("panic");
    let db = dir.join("library.sqlite");
    let (tx, rx) = std::sync::mpsc::channel();
    let indexer = Indexer::start(db, move |told| {
        if matches!(told, Told::Opened(_)) {
            panic!("a bug");
        }
        let _ = tx.send(told);
    })
    .expect("the indexer starts");
    match rx.recv_timeout(Duration::from_secs(20)) {
        Ok(Told::Failed {
            message, notice, ..
        }) => {
            assert!(message.contains("a bug"), "{message}");
            assert_eq!(notice, format!("No library index: {message}"));
        }
        other => panic!("{other:?}"),
    }
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// Any library that would not open is said for the session: a
/// folder opened after clears the row's error, and the failure stays.
#[test]
fn a_library_that_would_not_open_is_said_through_a_folder_opened() {
    use crate::testing::{state_for, window};
    let app = window(0);
    let (state, _worker) = state_for(&app, Vec::new());
    told(
        &app,
        Told::failed("library database: file is not a database".into()),
    );
    let notice = "No library index: library database: file is not a database";
    assert_eq!(app.get_filter_facet_note().as_str(), notice);
    // As a folder's open does.
    state.borrow_mut().views.index_error = None;
    crate::panel::cull::show_filter(&state.borrow(), &app);
    assert_eq!(app.get_filter_facet_note().as_str(), notice);
}

/// A later build's library, opened as the window opens it: refused
/// with not a byte of it moved and nothing left beside it, the log
/// told everything, and the header saying why before where, the path
/// once and last, so a narrow bar cuts the path and keeps the reason.
/// The roots are still listed.
#[test]
fn a_newer_library_is_said_reason_first_and_left_as_it_was() {
    use i_slint_backend_testing::ElementHandle;

    use crate::testing::{settle, state_for, window};
    let dir = scratch("newer");
    let (data, root) = (dir.join("data"), dir.join("archive"));
    std::fs::create_dir_all(&root).unwrap();
    let db = data.join("library.sqlite");
    drop(Library::open(&db).unwrap());
    let ours = greycard_library::SCHEMA_VERSION;
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.pragma_update(None, "user_version", ours + 1).unwrap();
    drop(conn);
    let listing = || {
        let mut names: Vec<String> = std::fs::read_dir(&data)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };
    let before = (std::fs::read(&db).unwrap(), listing());
    assert_eq!(before.1, ["library.sqlite"]);

    let (tx, rx) = std::sync::mpsc::channel();
    let indexer = Indexer::start(db.clone(), move |told| {
        let _ = tx.send(told);
    })
    .expect("the indexer starts");
    let failed = rx.recv_timeout(Duration::from_secs(20)).unwrap();
    indexer.stop(Duration::from_secs(20));
    let after = (std::fs::read(&db).unwrap(), listing());
    assert!(after.0 == before.0, "the library's bytes moved");
    assert_eq!(after.1, before.1, "beside the library");
    let Told::Failed { message, notice } = failed else {
        panic!("{failed:?}");
    };
    // The log keeps the schema numbers; the path is named once in each.
    let path = db.display().to_string();
    assert!(
        message.contains(&format!("is schema {}", ours + 1))
            && message.contains(&format!("({ours})")),
        "{message}"
    );
    assert_eq!(message.matches(&path).count(), 1, "{message}");
    assert_eq!(
        notice,
        format!(
            "The library index is from a newer greycard and was left alone. Use that \
             version, or close greycard and rename the file to start a new one: {path}"
        )
    );
    assert_eq!(notice.matches(&path).count(), 1, "{notice}");

    let app = window(0);
    let (state, _worker) = state_for(&app, Vec::new());
    state.borrow_mut().views.library.roots.add(&root).unwrap();
    told(
        &app,
        Told::Failed {
            message,
            notice: notice.clone(),
        },
    );
    assert_eq!(app.get_filter_facet_note().as_str(), notice.as_str());
    // A folder opened clears the row's error, as a pass's; this stays.
    state.borrow_mut().views.index_error = None;
    crate::panel::cull::show_filter(&state.borrow(), &app);
    assert_eq!(app.get_filter_facet_note().as_str(), notice.as_str());
    crate::roots::show(&state.borrow(), &app);
    assert_eq!(
        app.get_library_roots().row_count(),
        1,
        "the roots still listed"
    );
    // The header's note, at a bar narrower than it: cut to the bar's
    // width, so what goes is the path at its end.
    app.set_filter_bar(true);
    app.set_grid_open(true);
    app.window().set_size(slint::LogicalSize::new(700.0, 600.0));
    settle(&app);
    let notes: Vec<ElementHandle> =
        ElementHandle::find_by_element_id(&app, "FacetChips::note-text").collect();
    assert!(!notes.is_empty(), "the header's note");
    let widest_row = ElementHandle::find_by_element_id(&app, "FacetChips::flick")
        .map(|f| f.size().width)
        .fold(0.0f32, f32::max);
    for note in notes {
        let width = note.size().width;
        assert!(
            width > 0.0 && width <= widest_row + 0.5,
            "the note {width} wide, the row {widest_row}"
        );
    }
    drop(state);
    crate::testing::remove_dir_retry(&dir);
}

/// A library another process holds locked past the writer's
/// timeout: the pass says so in `Indexed`, so the window can say
/// busy and ask again, rather than report a pass that did
/// nothing as a folder with no EXIF.
#[test]
fn a_locked_library_is_an_error_in_the_pass_not_an_empty_folder() {
    let dir = scratch("locked");
    let shoot = dir.join("shoot");
    std::fs::create_dir_all(&shoot).unwrap();
    write_frame(&shoot.join("a.tif"), &R6, 1);
    let db = dir.join("library.sqlite");
    drop(Library::open(&db).unwrap());
    let (tx, rx) = std::sync::mpsc::channel();
    let indexer = Indexer::start(db.clone(), move |told| {
        let _ = tx.send(told);
    })
    .expect("the indexer starts");
    let wait = || rx.recv_timeout(Duration::from_secs(30)).expect("an answer");
    assert!(matches!(wait(), Told::Opened(_)));
    let holder = rusqlite::Connection::open(&db).unwrap();
    holder.execute_batch("BEGIN IMMEDIATE").unwrap();
    indexer.folders(vec![shoot.clone()], 1);
    loop {
        match wait() {
            Told::Indexed { error, .. } => {
                assert!(error.is_some(), "the lock was said");
                break;
            }
            Told::Progress { .. } => {}
            other => panic!("{other:?}"),
        }
    }
    holder.execute_batch("ROLLBACK").unwrap();
    drop(holder);
    indexer.folders(vec![shoot], 2);
    match wait() {
        Told::Indexed { error, report, .. } => {
            assert_eq!(error, None);
            assert_eq!(report.added, 1);
        }
        other => panic!("{other:?}"),
    }
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// The CULLING section's ISO and focal length are ranges over the
/// folder's values: an end moved writes its term into the text and
/// filters by it, a term typed shows on the ends, and the whole
/// range again takes the terms out.
#[test]
fn a_range_writes_its_terms_and_shows_the_typed_ones() {
    use slint::Model;

    use crate::testing::{state_for, window};
    let dir = scratch("ranges");
    let app = window(0);
    let (files, sidecars, reader) = folder(&dir);
    let (state, _worker) = state_for(&app, files);
    {
        let mut st = state.borrow_mut();
        st.sidecars = sidecars;
        st.views.index_reader = Some(reader);
        refresh_ids(&mut st);
        crate::panel::browser::rebuild_browser(&mut st, &app);
    }
    let shown =
        |r: &FacetRange| -> Vec<String> { r.values.iter().map(|v| v.to_string()).collect() };
    let iso = app.get_filter_iso_range();
    assert_eq!(shown(&iso), ["100", "3200", "6400"]);
    assert_eq!((iso.low, iso.high, iso.on), (0, 2, false));
    assert_eq!(
        shown(&app.get_filter_focal_range()),
        ["24 mm", "35 mm", "50 mm"]
    );
    // No chips for either, in the panel or the header.
    let rows: Vec<String> = app
        .get_filter_facets()
        .iter()
        .map(|r| r.name.to_string())
        .collect();
    assert!(!rows.iter().any(|n| n == "ISO" || n == "Focal"), "{rows:?}");

    // The low end to 3200: the two R6s, the A7, and the fifth,
    // which has no row yet.
    app.invoke_filter_range_moved(iso.code, 0, "3200".into(), "".into());
    assert_eq!(state.borrow().views.filter.text, "iso>=3200");
    assert_eq!(app.get_filter_text(), "iso>=3200");
    assert_eq!(app.get_filter_shown(), 4);
    let iso = app.get_filter_iso_range();
    assert_eq!((iso.low, iso.high, iso.on), (1, 2, true));
    // Its values stay the folder's, the range's own term aside.
    assert_eq!(shown(&iso), ["100", "3200", "6400"]);

    // A value the folder lacks, typed: the ends on the nearest it
    // has, the text as typed.
    app.invoke_filter_text_edited("harbor iso:5000".into());
    let iso = app.get_filter_iso_range();
    assert_eq!((iso.low, iso.high, iso.on), (2, 2, true));
    assert_eq!(state.borrow().views.filter.text, "harbor iso:5000");
    // The high end moved up from there to the folder's: the exact
    // term goes, and the low end is written as shown.
    app.invoke_filter_range_moved(iso.code, 1, "6400".into(), "".into());
    assert_eq!(app.get_filter_text(), "harbor iso>=6400");

    // The whole range again.
    app.invoke_filter_range_reset(iso.code);
    assert_eq!(app.get_filter_text(), "harbor");
    assert!(!app.get_filter_iso_range().on);
    state.borrow_mut().views.index_reader = None;
    drop(state);
    crate::testing::remove_dir_retry(&dir);
}

/// The grid's header has room for every row its filter bar draws: with
/// the ranges' row up, side by side at a wide window and one under the
/// other at a narrow one, the second facet row (kind, day, and keyword)
/// still sits whole above the sheet rather than clipped under it.
#[test]
fn the_grid_header_holds_both_facet_rows_under_the_ranges() {
    use i_slint_backend_testing::ElementHandle;
    use slint::Model;

    use crate::testing::{settle, state_for, window};
    let dir = scratch("header-rows");
    let app = window(0);
    let (files, sidecars, reader) = folder(&dir);
    let (state, _worker) = state_for(&app, files);
    {
        let mut st = state.borrow_mut();
        st.sidecars = sidecars;
        st.views.index_reader = Some(reader);
        refresh_ids(&mut st);
        crate::panel::browser::rebuild_browser(&mut st, &app);
    }
    assert!(app.get_filter_facets_long().row_count() > 0, "camera, lens");
    assert!(
        app.get_filter_facets_short().row_count() > 0,
        "day, keyword"
    );
    app.set_filter_bar(true);
    app.set_grid_open(true);
    // The ranges side by side, then one under the other.
    for (width, ranges_rows) in [(1500.0, 1), (420.0, 2)] {
        app.window().set_size(slint::LogicalSize::new(width, 900.0));
        settle(&app);
        let sheet = ElementHandle::find_by_element_id(&app, "GridSheet::grid-sheet")
            .next()
            .expect("the sheet");
        let (sheet_at, sheet_size) = crate::testing::bounds_of(&sheet);
        let in_header = |e: &ElementHandle| {
            let at = e.absolute_position();
            at.x >= sheet_at.x && at.x < sheet_at.x + sheet_size.width && at.y < sheet_at.y
        };
        let mut ranges: Vec<f32> = ElementHandle::find_by_element_type_name(&app, "RangeRow")
            .filter(in_header)
            .map(|r| r.absolute_position().y)
            .collect();
        ranges.dedup_by(|a, b| (*a - *b).abs() < 1.0);
        assert_eq!(ranges.len(), ranges_rows, "at {width} px: {ranges:?}");
        let rows: Vec<(f32, f32)> = ElementHandle::find_by_element_id(&app, "FacetChips::flick")
            .filter(in_header)
            .map(|f| (f.absolute_position().y, f.size().height))
            .collect();
        assert_eq!(rows.len(), 2, "at {width} px: {rows:?}");
        for (y, h) in rows {
            assert!(
                y + h <= sheet_at.y + 0.5,
                "at {width} px a facet row at {y}..{} runs under the sheet at {}",
                y + h,
                sheet_at.y
            );
        }
    }
    state.borrow_mut().views.index_reader = None;
    drop(state);
    crate::testing::remove_dir_retry(&dir);
}

/// The filter bar's chips as a folder of `count` frames to a chip would
/// have them: six stars, three flags, and six labels.
fn bar_chips(app: &crate::App, count: i32) {
    bar_counts(app, count, count, count);
}

/// [`bar_chips`], with `count` on every chip and the bar's count
/// saying `shown` of `total`.
fn bar_counts(app: &crate::App, count: i32, shown: i32, total: i32) {
    use crate::FilterChip;
    let model = |texts: &[&str]| -> slint::ModelRc<FilterChip> {
        let rows: Vec<FilterChip> = texts
            .iter()
            .enumerate()
            .map(|(i, t)| FilterChip {
                text: (*t).into(),
                count,
                code: i as i32,
                ..Default::default()
            })
            .collect();
        std::rc::Rc::new(slint::VecModel::from(rows)).into()
    };
    app.set_filter_stars(model(&["Any", "1+", "2+", "3+", "4+", "5"]));
    app.set_filter_flags(model(&["Unflagged", "Pick", "Reject"]));
    app.set_filter_labels(model(&["No label", "", "", "", "", ""]));
    app.set_filter_total(total);
    app.set_filter_shown(shown);
}

/// A window of 400 frames, the grid open with its filter bar, the left
/// pane open, at a width where the header's top row takes one line
/// over one-digit counts and two over five-digit ones.
fn wrap_point_window() -> (crate::App, f32) {
    use crate::testing::{settle, window};
    let app = window(400);
    app.set_filter_bar(true);
    app.set_left_hidden(false);
    bar_chips(&app, 9);
    app.set_grid_open(true);
    let lines = |app: &crate::App, w: f32, count: i32| {
        bar_chips(app, count);
        app.window().set_size(slint::LogicalSize::new(w, 800.0));
        settle(app);
        settle(app);
        sheet_top(app)
    };
    let mut w = 1300.0;
    while w < 2600.0 {
        let one = lines(&app, w, 9);
        let more = lines(&app, w, 99_999);
        if more > one && lines(&app, w + 40.0, 9) == one {
            bar_chips(&app, 9);
            settle(&app);
            settle(&app);
            return (app, w);
        }
        w += 20.0;
    }
    panic!("no width where five-digit counts wrap the row and one-digit ones do not");
}

/// The grid sheet's top, under the header.
fn sheet_top(app: &crate::App) -> f32 {
    i_slint_backend_testing::ElementHandle::find_by_element_id(app, "GridSheet::grid-sheet")
        .next()
        .map(|e| e.absolute_position().y)
        .expect("the sheet")
}

/// A count that gains digits at a width near the header's wrap point
/// adds a line to the header's top row: the sheet below it neither
/// lays out afresh nor goes back to the selection. Its scroll moves by
/// the header's change, so the cells keep their places on screen; and
/// the same when the count loses them again and the line goes.
#[test]
fn a_header_line_gained_or_lost_leaves_the_cells_where_they_were() {
    use crate::testing::settle;
    let (app, _) = wrap_point_window();
    app.invoke_select(0);
    settle(&app);
    // Wheeled well away from the selection, which is off the sheet.
    app.invoke_scroll_by(3000.0);
    settle(&app);
    let scroll = app.get_grid_scroll();
    assert!(scroll > 1000.0, "scrolled away: {scroll}");
    // Where a row of cells is on screen: the sheet's top less the
    // scroll, the same for every cell.
    let on_screen = |app: &crate::App| sheet_top(app) - app.get_grid_scroll();
    let at = on_screen(&app);
    let top = sheet_top(&app);
    bar_chips(&app, 99_999);
    settle(&app);
    settle(&app);
    assert!(sheet_top(&app) > top, "the header grew by a line");
    assert_eq!(on_screen(&app), at, "the cells moved as the header grew");
    assert!(app.get_grid_scroll() > 1000.0, "back to the selection");
    bar_chips(&app, 9);
    settle(&app);
    settle(&app);
    assert_eq!(sheet_top(&app), top, "the line went");
    assert_eq!(on_screen(&app), at, "the cells moved as the header shrank");
    assert_eq!(app.get_grid_scroll(), scroll);
}

/// A header line gained with the sheet at its top leaves it there, its
/// first row whole under the header: after a fresh open, and after
/// Home from a sheet wheeled away. At its very bottom the sheet ends at
/// its new end.
#[test]
fn a_header_line_gained_at_either_end_keeps_the_sheet_at_that_end() {
    use crate::testing::{press, settle};
    use slint::platform::Key;
    let (app, _) = wrap_point_window();
    // Keys reach the window's handler through a state.
    let (_state, _worker) = crate::testing::state_for(&app, crate::testing::folder(400));
    app.invoke_select(0);
    settle(&app);
    let counts = |app: &crate::App, count: i32| {
        bar_chips(app, count);
        settle(app);
        settle(app);
    };
    assert_eq!(app.get_grid_scroll(), 0.0, "opened at the top");
    let top = sheet_top(&app);
    counts(&app, 99_999);
    assert!(sheet_top(&app) > top, "the header grew by a line");
    assert_eq!(app.get_grid_scroll(), 0.0, "the first row cut, opened");
    counts(&app, 9);
    app.invoke_scroll_by(3000.0);
    settle(&app);
    assert!(app.get_grid_scroll() > 0.0);
    press(&app, Key::Home);
    settle(&app);
    assert_eq!(app.get_selected(), 0);
    assert_eq!(app.get_grid_scroll(), 0.0, "Home");
    counts(&app, 99_999);
    assert!(sheet_top(&app) > top, "the header grew by a line");
    assert_eq!(app.get_grid_scroll(), 0.0, "the first row cut after Home");
    counts(&app, 9);
    // The very bottom.
    app.invoke_scroll_by(1_000_000.0);
    settle(&app);
    let end = app.get_grid_scroll();
    assert!(end > 0.0);
    counts(&app, 99_999);
    let by = sheet_top(&app) - top;
    assert!(by > 0.0, "the header grew by a line");
    assert_eq!(app.get_grid_scroll(), end + by, "not at the new end");
    assert!(!app.invoke_scroll_by(1.0), "short of the new end");
}

/// The header's height over `steps` of the bar's counts at each width
/// from 600 to 2600 (never under the window's least), the left pane
/// open: `steps` gives each step's chip count, shown, and total, and
/// every step at a width must give the same header.
fn header_holds_over(steps: &[(i32, i32, i32)], what: &str) {
    use crate::testing::{settle, window};
    let app = window(400);
    app.set_filter_bar(true);
    app.set_left_hidden(false);
    bar_counts(&app, steps[0].0, steps[0].1, steps[0].2);
    app.set_grid_open(true);
    let mut w = app.get_least_width().max(600.0).round();
    let mut lines = std::collections::BTreeSet::new();
    while w <= 2600.0 {
        app.window().set_size(slint::LogicalSize::new(w, 800.0));
        let mut tops = Vec::new();
        for &(count, shown, total) in steps {
            bar_counts(&app, count, shown, total);
            settle(&app);
            settle(&app);
            tops.push(sheet_top(&app));
        }
        assert!(
            tops.iter().all(|t| *t == tops[0]),
            "{what}: at {w} wide the header moved: {tops:?}"
        );
        lines.insert(tops[0] as i32);
        w += 20.0;
    }
    // The sweep crossed a wrap point: the header took more than one
    // height across it.
    assert!(lines.len() > 1, "{what}: one header height {lines:?}");
}

/// The count after the words keeps its width while the words filter
/// the folder down, and between counts of as many digits: the field
/// never changes line under the typing, nor the header its height.
#[test]
fn the_bars_count_narrowing_moves_no_wrap_point() {
    header_holds_over(
        &[(9, 99_999, 99_999), (9, 9, 99_999), (9, 4_321, 99_999)],
        "shown narrowing",
    );
    header_holds_over(
        &[(9, 11_111, 11_111), (9, 88_888, 88_888)],
        "the count's digits",
    );
}

/// A chip's count keeps its width between counts of as many digits,
/// set at the widest digit's: the header's lines hold as they change.
#[test]
fn a_chips_count_of_as_many_digits_moves_no_wrap_point() {
    header_holds_over(
        &[(11_111, 9, 9), (88_888, 9, 9), (11_111, 9, 9)],
        "the chips' digits",
    );
}

/// Opened at a laptop's 1280 at 90% with the left pane open, over
/// four-digit counts, where the header's top row wraps: the filter
/// bar's chips are built a step after the sheet's first layout, and the
/// line they add lays the sheet out again from the top rather than
/// holding its scroll, so the first row is whole under the header.
/// Twice at most, the second at the header's full height.
#[test]
fn the_grid_opened_at_a_wrapping_width_lays_out_under_the_whole_header() {
    use crate::testing::{settle, window};
    let app = window(400);
    app.set_filter_bar(true);
    app.set_left_hidden(false);
    bar_chips(&app, 1205);
    app.window()
        .set_size(slint::LogicalSize::new((1280.0f32 / 0.9).round(), 800.0));
    settle(&app);
    let asked = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen = asked.clone();
    app.on_grid_range(move |scroll, h, cols, top| seen.borrow_mut().push((scroll, h, cols, top)));
    app.invoke_select(0);
    app.set_grid_open(true);
    settle(&app);
    settle(&app);
    let asked = asked.borrow();
    assert!(!asked.is_empty() && asked.len() <= 2, "{asked:?}");
    let sheet =
        i_slint_backend_testing::ElementHandle::find_by_element_id(&app, "GridSheet::grid-sheet")
            .next()
            .map(|e| e.size().height)
            .expect("the sheet");
    let last = asked.last().unwrap();
    assert_eq!((last.0, last.1), (0.0, sheet), "{asked:?}");
    assert_eq!(app.get_grid_scroll(), 0.0);
}

/// The header's top row keeps every chip whole and clear of the words
/// at any width the window takes: at a laptop's 1280 at a 90% scale
/// with the left pane open, the label chips once ran under the field.
/// The field gives up width first, then a group goes down a line, and
/// the header grows by the lines, so the facet rows stay above the
/// sheet. Over the fixture's counts and a large folder's, at 90, 100,
/// and 125%, the left pane open and away, then every few pixels from
/// the window's least with the pane open.
#[test]
fn the_grid_headers_chips_stay_whole_beside_the_words_at_any_width() {
    use i_slint_backend_testing::ElementHandle;
    use slint::platform::WindowEvent;
    use slint::{Model, VecModel};

    use crate::testing::{bounds_of, settle, state_for, window};
    let dir = scratch("header-wrap");
    let app = window(0);
    let (files, sidecars, reader) = folder(&dir);
    let (state, _worker) = state_for(&app, files);
    {
        let mut st = state.borrow_mut();
        st.sidecars = sidecars;
        st.views.index_reader = Some(reader);
        refresh_ids(&mut st);
        crate::panel::browser::rebuild_browser(&mut st, &app);
    }
    app.set_filter_bar(true);
    app.set_grid_open(true);
    let least = app.get_least_width();
    let small = (
        app.get_filter_stars(),
        app.get_filter_flags(),
        app.get_filter_labels(),
    );
    assert!(small.2.row_count() >= 6, "the label chips");
    // A large folder's: five-digit counts on every chip and the count.
    let large = |chips: &slint::ModelRc<crate::FilterChip>| -> slint::ModelRc<crate::FilterChip> {
        let rows: Vec<_> = chips
            .iter()
            .map(|mut c| {
                c.count += 48_000;
                c
            })
            .collect();
        std::rc::Rc::new(VecModel::from(rows)).into()
    };
    let large = (large(&small.0), large(&small.1), large(&small.2));
    let check = |at: &str| {
        let sheet = ElementHandle::find_by_element_id(&app, "GridSheet::grid-sheet")
            .next()
            .expect("the sheet");
        let (sheet_at, sheet_size) = bounds_of(&sheet);
        let in_grid = |e: &ElementHandle| {
            let p = e.absolute_position();
            p.x >= sheet_at.x && p.x < sheet_at.x + sheet_size.width && p.y < sheet_at.y
        };
        let (bar_at, bar_size) = ElementHandle::find_by_element_type_name(&app, "FilterBar")
            .find(in_grid)
            .map(|e| bounds_of(&e))
            .expect("the header's bar");
        let (field_at, field_size) = ElementHandle::find_by_element_id(&app, "FilterBar::field")
            .find(in_grid)
            .map(|e| bounds_of(&e))
            .expect("the field");
        assert!(
            field_size.width >= 96.0 - 0.5,
            "{at}: a field {} wide",
            field_size.width
        );
        let facets_top = ElementHandle::find_by_element_id(&app, "FacetChips::flick")
            .filter(in_grid)
            .map(|f| f.absolute_position().y)
            .fold(f32::MAX, f32::min);
        assert!(
            facets_top >= field_at.y + field_size.height,
            "{at}: a facet row over the field"
        );
        for f in ElementHandle::find_by_element_id(&app, "FacetChips::flick").filter(in_grid) {
            let (p, s) = bounds_of(&f);
            assert!(
                p.y + s.height <= sheet_at.y + 0.5,
                "{at}: a facet row under the sheet"
            );
        }
        let (tail_at, tail_size) = ElementHandle::find_by_element_id(&app, "FilterBar::tail")
            .find(in_grid)
            .map(|e| bounds_of(&e))
            .expect("the field's line");
        // Save..., Clear, and Sort, whole in the bar and clear of the
        // field.
        let (buttons_at, buttons_size) =
            ElementHandle::find_by_element_id(&app, "FilterBar::buttons")
                .find(in_grid)
                .map(|e| bounds_of(&e))
                .expect("the buttons");
        assert!(
            buttons_at.x >= bar_at.x - 0.5
                && buttons_at.x + buttons_size.width <= bar_at.x + bar_size.width + 0.5,
            "{at}: the buttons at {}..{}, the bar {}..{}",
            buttons_at.x,
            buttons_at.x + buttons_size.width,
            bar_at.x,
            bar_at.x + bar_size.width
        );
        assert!(
            buttons_at.y >= field_at.y + field_size.height
                || field_at.x + field_size.width <= buttons_at.x - 0.5,
            "{at}: the field runs under the buttons"
        );
        assert!(
            facets_top >= buttons_at.y + buttons_size.height,
            "{at}: a facet row over the buttons"
        );
        // The tail's own room, from the field on: its spacer is the
        // chips' if they share the line.
        let words_left = field_at.x;
        let chips: Vec<_> = ElementHandle::find_by_element_type_name(&app, "LabelChip")
            .chain(ElementHandle::find_by_element_type_name(&app, "Chip"))
            .filter(in_grid)
            .map(|e| bounds_of(&e))
            .filter(|(p, _)| p.y < facets_top)
            .collect();
        // Five stars and All, the mode, three flags, six labels.
        assert!(chips.len() >= 15, "{at}: {} chips", chips.len());
        for (p, s) in chips {
            assert!(
                p.x >= bar_at.x - 0.5 && p.x + s.width <= bar_at.x + bar_size.width + 0.5,
                "{at}: a chip at {}..{}, the bar {}..{}",
                p.x,
                p.x + s.width,
                bar_at.x,
                bar_at.x + bar_size.width
            );
            let same_line = p.y < tail_at.y + tail_size.height && p.y + s.height > tail_at.y;
            assert!(
                !same_line || p.x + s.width <= words_left - 0.5,
                "{at}: a chip to {} under the field from {words_left}",
                p.x + s.width
            );
        }
    };
    let size = |w: f32, scale: f32| {
        app.window()
            .dispatch_event(WindowEvent::ScaleFactorChanged {
                scale_factor: scale,
            });
        app.window().set_size(slint::PhysicalSize::new(
            (w * scale).round() as u32,
            (800.0 * scale) as u32,
        ));
        app.window().dispatch_event(WindowEvent::Resized {
            size: slint::LogicalSize::new(w, 800.0),
        });
        settle(&app);
        settle(&app);
    };
    for (counts, chips) in [("small", &small), ("large", &large)] {
        app.set_filter_stars(chips.0.clone());
        app.set_filter_flags(chips.1.clone());
        app.set_filter_labels(chips.2.clone());
        app.set_filter_total(if counts == "large" { 48_005 } else { 5 });
        app.set_filter_shown(app.get_filter_total());
        for scale in [0.9f32, 1.0, 1.25] {
            for hidden in [false, true] {
                app.set_left_hidden(hidden);
                // A screen's width, the window filling it, in the
                // layout's pixels at this scale; never under the least.
                for screen in [1024.0f32, 1280.0, 1376.0, 1440.0, 1512.0, 1920.0, 2560.0] {
                    let w = (screen / scale).max(least).round();
                    size(w, scale);
                    check(&format!(
                        "{counts} counts, {screen} at {scale}, {w} wide, left pane {hidden}"
                    ));
                }
                size(least, scale);
                check(&format!(
                    "{counts} counts, the least at {scale}, left pane {hidden}"
                ));
            }
        }
        app.set_left_hidden(false);
        let mut w = least;
        while w < 1700.0 {
            size(w, 1.0);
            check(&format!("{counts} counts, {w} wide"));
            w += 29.0;
        }
    }
    state.borrow_mut().views.index_reader = None;
    drop(state);
    crate::testing::remove_dir_retry(&dir);
}

/// ISO and the focal length have no chips: `--filter iso:3200` at
/// launch, and an older build's chips kept in a filter, come in as
/// the range's terms in the text, and the range shows them and
/// clears them as a range set by hand.
#[test]
fn launch_and_kept_chips_show_on_the_range() {
    use crate::filter::SavedBar;
    use crate::testing::{state_for, window};
    let dir = scratch("chosen");
    let app = window(0);
    let (files, sidecars, reader) = folder(&dir);
    let (state, _worker) = state_for(&app, files);
    let rebuild = || {
        let mut st = state.borrow_mut();
        crate::panel::browser::rebuild_browser(&mut st, &app);
    };
    {
        let mut st = state.borrow_mut();
        st.sidecars = sidecars;
        st.views.index_reader = Some(reader);
        refresh_ids(&mut st);
    }
    rebuild();
    let ends = |r: FacetRange| (r.low, r.high, r.on);
    let iso = app.get_filter_iso_range().code;
    let focal = app.get_filter_focal_range().code;

    // `--filter iso:3200` at launch: the term goes to the text.
    let (rest, wanted) = filter::from_cli("iso:3200");
    assert!(wanted.is_empty());
    app.invoke_filter_text_edited(rest.into());
    assert_eq!(ends(app.get_filter_iso_range()), (1, 1, true));
    assert!(app.get_filter_on());
    // Clear, as for any filter.
    app.invoke_filter_cleared();
    assert_eq!(ends(app.get_filter_iso_range()), (0, 2, false));
    assert!(!app.get_filter_on());

    // A filter kept from the last session or a smart collection by
    // a build that had the chips.
    let kept: filter::Saved = serde_json::from_str(
        r#"{"stars": 0, "exact": false, "flags": [], "labels": [], "text": "",
                "facets": {"iso": ["6400", "100"], "focal": ["50"]}}"#,
    )
    .unwrap();
    let read = kept.filter();
    app.set_filter_text(read.text.clone().into());
    state.borrow_mut().views.filter = read;
    rebuild();
    assert_eq!(app.get_filter_text(), "iso>=100 iso<=6400 focal:50");
    assert_eq!(ends(app.get_filter_iso_range()), (0, 2, true));
    assert_eq!(ends(app.get_filter_focal_range()), (2, 2, true));
    // The whole ISO range: its terms go, the focal length's stay.
    app.invoke_filter_range_reset(iso);
    assert_eq!(ends(app.get_filter_iso_range()), (0, 2, false));
    assert_eq!(app.get_filter_text(), "focal:50");
    // The focal length's low end down a stop: the exact term goes,
    // both ends written as shown.
    app.invoke_filter_range_moved(focal, 0, "35".into(), "".into());
    assert_eq!(app.get_filter_text(), "focal>=35");
    state.borrow_mut().views.index_reader = None;
    drop(state);
    crate::testing::remove_dir_retry(&dir);
}

/// A range's drag filters nothing until release: a scrub past the
/// open frame's ISO and back, a click on the track, and a
/// double-click on a handle leave
/// the open frame, the set, the filter, and the grid's rows alone.
#[test]
fn a_scrub_and_a_double_click_leave_the_open_frame_and_the_set() {
    use crate::testing::{settle, state_for, window};
    use slint::platform::{PointerEventButton, WindowEvent};
    let dir = scratch("scrub");
    let app = window(0);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 900.0));
    let (files, sidecars, reader) = folder(&dir);
    let (state, _worker) = state_for(&app, files);
    {
        let mut st = state.borrow_mut();
        st.sidecars = sidecars;
        st.views.index_reader = Some(reader);
        refresh_ids(&mut st);
        // The R5 at ISO 100 open, the A7 at 3200 with it.
        st.current = Some(2);
        st.views.picked = vec![2, 3];
        crate::panel::browser::rebuild_browser(&mut st, &app);
    }
    app.set_library_right_away(false);
    app.set_culling(true);
    app.set_panel_tab("Cull".into());
    settle(&app);
    settle(&app);
    assert_eq!(app.get_filter_iso_range().values.row_count(), 3);
    let (at, s) =
        i_slint_backend_testing::ElementHandle::find_by_element_type_name(&app, "RangeSlider")
            .next()
            .map(|e| crate::testing::bounds_of(&e))
            .expect("the ISO range");
    let y = at.y + s.height / 2.0;
    let stop = |i: f32| slint::LogicalPosition::new(at.x + 8.0 + (s.width - 16.0) * i / 2.0, y);
    let rows = app.get_thumbs();
    let alone = |when: &str| {
        let st = state.borrow();
        assert_eq!(st.current, Some(2), "{when}: the open frame");
        assert_eq!(st.views.picked, [2, 3], "{when}: the set");
        assert_eq!(st.views.filter.text, "", "{when}: the filter");
        assert!(app.get_thumbs() == rows, "{when}: no rebuild");
    };
    let pointer = |event: WindowEvent| app.window().dispatch_event(event);
    let button = PointerEventButton::Left;
    // The low end to 6400 and back to 100.
    pointer(WindowEvent::PointerMoved {
        position: stop(0.0),
    });
    pointer(WindowEvent::PointerPressed {
        position: stop(0.0),
        button,
    });
    for i in [1.0, 2.0, 1.0, 0.0] {
        pointer(WindowEvent::PointerMoved { position: stop(i) });
        alone(&format!("held at {i}"));
    }
    pointer(WindowEvent::PointerReleased {
        position: stop(0.0),
        button,
    });
    settle(&app);
    alone("scrubbed and back");
    // A click on the track past the open frame's ISO, and a
    // double-click on the low handle.
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_secs(1));
    crate::testing::click(&app, stop(1.5).x, y);
    settle(&app);
    alone("clicked off the handles");
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_secs(1));
    crate::testing::click(&app, stop(0.0).x, y);
    crate::testing::click(&app, stop(0.0).x, y);
    settle(&app);
    alone("double-clicked");
    // The ranges sit above the panel's facet rows, which come and go
    // with the filter a range sets: applied, to the R6s alone, the
    // ranges keep their place in the section. (Measured from the
    // section's top: the panel's head, above the sections, is not
    // the filter's, and here it is drawn again at the first rebuild
    // since the frame was set open without opening it.)
    use i_slint_backend_testing::ElementHandle;
    let bounds = |kind: &str| -> Vec<(f32, f32, f32)> {
        let top = ElementHandle::find_by_element_type_name(&app, "CullSection")
            .next()
            .map(|e| crate::testing::bounds_of(&e).0.y)
            .expect("the CULLING section");
        ElementHandle::find_by_element_type_name(&app, kind)
            .map(|e| crate::testing::bounds_of(&e))
            .map(|(p, s)| (p.x, p.y - top, s.height))
            .collect()
    };
    let ranges = bounds("RangeRow");
    assert_eq!(ranges.len(), 2);
    let (panel_x, bottom) = (ranges[0].0, ranges[1].1 + ranges[1].2);
    let facets: Vec<_> = (bounds("FacetChips").into_iter())
        .filter(|f| f.0 >= panel_x - 1.0)
        .collect();
    assert!(!facets.is_empty(), "the panel's facet rows");
    for f in &facets {
        assert!(
            f.1 >= bottom,
            "a facet row at {} above a range ending at {bottom}",
            f.1
        );
    }
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_secs(1));
    crate::testing::drag(
        &app,
        &[(stop(0.0).x, y), (stop(1.0).x, y), (stop(2.0).x, y)],
    );
    settle(&app);
    settle(&app);
    assert_eq!(state.borrow().views.filter.text, "iso>=6400");
    assert_eq!(bounds("RangeRow"), ranges);
    state.borrow_mut().views.index_reader = None;
    drop(state);
    crate::testing::remove_dir_retry(&dir);
}

/// The grid's header has two facet rows: camera and lens on the
/// first, whatever else the index counts on the second.
#[test]
fn the_headers_facets_split_into_camera_and_lens_then_the_rest() {
    use crate::testing::{state_for, window};
    let dir = scratch("rows");
    let app = window(0);
    let (files, sidecars, reader) = folder(&dir);
    let (state, _worker) = state_for(&app, files);
    {
        let mut st = state.borrow_mut();
        st.sidecars = sidecars;
        st.views.index_reader = Some(reader);
        refresh_ids(&mut st);
        crate::panel::browser::rebuild_browser(&mut st, &app);
    }
    let names = |rows: slint::ModelRc<FacetRow>| -> Vec<String> {
        rows.iter().map(|r| r.name.to_string()).collect()
    };
    let long = names(app.get_filter_facets_long());
    let short = names(app.get_filter_facets_short());
    assert_eq!(long, ["Camera", "Lens"]);
    assert!(!short.is_empty(), "{short:?}");
    assert!(
        short.iter().all(|n| n != "Camera" && n != "Lens"),
        "{short:?}"
    );
    // ISO and the focal length are ranges, here as in the CULLING
    // section, with no chips.
    assert!(
        short.iter().all(|n| n != "ISO" && n != "Focal"),
        "{short:?}"
    );
    // Together they are the rows the stacked bar shows.
    assert_eq!(
        long.len() + short.len(),
        app.get_filter_facets().row_count()
    );
    state.borrow_mut().views.index_reader = None;
    drop(state);
    crate::testing::remove_dir_retry(&dir);
}

/// The grid's header has the ranges too, side by side on a row of
/// their own under the top row and above the facets' rows, a fair
/// width at a laptop's window, the default, and a wide one, and no
/// taller than a chip row. A drag applies on release, as in Cull,
/// and the ranges stay put when the facets' rows change with it. A
/// facet with one value has no range here.
#[test]
fn the_grids_header_has_the_ranges_where_the_filter_cannot_move_them() {
    use crate::testing::{settle, state_for, window};
    use i_slint_backend_testing::ElementHandle;
    let dir = scratch("header-ranges");
    let app = window(0);
    let (files, sidecars, reader) = folder(&dir);
    let (state, _worker) = state_for(&app, files);
    {
        let mut st = state.borrow_mut();
        st.sidecars = sidecars;
        st.views.index_reader = Some(reader);
        refresh_ids(&mut st);
        st.current = Some(2);
        crate::panel::browser::rebuild_browser(&mut st, &app);
    }
    app.set_grid_open(true);
    // The header's, inside the grid's sheet, by kind: left, top,
    // width, and height.
    let header = |kind: &str| -> Vec<(f32, f32, f32, f32)> {
        let (sheet, size) = ElementHandle::find_by_element_type_name(&app, "GridSheet")
            .next()
            .map(|e| crate::testing::bounds_of(&e))
            .expect("the grid");
        ElementHandle::find_by_element_type_name(&app, kind)
            .map(|e| crate::testing::bounds_of(&e))
            .filter(|(p, _)| p.x >= sheet.x && p.x < sheet.x + size.width)
            .map(|(p, s)| (p.x, p.y, s.width, s.height))
            .collect()
    };
    // The window at its least and on up to wide, the left pane open
    // and put away: the ranges side by side where both fit, else one
    // under the other, whole inside the grid either way.
    let sheet_right = || {
        ElementHandle::find_by_element_type_name(&app, "GridSheet")
            .next()
            .map(|e| {
                let (p, s) = crate::testing::bounds_of(&e);
                p.x + s.width
            })
            .expect("the grid")
    };
    let sizes = [
        (670.0, 768.0),
        (700.0, 768.0),
        (736.0, 768.0),
        (1366.0, 768.0),
        (1500.0, 800.0),
        (2560.0, 1440.0),
    ];
    for hidden in [false, true] {
        app.set_left_hidden(hidden);
        for (w, h) in sizes {
            app.window().set_size(slint::LogicalSize::new(w, h));
            settle(&app);
            settle(&app);
            let at = format!(
                "{w} wide, left pane {}",
                if hidden { "away" } else { "open" }
            );
            let rows = header("RangeRow");
            assert_eq!(rows.len(), 2, "{at}: both ranges");
            let right = sheet_right().min(w);
            if w >= 1366.0 {
                assert_eq!(rows[0].1, rows[1].1, "{at}: on one row");
            }
            let chip_row = header("FacetChips")
                .iter()
                .map(|f| f.3)
                .fold(f32::MAX, f32::min);
            for r in &rows {
                assert!(
                    r.3 <= chip_row,
                    "{at}: a range {} tall, a chip row {chip_row}",
                    r.3
                );
                assert!(
                    r.2 <= 420.5 || rows[0].1 != rows[1].1,
                    "{at}: a range {} wide",
                    r.2
                );
                assert!(
                    r.0 + r.2 <= right + 0.5,
                    "{at}: a range to {}, the grid to {right}",
                    r.0 + r.2
                );
            }
            for t in header("RangeSlider") {
                assert!(t.2 >= 100.0, "{at}: a track {} wide", t.2);
                assert!(t.0 + t.2 <= right + 0.5, "{at}: a track past the grid");
            }
            let bottom = rows.iter().map(|r| r.1 + r.3).fold(0.0, f32::max);
            for f in header("FacetChips") {
                assert!(
                    f.1 >= bottom,
                    "{at}: a facet row at {} above the ranges",
                    f.1
                );
            }
        }
    }
    app.set_left_hidden(false);
    // A drag of the ISO's low end, to 6400: nothing during it, the
    // filter on release, and the ranges where they were.
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 800.0));
    settle(&app);
    settle(&app);
    let rows = header("RangeRow");
    let track = header("RangeSlider")[0];
    let y = track.1 + track.3 / 2.0;
    let stop = |i: f32| track.0 + 8.0 + (track.2 - 16.0) * i / 2.0;
    let pointer = |e: slint::platform::WindowEvent| app.window().dispatch_event(e);
    let at = |x: f32| slint::LogicalPosition::new(x, y);
    let button = slint::platform::PointerEventButton::Left;
    use slint::platform::WindowEvent::{PointerMoved, PointerPressed, PointerReleased};
    pointer(PointerMoved {
        position: at(stop(0.0)),
    });
    pointer(PointerPressed {
        position: at(stop(0.0)),
        button,
    });
    pointer(PointerMoved {
        position: at(stop(1.0)),
    });
    pointer(PointerMoved {
        position: at(stop(2.0)),
    });
    assert_eq!(
        state.borrow().views.filter.text,
        "",
        "nothing during a drag"
    );
    pointer(PointerReleased {
        position: at(stop(2.0)),
        button,
    });
    settle(&app);
    settle(&app);
    assert_eq!(state.borrow().views.filter.text, "iso>=6400");
    assert_eq!(app.get_filter_text(), "iso>=6400");
    assert_eq!(header("RangeRow"), rows, "the ranges stay put");
    // Typed, the other way: the handles follow the text.
    app.invoke_filter_text_edited("focal:35".into());
    settle(&app);
    let focal = app.get_filter_focal_range();
    assert_eq!((focal.low, focal.high, focal.on), (1, 1, true));
    // One value: no range in the header.
    let mut one = app.get_filter_iso_range();
    one.values = ModelRc::new(VecModel::from(vec![slint::SharedString::from("100")]));
    one.keys = one.values.clone();
    (one.low, one.high) = (0, 0);
    app.set_filter_iso_range(one);
    settle(&app);
    assert_eq!(header("RangeRow").len(), 1);
    state.borrow_mut().views.index_reader = None;
    drop(state);
    crate::testing::remove_dir_retry(&dir);
}

/// A facet row longer than the header scrolls sideways under a
/// plain wheel, which is the only wheel most mice have.
#[test]
fn a_plain_wheel_scrolls_a_long_facet_row_sideways() {
    use slint::platform::WindowEvent;
    let app = crate::testing::window(0);
    app.window().set_size(slint::LogicalSize::new(800.0, 600.0));
    app.set_grid_open(true);
    let chips: Vec<FacetChip> = (0..40)
        .map(|i| FacetChip {
            text: format!("{}", 100 * (i + 1)).into(),
            key: format!("k{i}").into(),
            count: 1,
            on: false,
            out: false,
        })
        .collect();
    app.set_filter_facets_short(ModelRc::new(VecModel::from(vec![FacetRow {
        name: "ISO".into(),
        code: 2,
        chips: ModelRc::new(VecModel::from(chips)),
        inert: false,
    }])));
    let pressed = Rc::new(RefCell::new(Vec::new()));
    let seen = pressed.clone();
    app.on_filter_facet_toggled(move |_, key, _| seen.borrow_mut().push(key.to_string()));
    // Locate the first ISO chip directly so sidebar widths and header
    // wrapping do not shift the click off the row.
    crate::testing::settle(&app);
    let chip = i_slint_backend_testing::ElementHandle::find_by_element_type_name(&app, "Chip")
        .find(|e| e.accessible_label().is_some_and(|l| l.starts_with("100")))
        .expect("the 100 ISO chip");
    let (at, sz) = crate::testing::bounds_of(&chip);
    let (x, y) = (at.x + sz.width / 2.0, at.y + sz.height / 2.0);
    crate::testing::click(&app, x, y);
    let position = slint::LogicalPosition::new(x, y);
    app.window().dispatch_event(WindowEvent::PointerScrolled {
        position,
        delta_x: 0.0,
        delta_y: -400.0,
    });
    // A pointer that has not moved since the wheel still points
    // at the chip that was under it, as far as Slint's hover is
    // concerned; a hand moves, and so does this.
    crate::testing::click(&app, x + 5.0, y);
    let pressed = pressed.borrow();
    assert_eq!(pressed.len(), 2, "{pressed:?}");
    let at = |k: &str| k[1..].parse::<i32>().unwrap();
    assert!(
        at(&pressed[1]) > at(&pressed[0]),
        "down the wheel is along the row"
    );
}

/// A row shown disabled (the kind of a folder of one kind) is there,
/// its chip dimmed, and a press on it asks nothing; a live row's chip
/// beside it still does.
#[test]
fn a_disabled_facet_row_is_shown_and_takes_no_press() {
    use i_slint_backend_testing::ElementHandle;
    let app = crate::testing::window(0);
    app.window()
        .set_size(slint::LogicalSize::new(1200.0, 700.0));
    app.set_grid_open(true);
    let row = |name: &str, code: Facet, key: &str, inert: bool| FacetRow {
        name: name.into(),
        code: slot(code),
        chips: ModelRc::new(VecModel::from(vec![FacetChip {
            text: key.to_uppercase().into(),
            key: key.into(),
            count: 5,
            on: false,
            out: false,
        }])),
        inert,
    };
    app.set_filter_facets_short(ModelRc::new(VecModel::from(vec![
        row("Kind", Facet::Kind, "tiff", true),
        row("Style", Facet::Style, "std", false),
    ])));
    let pressed = Rc::new(RefCell::new(Vec::new()));
    let seen = pressed.clone();
    app.on_filter_facet_toggled(move |_, key, _| seen.borrow_mut().push(key.to_string()));
    crate::testing::settle(&app);
    let chip = |label: &str| {
        let e = ElementHandle::find_by_accessible_label(&app, label)
            .find(|e| e.size().width > 0.0)
            .unwrap_or_else(|| panic!("the {label} chip is shown"));
        let (at, size) = (e.absolute_position(), e.size());
        (at.x + size.width / 2.0, at.y + size.height / 2.0)
    };
    let (x, y) = chip("TIFF");
    crate::testing::click(&app, x, y);
    assert!(pressed.borrow().is_empty(), "{:?}", pressed.borrow());
    // Said disabled to a screen reader, and its press does nothing too.
    let tiff = ElementHandle::find_by_accessible_label(&app, "TIFF")
        .find(|e| e.size().width > 0.0)
        .unwrap();
    assert_eq!(tiff.accessible_enabled(), Some(false));
    tiff.invoke_accessible_default_action();
    assert!(pressed.borrow().is_empty(), "{:?}", pressed.borrow());
    let (x, y) = chip("STD");
    crate::testing::click(&app, x, y);
    assert_eq!(*pressed.borrow(), ["std"]);
}

/// The kind's row a window showed disabled, in a folder of one kind,
/// is live in the next folder of several: its chips counted, a press
/// narrowing, the chip on still live to be pressed off. A row kept in
/// place takes the new answer whole, not only its chips.
#[test]
fn a_kind_row_once_disabled_is_live_in_a_folder_of_several_kinds() {
    use crate::testing::{state_for, window};
    let app = window(0);
    let kind = |app: &App| -> Vec<FacetRow> {
        [app.get_filter_facets(), app.get_filter_facets_short()]
            .iter()
            .map(|m| {
                m.iter()
                    .find(|r| r.code == slot(Facet::Kind))
                    .expect("a kind row")
            })
            .collect()
    };
    let chips = |row: &FacetRow| -> Vec<(String, i32, bool)> {
        row.chips
            .iter()
            .map(|c| (c.text.to_string(), c.count, c.on))
            .collect()
    };
    let show = |names: &[&str]| {
        let files = names
            .iter()
            .map(|n| Path::new("/nowhere").join(n))
            .collect();
        let (state, worker) = state_for(&app, files);
        crate::panel::browser::rebuild_browser(&mut state.borrow_mut(), &app);
        (state, worker)
    };
    let held = show(&["a.dng", "b.nef"]);
    assert!(kind(&app).iter().all(|r| r.inert), "one kind: disabled");
    drop(held);

    let (state, _worker) = show(&["a.dng", "b.nef", "c.jpg", "d.tif", "e.png"]);
    for row in kind(&app) {
        assert!(!row.inert, "several kinds: live");
        assert_eq!(
            chips(&row),
            [
                ("Raw".to_string(), 2, false),
                ("JPEG".to_string(), 1, false),
                ("PNG".to_string(), 1, false),
                ("TIFF".to_string(), 1, false),
            ]
        );
    }
    app.invoke_filter_facet_toggled(slot(Facet::Kind), "jpeg".into(), false);
    assert_eq!(state.borrow().views.shown, [2]);
    for row in kind(&app) {
        assert!(!row.inert, "a kind on: live, to be pressed off");
        assert!(chips(&row).contains(&("JPEG".to_string(), 1, true)));
    }
    // A text the JPEG does not hold leaves it at nothing: still on,
    // still live; the kinds the text leaves are offered, the rest not.
    app.invoke_filter_text_edited("a.dng".into());
    assert!(state.borrow().views.shown.is_empty());
    for row in kind(&app) {
        assert!(!row.inert);
        assert_eq!(
            chips(&row),
            [("Raw".to_string(), 1, false), ("JPEG".to_string(), 0, true)]
        );
    }
    app.invoke_filter_facet_toggled(slot(Facet::Kind), "jpeg".into(), false);
    assert_eq!(state.borrow().views.shown, [0]);
    for row in kind(&app) {
        assert!(row.inert, "one kind left by the text: disabled");
    }
}

/// The indexer's thread: it makes the library, indexes the folders
/// asked for, and brings a row up to date after a save, saying
/// each as it goes — on a database of the test's own.
#[test]
fn the_indexer_indexes_a_folder_and_a_saved_sidecar() {
    let dir = scratch("indexer");
    let shoot = dir.join("shoot");
    std::fs::create_dir_all(&shoot).unwrap();
    let (a, b) = (shoot.join("a.tif"), shoot.join("b.tif"));
    write_frame(&a, &R6, 1);
    write_frame(&b, &R5, 2);
    let db = dir.join("data").join("library.sqlite");
    let (tx, rx) = std::sync::mpsc::channel();
    let indexer = Indexer::start(db.clone(), move |told| {
        let _ = tx.send(told);
    })
    .expect("the indexer starts");
    let wait = |want: &dyn Fn(&Told) -> bool| loop {
        let told = rx
            .recv_timeout(Duration::from_secs(20))
            .expect("the indexer answers");
        if want(&told) {
            return told;
        }
    };
    assert!(matches!(wait(&|t| matches!(t, Told::Opened(_))), Told::Opened(p) if p == db));
    indexer.folders(folders_of(&[a.clone(), b.clone()]), 7);
    match wait(&|t| matches!(t, Told::Indexed { .. })) {
        Told::Indexed {
            generation, report, ..
        } => {
            assert_eq!(generation, 7);
            assert_eq!(report.added, 2, "{report:?}");
        }
        other => panic!("{other:?}"),
    }
    let reader = Library::open_read_only(&db).unwrap();
    assert_eq!(reader.by_path(&a).unwrap().unwrap().meta.rating, 0);
    // The pass scored nothing; the scorer behind it scores both and
    // says where.
    match wait(&|t| matches!(t, Told::Scored(_))) {
        Told::Scored(folders) => assert_eq!(folders.len(), 1, "{folders:?}"),
        other => panic!("{other:?}"),
    }
    for p in [&a, &b] {
        assert!(reader.by_path(p).unwrap().unwrap().exif.focus.is_some());
    }

    // A rating saved, and the row follows once the indexer says so.
    let mut s = Sidecar::default();
    s.meta.rating = 4;
    s.save(&a).unwrap();
    indexer.file(a.clone());
    wait(&|t| matches!(t, Told::FilesIndexed(..)));
    assert_eq!(reader.by_path(&a).unwrap().unwrap().meta.rating, 4);
    indexer.stop(Duration::from_secs(20));
    drop(reader);
    crate::testing::remove_dir_retry(&dir);
}

/// The indexer's pass over a folder of raws, and the thumbnail and
/// the local preview the pool makes of each, map no raw: they walk
/// shares, and a mapped raw whose volume drops while the machine
/// sleeps is a SIGBUS nothing catches. The test DNGs carry no
/// preview, so the thumbnail is the quick develop, read whole; it
/// decodes, and stops at the color matrix the DNGs do not carry.
#[test]
fn the_indexers_pass_and_the_thumbnails_map_no_raw() {
    let dir = scratch("unmapped");
    let shoot = dir.join("shoot");
    std::fs::create_dir_all(&shoot).unwrap();
    let (a, b) = (shoot.join("a.dng"), shoot.join("b.DNG"));
    write_mosaic_dng(&a, "RGGB");
    write_mosaic_dng(&b, "RGGB");
    greycard_core::decode::watch_maps_under(&shoot);
    let db = dir.join("data").join("library.sqlite");
    let (tx, rx) = std::sync::mpsc::channel();
    let indexer = Indexer::start(db.clone(), move |told| {
        let _ = tx.send(told);
    })
    .expect("the indexer starts");
    indexer.folders(folders_of(&[a.clone(), b.clone()]), 1);
    loop {
        match rx
            .recv_timeout(Duration::from_secs(20))
            .expect("the indexer answers")
        {
            Told::Indexed { report, .. } => {
                assert_eq!(report.added, 2, "{report:?}");
                break;
            }
            _ => continue,
        }
    }
    indexer.stop(Duration::from_secs(20));
    for p in [&a, &b] {
        let made = crate::worker::thumbnail(p, crate::worker::THUMB_WIDTH);
        let e = made.expect_err("no color matrix").to_string();
        assert!(e.contains("calibration"), "{e}");
        assert!(crate::cull::camera_picture(p).is_err(), "no preview in it");
    }
    assert_eq!(greycard_core::decode::maps_under(&shoot), 0, "raws mapped");
    crate::testing::remove_dir_retry(&dir);
}

/// Two roots of two frames each under `dir`, `a` and `b`, and an
/// indexer on a library there with `guard`; what it tells, on a
/// channel.
/// The guard's wait in the tests that hang a pass. The hang is the
/// test's own, held until it lets go, so any wait sets that pass
/// aside; the wait is for the passes meant to land, which must never
/// go this long without a word. 300 ms did on a Windows runner (a
/// fresh TIFF scanned before it is read), and a pass meant to land
/// was set aside.
const SET_ASIDE_WAIT: Duration = Duration::from_secs(2);

fn two_roots(dir: &Path, guard: Guard) -> (PathBuf, PathBuf, Indexer, mpsc::Receiver<Told>) {
    let (a, b) = (dir.join("a"), dir.join("b"));
    for (root, seed) in [(&a, 1), (&b, 3)] {
        std::fs::create_dir_all(root.join("day")).unwrap();
        write_frame(&root.join("day").join("x.tif"), &R6, seed);
        write_frame(&root.join("day").join("y.tif"), &R5, seed + 1);
    }
    let (tx, rx) = mpsc::channel();
    let indexer = Indexer::start_with(
        dir.join("data").join("library.sqlite"),
        move |told| {
            let _ = tx.send(told);
        },
        guard,
    )
    .expect("the indexer starts");
    (a, b, indexer, rx)
}

fn wait_for(rx: &mpsc::Receiver<Told>, want: &dyn Fn(&Told) -> bool) -> Told {
    loop {
        let told = rx
            .recv_timeout(Duration::from_secs(20))
            .expect("the indexer answers");
        if want(&told) {
            return told;
        }
    }
}

/// A root that does not answer the look before its pass is skipped,
/// said once, its rows left as they are, and the other root's pass
/// and report come all the same.
#[test]
fn a_pass_over_a_root_that_does_not_answer_is_skipped_and_the_next_lands() {
    let dir = scratch("skipped");
    let asked = Arc::new(AtomicUsize::new(0));
    let counted = asked.clone();
    let guard = Guard {
        answers: Box::new(move |root| {
            counted.fetch_add(1, Ordering::SeqCst);
            !root.ends_with("a")
        }),
        ..Guard::default()
    };
    let (a, b, indexer, rx) = two_roots(&dir, guard);
    wait_for(&rx, &|t| matches!(t, Told::Opened(_)));
    indexer.roots(vec![a.clone(), b.clone()]);
    match wait_for(&rx, &|t| {
        matches!(t, Told::Skipped { .. } | Told::Background { .. })
    }) {
        Told::Skipped {
            path,
            root,
            launch,
            generation,
            first,
            slow,
        } => {
            assert_eq!((path, root), (a.clone(), a.clone()));
            assert!(launch && first && !slow);
            assert_eq!(generation, None);
        }
        other => panic!("the root that did not answer comes first: {other:?}"),
    }
    match wait_for(&rx, &|t| matches!(t, Told::Background { .. })) {
        Told::Background {
            path,
            report,
            error,
            ..
        } => {
            assert_eq!(path, b);
            assert_eq!(error, None);
            assert_eq!(report.added, 2, "{report:?}");
        }
        other => panic!("{other:?}"),
    }
    // Asked again: skipped again, and not said again.
    indexer.asker().poll(vec![a.clone()]);
    match wait_for(&rx, &|t| matches!(t, Told::Skipped { .. })) {
        Told::Skipped { first, launch, .. } => assert!(!first && !launch),
        other => panic!("{other:?}"),
    }
    assert_eq!(asked.load(Ordering::SeqCst), 3, "one look a pass begun");
    let reader = Library::open_read_only(&dir.join("data").join("library.sqlite")).unwrap();
    assert_eq!(
        reader.count_under(&a).unwrap(),
        0,
        "nothing indexed under a"
    );
    assert_eq!(reader.count_under(&b).unwrap(), 2);
    drop(reader);
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// A root that answers the look and then hangs in the middle of its
/// walk: the pass is set aside once it has said nothing for the
/// wait, said, and the other root's pass and report come while it
/// is still stuck. The stuck root is skipped without a look while
/// its pass is out; let go, that pass finishes and its report lands
/// as any other.
#[test]
fn a_root_that_hangs_mid_walk_never_stops_the_other_roots_reports() {
    let dir = scratch("hangs");
    let released = Arc::new(AtomicBool::new(false));
    let let_go = released.clone();
    let hang_under = dir.join("a");
    let asked = Arc::new(AtomicUsize::new(0));
    let counted = asked.clone();
    let guard = Guard {
        answers: Box::new(move |_| {
            counted.fetch_add(1, Ordering::SeqCst);
            true
        }),
        wait: SET_ASIDE_WAIT,
        local_wait: SET_ASIDE_WAIT,
        look_again: LOOK_AGAIN,
        each_file: Some(Arc::new(move |file: &Path| {
            while file.starts_with(&hang_under) && !let_go.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
        })),
    };
    let (a, b, indexer, rx) = two_roots(&dir, guard);
    wait_for(&rx, &|t| matches!(t, Told::Opened(_)));
    let begun = Instant::now();
    indexer.roots(vec![a.clone(), b.clone()]);
    match wait_for(&rx, &|t| {
        matches!(t, Told::Skipped { .. } | Told::Background { .. })
    }) {
        Told::Skipped {
            root,
            launch,
            first,
            ..
        } => {
            assert_eq!(root, a);
            assert!(launch && first);
        }
        other => panic!("{other:?}"),
    }
    match wait_for(&rx, &|t| matches!(t, Told::Background { .. })) {
        Told::Background { path, report, .. } => {
            assert_eq!(path, b);
            assert_eq!(report.added, 2, "{report:?}");
        }
        other => panic!("{other:?}"),
    }
    assert!(
        !released.load(Ordering::SeqCst),
        "b's report came while a's walk was still stuck"
    );
    assert!(begun.elapsed() < Duration::from_secs(10));
    // While its thread is out: skipped at once, with no look.
    let looks = asked.load(Ordering::SeqCst);
    indexer.asker().poll(vec![a.clone()]);
    match wait_for(&rx, &|t| matches!(t, Told::Skipped { .. })) {
        Told::Skipped { first, .. } => assert!(!first),
        other => panic!("{other:?}"),
    }
    assert_eq!(asked.load(Ordering::SeqCst), looks);
    // Let go: the pass set aside finishes, and its report lands.
    released.store(true, Ordering::SeqCst);
    match wait_for(&rx, &|t| matches!(t, Told::Background { .. })) {
        Told::Background {
            path,
            launch,
            report,
            error,
            ..
        } => {
            assert_eq!(path, a);
            assert!(!launch, "counted when it was set aside");
            assert_eq!(error, None);
            assert_eq!(report.added, 2, "{report:?}");
        }
        other => panic!("{other:?}"),
    }
    // And the root is passed over again at the next tick, looked at.
    indexer.asker().poll(vec![a.clone()]);
    match wait_for(&rx, &|t| {
        matches!(t, Told::Skipped { .. } | Told::Background { .. })
    }) {
        Told::Background { path, report, .. } => {
            assert_eq!(path, a);
            assert_eq!(report.unchanged, 2, "{report:?}");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(asked.load(Ordering::SeqCst), looks + 1);
    let reader = Library::open_read_only(&dir.join("data").join("library.sqlite")).unwrap();
    assert_eq!(reader.count_under(&a).unwrap(), 2);
    drop(reader);
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// A pass set aside that speaks again (a first walk on a slow disk) has
/// the window told its root answers while it is still out, and no second
/// pass begins over the root meanwhile; back, its rows land (issue 329:
/// a walk that came back 88 minutes later under words saying its root
/// was not reachable read as a scan that had stopped).
#[test]
fn a_pass_set_aside_that_speaks_again_says_its_root_answers() {
    let dir = scratch("aside-speaks");
    let stage = Arc::new(AtomicUsize::new(0));
    let at = stage.clone();
    let calls = Arc::new(AtomicUsize::new(0));
    let hang_under = dir.join("a");
    let guard = Guard {
        answers: Box::new(|_| true),
        wait: SET_ASIDE_WAIT,
        local_wait: SET_ASIDE_WAIT,
        look_again: LOOK_AGAIN,
        // a's first file held until stage 1, the files after it until
        // stage 2: each beats before it is held.
        each_file: Some(Arc::new(move |file: &Path| {
            if !file.starts_with(&hang_under) {
                return;
            }
            let until = if calls.fetch_add(1, Ordering::SeqCst) == 0 {
                1
            } else {
                2
            };
            while at.load(Ordering::SeqCst) < until {
                std::thread::sleep(Duration::from_millis(5));
            }
        })),
    };
    let (a, b, indexer, rx) = two_roots(&dir, guard);
    wait_for(&rx, &|t| matches!(t, Told::Opened(_)));
    indexer.roots(vec![a.clone(), b.clone()]);
    let quiet = |t: &Told| assert!(!matches!(t, Told::Answers(_)), "{t:?}");
    wait_for(&rx, &|t| {
        quiet(t);
        matches!(t, Told::Skipped { root, first: true, .. } if *root == a)
    });
    wait_for(&rx, &|t| {
        quiet(t);
        matches!(t, Told::Background { path, .. } if *path == b)
    });
    // It speaks: its root answers, though its pass is still out.
    stage.store(1, Ordering::SeqCst);
    let not_landed = |t: &Told| {
        assert!(
            !matches!(t, Told::Background { path, .. } if *path == a),
            "{t:?}"
        )
    };
    wait_for(&rx, &|t| {
        not_landed(t);
        matches!(t, Told::Answers(r) if *r == a)
    });
    // Still out: a's tick is skipped, with nothing said, and no second
    // pass begins.
    indexer.asker().poll(vec![a.clone()]);
    match wait_for(&rx, &|t| {
        not_landed(t);
        matches!(t, Told::Skipped { .. })
    }) {
        Told::Skipped {
            root, first, slow, ..
        } => {
            assert_eq!(root, a);
            assert!(!first && slow, "skipped behind a pass that reads");
        }
        other => panic!("{other:?}"),
    }
    // Back: its rows land.
    stage.store(2, Ordering::SeqCst);
    match wait_for(
        &rx,
        &|t| matches!(t, Told::Background { path, .. } if *path == a),
    ) {
        Told::Background { report, error, .. } => {
            assert_eq!(error, None);
            assert_eq!(report.added, 2, "{report:?}");
        }
        other => panic!("{other:?}"),
    }
    let reader = Library::open_read_only(&dir.join("data").join("library.sqlite")).unwrap();
    assert_eq!(reader.count_under(&a).unwrap(), 2);
    drop(reader);
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// A pass set aside whose lane died with it (no report) keeps its root
/// skipped while its thread lives; once that has left, the root has one
/// walk put by, as a walk that could not read folders has, and as
/// bounded (§787).
#[test]
fn a_lane_gone_with_its_pass_set_aside_has_its_root_walked_again() {
    let root = PathBuf::from("/usb");
    let mut walks = HashMap::new();
    let mut background = VecDeque::new();
    let mut parked = Vec::new();
    let mut stalls = Stalls::default();
    let mut hung = Hung::default();
    let mut retries = Retries::default();
    let share = PathBuf::from("/nas");
    retries.local.insert(root.clone(), true);
    retries.local.insert(share.clone(), false);
    let mut put = Put {
        walks: &mut walks,
        background: &mut background,
        parked: &mut parked,
        stalls: &mut stalls,
        hung: &mut hung,
        removed: &[],
        retries: &mut retries,
        look_again: LOOK_AGAIN,
    };
    let said = RefCell::new(Vec::new());
    let told = |t: Told| said.borrow_mut().push(t);
    let working = AtomicBool::new(false);
    let dead_under = |root: &Path, thread: Option<std::thread::JoinHandle<()>>| {
        let (back, answers) = mpsc::channel::<Back<Passed>>();
        drop(back);
        AsideJob {
            job: Background::Poll(root.to_path_buf()),
            tree: Some(root.to_path_buf()),
            key: root.to_path_buf(),
            started: Instant::now(),
            aside: Aside::new(answers, thread),
            last_read: None,
            wait: SET_ASIDE_WAIT,
        }
    };
    let dead = |thread| dead_under(&root, thread);
    // A share's lane gone: not walked again, its timer stands (§787).
    put.hung.jobs.push(dead_under(&share, None));
    put.hung.hear(&told, &working);
    land_set_aside(&mut put, &told);
    assert!(put.hung.jobs.is_empty());
    assert!(put.parked.is_empty(), "a share is not walked again");
    assert!(put.retries.walks.is_empty());
    let (go, held) = mpsc::channel::<()>();
    let thread = std::thread::spawn(move || {
        let _ = held.recv();
    });
    put.hung.first(&root);
    put.hung.jobs.push(dead(Some(thread)));
    put.hung.hear(&told, &working);
    land_set_aside(&mut put, &told);
    assert_eq!(put.hung.jobs.len(), 1, "kept while its thread lives");
    assert!(put.hung.out(&root, true, &[]), "its root still skipped");
    assert!(put.parked.is_empty(), "no second walk while it lives");
    // Its thread leaves.
    drop(go);
    while !put.hung.jobs[0]
        .aside
        .thread
        .as_ref()
        .is_none_or(|t| t.is_finished())
    {
        std::thread::yield_now();
    }
    put.hung.hear(&told, &working);
    land_set_aside(&mut put, &told);
    assert!(put.hung.jobs.is_empty());
    assert_eq!(put.parked.len(), 1, "one walk put by");
    assert_eq!(put.parked[0].job, Background::Poll(root.clone()));
    let wait = put.parked[0].not_before.unwrap();
    assert!(wait.saturating_duration_since(Instant::now()) <= LOOK_AGAIN);
    assert_eq!(put.retries.walks.get(&root), Some(&1));
    assert!(
        said.borrow().is_empty(),
        "nothing said: {:?}",
        said.borrow()
    );
    // Bounded: the walks' count gives the root up as §787's does.
    for _ in 1..=WALK_TRIES {
        put.parked.clear();
        put.hung.jobs.push(dead(None));
        put.hung.hear(&told, &working);
        land_set_aside(&mut put, &told);
    }
    assert!(put.retries.given_up.contains(&root));
    assert!(put.parked.is_empty(), "given up");
}

/// A `Put` over the given parts, for the tests that land passes by hand.
macro_rules! put_over {
    ($hung:expr, $retries:expr, $walks:ident, $background:ident, $parked:ident, $stalls:ident) => {
        Put {
            walks: &mut $walks,
            background: &mut $background,
            parked: &mut $parked,
            stalls: &mut $stalls,
            hung: $hung,
            removed: &[],
            retries: $retries,
            look_again: LOOK_AGAIN,
        }
    };
}

/// A pass set aside that only beats (a walk racing through a dead disk's
/// errors beats at every check) takes nothing back; one that reads a file
/// does. Back with its disk dropped, its root's words are said again.
#[test]
fn beats_alone_take_nothing_back_and_a_drop_says_the_words_again() {
    let root = PathBuf::from("/usb");
    let (mut walks, mut background, mut parked, mut stalls) = (
        HashMap::new(),
        VecDeque::new(),
        Vec::new(),
        Stalls::default(),
    );
    let mut hung = Hung::default();
    let mut retries = Retries::default();
    retries.local.insert(root.clone(), true);
    let mut put = put_over!(&mut hung, &mut retries, walks, background, parked, stalls);
    let said = RefCell::new(Vec::new());
    let told = |t: Told| said.borrow_mut().push(t);
    let working = AtomicBool::new(false);
    let (back, answers) = mpsc::channel::<Back<Passed>>();
    assert!(put.hung.first(&root));
    put.hung.jobs.push(AsideJob {
        job: Background::Poll(root.clone()),
        tree: Some(root.clone()),
        key: root.clone(),
        started: Instant::now(),
        aside: Aside::new(answers, None),
        last_read: None,
        wait: SET_ASIDE_WAIT,
    });
    let answers_said = |said: &RefCell<Vec<Told>>| {
        said.borrow()
            .iter()
            .filter(|t| matches!(t, Told::Answers(r) if *r == root))
            .count()
    };
    for _ in 0..10 {
        back.send(Back::Word(Word::Beat)).unwrap();
    }
    put.hung.hear(&told, &working);
    land_set_aside(&mut put, &told);
    assert_eq!(answers_said(&said), 0, "beats alone");
    back.send(Back::Word(Word::Read)).unwrap();
    put.hung.hear(&told, &working);
    assert_eq!(answers_said(&said), 1, "a file read");
    assert!(!put.hung.first(&root), "skipped behind it, nothing said");
    // Back, its disk dropped under it: said again, and not answered.
    let dropped = Report {
        unreadable: vec![root.join("day")],
        disk_dropped: true,
        ..Report::default()
    };
    back.send(Back::Done((Ok(dropped), None))).unwrap();
    said.borrow_mut().clear();
    put.hung.hear(&told, &working);
    land_set_aside(&mut put, &told);
    assert!(put.hung.jobs.is_empty());
    assert_eq!(answers_said(&said), 0, "{:?}", said.borrow());
    assert!(
        said.borrow().iter().any(|t| matches!(
            t,
            Told::Skipped { root: r, first: true, .. } if *r == root
        )),
        "{:?}",
        said.borrow()
    );
}

/// A pass set aside that read a file and then went quiet for good (a
/// flaky disk) has its root's words said again after its wait; a later
/// read takes them back again, at most once a wait.
#[test]
fn a_pass_quiet_again_for_its_wait_has_its_words_said_again() {
    let root = PathBuf::from("/usb");
    let mut hung = Hung::default();
    let said = RefCell::new(Vec::new());
    let told = |t: Told| said.borrow_mut().push(t);
    let working = AtomicBool::new(false);
    let (back, answers) = mpsc::channel::<Back<Passed>>();
    assert!(hung.first(&root));
    hung.jobs.push(AsideJob {
        job: Background::Poll(root.clone()),
        tree: Some(root.clone()),
        key: root.clone(),
        started: Instant::now(),
        aside: Aside::new(answers, None),
        last_read: None,
        wait: SET_ASIDE_WAIT,
    });
    let count = |said: &RefCell<Vec<Told>>| {
        let said = said.borrow();
        (
            said.iter()
                .filter(|t| matches!(t, Told::Answers(r) if *r == root))
                .count(),
            said.iter()
                .filter(|t| matches!(t, Told::Skipped { root: r, first: true, .. } if *r == root))
                .count(),
        )
    };
    let t0 = Instant::now();
    // Quiet before any read: nothing to say again.
    hung.hear_at(&told, &working, t0 + SET_ASIDE_WAIT * 3);
    assert_eq!(count(&said), (0, 0));
    back.send(Back::Word(Word::Read)).unwrap();
    hung.hear_at(&told, &working, t0);
    assert_eq!(count(&said), (1, 0), "taken back");
    back.send(Back::Word(Word::Beat)).unwrap();
    hung.hear_at(&told, &working, t0 + SET_ASIDE_WAIT / 2);
    assert_eq!(count(&said), (1, 0), "within its wait");
    hung.hear_at(&told, &working, t0 + SET_ASIDE_WAIT);
    assert_eq!(count(&said), (1, 1), "quiet for its wait: said again");
    assert!(!hung.first(&root), "said, and once");
    hung.hear_at(&told, &working, t0 + SET_ASIDE_WAIT * 4);
    assert_eq!(count(&said), (1, 1), "once a wait at most");
    // It reads again: taken back again.
    back.send(Back::Word(Word::Read)).unwrap();
    hung.hear_at(&told, &working, t0 + SET_ASIDE_WAIT * 5);
    assert_eq!(count(&said), (2, 1));
}

/// A pass set aside that then streams a raw read whole, slower than its
/// wait, is reading: its root's words stay taken back the whole way, not
/// said again once a file.
#[test]
fn a_pass_set_aside_streaming_a_large_raw_stays_slow() {
    let dir = scratch("aside-streams");
    let stage = Arc::new(AtomicUsize::new(0));
    let at = stage.clone();
    let calls = Arc::new(AtomicUsize::new(0));
    let hang_under = dir.join("a");
    let guard = Guard {
        answers: Box::new(|_| true),
        wait: SET_ASIDE_WAIT,
        local_wait: SET_ASIDE_WAIT,
        look_again: LOOK_AGAIN,
        // a's first file held until let go, so the pass is set aside.
        each_file: Some(Arc::new(move |file: &Path| {
            if file.starts_with(&hang_under) && calls.fetch_add(1, Ordering::SeqCst) == 0 {
                while at.load(Ordering::SeqCst) < 1 {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        })),
    };
    let (a, b, indexer, rx) = two_roots(&dir, guard);
    // Junk under a raw's name, after x and y: read whole, twelve quarter
    // megabytes 300 ms apart, 3.6 s against the wait's 2 s.
    std::fs::write(a.join("day").join("zz.CR3"), vec![0x5a; 3 << 20]).unwrap();
    let paced = greycard_core::decode::pace_whole_reads(&a, Duration::from_millis(300));
    wait_for(&rx, &|t| matches!(t, Told::Opened(_)));
    indexer.roots(vec![a.clone(), b.clone()]);
    wait_for(
        &rx,
        &|t| matches!(t, Told::Skipped { root, first: true, .. } if *root == a),
    );
    wait_for(
        &rx,
        &|t| matches!(t, Told::Background { path, .. } if *path == b),
    );
    stage.store(1, Ordering::SeqCst);
    wait_for(&rx, &|t| matches!(t, Told::Answers(r) if *r == a));
    // Until it lands: never said again.
    match wait_for(&rx, &|t| {
        assert!(
            !matches!(t, Told::Skipped { root, first: true, .. } if *root == a),
            "said again while streaming: {t:?}"
        );
        matches!(t, Told::Background { path, .. } if *path == a)
    }) {
        Told::Background { report, .. } => assert_eq!(report.added, 3, "{report:?}"),
        other => panic!("{other:?}"),
    }
    drop(paced);
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// A folder's pass below a root that failed for an error that may pass
/// (its disk gone) does not take the root's words back.
#[test]
fn a_folder_pass_failing_as_a_disk_goes_is_not_an_answer() {
    let root = PathBuf::from("/usb");
    let (mut walks, mut background, mut parked, mut stalls) = (
        HashMap::new(),
        VecDeque::new(),
        Vec::new(),
        Stalls::default(),
    );
    let mut hung = Hung::default();
    let mut retries = Retries::default();
    retries.local.insert(root.clone(), true);
    let mut put = put_over!(&mut hung, &mut retries, walks, background, parked, stalls);
    let said = RefCell::new(Vec::new());
    let told = |t: Told| said.borrow_mut().push(t);
    put.hung.first(&root);
    let day = root.join("day");
    let handed = || Handed {
        job: Background::Change(Change::Folder(day.clone())),
        tree: None,
        key: root.clone(),
        started: Instant::now(),
    };
    // A disk gone reads as EIO on Unix and ERROR_NOT_READY on Windows,
    // where 5 is ERROR_ACCESS_DENIED.
    let code = if cfg!(windows) { 21 } else { 5 };
    let gone = greycard_library::Error::Io(std::io::Error::from_raw_os_error(code));
    assert!(gone.may_pass());
    assert!(!pass_back(handed(), (Err(gone), None), &mut put, &told));
    assert!(
        !said.borrow().iter().any(|t| matches!(t, Told::Answers(_))),
        "{:?}",
        said.borrow()
    );
    assert!(pass_back(
        handed(),
        (Ok(Report::default()), None),
        &mut put,
        &told
    ));
    assert!(said.borrow().iter().any(|t| matches!(t, Told::Answers(_))));
}

/// A pass set aside whose every file fails to read (a dead disk under a
/// folder that listed) beats but reads nothing, through the pass's own
/// progress: the root's words stay.
#[test]
fn a_folder_of_failing_reads_takes_nothing_back() {
    let dir = scratch("aside-failing");
    let stage = Arc::new(AtomicUsize::new(0));
    let reached = Arc::new(AtomicBool::new(false));
    let (at, seen) = (stage.clone(), reached.clone());
    let calls = Arc::new(AtomicUsize::new(0));
    let hang_under = dir.join("a");
    let guard = Guard {
        answers: Box::new(|_| true),
        wait: SET_ASIDE_WAIT,
        local_wait: SET_ASIDE_WAIT,
        look_again: LOOK_AGAIN,
        // Each of a's files gone before it is read; the first held until
        // stage 1 so the pass is set aside, the second until stage 2.
        each_file: Some(Arc::new(move |file: &Path| {
            if !file.starts_with(&hang_under) {
                return;
            }
            let _ = std::fs::remove_file(file);
            let until = if calls.fetch_add(1, Ordering::SeqCst) == 0 {
                1
            } else {
                seen.store(true, Ordering::SeqCst);
                2
            };
            while at.load(Ordering::SeqCst) < until {
                std::thread::sleep(Duration::from_millis(5));
            }
        })),
    };
    let (a, b, indexer, rx) = two_roots(&dir, guard);
    wait_for(&rx, &|t| matches!(t, Told::Opened(_)));
    indexer.roots(vec![a.clone(), b.clone()]);
    let quiet = |t: &Told| assert!(!matches!(t, Told::Answers(_)), "{t:?}");
    wait_for(&rx, &|t| {
        quiet(t);
        matches!(t, Told::Skipped { root, first: true, .. } if *root == a)
    });
    wait_for(&rx, &|t| {
        quiet(t);
        matches!(t, Told::Background { path, .. } if *path == b)
    });
    // The first file fails; the pass beats at the second.
    stage.store(1, Ordering::SeqCst);
    let until = Instant::now() + Duration::from_secs(20);
    while !reached.load(Ordering::SeqCst) {
        assert!(Instant::now() < until, "a's second file reached");
        std::thread::yield_now();
    }
    // A pass over b after it: the indexer has heard a's beat by then.
    indexer.asker().poll(vec![b.clone()]);
    wait_for(&rx, &|t| {
        quiet(t);
        matches!(t, Told::Background { path, .. } if *path == b)
    });
    stage.store(2, Ordering::SeqCst);
    wait_for(
        &rx,
        &|t| matches!(t, Told::Background { path, .. } if *path == a),
    );
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// A walk whose disk dropped under it does not take its root's words
/// back; one read to its end does.
#[test]
fn a_dropped_disk_is_not_a_root_that_answers() {
    let root = PathBuf::from("/usb");
    let (mut walks, mut background, mut parked, mut stalls) = (
        HashMap::new(),
        VecDeque::new(),
        Vec::new(),
        Stalls::default(),
    );
    let mut hung = Hung::default();
    let mut retries = Retries::default();
    retries.local.insert(root.clone(), true);
    let mut put = put_over!(&mut hung, &mut retries, walks, background, parked, stalls);
    let said = RefCell::new(Vec::new());
    let told = |t: Told| said.borrow_mut().push(t);
    put.hung.first(&root);
    let handed = || Handed {
        job: Background::Poll(root.clone()),
        tree: Some(root.clone()),
        key: root.clone(),
        started: Instant::now(),
    };
    let dropped = Report {
        unreadable: vec![root.join("day")],
        disk_dropped: true,
        ..Report::default()
    };
    assert!(!pass_back(handed(), (Ok(dropped), None), &mut put, &told));
    // Folders it could not read for errors that may pass: no answer.
    let failing = Report {
        unreadable: vec![root.join("day")],
        may_pass: vec![root.join("day")],
        ..Report::default()
    };
    assert!(!pass_back(handed(), (Ok(failing), None), &mut put, &told));
    assert!(
        !said.borrow().iter().any(|t| matches!(t, Told::Answers(_))),
        "{:?}",
        said.borrow()
    );
    assert!(pass_back(
        handed(),
        (Ok(Report::default()), None),
        &mut put,
        &told
    ));
    assert!(
        said.borrow()
            .iter()
            .any(|t| matches!(t, Told::Answers(r) if *r == root))
    );
}

/// A root said not to answer has its words taken back when it answers,
/// and only its own: other words in the status line stay.
#[test]
fn a_root_that_answers_takes_back_its_words() {
    use crate::testing::{state_for, window};
    let dir = scratch("answers-said");
    let root = dir.join("usb");
    std::fs::create_dir_all(&root).unwrap();
    let app = window(0);
    let (state, _worker) = state_for(&app, Vec::new());
    let root = {
        let mut st = state.borrow_mut();
        st.views.library.roots.add(&root).unwrap();
        let root = st.views.library.roots.list()[0].clone();
        st.views.library.roots.set_name(&root, "Usb");
        root
    };
    told(
        &app,
        Told::Skipped {
            path: root.clone(),
            root: root.clone(),
            launch: false,
            generation: None,
            first: true,
            slow: false,
        },
    );
    assert!(app.get_status().starts_with("Usb isn't reachable"));
    told(&app, Told::Answers(dir.join("other")));
    assert!(app.get_status().starts_with("Usb isn't reachable"));
    told(&app, Told::Answers(root.clone()));
    assert_eq!(app.get_status(), "");
    app.set_status("something else".into());
    told(&app, Told::Answers(root.clone()));
    assert_eq!(app.get_status(), "something else");
    // The window's folder pass: its filter line agrees with the status.
    let window_skipped = |first: bool, slow: bool| Told::Skipped {
        path: root.clone(),
        root: root.clone(),
        launch: false,
        generation: Some(7),
        first,
        slow,
    };
    state.borrow_mut().views.index_generation = 7;
    told(&app, window_skipped(false, false));
    assert!(state.borrow().views.index_error.is_some());
    told(&app, Told::Answers(dir.join("other")));
    assert!(state.borrow().views.index_error.is_some(), "not its words");
    told(&app, Told::Answers(root.clone()));
    assert_eq!(state.borrow().views.index_error, None, "taken back");
    told(&app, window_skipped(false, true));
    assert_eq!(state.borrow().views.index_error, None, "behind a slow pass");
    crate::testing::remove_scratch(state, &dir);
}

/// The lane's beat, sent as a pass's busy handler sends it.
fn lane_beat() {
    LANE_BEAT.with(|b| {
        if let Some(beat) = &*b.borrow() {
            beat();
        }
    });
}

/// A pass set aside that beats many times, says how far it got, and
/// ends, all while the indexer waits on another root's pass: what it
/// says is heard during that wait, so its word reaches the window while
/// the other pass is still out, and its end lands right after that pass,
/// once. Not heard during the wait, its beats piled up for as long as
/// the other pass ran (hundreds of MB over a large archive), its word
/// behind them.
#[test]
fn a_pass_set_aside_is_heard_while_the_indexer_waits_on_another() {
    let dir = scratch("aside-backlog");
    let (a_go, b_go) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    let (b_in, burst) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    let (a_dir, b_dir) = (dir.join("a"), dir.join("b"));
    let hook = (a_go.clone(), b_go.clone(), b_in.clone(), burst.clone());
    let guard = Guard {
        answers: Box::new(|_| true),
        wait: SET_ASIDE_WAIT,
        local_wait: SET_ASIDE_WAIT,
        look_again: LOOK_AGAIN,
        each_file: Some(Arc::new(move |file: &Path| {
            let (a_go, b_go, b_in, burst) = &hook;
            if file.starts_with(&a_dir) {
                // Quiet until let go, so it is set aside; then a burst
                // of beats, once, before it walks on and ends.
                while !a_go.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                if !burst.swap(true, Ordering::SeqCst) {
                    for _ in 0..10_000 {
                        lane_beat();
                    }
                }
            } else if file.starts_with(&b_dir) {
                // Held, beating, so it is the pass in hand meanwhile.
                b_in.store(true, Ordering::SeqCst);
                while !b_go.load(Ordering::SeqCst) {
                    lane_beat();
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
        })),
    };
    let (a, b, indexer, rx) = two_roots(&dir, guard);
    wait_for(&rx, &|t| matches!(t, Told::Opened(_)));
    indexer.roots(vec![a.clone(), b.clone()]);
    match wait_for(&rx, &|t| {
        matches!(t, Told::Skipped { .. } | Told::Background { .. })
    }) {
        Told::Skipped { root, .. } => assert_eq!(root, a),
        other => panic!("{other:?}"),
    }
    let begun = Instant::now();
    while !b_in.load(Ordering::SeqCst) {
        assert!(begun.elapsed() < Duration::from_secs(20), "b's pass begins");
        std::thread::sleep(Duration::from_millis(5));
    }
    // a beats its burst and ends while the indexer waits on b.
    a_go.store(true, Ordering::SeqCst);
    while !burst.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(5));
    }
    // a's word of how far it got (its first file written, more than
    // BACKGROUND_EVERY in) comes behind its burst, with b still held.
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut heard_while_b = false;
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        match rx.recv_timeout(left) {
            Ok(Told::BackgroundProgress { path, .. }) if path == a => {
                heard_while_b = true;
                break;
            }
            Ok(Told::Background { path, .. }) => {
                panic!("{} landed while b was held", path.display())
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
    b_go.store(true, Ordering::SeqCst);
    assert!(
        heard_while_b,
        "a's word heard while the indexer waited on b"
    );
    match wait_for(&rx, &|t| matches!(t, Told::Background { .. })) {
        Told::Background { path, .. } => assert_eq!(path, b),
        other => panic!("{other:?}"),
    }
    // a's end the next report after b's; a word of its own still on its
    // way (a slow runner, its walk past BACKGROUND_EVERY again) may come
    // between.
    match wait_for(&rx, &|t| matches!(t, Told::Background { .. })) {
        Told::Background {
            path,
            report,
            error,
            ..
        } => {
            assert_eq!(path, a);
            assert_eq!(error, None);
            assert_eq!(report.added, 2, "{report:?}");
        }
        other => panic!("a's end right after b's: {other:?}"),
    }
    // Once: nothing more from a.
    while let Ok(told) = rx.recv_timeout(Duration::from_secs(1)) {
        assert!(
            !matches!(told, Told::Background { .. }),
            "a second report: {told:?}"
        );
    }
    let reader = Library::open_read_only(&dir.join("data").join("library.sqlite")).unwrap();
    assert_eq!(reader.count_under(&a).unwrap(), 2);
    drop(reader);
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// A raw on a local disk read whole, slowly, longer than the pass's
/// wait from its first byte to its last (a 200 MB raw off a busy USB
/// disk): the read beats as it goes, so the pass is not set aside and
/// lands. The same root stopping dead in a later pass is still set
/// aside after the wait, and the other root's pass lands meanwhile.
/// The first cut beat only between files, and three roots on one
/// spinning disk were each set aside in turn (issue 251).
#[test]
fn a_slow_read_on_a_local_disk_beats_and_a_dead_one_is_set_aside() {
    let dir = scratch("slow-local");
    let dead = Arc::new(AtomicBool::new(false));
    let released = Arc::new(AtomicBool::new(false));
    let (stops, let_go) = (dead.clone(), released.clone());
    let hang_under = dir.join("a");
    let guard = Guard {
        answers: Box::new(|_| true),
        wait: SET_ASIDE_WAIT,
        local_wait: SET_ASIDE_WAIT,
        look_again: LOOK_AGAIN,
        each_file: Some(Arc::new(move |file: &Path| {
            while stops.load(Ordering::SeqCst)
                && file.starts_with(&hang_under)
                && !let_go.load(Ordering::SeqCst)
            {
                std::thread::sleep(Duration::from_millis(5));
            }
        })),
    };
    let (a, b, indexer, rx) = two_roots(&dir, guard);
    // Junk under a raw's name: its pieces will not read, so it is read
    // whole, twelve quarter megabytes 300 ms apart.
    let raw = a.join("day").join("IMG_0001.CR3");
    std::fs::write(&raw, vec![0x5a; 3 << 20]).unwrap();
    let paced = greycard_core::decode::pace_whole_reads(&a, Duration::from_millis(300));
    wait_for(&rx, &|t| matches!(t, Told::Opened(_)));
    let begun = Instant::now();
    indexer.roots(vec![a.clone()]);
    match wait_for(&rx, &|t| {
        matches!(t, Told::Skipped { .. } | Told::Background { .. })
    }) {
        Told::Background { path, report, .. } => {
            assert_eq!(path, a);
            assert_eq!(report.added, 3, "{report:?}");
        }
        other => panic!("set aside while reading: {other:?}"),
    }
    assert!(
        begun.elapsed() > SET_ASIDE_WAIT,
        "the read took longer than the wait"
    );
    drop(paced);

    // Dead: a's next pass says nothing at all, and is set aside; b's
    // lands while it is out.
    dead.store(true, Ordering::SeqCst);
    indexer.asker().poll(vec![a.clone(), b.clone()]);
    match wait_for(&rx, &|t| {
        matches!(t, Told::Skipped { .. } | Told::Background { .. })
    }) {
        Told::Skipped { root, first, .. } => {
            assert_eq!(root, a);
            assert!(first);
        }
        other => panic!("{other:?}"),
    }
    match wait_for(&rx, &|t| matches!(t, Told::Background { .. })) {
        Told::Background { path, .. } => assert_eq!(path, b),
        other => panic!("{other:?}"),
    }
    released.store(true, Ordering::SeqCst);
    wait_for(&rx, &|t| matches!(t, Told::Background { .. }));
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// A local disk quiet for longer than a share's wait, as one spinning
/// up from sleep is, does not have its pass set aside: a local root
/// waits [`LOCAL_PASS_WAIT`].
#[test]
fn a_local_root_quiet_past_a_shares_wait_is_not_set_aside() {
    let dir = scratch("quiet-local");
    let hang_under = dir.join("a");
    let once = Arc::new(AtomicBool::new(true));
    let guard = Guard {
        answers: Box::new(|_| true),
        each_file: Some(Arc::new(move |file: &Path| {
            if file.starts_with(&hang_under) && once.swap(false, Ordering::SeqCst) {
                std::thread::sleep(PASS_WAIT + Duration::from_secs(1));
            }
        })),
        ..Guard::default()
    };
    let (a, _b, indexer, rx) = two_roots(&dir, guard);
    wait_for(&rx, &|t| matches!(t, Told::Opened(_)));
    indexer.roots(vec![a.clone()]);
    match wait_for(&rx, &|t| {
        matches!(t, Told::Skipped { .. } | Told::Background { .. })
    }) {
        Told::Background { path, report, .. } => {
            assert_eq!(path, a);
            assert_eq!(report.added, 2, "{report:?}");
        }
        other => panic!("set aside: {other:?}"),
    }
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// The window hears a skipped pass: said on the status line once, a
/// launch pass skipped counts as done for a capture waiting on the
/// roots, and its own folder's pass skipped is said in the filter's
/// line, its wait over.
#[test]
fn the_window_says_a_skipped_root_once_and_counts_its_launch_pass() {
    use crate::testing::{state_for, window};
    let dir = scratch("skipped-said");
    let root = dir.join("archive");
    std::fs::create_dir_all(&root).unwrap();
    let app = window(0);
    let (state, _worker) = state_for(&app, Vec::new());
    let root = {
        let mut st = state.borrow_mut();
        st.views.library.roots.add(&root).unwrap();
        let root = st.views.library.roots.list()[0].clone();
        st.views.library.roots.set_name(&root, "Archive");
        st.views.library.launch_left = 1;
        st.views.library.awaiting = true;
        root
    };
    let skipped = |first: bool, launch: bool, generation: Option<u64>| Told::Skipped {
        path: root.clone(),
        root: root.clone(),
        launch,
        generation,
        first,
        slow: false,
    };
    told(&app, skipped(true, true, None));
    assert!(
        app.get_status().starts_with("Archive isn't reachable"),
        "{}",
        app.get_status()
    );
    assert_eq!(state.borrow().views.library.launch_left, 0);
    assert!(!state.borrow().views.library.awaiting);
    app.set_status("something else".into());
    told(&app, skipped(false, false, None));
    assert_eq!(app.get_status(), "something else", "said once");
    {
        let mut st = state.borrow_mut();
        st.views.index_generation = 9;
        st.launch.awaiting_index = true;
        st.views.index_progress = Some((0, 3));
    }
    told(&app, skipped(false, false, Some(9)));
    let st = state.borrow();
    assert!(!st.launch.awaiting_index);
    assert_eq!(st.views.index_progress, None);
    assert!(
        st.views
            .index_error
            .as_deref()
            .is_some_and(|e| e.starts_with("Archive isn't reachable"))
    );
    drop(st);
    drop(state);
    crate::testing::remove_dir_retry(&dir);
}

/// A share mounted below a local root that hangs holds its own pass
/// and not the local root's: the local root's walk leaves it out, its
/// changes are passed over, and only the share's tick is set aside.
#[test]
fn a_hung_share_below_a_local_root_holds_only_its_own_pass() {
    let dir = scratch("below-hangs");
    let hang_under = dir.join("a").join("nas");
    let held = hang_under.clone();
    let released = Arc::new(AtomicBool::new(false));
    let let_go = released.clone();
    let guard = Guard {
        answers: Box::new(|_| true),
        wait: SET_ASIDE_WAIT,
        local_wait: SET_ASIDE_WAIT,
        look_again: LOOK_AGAIN,
        each_file: Some(Arc::new(move |file: &Path| {
            while file.starts_with(&held) && !let_go.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
        })),
    };
    let (a, b, indexer, rx) = two_roots(&dir, guard);
    std::fs::create_dir_all(&hang_under).unwrap();
    write_frame(&hang_under.join("n.tif"), &A7, 7);
    let nas = hang_under;
    wait_for(&rx, &|t| matches!(t, Told::Opened(_)));
    // The mounts left out come in the launch's own ask.
    indexer.launch(vec![a.clone(), b.clone()], vec![nas.clone()]);
    for root in [&a, &b] {
        match wait_for(&rx, &|t| {
            matches!(t, Told::Skipped { .. } | Told::Background { .. })
        }) {
            Told::Background { path, report, .. } => {
                assert_eq!(&path, root);
                assert_eq!(report.added, 2, "the share left out: {report:?}");
            }
            other => panic!("nothing set aside: {other:?}"),
        }
    }
    // The share's tick hangs, and is set aside alone.
    indexer.asker().poll(vec![nas.clone()]);
    match wait_for(&rx, &|t| {
        matches!(t, Told::Skipped { .. } | Told::Background { .. })
    }) {
        Told::Skipped { root, .. } => assert_eq!(root, nas),
        other => panic!("{other:?}"),
    }
    // A change in the local root, and the root's own tree, still pass.
    write_frame(&a.join("day").join("w.tif"), &R6, 8);
    indexer
        .asker()
        .changes(vec![Change::Folder(a.join("day")), Change::Tree(a.clone())]);
    for want in [a.join("day"), a.clone()] {
        match wait_for(&rx, &|t| {
            matches!(t, Told::Skipped { .. } | Told::Background { .. })
        }) {
            Told::Background { path, error, .. } => {
                assert_eq!(path, want);
                assert_eq!(error, None);
            }
            other => panic!("{other:?}"),
        }
    }
    released.store(true, Ordering::SeqCst);
    match wait_for(&rx, &|t| matches!(t, Told::Background { .. })) {
        Told::Background { path, report, .. } => {
            assert_eq!(path, nas);
            assert_eq!(report.added, 1, "{report:?}");
        }
        other => panic!("{other:?}"),
    }
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// A pass set aside on a tree below a root (a share's tick, the share
/// not known to be left out of the root's walk) keeps a pass over the
/// root from walking into it: that pass is skipped until the share's
/// is back, and then made.
#[test]
fn a_pass_over_a_tree_with_one_set_aside_in_it_waits() {
    let dir = scratch("tree-aside");
    let nas = dir.join("a").join("nas");
    let held = nas.clone();
    let released = Arc::new(AtomicBool::new(false));
    let let_go = released.clone();
    let guard = Guard {
        answers: Box::new(|_| true),
        wait: SET_ASIDE_WAIT,
        local_wait: SET_ASIDE_WAIT,
        look_again: LOOK_AGAIN,
        each_file: Some(Arc::new(move |file: &Path| {
            while file.starts_with(&held) && !let_go.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
        })),
    };
    let (a, _b, indexer, rx) = two_roots(&dir, guard);
    std::fs::create_dir_all(&nas).unwrap();
    write_frame(&nas.join("n.tif"), &A7, 7);
    wait_for(&rx, &|t| matches!(t, Told::Opened(_)));
    indexer.asker().poll(vec![nas.clone()]);
    match wait_for(&rx, &|t| {
        matches!(t, Told::Skipped { .. } | Told::Background { .. })
    }) {
        Told::Skipped { root, .. } => assert_eq!(root, nas),
        other => panic!("{other:?}"),
    }
    indexer.roots(vec![a.clone()]);
    match wait_for(&rx, &|t| {
        matches!(t, Told::Skipped { .. } | Told::Background { .. })
    }) {
        Told::Skipped { path, .. } => assert_eq!(path, a, "not walked into the share"),
        other => panic!("{other:?}"),
    }
    released.store(true, Ordering::SeqCst);
    match wait_for(&rx, &|t| matches!(t, Told::Background { .. })) {
        Told::Background { path, .. } => assert_eq!(path, nas),
        other => panic!("{other:?}"),
    }
    indexer.roots(vec![a.clone()]);
    match wait_for(&rx, &|t| {
        matches!(t, Told::Skipped { .. } | Told::Background { .. })
    }) {
        Told::Background { path, report, .. } => {
            assert_eq!(path, a);
            assert_eq!(report.added, 2, "{report:?}");
        }
        other => panic!("{other:?}"),
    }
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// A launch pass set aside is counted once: the word that it was set
/// aside says launch, and when it lands it does not, so three roots,
/// the first set aside, are three launch passes done and no more.
#[test]
fn a_launch_pass_set_aside_is_counted_once() {
    let dir = scratch("launch-once");
    let released = Arc::new(AtomicBool::new(false));
    let let_go = released.clone();
    let hang_under = dir.join("a");
    let guard = Guard {
        answers: Box::new(|_| true),
        wait: SET_ASIDE_WAIT,
        local_wait: SET_ASIDE_WAIT,
        look_again: LOOK_AGAIN,
        each_file: Some(Arc::new(move |file: &Path| {
            while file.starts_with(&hang_under) && !let_go.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
        })),
    };
    let (a, b, indexer, rx) = two_roots(&dir, guard);
    let c = dir.join("c");
    std::fs::create_dir_all(&c).unwrap();
    write_frame(&c.join("z.tif"), &R6, 9);
    wait_for(&rx, &|t| matches!(t, Told::Opened(_)));
    indexer.roots(vec![a.clone(), b.clone(), c.clone()]);
    let mut launches = Vec::new();
    let mut a_landed = None;
    while a_landed.is_none() {
        match wait_for(&rx, &|t| {
            matches!(t, Told::Skipped { .. } | Told::Background { .. })
        }) {
            Told::Skipped { path, launch, .. } => {
                if launch {
                    launches.push(path.clone());
                }
            }
            Told::Background { path, launch, .. } => {
                if launch {
                    launches.push(path.clone());
                }
                if path == a {
                    a_landed = Some(launch);
                } else if path == c {
                    // Every other root done: let a go.
                    released.store(true, Ordering::SeqCst);
                }
            }
            _ => {}
        }
    }
    assert_eq!(a_landed, Some(false), "a's pass lands as no launch pass");
    assert_eq!(launches, vec![a.clone(), b, c], "each root counted once");
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// The window's own folder pass, stuck the same way, is said to the
/// window with its generation, and the indexer goes on with the
/// passes in the background.
#[test]
fn a_folder_pass_that_hangs_is_said_and_the_indexer_goes_on() {
    let dir = scratch("folder-hangs");
    let released = Arc::new(AtomicBool::new(false));
    let let_go = released.clone();
    let hang_under = dir.join("a");
    let guard = Guard {
        answers: Box::new(|_| true),
        wait: SET_ASIDE_WAIT,
        local_wait: SET_ASIDE_WAIT,
        look_again: LOOK_AGAIN,
        each_file: Some(Arc::new(move |file: &Path| {
            while file.starts_with(&hang_under) && !let_go.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
        })),
    };
    let (a, b, indexer, rx) = two_roots(&dir, guard);
    wait_for(&rx, &|t| matches!(t, Told::Opened(_)));
    indexer.folders(vec![a.join("day")], 3);
    match wait_for(&rx, &|t| {
        matches!(t, Told::Skipped { .. } | Told::Indexed { .. })
    }) {
        Told::Skipped {
            path,
            generation,
            first,
            launch,
            ..
        } => {
            assert_eq!(path, a.join("day"));
            assert_eq!(generation, Some(3));
            assert!(first && !launch);
        }
        other => panic!("{other:?}"),
    }
    indexer.roots(vec![b.clone()]);
    match wait_for(&rx, &|t| matches!(t, Told::Background { .. })) {
        Told::Background { path, report, .. } => {
            assert_eq!(path, b);
            assert_eq!(report.added, 2, "{report:?}");
        }
        other => panic!("{other:?}"),
    }
    assert!(!released.load(Ordering::SeqCst));
    // Let go: the folder's pass set aside finishes, and says so with
    // its own generation.
    released.store(true, Ordering::SeqCst);
    match wait_for(&rx, &|t| matches!(t, Told::Indexed { .. })) {
        Told::Indexed {
            generation,
            report,
            error,
            ..
        } => {
            assert_eq!(generation, 3);
            assert_eq!(error, None);
            assert_eq!(report.added, 2, "{report:?}");
        }
        other => panic!("{other:?}"),
    }
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

#[test]
fn a_facet_row_keeps_its_chips_on_and_caps_the_rest() {
    let counts: Vec<FacetCount> = (0..20)
        .map(|i| FacetCount {
            value: (100 * (i + 1)).to_string(),
            label: (100 * (i + 1)).to_string(),
            count: if i == 3 { 1 } else { 20 - i },
        })
        .collect();
    let on = vec!["400".to_string(), "99999".to_string()];
    let chips = chips_of(Facet::Iso, &counts, &on, &[], &|v| v.to_string());
    // Twelve by count, the one on kept past the cut, and a value
    // on that no frame holds any more, so it can be let go.
    assert_eq!(chips.len(), CHIPS_A_FACET + 2);
    assert!(chips.iter().any(|c| c.key == "400" && c.on));
    assert!(
        chips
            .iter()
            .any(|c| c.key == "99999" && c.on && c.count == 0)
    );
    // In the facet's own order, not the count's.
    let keys: Vec<i32> = chips
        .iter()
        .filter(|c| c.count > 0)
        .map(|c| c.key.parse().unwrap())
        .collect();
    let mut sorted = keys.clone();
    sorted.sort();
    assert_eq!(keys, sorted);
    assert_eq!(
        chips_of(Facet::Focal, &counts[..1], &[], &[], &|v| v.to_string())[0].text,
        "100 mm"
    );
    // A chip held out is kept past the cut as one on is, and says
    // which it is.
    let chips = chips_of(Facet::Iso, &counts, &[], &["2000".into()], &|v| {
        v.to_string()
    });
    assert_eq!(chips.len(), CHIPS_A_FACET + 1);
    assert!(chips.iter().any(|c| c.key == "2000" && c.out && !c.on));
}

/// Ties at the cut do not push out the values held more often:
/// a day's many one-frame focal lengths, first in the facet's
/// order, leave the 200 mm held three times on the row.
#[test]
fn a_facet_row_keeps_the_most_held_when_the_cut_is_a_tie() {
    let mut counts: Vec<FacetCount> = (1..=16)
        .map(|mm| FacetCount {
            value: mm.to_string(),
            label: mm.to_string(),
            count: 1,
        })
        .collect();
    for (mm, n) in [(120, 2), (200, 3), (400, 6)] {
        counts.push(FacetCount {
            value: mm.to_string(),
            label: mm.to_string(),
            count: n,
        });
    }
    let chips = chips_of(Facet::Focal, &counts, &[], &[], &|v| v.to_string());
    assert_eq!(chips.len(), CHIPS_A_FACET);
    for held in ["120", "200", "400"] {
        assert!(chips.iter().any(|c| c.key == held), "{held} mm kept");
    }
    // The rest of the room goes to the ties, in the facet's order.
    let ones: Vec<&str> = chips
        .iter()
        .filter(|c| c.count == 1)
        .map(|c| c.key.as_str())
        .collect();
    assert_eq!(ones, ["1", "2", "3", "4", "5", "6", "7", "8", "9"]);
    // A keyword on that no frame holds is named as written.
    let chips = chips_of(Facet::Keyword, &[], &["harbor".into()], &[], &|_| {
        "Harbor".into()
    });
    assert_eq!(chips[0].text, "Harbor");
}

/// The timer's tick goes behind the launch pass, and is skipped for
/// a root whose whole pass is still waiting or stopped partway:
/// the launch's, or the last tick's.
#[test]
fn a_tick_waits_behind_the_launch_and_is_never_doubled() {
    let (share, local) = (PathBuf::from("/mnt/nas"), PathBuf::from("/home/p"));
    let mut q: VecDeque<Background> = VecDeque::new();
    queue(&mut q, Background::Root(share.clone()));
    queue(&mut q, Background::Root(local.clone()));
    // During the share's launch walk (in the queue, stopped or not
    // yet taken up): skipped.
    assert!(!queue_poll(&mut q, share.clone()));
    assert_eq!(q.len(), 2);
    // The launch walk done: a tick is queued, behind the local
    // root's launch pass.
    q.pop_front();
    assert!(queue_poll(&mut q, share.clone()));
    assert_eq!(
        Vec::from(q.clone()),
        vec![
            Background::Root(local.clone()),
            Background::Poll(share.clone())
        ]
    );
    // The next tick while that one is outstanding: skipped.
    assert!(!queue_poll(&mut q, share.clone()));
    assert_eq!(q.len(), 2);
    // A folder pass under the share is not a pass over the whole.
    q.clear();
    queue(
        &mut q,
        Background::Change(Change::Folder(share.join("day"))),
    );
    assert!(queue_poll(&mut q, share.clone()));
    assert_eq!(q.len(), 2);
    // A watcher's change still goes ahead of the tick.
    queue(&mut q, Background::Change(Change::Folder(local.join("x"))));
    assert_eq!(q.back(), Some(&Background::Poll(share)));
    // A share mounted below a local root: its tick is skipped while
    // the local root's launch pass, which walks it, is queued.
    q.clear();
    let below = local.join("NAS");
    queue(&mut q, Background::Root(local.clone()));
    assert!(!queue_poll(&mut q, below.clone()));
    q.clear();
    assert!(queue_poll(&mut q, below.clone()));
    assert_eq!(Vec::from(q), vec![Background::Poll(below)]);
}

/// A pass over the window's own folder says how far it has got at
/// every batch, and each word puts the filter on the window again:
/// the CULLING section holds still through them. A facet row scrolled
/// sideways stays scrolled, which a row made again at each word would
/// not (it would snap back to its start), and nothing under the rows
/// moves up or down, read from the handle found before with no walk
/// first, then at each frame of the next 160 ms. The pass's note comes
/// with its first word and stays while it runs: that line is the one
/// move, and it is made before the rest are watched.
#[test]
fn a_pass_ticking_moves_nothing_in_the_culling_section() {
    use crate::testing::{state_for, window};
    use i_slint_backend_testing::ElementHandle;
    let dir = scratch("cull-still");
    let app = window(0);
    app.window()
        .set_size(slint::LogicalSize::new(1500.0, 950.0));
    let (files, mut sidecars, reader) = folder(&dir);
    // Keywords enough that their row runs past the panel and scrolls.
    let words: Vec<String> = (0..10).map(|k| format!("a long keyword {k}")).collect();
    sidecars[1].meta.set_keywords(words);
    let (state, _worker) = state_for(&app, files);
    {
        let mut st = state.borrow_mut();
        st.sidecars = sidecars;
        st.views.index_reader = Some(reader);
        refresh_ids(&mut st);
        crate::panel::browser::rebuild_browser(&mut st, &app);
    }
    crate::STATE.with(|s| *s.borrow_mut() = Some(state.clone()));
    app.set_filter_bar(true);
    app.invoke_select(0);
    crate::testing::open_loupe(&app);
    assert!(app.get_culling());
    crate::testing::settle(&app);
    assert!(
        app.get_filter_facets().row_count() > 1,
        "facet rows to keep"
    );
    // Under the chips and the facet rows, in the same section.
    let below = ElementHandle::find_by_element_id(&app, "CullSection::compare-words")
        .next()
        .expect("the Compare row");
    let generation = state.borrow().views.index_generation;
    let word = |done: usize| {
        told(
            &app,
            Told::Progress {
                generation,
                done,
                total: 8,
            },
        )
    };
    word(1);
    crate::testing::settle(&app);
    assert_ne!(app.get_filter_facet_note(), "", "the pass's note");
    // The facet rows in the panel, each its chips' left edge, top first:
    // where its sideways scroll has it.
    let panel_x = below.absolute_position().x;
    let rows = || -> Vec<(f32, f32)> {
        crate::testing::settle(&app);
        let mut found: Vec<(f32, f32)> = ElementHandle::find_by_element_id(&app, "FacetChips::row")
            .map(|r| (r.absolute_position().y, r.absolute_position().x))
            .filter(|(_, x)| *x >= panel_x - 40.0)
            .collect();
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        found
    };
    // The row that runs past the panel: wider than its scroller.
    let flicks: Vec<ElementHandle> = ElementHandle::find_by_element_id(&app, "FacetChips::flick")
        .filter(|f| f.absolute_position().x >= panel_x - 40.0)
        .collect();
    let long = flicks
        .iter()
        .find(|f| {
            let y = f.absolute_position().y;
            ElementHandle::find_by_element_id(&app, "FacetChips::row").any(|r| {
                (r.absolute_position().y - y).abs() < 1.0 && r.size().width > f.size().width + 10.0
            })
        })
        .expect("a facet row past the panel");
    let unscrolled = rows();
    // Turned sideways by a wheel short of its end.
    let (at, size) = crate::testing::bounds_of(long);
    app.window()
        .dispatch_event(slint::platform::WindowEvent::PointerScrolled {
            position: slint::LogicalPosition::new(
                at.x + size.width / 2.0,
                at.y + size.height / 2.0,
            ),
            delta_x: 0.0,
            delta_y: -40.0,
        });
    let scrolled = rows();
    assert!(
        scrolled
            .iter()
            .zip(&unscrolled)
            .any(|(now, was)| now.1 < was.1 - 1.0),
        "no facet row scrolled sideways: {unscrolled:?} then {scrolled:?}"
    );
    // A row at its end hands the wheel on to the panel, which may have
    // scrolled too: the section is watched from where it is now.
    let before = below.absolute_position().y;
    for done in 2..=6 {
        word(done);
        for tick in 0..=10 {
            assert_eq!(
                below.absolute_position().y,
                before,
                "word {done}: the Compare row moved {} ms after it",
                tick * 16
            );
            i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(16));
            slint::platform::update_timers_and_animations();
        }
        assert_eq!(rows(), scrolled, "word {done}: a facet row's scroll");
    }
    crate::STATE.with(|s| *s.borrow_mut() = None);
    drop(flicks);
    drop(below);
    crate::testing::remove_scratch(state, &dir);
}

/// The folders a test takes for a share: the lane reads under them as a
/// network mount's reads, each under [`NETWORK_LIMIT`].
static NETWORK: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// The limit a test's share reads under: past the set-aside wait, as the
/// editor's 20 s is past its 3 s, so a read asleep sets the pass aside
/// first and stops it after.
pub(super) const NETWORK_LIMIT: Duration = Duration::from_secs(4);

pub(super) fn on_network(path: &Path) -> bool {
    NETWORK
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .any(|d| path.starts_with(d))
}

/// A root on a share for a test: `days` dated folders of three frames
/// each, read by the lane as a network mount until it is dropped.
struct Share {
    root: PathBuf,
}

impl Drop for Share {
    fn drop(&mut self) {
        NETWORK
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|d| *d != self.root);
    }
}

fn share(dir: &Path, days: u16) -> Share {
    let root = dir.join("nas");
    for d in 0..days {
        let day = root.join(format!("2024-05-{:02}", d + 1));
        std::fs::create_dir_all(&day).unwrap();
        for i in 0..3u16 {
            write_frame(&day.join(format!("f{i}.tif")), &R5, d * 10 + i);
        }
    }
    NETWORK.lock().unwrap().push(root.clone());
    Share { root }
}

/// The share's day `d` (from 0), and its frame `i` in it.
fn day_of(root: &Path, d: u16) -> PathBuf {
    root.join(format!("2024-05-{:02}", d + 1))
}

/// Reads of `file` held while the flag returned is set.
fn asleep_at(
    root: &Path,
    file: PathBuf,
) -> (Arc<AtomicBool>, greycard_library::fixture::HeldReads) {
    let asleep = Arc::new(AtomicBool::new(true));
    let a = asleep.clone();
    let held = greycard_library::fixture::hold_reads(
        root,
        Arc::new(move |p: &Path| {
            while a.load(Ordering::SeqCst) && p == file {
                std::thread::sleep(Duration::from_millis(5));
            }
        }),
    );
    (asleep, held)
}

fn indexer_in(dir: &Path, guard: Guard) -> (Indexer, mpsc::Receiver<Told>) {
    let (tx, rx) = mpsc::channel();
    let indexer = Indexer::start_with(
        dir.join("data").join("library.sqlite"),
        move |told| {
            let _ = tx.send(told);
        },
        guard,
    )
    .expect("the indexer starts");
    wait_for(&rx, &|t| matches!(t, Told::Opened(_)));
    (indexer, rx)
}

fn indexed_under(dir: &Path, root: &Path) -> usize {
    let reader = Library::open_read_only(&dir.join("data").join("library.sqlite")).unwrap();
    reader.count_under(root).unwrap()
}

/// Until a read under `root` has been given up on, every word told
/// meanwhile checked by `meanwhile`.
fn until_reads_out(rx: &mpsc::Receiver<Told>, root: &Path, meanwhile: &mut dyn FnMut(Told)) {
    let until = Instant::now() + Duration::from_secs(30);
    while !greycard_library::reads_out(root) {
        assert!(
            Instant::now() < until,
            "a read under {} given up on",
            root.display()
        );
        if let Ok(t) = rx.recv_timeout(Duration::from_millis(20)) {
            meanwhile(t);
        }
    }
}

fn network_guard(answers: Box<dyn Fn(&Path) -> bool + Send>) -> Guard {
    Guard {
        answers,
        wait: SET_ASIDE_WAIT,
        // Past every wait for a word here: a share's pass that took a
        // local disk's wait would time these tests out.
        local_wait: Duration::from_secs(60),
        look_again: LOOK_AGAIN,
        each_file: None,
    }
}

/// A share's pass that goes quiet is set aside after the share's short
/// wait, not a local disk's long one.
#[test]
fn a_quiet_share_takes_the_shares_wait() {
    let dir = scratch("quiet-share");
    let nas = share(&dir, 1);
    let released = Arc::new(AtomicBool::new(false));
    let let_go = released.clone();
    let under = nas.root.clone();
    let guard = Guard {
        each_file: Some(Arc::new(move |file: &Path| {
            while file.starts_with(&under) && !let_go.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
        })),
        ..network_guard(Box::new(|_| true))
    };
    let (indexer, rx) = indexer_in(&dir, guard);
    let begun = Instant::now();
    indexer.roots(vec![nas.root.clone()]);
    match wait_for(&rx, &|t| {
        matches!(t, Told::Skipped { .. } | Told::Background { .. })
    }) {
        Told::Skipped { root, .. } => assert_eq!(root, nas.root),
        other => panic!("{other:?}"),
    }
    assert!(
        begun.elapsed() < Duration::from_secs(30),
        "{:?}",
        begun.elapsed()
    );
    released.store(true, Ordering::SeqCst);
    wait_for(&rx, &|t| matches!(t, Told::Background { .. }));
    indexer.stop(Duration::from_secs(20));
    drop(nas);
    crate::testing::remove_dir_retry(&dir);
}

/// A background folder pass stopped for a save says the rows its batches
/// wrote before the stop: taken up again it starts over and finds them
/// unchanged, so its final report would leave the roots' counts and the
/// tree as they were.
#[test]
fn a_pass_stopped_for_a_save_says_the_rows_it_placed() {
    let dir = scratch("stopped-placed");
    let folder = dir.join("shoot");
    std::fs::create_dir_all(&folder).unwrap();
    for i in 0..12u16 {
        write_frame(&folder.join(format!("f{i:02}.tif")), &R5, i);
    }
    let (reached, at) = mpsc::channel();
    let reached = Mutex::new(Some(reached));
    let asked = Arc::new(AtomicBool::new(false));
    let saved = asked.clone();
    let hold = folder.join("f04.tif");
    let guard = Guard {
        answers: Box::new(|_| true),
        each_file: Some(Arc::new(move |file: &Path| {
            if file != hold {
                return;
            }
            if let Some(tx) = reached.lock().unwrap().take() {
                let _ = tx.send(());
                while !saved.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                // Past the batch's second, so the batch is written here
                // and the save is heard between it and the next.
                std::thread::sleep(Duration::from_millis(1200));
            }
        })),
        ..Guard::default()
    };
    let (indexer, rx) = indexer_in(&dir, guard);
    indexer
        .asker()
        .changes(vec![Change::Folder(folder.clone())]);
    at.recv_timeout(Duration::from_secs(20))
        .expect("the pass reaches f04");
    indexer.file(folder.join("f00.tif"));
    asked.store(true, Ordering::SeqCst);
    // Said before the save's row: the rows written before the stop, each
    // once. Words after it are the pass taken up again, whose rows its
    // final report names.
    let mut placed = 0;
    let mut saved = false;
    let added = loop {
        match rx
            .recv_timeout(Duration::from_secs(20))
            .expect("the pass lands")
        {
            Told::BackgroundProgress { placed: p, .. } if !saved => placed += p,
            Told::FilesIndexed(..) => saved = true,
            Told::Background { report, error, .. } => {
                assert_eq!(error, None);
                break report.added;
            }
            _ => {}
        }
    };
    assert!(saved);
    assert!(added < 12, "the pass stopped and was taken up: {added}");
    assert_eq!(
        placed + added,
        12,
        "every row said once: {placed} + {added}"
    );
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// A root on a share, a dozen dated folders under it, one file asleep
/// past the read limit once, as a NAS whose disks spin up is. The pass is
/// set aside and then stopped where it was; with no ask from anybody, it
/// is taken up there once the read comes back, and every frame is indexed,
/// each counted once. The first cut took every folder after the stall for
/// one it could not read, landed a report of the part it had done, and
/// read the rest at no time short of the next launch where no timer
/// passes over shares (issue 231). The root is said not to answer once,
/// though the pass is set aside and stopped more than once on the way.
#[test]
fn a_share_asleep_once_mid_walk_is_indexed_whole_when_it_answers() {
    let dir = scratch("asleep-once");
    let nas = share(&dir, 12);
    let root = nas.root.clone();
    let (asleep, _held) = asleep_at(&root, day_of(&root, 4).join("f1.tif"));
    let (indexer, rx) = indexer_in(&dir, network_guard(Box::new(|_| true)));
    indexer.roots(vec![root.clone()]);
    let mut said_first = 0;
    let mut heard = |t: Told| match t {
        Told::Skipped { first, .. } => said_first += usize::from(first),
        Told::Background { .. } => panic!("landed asleep: {t:?}"),
        _ => {}
    };
    until_reads_out(&rx, &root, &mut heard);
    // Stopped where it was: nothing lands while the read is out.
    let quiet_until = Instant::now() + Duration::from_millis(500);
    while Instant::now() < quiet_until {
        if let Ok(t) = rx.recv_timeout(Duration::from_millis(20)) {
            heard(t);
        }
    }
    let partway = indexed_under(&dir, &root);
    assert!(partway < 36, "{partway} indexed while asleep");
    // Awake: nothing asked, and the rest comes.
    asleep.store(false, Ordering::SeqCst);
    let landed = loop {
        match rx
            .recv_timeout(Duration::from_secs(30))
            .expect("the pass lands")
        {
            Told::Background {
                path,
                launch,
                report,
                error,
                ..
            } => break (path, launch, report, error),
            t => heard(t),
        }
    };
    let (path, launch, report, error) = landed;
    assert_eq!(path, root);
    assert!(!launch, "counted when it was set aside");
    assert_eq!(error, None);
    assert_eq!(report.added, 36, "each frame once: {report:?}");
    assert!(report.errors.is_empty(), "{report:?}");
    assert!(report.unreadable.is_empty(), "{report:?}");
    assert_eq!(report.missing, 0, "{report:?}");
    assert_eq!(said_first, 1, "said once");
    assert_eq!(indexed_under(&dir, &root), 36);
    indexer.stop(Duration::from_secs(20));
    drop(nas);
    crate::testing::remove_dir_retry(&dir);
}

/// The share asleep at launch, its look answered from a cache, and the
/// root's own read past the limit: the launch pass is put by, not
/// dropped, and walks the root once the share answers. The first cut made
/// the walk an error, and the root went unindexed until the next launch.
#[test]
fn a_share_asleep_at_its_first_read_is_walked_when_it_answers() {
    let dir = scratch("asleep-first");
    let nas = share(&dir, 3);
    let root = nas.root.clone();
    let (asleep, _held) = asleep_at(&root, root.clone());
    let (indexer, rx) = indexer_in(&dir, network_guard(Box::new(|_| true)));
    indexer.roots(vec![root.clone()]);
    until_reads_out(&rx, &root, &mut |t| {
        assert!(
            !matches!(t, Told::Background { .. }),
            "landed asleep: {t:?}"
        );
    });
    asleep.store(false, Ordering::SeqCst);
    match wait_for(&rx, &|t| matches!(t, Told::Background { .. })) {
        Told::Background { report, error, .. } => {
            assert_eq!(error, None);
            assert_eq!(report.added, 9, "{report:?}");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(indexed_under(&dir, &root), 9);
    indexer.stop(Duration::from_secs(20));
    drop(nas);
    crate::testing::remove_dir_retry(&dir);
}

/// A watcher's change in a root whose pass is set aside is put by, not
/// dropped, and passed over once that pass is back.
#[test]
fn a_change_behind_a_pass_set_aside_is_passed_over_after_it() {
    let dir = scratch("behind-aside");
    let released = Arc::new(AtomicBool::new(false));
    let let_go = released.clone();
    let hang_under = dir.join("a").join("day").join("y.tif");
    let guard = Guard {
        answers: Box::new(|_| true),
        wait: SET_ASIDE_WAIT,
        local_wait: SET_ASIDE_WAIT,
        look_again: LOOK_AGAIN,
        each_file: Some(Arc::new(move |file: &Path| {
            while file == hang_under && !let_go.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
        })),
    };
    let (a, _b, indexer, rx) = two_roots(&dir, guard);
    wait_for(&rx, &|t| matches!(t, Told::Opened(_)));
    indexer.roots(vec![a.clone()]);
    wait_for(&rx, &|t| matches!(t, Told::Skipped { .. }));
    let day = a.join("day");
    write_frame(&day.join("z.tif"), &A7, 7);
    indexer.asker().changes(vec![Change::Folder(day.clone())]);
    match wait_for(&rx, &|t| matches!(t, Told::Skipped { .. })) {
        Told::Skipped { path, first, .. } => assert!(path == day && !first),
        other => panic!("{other:?}"),
    }
    released.store(true, Ordering::SeqCst);
    let mut landed = Vec::new();
    while landed.len() < 2 {
        if let Told::Background { path, .. } =
            wait_for(&rx, &|t| matches!(t, Told::Background { .. }))
        {
            landed.push(path);
        }
    }
    assert_eq!(landed, vec![a.clone(), day], "the change after the pass");
    assert_eq!(indexed_under(&dir, &a), 3);
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// A share that did not answer its look is looked at again after a while,
/// and passed over once it answers; a local root that did not is looked
/// at again too, and walked (issue 329).
#[test]
fn a_share_that_did_not_answer_its_look_is_looked_at_again() {
    let dir = scratch("look-again");
    let nas = share(&dir, 1);
    let root = nas.root.clone();
    let local = dir.join("usb");
    std::fs::create_dir_all(&local).unwrap();
    let looks = Arc::new(Mutex::new(Vec::<PathBuf>::new()));
    let seen = looks.clone();
    let guard = Guard {
        answers: Box::new(move |r| {
            let mut seen = seen.lock().unwrap();
            seen.push(r.to_path_buf());
            // Each answers its second look.
            seen.iter().filter(|s| *s == r).count() > 1
        }),
        wait: SET_ASIDE_WAIT,
        local_wait: SET_ASIDE_WAIT,
        look_again: Duration::from_millis(300),
        each_file: None,
    };
    let (indexer, rx) = indexer_in(&dir, guard);
    indexer.roots(vec![root.clone(), local.clone()]);
    let mut landed = Vec::new();
    for _ in 0..2 {
        match wait_for(&rx, &|t| matches!(t, Told::Background { .. })) {
            Told::Background {
                path,
                report,
                error,
                ..
            } => {
                assert_eq!(error, None);
                landed.push((path, report.added));
            }
            other => panic!("{other:?}"),
        }
    }
    landed.sort();
    let mut want = vec![(root.clone(), 3), (local.clone(), 0)];
    want.sort();
    assert_eq!(landed, want);
    let looks = looks.lock().unwrap().clone();
    assert_eq!(looks.iter().filter(|r| **r == root).count(), 2, "{looks:?}");
    assert_eq!(
        looks.iter().filter(|r| **r == local).count(),
        2,
        "{looks:?}"
    );
    indexer.stop(Duration::from_secs(20));
    drop(nas);
    crate::testing::remove_dir_retry(&dir);
}

/// The window's own folder pass stopped by a read that went unanswered
/// says what it wrote, and is taken up when the share answers while the
/// window is still there.
#[test]
fn the_windows_folder_pass_on_a_share_asleep_is_taken_up_when_it_answers() {
    let dir = scratch("window-asleep");
    let nas = share(&dir, 1);
    let root = nas.root.clone();
    let day = day_of(&root, 0);
    let (asleep, _held) = asleep_at(&root, day.join("f1.tif"));
    let (indexer, rx) = indexer_in(&dir, network_guard(Box::new(|_| true)));
    indexer.folders(vec![day.clone()], 4);
    let mut said = false;
    until_reads_out(&rx, &root, &mut |t| {
        said |= matches!(
            t,
            Told::Skipped {
                generation: Some(4),
                ..
            }
        );
    });
    assert!(indexed_under(&dir, &day) < 3);
    asleep.store(false, Ordering::SeqCst);
    let until = Instant::now() + Duration::from_secs(30);
    while indexed_under(&dir, &day) < 3 {
        assert!(Instant::now() < until, "taken up");
        if let Ok(t) = rx.recv_timeout(Duration::from_millis(50)) {
            said |= matches!(
                t,
                Told::Skipped {
                    generation: Some(4),
                    ..
                }
            );
        }
    }
    assert!(said, "the stop was said in the filter's line");
    indexer.stop(Duration::from_secs(20));
    drop(nas);
    crate::testing::remove_dir_retry(&dir);
}

/// A root taken out of the library while its pass is set aside on its
/// lane: the pass that comes back is dropped, not put by or taken up over
/// the root gone, and the root added again is looked at and walked anew.
#[test]
fn a_root_taken_out_drops_its_pass_out_and_its_walk() {
    let dir = scratch("taken-out");
    let nas = share(&dir, 4);
    let root = nas.root.clone();
    let (asleep, _held) = asleep_at(&root, day_of(&root, 2).join("f1.tif"));
    let looks = Arc::new(AtomicUsize::new(0));
    let counted = looks.clone();
    let (indexer, rx) = indexer_in(
        &dir,
        network_guard(Box::new(move |_| {
            counted.fetch_add(1, Ordering::SeqCst);
            true
        })),
    );
    indexer.roots(vec![root.clone()]);
    // Set aside: out on its lane, as the root goes.
    wait_for(&rx, &|t| matches!(t, Told::Skipped { .. }));
    indexer.forget_pending_under(root.clone());
    until_reads_out(&rx, &root, &mut |_| {});
    asleep.store(false, Ordering::SeqCst);
    let until = Instant::now() + Duration::from_secs(30);
    while greycard_library::reads_out(&root) {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(20));
    }
    let quiet_until = Instant::now() + Duration::from_millis(1000);
    while Instant::now() < quiet_until {
        if let Ok(t) = rx.recv_timeout(Duration::from_millis(20)) {
            assert!(!matches!(t, Told::Background { .. }), "taken up: {t:?}");
        }
    }
    let partway = indexed_under(&dir, &root);
    assert!(partway < 12, "{partway}");
    let before = looks.load(Ordering::SeqCst);
    indexer.roots(vec![root.clone()]);
    match wait_for(&rx, &|t| matches!(t, Told::Background { .. })) {
        Told::Background { report, .. } => {
            assert_eq!(report.seen(), 12, "walked anew: {report:?}");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(looks.load(Ordering::SeqCst), before + 1, "looked at");
    assert_eq!(indexed_under(&dir, &root), 12);
    indexer.stop(Duration::from_secs(20));
    drop(nas);
    crate::testing::remove_dir_retry(&dir);
}

/// A root taken out, then a root above it added: a change under the one
/// taken out is passed over, the root above covering it now.
#[test]
fn a_root_added_above_one_taken_out_takes_its_changes() {
    let dir = scratch("readd-above");
    let nas = dir.join("nas");
    let photos = nas.join("photos");
    let day = photos.join("day");
    std::fs::create_dir_all(&day).unwrap();
    write_frame(&day.join("x.tif"), &R5, 1);
    let (indexer, rx) = indexer_in(&dir, network_guard(Box::new(|_| true)));
    indexer.forget_pending_under(photos.clone());
    indexer.roots(vec![nas.clone()]);
    match wait_for(&rx, &|t| matches!(t, Told::Background { .. })) {
        Told::Background { path, .. } => assert_eq!(path, nas),
        other => panic!("{other:?}"),
    }
    write_frame(&day.join("y.tif"), &R6, 2);
    indexer.asker().changes(vec![Change::Folder(day.clone())]);
    match wait_for(&rx, &|t| matches!(t, Told::Background { .. })) {
        Told::Background { path, report, .. } => {
            assert_eq!(path, day);
            assert_eq!(report.added, 1, "{report:?}");
        }
        other => panic!("{other:?}"),
    }
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// A timer's tick for a root taken out passes over nothing: it is not a
/// root added again.
#[test]
fn a_tick_for_a_root_taken_out_passes_over_nothing() {
    let dir = scratch("tick-removed");
    let nas = share(&dir, 1);
    let root = nas.root.clone();
    let (indexer, rx) = indexer_in(&dir, network_guard(Box::new(|_| true)));
    indexer.forget_pending_under(root.clone());
    indexer.asker().poll(vec![root.clone()]);
    let quiet_until = Instant::now() + Duration::from_millis(1500);
    while Instant::now() < quiet_until {
        if let Ok(t) = rx.recv_timeout(Duration::from_millis(20)) {
            assert!(
                !matches!(t, Told::Background { .. } | Told::Skipped { .. }),
                "{t:?}"
            );
        }
    }
    assert_eq!(indexed_under(&dir, &root), 0);
    indexer.stop(Duration::from_secs(20));
    drop(nas);
    crate::testing::remove_dir_retry(&dir);
}

/// A share whose mount point goes while its walk is put by (macOS takes
/// `/Volumes/NAS` away with the share): the walk is not taken up without
/// a look, the look finds no root, and nothing under it is marked
/// missing. The root is said not to answer, as one offline is.
#[test]
fn a_share_gone_with_its_mount_point_while_put_by_marks_nothing_missing() {
    let dir = scratch("mount-gone");
    let nas = share(&dir, 3);
    let root = nas.root.clone();
    let (asleep, _held) = asleep_at(&root, root.clone());
    asleep.store(false, Ordering::SeqCst);
    let (indexer, rx) = indexer_in(&dir, network_guard(Box::new(|r: &Path| r.exists())));
    indexer.roots(vec![root.clone()]);
    wait_for(&rx, &|t| matches!(t, Told::Background { .. }));
    assert_eq!(indexed_under(&dir, &root), 9);
    // Asleep at the root's own read, then gone, mount point and all.
    asleep.store(true, Ordering::SeqCst);
    indexer.asker().poll(vec![root.clone()]);
    until_reads_out(&rx, &root, &mut |_| {});
    let away = dir.join("away");
    greycard_core::testing::rename_retry(&root, &away);
    asleep.store(false, Ordering::SeqCst);
    match wait_for(&rx, &|t| {
        matches!(t, Told::Background { .. })
            || matches!(t, Told::Skipped { launch: false, path, .. } if *path == root)
    }) {
        Told::Skipped { .. } => {}
        other => panic!("taken up without a look: {other:?}"),
    }
    let quiet_until = Instant::now() + Duration::from_millis(800);
    while Instant::now() < quiet_until {
        if let Ok(t) = rx.recv_timeout(Duration::from_millis(20)) {
            assert!(!matches!(t, Told::Background { .. }), "{t:?}");
        }
    }
    greycard_core::testing::rename_retry(&away, &root);
    assert_eq!(indexed_under(&dir, &root), 9, "nothing marked missing");
    indexer.stop(Duration::from_secs(20));
    drop(nas);
    crate::testing::remove_dir_retry(&dir);
}

/// The window's folder pass stopped once at a file, landed, and stopped
/// there once again hours later is taken up again both times: a landing
/// clears what was counted, so two spin-ups are two first stops.
#[test]
fn two_stops_at_one_file_apart_give_nothing_up() {
    let dir = scratch("two-spin-ups");
    let nas = share(&dir, 1);
    let root = nas.root.clone();
    let day = day_of(&root, 0);
    let (asleep, _held) = asleep_at(&root, day.join("f1.tif"));
    let (indexer, rx) = indexer_in(&dir, network_guard(Box::new(|_| true)));
    for generation in [4, 5] {
        asleep.store(true, Ordering::SeqCst);
        indexer.folders(vec![day.clone()], generation);
        until_reads_out(&rx, &root, &mut |_| {});
        asleep.store(false, Ordering::SeqCst);
        let until = Instant::now() + Duration::from_secs(30);
        loop {
            assert!(Instant::now() < until, "pass {generation} taken up");
            if let Ok(Told::Indexed {
                generation: g,
                report,
                ..
            }) = rx.recv_timeout(Duration::from_millis(50))
                && g == generation
                && report.seen() == 3
                && report.errors.is_empty()
                && indexed_under(&dir, &day) == 3
            {
                break;
            }
        }
    }
    indexer.stop(Duration::from_secs(20));
    drop(nas);
    crate::testing::remove_dir_retry(&dir);
}

/// A file whose read outlasts the limit every time stops the window's
/// folder pass twice and is then given up: the pass goes on past it and
/// indexes the rest of the folder, never giving up the folder.
#[test]
fn a_file_that_never_answers_gives_up_the_file_not_the_folder() {
    let dir = scratch("bad-file-window");
    let nas = share(&dir, 1);
    let root = nas.root.clone();
    let day = day_of(&root, 0);
    let bad = day.join("f1.tif");
    let _held = greycard_library::fixture::hold_reads(
        &root,
        Arc::new(move |p: &Path| {
            if p == bad {
                std::thread::sleep(NETWORK_LIMIT + Duration::from_millis(300));
            }
        }),
    );
    let (indexer, rx) = indexer_in(&dir, network_guard(Box::new(|_| true)));
    indexer.folders(vec![day.clone()], 7);
    let until = Instant::now() + Duration::from_secs(60);
    while indexed_under(&dir, &day) < 2 {
        assert!(Instant::now() < until, "the rest of the folder indexed");
        let _ = rx.recv_timeout(Duration::from_millis(50));
    }
    assert!(
        indexed_under(&dir, &day) == 2,
        "the file given up, the rest read"
    );
    let until = Instant::now() + Duration::from_secs(10);
    while greycard_library::reads_out(&root) {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(20));
    }
    indexer.stop(Duration::from_secs(20));
    drop(nas);
    crate::testing::remove_dir_retry(&dir);
}

/// The window's folder pass over a share's mount point, stopped, and the
/// mount point gone before the read comes back: the pass is not taken up
/// without a look, and the folder's frames are not marked missing.
#[test]
fn the_windows_pass_over_a_mount_point_gone_marks_nothing_missing() {
    let dir = scratch("window-mount-gone");
    let root = dir.join("nas");
    std::fs::create_dir_all(&root).unwrap();
    for i in 0..3u16 {
        write_frame(&root.join(format!("f{i}.tif")), &R5, i);
    }
    NETWORK.lock().unwrap().push(root.clone());
    let nas = Share { root: root.clone() };
    let (asleep, _held) = asleep_at(&root, root.join("f1.tif"));
    asleep.store(false, Ordering::SeqCst);
    let (indexer, rx) = indexer_in(&dir, network_guard(Box::new(|r: &Path| r.exists())));
    indexer.folders(vec![root.clone()], 3);
    wait_for(&rx, &|t| matches!(t, Told::Indexed { generation: 3, .. }));
    assert_eq!(indexed_under(&dir, &root), 3);
    // Changed, so the next pass reads them; asleep at the second.
    for i in 0..3u16 {
        write_frame(&root.join(format!("f{i}.tif")), &R5, 10 + i);
    }
    asleep.store(true, Ordering::SeqCst);
    indexer.folders(vec![root.clone()], 4);
    until_reads_out(&rx, &root, &mut |_| {});
    let away = dir.join("away");
    greycard_core::testing::rename_retry(&root, &away);
    asleep.store(false, Ordering::SeqCst);
    let until = Instant::now() + Duration::from_secs(10);
    while greycard_library::reads_out(&root) {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(20));
    }
    let quiet_until = Instant::now() + Duration::from_millis(1500);
    while Instant::now() < quiet_until {
        if let Ok(t) = rx.recv_timeout(Duration::from_millis(20)) {
            assert!(
                !matches!(&t, Told::Indexed { report, .. } if report.missing > 0),
                "{t:?}"
            );
        }
    }
    greycard_core::testing::rename_retry(&away, &root);
    assert_eq!(indexed_under(&dir, &root), 3, "nothing marked missing");
    indexer.stop(Duration::from_secs(20));
    drop(nas);
    crate::testing::remove_dir_retry(&dir);
}

/// A share unmounted, its mount point left a bare local folder, which
/// the root's look answers on and the mount table takes for local: the
/// window's folder pass and a watcher's under it mark nothing missing.
/// The window's is told as a share that does not answer; the watcher's
/// lands as an error. Before, both marked their folder's frames missing.
#[test]
fn folder_passes_under_a_bare_mount_point_mark_nothing_missing() {
    let dir = scratch("bare-mount-passes");
    let nas = share(&dir, 2);
    let root = nas.root.clone();
    let mounted = Arc::new(AtomicBool::new(true));
    let (m, on) = (mounted.clone(), root.clone());
    let _devices = greycard_library::fixture::fake_devices(
        &dir,
        Arc::new(move |p: &Path| {
            if m.load(Ordering::SeqCst) && p.starts_with(&on) {
                2
            } else {
                1
            }
        }),
    );
    let (indexer, rx) = indexer_in(&dir, network_guard(Box::new(|r: &Path| r.exists())));
    indexer.roots(vec![root.clone()]);
    wait_for(&rx, &|t| matches!(t, Told::Background { .. }));
    assert_eq!(indexed_under(&dir, &root), 6);
    // Unmounted: no longer a share to the table, the folders away, the
    // mount point a bare folder on its parent's device.
    drop(nas);
    mounted.store(false, Ordering::SeqCst);
    let away = dir.join("away");
    greycard_core::testing::rename_retry(&root, &away);
    std::fs::create_dir_all(&root).unwrap();
    indexer.folders(vec![day_of(&root, 0)], 3);
    let window = match wait_for(&rx, &|t| matches!(t, Told::Indexed { generation: 3, .. })) {
        Told::Indexed { report, error, .. } => (report.missing, error),
        _ => unreachable!(),
    };
    // Said as a share that does not answer, right after.
    let skipped = matches!(
        rx.recv_timeout(Duration::from_secs(5)),
        Ok(Told::Skipped {
            generation: Some(3),
            ..
        })
    );
    indexer
        .asker()
        .changes(vec![Change::Folder(day_of(&root, 1))]);
    let watcher = match wait_for(&rx, &|t| matches!(t, Told::Background { .. })) {
        Told::Background { report, error, .. } => (report.missing, error.is_some()),
        _ => unreachable!(),
    };
    assert_eq!((window, skipped, watcher), ((0, None), true, (0, true)));
    assert_eq!(indexed_under(&dir, &root), 6, "nothing marked missing");
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// A root offline in the window comes back when a pass over it lands,
/// though the pass found nothing new to read the list again for.
#[test]
fn a_pass_that_lands_brings_its_root_back_online() {
    use crate::testing::{state_for, window};
    let dir = scratch("back-online");
    let root = dir.join("archive");
    std::fs::create_dir_all(root.join("day")).unwrap();
    let app = window(0);
    let (state, _worker) = state_for(&app, Vec::new());
    let root = {
        let mut st = state.borrow_mut();
        st.views.library.roots.add(&root).unwrap();
        let root = st.views.library.roots.list()[0].clone();
        st.views.library.offline.insert(root.clone());
        root
    };
    told(
        &app,
        Told::Background {
            path: root.join("day"),
            launch: false,
            report: Report {
                unchanged: 2,
                ..Report::default()
            },
            seconds: 0.1,
            error: None,
        },
    );
    assert!(state.borrow().views.library.offline.is_empty());
    drop(state);
    crate::testing::remove_dir_retry(&dir);
}

/// A watcher's change over the whole root, come while the root's walk is
/// put by, takes that walk up and finishes it; the tick put by for the
/// same walk then has nothing to do and does not walk the root again.
#[test]
fn a_walk_finished_by_a_change_leaves_no_second_walk_behind() {
    let dir = scratch("no-double-walk");
    let nas = share(&dir, 4);
    let root = nas.root.clone();
    let (asleep, _held) = asleep_at(&root, day_of(&root, 2).join("f1.tif"));
    let (indexer, rx) = indexer_in(&dir, network_guard(Box::new(|_| true)));
    indexer.roots(vec![root.clone()]);
    until_reads_out(&rx, &root, &mut |_| {});
    std::thread::sleep(Duration::from_millis(500));
    indexer.asker().changes(vec![Change::Tree(root.clone())]);
    std::thread::sleep(Duration::from_millis(300));
    asleep.store(false, Ordering::SeqCst);
    wait_for(&rx, &|t| matches!(t, Told::Background { .. }));
    assert_eq!(indexed_under(&dir, &root), 12);
    let quiet_until = Instant::now() + Duration::from_millis(1500);
    while Instant::now() < quiet_until {
        if let Ok(t) = rx.recv_timeout(Duration::from_millis(20)) {
            assert!(!matches!(t, Told::Background { .. }), "walked again: {t:?}");
        }
    }
    indexer.stop(Duration::from_secs(20));
    drop(nas);
    crate::testing::remove_dir_retry(&dir);
}

/// The guard for a local root's tests: the look `answers`, and a short
/// wait before a root or a walk is tried again.
fn local_guard(answers: Box<dyn Fn(&Path) -> bool + Send>, each_file: Option<EachFile>) -> Guard {
    Guard {
        answers,
        wait: SET_ASIDE_WAIT,
        local_wait: Duration::from_secs(60),
        look_again: Duration::from_millis(300),
        each_file,
    }
}

/// A local root that stops answering in the session (a disk gone across
/// a sleep) is looked at again, walked once it answers, and said back so
/// its watches are asked for again. The first cut dropped its pass, and
/// nothing but a restart walked it again (issue 329).
#[test]
fn a_local_root_that_did_not_answer_is_looked_at_again_and_walked() {
    let dir = scratch("local-look-again");
    let usb = dir.join("usb");
    std::fs::create_dir_all(usb.join("day")).unwrap();
    write_frame(&usb.join("day").join("x.tif"), &R5, 1);
    write_frame(&usb.join("day").join("y.tif"), &R6, 2);
    let looks = Arc::new(AtomicUsize::new(0));
    let counted = looks.clone();
    let guard = local_guard(
        // Away for its first two looks.
        Box::new(move |_| counted.fetch_add(1, Ordering::SeqCst) >= 2),
        None,
    );
    let (indexer, rx) = indexer_in(&dir, guard);
    indexer.roots(vec![usb.clone()]);
    match wait_for(&rx, &|t| matches!(t, Told::Skipped { .. })) {
        Told::Skipped { first, launch, .. } => assert!(first && launch),
        other => panic!("{other:?}"),
    }
    match wait_for(&rx, &|t| matches!(t, Told::Background { .. })) {
        Told::Background {
            path,
            report,
            error,
            launch,
            ..
        } => {
            assert_eq!((path, error, launch), (usb.clone(), None, false));
            assert_eq!(report.added, 2, "{report:?}");
        }
        other => panic!("{other:?}"),
    }
    match wait_for(&rx, &|t| matches!(t, Told::Back(_))) {
        Told::Back(root) => assert_eq!(root, usb),
        other => panic!("{other:?}"),
    }
    assert_eq!(looks.load(Ordering::SeqCst), 3, "a look a wait");
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// A walk over a local root that drops mid-walk (its folders listed, then
/// gone with the root) is walked again once the root answers, indexes
/// what it missed, and is said back. The look answers only while the
/// root is there, so the walk again waits for the disk however its timer
/// falls.
#[test]
fn a_walk_that_ended_on_errors_that_may_pass_is_walked_again() {
    let dir = scratch("walk-again");
    let usb = dir.join("usb");
    let (a, b) = (usb.join("a"), usb.join("b"));
    std::fs::create_dir_all(&a).unwrap();
    std::fs::create_dir_all(&b).unwrap();
    write_frame(&a.join("x.tif"), &R5, 1);
    write_frame(&b.join("y.tif"), &R6, 2);
    write_frame(&b.join("z.tif"), &A7, 3);
    let away = dir.join("usb-away");
    // What the hook's rename said: a refusal fails the test, not the lane.
    let renamed: Arc<Mutex<Option<std::io::Result<()>>>> = Arc::new(Mutex::new(None));
    let (said, a_files, from, to) = (renamed.clone(), a.clone(), usb.clone(), away.clone());
    let each: EachFile = Arc::new(move |p: &Path| {
        let mut said = said.lock().unwrap_or_else(|e| e.into_inner());
        if p.starts_with(&a_files) && said.is_none() {
            // rename allowed: on the lane's thread, where a retry's panic would hang the test; the refusal is kept and fails it below
            *said = Some(std::fs::rename(&from, &to));
        }
    });
    let there = usb.clone();
    let (indexer, rx) = indexer_in(
        &dir,
        local_guard(Box::new(move |_| there.exists()), Some(each)),
    );
    indexer.roots(vec![usb.clone()]);
    let first = wait_for(&rx, &|t| matches!(t, Told::Background { .. }));
    match &*renamed.lock().unwrap() {
        Some(Ok(())) => {}
        other => panic!("the root was not taken away: {other:?}"),
    }
    match first {
        Told::Background { report, error, .. } => {
            assert_eq!(error, None);
            assert!(report.may_pass.contains(&b), "{report:?}");
        }
        other => panic!("{other:?}"),
    }
    // The disk is back.
    greycard_core::testing::rename_retry(&away, &usb);
    let until = Instant::now() + Duration::from_secs(30);
    let mut back = false;
    while !(back && indexed_under(&dir, &usb) == 3) {
        assert!(Instant::now() < until, "walked again");
        if let Ok(t) = rx.recv_timeout(Duration::from_millis(50)) {
            back |= matches!(&t, Told::Back(root) if *root == usb);
        }
    }
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// A folder locked (permission denied) is not a disk waking: the walk
/// that could not read it is not walked again for it.
#[cfg(unix)]
#[test]
fn a_locked_folder_is_not_walked_again() {
    use std::os::unix::fs::PermissionsExt;
    let dir = scratch("locked-not-again");
    let usb = dir.join("usb");
    let (locked, open) = (usb.join("a-locked"), usb.join("b-open"));
    std::fs::create_dir_all(&locked).unwrap();
    std::fs::create_dir_all(&open).unwrap();
    write_frame(&open.join("y.tif"), &R6, 2);
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read_dir(&locked).is_ok() {
        // Run as root, which reads the folder anyway.
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
        crate::testing::remove_dir_retry(&dir);
        return;
    }
    let (indexer, rx) = indexer_in(&dir, local_guard(Box::new(|_| true), None));
    indexer.roots(vec![usb.clone()]);
    match wait_for(&rx, &|t| matches!(t, Told::Background { .. })) {
        Told::Background { report, .. } => {
            assert_eq!(
                report.unreadable,
                std::slice::from_ref(&locked),
                "{report:?}"
            );
            assert!(report.may_pass.is_empty(), "{report:?}");
        }
        other => panic!("{other:?}"),
    }
    let quiet_until = Instant::now() + Duration::from_millis(1500);
    while Instant::now() < quiet_until {
        if let Ok(t) = rx.recv_timeout(Duration::from_millis(20)) {
            assert!(!matches!(t, Told::Background { .. }), "walked again: {t:?}");
        }
    }
    indexer.stop(Duration::from_secs(20));
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
    crate::testing::remove_dir_retry(&dir);
}

/// A change's pass over a folder below a root that answers, gone before
/// its pass (made and removed at once), is not tried again: the usual
/// failure of a change, not a disk away.
#[test]
fn a_change_below_a_root_that_failed_is_not_tried_again() {
    let dir = scratch("change-gone");
    let usb = dir.join("usb");
    std::fs::create_dir_all(usb.join("day")).unwrap();
    write_frame(&usb.join("day").join("x.tif"), &R5, 1);
    let (indexer, rx) = indexer_in(&dir, local_guard(Box::new(|_| true), None));
    indexer.roots(vec![usb.clone()]);
    wait_for(&rx, &|t| matches!(t, Told::Background { .. }));
    let gone = usb.join("made-and-removed");
    indexer.asker().changes(vec![Change::Tree(gone.clone())]);
    match wait_for(&rx, &|t| matches!(t, Told::Background { .. })) {
        Told::Background { path, error, .. } => {
            assert_eq!(path, gone);
            assert!(error.is_some(), "not there");
        }
        other => panic!("{other:?}"),
    }
    let quiet_until = Instant::now() + Duration::from_millis(1500);
    while Instant::now() < quiet_until {
        if let Ok(t) = rx.recv_timeout(Duration::from_millis(20)) {
            assert!(
                !matches!(t, Told::Background { .. } | Told::Back(_)),
                "tried again: {t:?}"
            );
        }
    }
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// A local root's disk unmounted reads as something else in the mount
/// list (the volume below it, or none it can name). What it was on when
/// it last answered decides: its skipped pass is looked at again as a
/// local root's, walked, and said back.
#[test]
fn a_root_is_taken_for_what_it_was_on_when_it_last_answered() {
    let dir = scratch("remembered-local");
    let usb = dir.join("usb");
    std::fs::create_dir_all(usb.join("day")).unwrap();
    write_frame(&usb.join("day").join("x.tif"), &R5, 1);
    let up = Arc::new(AtomicBool::new(true));
    let looks = up.clone();
    let (indexer, rx) = indexer_in(
        &dir,
        local_guard(Box::new(move |_| looks.load(Ordering::SeqCst)), None),
    );
    indexer.roots(vec![usb.clone()]);
    wait_for(&rx, &|t| matches!(t, Told::Background { .. }));
    // Unmounted: the mount list no longer calls it local.
    up.store(false, Ordering::SeqCst);
    NETWORK.lock().unwrap().push(usb.clone());
    let _unmounted = Share { root: usb.clone() };
    indexer.asker().changes(vec![Change::Tree(usb.clone())]);
    wait_for(&rx, &|t| matches!(t, Told::Skipped { .. }));
    up.store(true, Ordering::SeqCst);
    match wait_for(&rx, &|t| matches!(t, Told::Back(_))) {
        Told::Back(root) => assert_eq!(root, usb),
        other => panic!("{other:?}"),
    }
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// A local root's walks tried again are bounded per root, wherever each
/// fails, each wait twice the last up to ten minutes; only a walk of the
/// root read whole counts again from none.
#[test]
fn walks_tried_again_are_bounded_and_back_off() {
    let mut walks = HashMap::new();
    let mut background = VecDeque::new();
    let mut parked = Vec::new();
    let mut stalls = Stalls::default();
    let mut hung = Hung::default();
    let mut retries = Retries::default();
    let root = PathBuf::from("/usb");
    let mut put = Put {
        walks: &mut walks,
        background: &mut background,
        parked: &mut parked,
        stalls: &mut stalls,
        hung: &mut hung,
        removed: &[],
        retries: &mut retries,
        look_again: LOOK_AGAIN,
    };
    // Each wait as the clock read just after and just before its call
    // would have it: the exact wait lies between, whatever the clock
    // did meanwhile.
    let mut waits = Vec::new();
    for _ in 0..WALK_TRIES + 3 {
        let before = Instant::now();
        walk_again(&mut put, root.clone(), true, false, None);
        let after = Instant::now();
        waits.extend(
            put.parked
                .drain(..)
                .filter_map(|p| p.not_before)
                .map(|t| (t.duration_since(after), t.duration_since(before))),
        );
    }
    let meant = [60, 120, 240, 480, 600].map(Duration::from_secs);
    assert_eq!(waits.len(), meant.len(), "bounded");
    for (&(least, most), wait) in waits.iter().zip(meant) {
        assert!(least <= wait && wait <= most, "{wait:?} in {waits:?}");
    }
    // Given up until the root reads whole; then counted from none.
    walk_again(&mut put, root.clone(), false, true, None);
    walk_again(&mut put, root.clone(), true, false, None);
    walk_again(&mut put, root.clone(), true, false, None);
    assert_eq!(put.parked.len(), 1, "counted again");
    put.parked.clear();
    // A walk below the root read whole is not the root read whole.
    walk_again(&mut put, root.clone(), false, false, None);
    walk_again(&mut put, root.clone(), true, false, None);
    let wait = put.parked[0].not_before.unwrap();
    assert!(wait.saturating_duration_since(Instant::now()) > LOOK_AGAIN * 3);
}

/// What `pass_back` tells for a walk of local root `root` that landed
/// with `report`, the root away before it when `away`; and what it put
/// by.
fn landed(root: &Path, away: bool, report: Report) -> (Vec<Told>, Vec<Parked>) {
    let mut walks = HashMap::new();
    let mut background = VecDeque::new();
    let mut parked = Vec::new();
    let mut stalls = Stalls::default();
    let mut hung = Hung::default();
    let mut retries = Retries::default();
    retries.local.insert(root.to_path_buf(), true);
    if away {
        retries.away.insert(root.to_path_buf());
    }
    let said = RefCell::new(Vec::new());
    let mut put = Put {
        walks: &mut walks,
        background: &mut background,
        parked: &mut parked,
        stalls: &mut stalls,
        hung: &mut hung,
        removed: &[],
        retries: &mut retries,
        look_again: LOOK_AGAIN,
    };
    pass_back(
        Handed {
            job: Background::Poll(root.to_path_buf()),
            tree: Some(root.to_path_buf()),
            key: root.to_path_buf(),
            started: Instant::now(),
        },
        (Ok(report), None),
        &mut put,
        &|t| said.borrow_mut().push(t),
    );
    (said.into_inner(), parked)
}

/// A root back whose own walk ran to its end is said back, its watches
/// asked for again, though a folder in it still cannot be read: the
/// first cut waited for a walk read whole, which such a root never had.
#[test]
fn a_root_back_with_a_folder_still_failing_is_said_back() {
    let root = PathBuf::from("/usb");
    let failing = Report {
        unreadable: vec![root.join("bad")],
        may_pass: vec![root.join("bad")],
        ..Report::default()
    };
    let (said, parked) = landed(&root, true, failing.clone());
    assert!(
        said.iter()
            .any(|t| matches!(t, Told::Back(r) if *r == root)),
        "{said:?}"
    );
    assert_eq!(parked.len(), 1, "the folder tried again");
    let (said, _) = landed(&root, false, failing);
    assert!(
        !said.iter().any(|t| matches!(t, Told::Back(_))),
        "never away"
    );
}

/// A disk that dropped and came back before the walk ended (its folders
/// indexed before went missing mid-walk, the root reading at the end) has
/// its root walked once more, and is said back then, not now.
#[test]
fn a_disk_back_before_its_walk_ended_is_walked_once_more() {
    let root = PathBuf::from("/usb");
    let dropped = Report {
        unreadable: vec![root.join("day")],
        disk_dropped: true,
        ..Report::default()
    };
    let (said, parked) = landed(&root, false, dropped);
    assert!(!said.iter().any(|t| matches!(t, Told::Back(_))), "{said:?}");
    assert_eq!(parked.len(), 1, "walked once more");
    assert_eq!(parked[0].job, Background::Poll(root.clone()));
    let wait = parked[0].not_before.unwrap();
    assert!(wait.saturating_duration_since(Instant::now()) <= LOOK_AGAIN);
    // That walk, whole: said back.
    let (said, parked) = landed(&root, true, Report::default());
    assert!(said.iter().any(|t| matches!(t, Told::Back(_))), "{said:?}");
    assert!(parked.is_empty());
}

/// A local root said back has its watches asked for again; a root no
/// longer in the library does not.
#[test]
fn a_root_back_has_its_watches_asked_for_again() {
    use crate::testing::{state_for, window};
    let dir = scratch("back-watched");
    let root = dir.join("usb");
    std::fs::create_dir_all(&root).unwrap();
    let app = window(0);
    let (state, _worker) = state_for(&app, Vec::new());
    let root = {
        let mut st = state.borrow_mut();
        st.views.library.roots.add(&root).unwrap();
        st.views.library.roots.list()[0].clone()
    };
    let token = state.borrow().views.library.watch_token;
    told(&app, Told::Back(root.clone()));
    assert_eq!(state.borrow().views.library.watch_token, token + 1);
    told(&app, Told::Back(dir.join("gone")));
    assert_eq!(state.borrow().views.library.watch_token, token + 1);
    crate::testing::remove_scratch(state, &dir);
}

/// A root taken out of the library is not tried again: a change under it
/// that comes after is looked at once, skipped, and dropped. The root's
/// first look is begun before the taking out is sent (a walk still
/// queued goes with its root unlooked at), and held until both asks are
/// sent, so the taking out comes before any look again could be due.
#[test]
fn nothing_retries_a_root_taken_out() {
    let dir = scratch("local-taken-out");
    let usb = dir.join("usb");
    std::fs::create_dir_all(usb.join("day")).unwrap();
    let looks = Arc::new(AtomicUsize::new(0));
    let asked = Arc::new(AtomicBool::new(false));
    let begun = Arc::new(AtomicBool::new(false));
    let (counted, sent, looking) = (looks.clone(), asked.clone(), begun.clone());
    let guard = local_guard(
        Box::new(move |_| {
            looking.store(true, Ordering::SeqCst);
            let until = Instant::now() + Duration::from_secs(20);
            while !sent.load(Ordering::SeqCst) && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(5));
            }
            counted.fetch_add(1, Ordering::SeqCst);
            false
        }),
        None,
    );
    let (indexer, rx) = indexer_in(&dir, guard);
    indexer.roots(vec![usb.clone()]);
    let until = Instant::now() + Duration::from_secs(20);
    while !begun.load(Ordering::SeqCst) {
        assert!(Instant::now() < until, "the root's look begun");
        std::thread::sleep(Duration::from_millis(5));
    }
    indexer.forget_pending_under(usb.clone());
    indexer
        .asker()
        .changes(vec![Change::Folder(usb.join("day"))]);
    asked.store(true, Ordering::SeqCst);
    wait_for(&rx, &|t| matches!(t, Told::Skipped { .. }));
    wait_for(&rx, &|t| matches!(t, Told::Skipped { .. }));
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(looks.load(Ordering::SeqCst), 2, "looked at once a pass");
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// A folder opened before it was a root (an import's destination, the
/// grid on it when the import ended) and then added: the root's pass
/// walks the whole tree, not only the folder the window's pass read.
#[test]
fn a_folder_opened_and_then_added_has_its_subfolders_indexed() {
    let dir = scratch("opened-then-added");
    let dest = dir.join("photos");
    let day = dest.join("day");
    std::fs::create_dir_all(&day).unwrap();
    write_frame(&dest.join("a.tif"), &R5, 1);
    write_frame(&dest.join("b.tif"), &R6, 2);
    write_frame(&day.join("c.tif"), &R5, 3);
    write_frame(&day.join("d.tif"), &A7, 4);
    let (indexer, rx) = indexer_in(&dir, Guard::default());
    indexer.folders(vec![dest.clone()], 1);
    wait_for(&rx, &|t| matches!(t, Told::Indexed { .. }));
    assert_eq!(indexed_under(&dir, &dest), 2);
    indexer.roots(vec![dest.clone()]);
    wait_for(
        &rx,
        &|t| matches!(t, Told::Background { path, launch: true, .. } if *path == dest),
    );
    assert_eq!(indexed_under(&dir, &day), 2, "the subfolder's frames");
    assert_eq!(indexed_under(&dir, &dest), 4);
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}

/// [`a_folder_opened_and_then_added_has_its_subfolders_indexed`] with the
/// passes over each other: the root added while the window's pass over
/// the folder is still reading, and the window asking for its folder
/// again while the root's walk is under way, so the walk stops and is
/// taken up where it stopped.
#[test]
fn a_root_added_under_the_windows_pass_walks_its_whole_tree() {
    let dir = scratch("added-under-pass");
    let dest = dir.join("photos");
    let days = [dest.join("day1"), dest.join("day2")];
    for (i, folder) in [&dest, &days[0], &days[1]].into_iter().enumerate() {
        std::fs::create_dir_all(folder).unwrap();
        for j in 0..6 {
            let seed = (i * 6 + j) as u16 + 1;
            write_frame(&folder.join(format!("f{j}.tif")), &R5, seed);
        }
    }
    // Two holds: the window's pass at its first file, until the root is
    // added; the root's walk at its first file in `day1`, until the
    // window asks for its folder again, which stops the walk before
    // `day2`.
    let (reached, at) = mpsc::channel::<u8>();
    let (release, released) = mpsc::channel::<()>();
    let (reached, released) = (Mutex::new(reached), Mutex::new(released));
    let held = [AtomicBool::new(false), AtomicBool::new(false)];
    let day1 = days[0].clone();
    let guard = Guard {
        each_file: Some(Arc::new(move |file: &Path| {
            let gate = if file.starts_with(&day1) { 1 } else { 0 };
            if !held[gate].swap(true, Ordering::SeqCst) {
                let _ = reached.lock().unwrap().send(gate as u8);
                let _ = released
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(20));
            }
        })),
        ..Guard::default()
    };
    let (indexer, rx) = indexer_in(&dir, guard);
    indexer.folders(vec![dest.clone()], 1);
    assert_eq!(at.recv_timeout(Duration::from_secs(20)), Ok(0));
    indexer.roots(vec![dest.clone()]);
    release.send(()).unwrap();
    assert_eq!(at.recv_timeout(Duration::from_secs(20)), Ok(1));
    indexer.folders(vec![dest.clone()], 2);
    release.send(()).unwrap();
    wait_for(
        &rx,
        &|t| matches!(t, Told::Background { path, launch: true, .. } if *path == dest),
    );
    for day in &days {
        assert_eq!(indexed_under(&dir, day), 6, "{}", day.display());
    }
    assert_eq!(indexed_under(&dir, &dest), 18);
    indexer.stop(Duration::from_secs(20));
    crate::testing::remove_dir_retry(&dir);
}
