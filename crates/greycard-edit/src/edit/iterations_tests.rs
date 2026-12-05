//! The capture sharpen's iterations: a new edit starts at ten and
//! writes them, a state that leaves them out means twenty, the count
//! every edit started at before. So the count is on the frame, and no
//! state an earlier build wrote reads, shows, or is written back any
//! other way than it was.

use crate::{Edit, Exported, Preset, Section, Sidecar};

const TEN: u32 = 10;
// Said, not taken from `Sharpen::ITERATIONS_LEFT_OUT`: the count earlier
// builds wrote, which no change here may move.
const TWENTY: u32 = 20;

/// A sidecar as a build at schema 10 wrote it for a frame developed
/// there, its sharpen at that build's start: the state leaves the
/// iterations out, and an export is recorded on it.
const OLD: &str = r#"{"floors": {"read": 10, "write": 10}, "current": {"version": 10, "process": 4, "light": {"exposure": 0.5}}, "exported": [{"file": "/out/a.jpg", "at": 1800000000}], "id": "c0ffee"}"#;

fn old() -> Sidecar {
    Sidecar::from_json(OLD, &Edit::default()).unwrap()
}

/// The current state of `s`'s file as written.
fn written_current(s: &Sidecar) -> serde_json::Value {
    let v: serde_json::Value = serde_json::from_str(&s.to_json()).unwrap();
    v["current"].clone()
}

/// A new frame starts at ten and its state says so, so every build,
/// whatever count it starts a frame at, reads ten.
#[test]
fn a_new_frame_starts_at_ten_and_writes_it() {
    let mut s = Sidecar::default();
    assert_eq!(s.current().sharpen.iterations, TEN);
    let mut e = s.current().clone();
    e.light.exposure = 0.5;
    s.record(e);
    let current = written_current(&s);
    assert_eq!(current["sharpen"]["iterations"], TEN);
    assert_eq!(current["version"], 10, "no schema of its own");
    let back = Sidecar::from_json(&s.to_json(), &Edit::default()).unwrap();
    assert_eq!(back.current().sharpen.iterations, TEN);
}

/// A state an earlier build wrote, leaving the count out, reads at
/// twenty here and keeps its bytes, its id, and its export: the export
/// is still of the state shown, and an export made here of it is made
/// of a state an earlier build has under the same id.
#[test]
fn an_old_state_keeps_twenty_its_bytes_and_its_export() {
    let s = old();
    assert_eq!(s.current().sharpen.iterations, TWENTY);
    assert_eq!(s.line.current_exports.len(), 1);
    let id = s.line.current_id.clone();
    let current = written_current(&s);
    assert!(current.get("sharpen").is_none(), "{current}");
    // Written and read again, as the next open does: the same state.
    let back = Sidecar::from_json(&s.to_json(), &Edit::default()).unwrap();
    assert_eq!(back.current().sharpen.iterations, TWENTY);
    assert_eq!(back.line.current_id, id);
    assert_eq!(back.to_json(), s.to_json());
    // An export made here is recorded on that very state.
    let mut s = back;
    let shown = s.current().clone();
    s.record_export(
        &shown,
        Exported {
            file: "/out/b.jpg".into(),
            preset: None,
            at: 1_800_000_100,
            fingerprint: None,
            bytes: None,
            hash: None,
        },
    );
    assert_eq!(s.line.current_id, id);
    assert_eq!(s.line.current_exports.len(), 2);
    assert!(s.line.history.is_empty());
}

/// An old frame edited further, here or by an earlier build, keeps its
/// twenty: the new state is the last with one thing moved, and still
/// leaves the count out.
#[test]
fn an_old_frame_edited_keeps_twenty() {
    let mut s = old();
    let mut e = s.current().clone();
    e.light.exposure = 1.0;
    s.record(e);
    assert_eq!(s.current().sharpen.iterations, TWENTY);
    assert!(written_current(&s).get("sharpen").is_none());
    let back = Sidecar::from_json(&s.to_json(), &Edit::default()).unwrap();
    assert_eq!(back.current().sharpen.iterations, TWENTY);
}

/// A frame a build before 10 recorded anything of keeps its count:
/// a develop, a history, an export, a snapshot, or a step's words. Its
/// twenty, said whole or left out, renders as it did, and is a default
/// still for the edited mark and the history's Original.
#[test]
fn a_frame_from_before_10_keeps_twenty() {
    for file in [
        r#"{"current": {"version": 9, "sharpen": {"iterations": 20}, "light": {"exposure": 0.5}}}"#,
        r#"{"current": {"version": 4, "light": {"exposure": 0.5}}}"#,
        r#"{"current": {"version": 9}, "history": [{"version": 9, "light": {"exposure": 0.5}}]}"#,
        r#"{"current": {"version": 9}, "exported": [{"file": "/out/a.jpg", "at": 1}]}"#,
        r#"{"current": {"version": 9}, "snapshots": [{"name": "s", "taken": 1, "edit": {"version": 9}}]}"#,
        r#"{"current": {"version": 9}, "step": "Paste"}"#,
    ] {
        let s = Sidecar::from_json(file, &Edit::default()).unwrap();
        assert_eq!(s.current().sharpen.iterations, TWENTY, "{file}");
        assert!(s.line.recorded(), "{file}");
    }
    let s = Sidecar::from_json(
        r#"{"current": {"version": 9}, "step": "Paste"}"#,
        &Edit::default(),
    )
    .unwrap();
    assert!(
        Edit::raw_defaults()
            .iter()
            .any(|d| s.current().develops_as(d))
    );
}

/// A frame a build before 10 wrote at its own start, its twenty and
/// nothing else, is one nobody developed (§724), as a frame with no
/// sidecar is: it starts at ten. Said with its version 9, and with
/// none, which reads as 1.
#[test]
fn a_frame_before_10_nobody_developed_starts_at_ten() {
    for file in [r#"{"current": {"version": 9}}"#, r#"{"current": {}}"#] {
        let s = Sidecar::from_json(file, &Edit::default()).unwrap();
        assert!(!s.line.recorded(), "{file}");
        assert_eq!(s.current().sharpen.iterations, TEN, "{file}");
    }
}

/// Ten said before 10 was set (every edit started at twenty then): a
/// develop, kept, and at ten in every build.
#[test]
fn ten_said_before_10_is_a_develop_kept() {
    let s = Sidecar::from_json(
        r#"{"current": {"version": 9, "sharpen": {"iterations": 10}}}"#,
        &Edit::default(),
    )
    .unwrap();
    assert!(s.line.recorded());
    assert_eq!(s.current().sharpen.iterations, TEN);
    let back = Sidecar::from_json(&s.to_json(), &Edit::default()).unwrap();
    assert!(back.line.recorded());
    assert_eq!(written_current(&back)["sharpen"]["iterations"], TEN);
}

/// A preset or a copy carries the count only with the sharpen section:
/// laid on an old frame without it, the frame keeps its twenty; with
/// it, the source's count, written in the preset as it is in a state.
#[test]
fn a_preset_or_a_copy_carries_the_count_with_its_section() {
    let old_edit = old().current().clone();
    let new_edit = Edit::default();
    let light = Preset::from_edit("Light", &new_edit, &[Section::Light]);
    assert_eq!(light.applied(&old_edit).sharpen.iterations, TWENTY);
    let sharpen = Preset::from_edit("Sharpen", &new_edit, &[Section::Sharpen]);
    assert_eq!(sharpen.applied(&old_edit).sharpen.iterations, TEN);
    let back = Preset::from_json(&sharpen.to_json()).unwrap();
    assert_eq!(back.applied(&old_edit).sharpen.iterations, TEN);
    // And the other way: an old frame's copied onto a new one.
    let from_old = Preset::from_edit("Old", &old_edit, &[Section::Sharpen]);
    assert_eq!(from_old.applied(&new_edit).sharpen.iterations, TWENTY);
    let back = Preset::from_json(&from_old.to_json()).unwrap();
    assert_eq!(back.applied(&new_edit).sharpen.iterations, TWENTY);
    let from_old = Preset::from_edit("Old", &old_edit, &[Section::Light]);
    assert_eq!(from_old.applied(&new_edit).sharpen.iterations, TEN);
}

/// A preset an earlier build wrote with the sharpen section and no
/// count carries that build's twenty.
#[test]
fn an_old_preset_with_the_section_and_no_count_carries_twenty() {
    let p = Preset::from_json(
        r#"{"version": 10, "name": "Crisp", "sections": ["sharpen"], "edit": {"sharpen": {"threshold": 0.2}}}"#,
    )
    .unwrap();
    assert_eq!(p.applied(&Edit::default()).sharpen.iterations, TWENTY);
}

/// A virtual copy of an old frame is that frame's state, twenty and
/// all; one made from the defaults is a new edit, at ten.
#[test]
fn a_virtual_copy_of_an_old_frame_keeps_twenty() {
    let mut s = old();
    let id = s.new_version(None, Some("Copy")).unwrap();
    let v = s.version(&id).unwrap();
    assert_eq!(v.line.current().sharpen.iterations, TWENTY);
    let fresh = s
        .new_version_from_original(Edit::default(), Some("Fresh"))
        .unwrap();
    let v = s.version(&fresh).unwrap();
    assert_eq!(v.line.current().sharpen.iterations, TEN);
    let back = Sidecar::from_json(&s.to_json(), &Edit::default()).unwrap();
    assert_eq!(
        back.version(&id).unwrap().line.current().sharpen.iterations,
        TWENTY
    );
    assert_eq!(
        back.version(&fresh)
            .unwrap()
            .line
            .current()
            .sharpen
            .iterations,
        TEN
    );
}

/// The count is a sharpen change in the history, in the words the
/// section's every change has.
#[test]
fn the_count_moved_is_the_sharpen_s_history_line() {
    let old_edit = old().current().clone();
    let mut e = old_edit.clone();
    e.sharpen.iterations = TEN;
    assert_eq!(crate::history::describe(&old_edit, &e, &[]), "Sharpen");
}
