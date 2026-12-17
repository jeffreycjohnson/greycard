//! The film in a window's drag: the frame's own print where the device
//! is to make it quickly enough, as every other stage on the device is;
//! the quick print, and the settle after it, everywhere else (no
//! device, no rate known or a slow one, the film's shortage noted, a
//! decline for the card's room, or the device failing part way).
//!
//! lavapipe prints slowly, so a test of the drag's whole print notes a
//! quick rate on the device itself
//! (`Context::note_film_seconds_per_megapixel`) rather than depend on
//! the machine; one of a slow rate notes a slow one.

use super::develop::{Round, develop_round};
use super::seen::Seen;
use super::tests::{aberrated_frame, skipped};
use super::*;
use crate::film::tests::{Noted, Print, take_prints};
use crate::stages::Stage;
use crate::walk::{Hold, NoHold};

/// Large enough that a fit view's quick print is under half the frame
/// on a side (`film::quick`).
const W: usize = 1200;
const H: usize = 800;

/// A rate well within the drag's budget at this frame's size, seconds
/// a megapixel; and one well past it.
const FAST: f64 = 0.01;
const SLOW: f64 = 10.0;

const FIT: Seen = Seen {
    rect: [0.0, 0.0, 1.0, 1.0],
    zoom: 0.25,
};

/// One round of `edit` on the frame kept `base`, delivering nothing.
fn go(
    input: &Input,
    edit: &Edit,
    base: &mut Option<FrameKept>,
    gpu: &mut Option<greycard_gpu::Context>,
    round: &mut Round,
    hold: &dyn Hold,
) -> Outcome {
    let deliver: Deliver = Arc::new(|_| {});
    develop_round(
        input,
        edit,
        0,
        1,
        base,
        &mut Ai::new(),
        (None, None),
        gpu,
        &deliver,
        round,
        hold,
    )
    .0
}

/// An edit with the film on, on greycard-film's made pack, at the
/// film's `exposure`.
fn film_edit(exposure: f32) -> Edit {
    let pack = crate::film::use_made_pack();
    let mut on = Edit::default();
    on.film.enabled = true;
    on.film.negative = crate::film::default_negative(&pack).unwrap();
    on.film.paper = crate::film::default_paper(&pack, &on.film.negative).unwrap();
    on.film.base = Some(-0.5);
    on.film.exposure = exposure;
    on
}

/// The frame, its developed size, and the size a fit view's quick
/// print makes.
fn frame() -> (Input, (usize, usize), (usize, usize)) {
    let input = Input::Raw(Arc::new(aberrated_frame(W, H)));
    let full = input.walked().facts(0).full();
    let quick = crate::film::quick(full.0, full.1, FIT.zoom).expect("a quick print");
    (input, full, quick)
}

/// The picture an outcome carries, its bytes: its half floats, or its
/// texture read back.
fn picture(gpu: &Option<greycard_gpu::Context>, outcome: &Outcome) -> Vec<u8> {
    let Outcome::Developed { image, .. } = outcome else {
        panic!("a picture");
    };
    match image {
        Developed::Halves(h) => h
            .pixels
            .iter()
            .flat_map(|p| p.to_bits().to_le_bytes())
            .collect(),
        Developed::Texture(texture) | Developed::Reduced { texture, .. } => gpu
            .as_ref()
            .expect("a device")
            .read_viewport_rows(texture, 0, texture.height())
            .expect("reads back"),
    }
}

/// The frame opened under the film at exposure 0, its prints read off.
fn opened(
    input: &Input,
    gpu: &mut Option<greycard_gpu::Context>,
) -> (Option<FrameKept>, Vec<Noted>) {
    let mut base = None;
    take_prints();
    let mut round = Round::first();
    go(input, &film_edit(0.0), &mut base, gpu, &mut round, &NoHold);
    assert!(round.quick.is_none(), "an open's develop is whole");
    let prints = take_prints();
    if let Some(ctx) = gpu.as_ref()
        && prints.contains(&(Print::OnDevice, input.walked().facts(0).full()))
    {
        assert!(
            ctx.film_seconds_per_megapixel().is_some(),
            "the open's whole print on the device notes its rate"
        );
    }
    (base, prints)
}

/// With a device whose last whole print was quick, a drag of the film
/// prints the frame at its own size on the device, makes no quick print, and asks for no settle: its
/// picture is the one at rest, the whole develop's to the bit, so the
/// drag's end prints nothing again.
#[test]
fn a_drag_prints_the_film_whole_on_the_device() {
    let Some(ctx) = greycard_gpu::Context::own().ok() else {
        skipped("the film's drag on the device");
        return;
    };
    let (input, full, _) = frame();
    let mut gpu = Some(ctx);
    let on_device = vec![(Print::AskedOfDevice, full), (Print::OnDevice, full)];
    // The whole develop of the moved film, from nothing.
    take_prints();
    let whole = go(
        &input,
        &film_edit(0.5),
        &mut None,
        &mut gpu,
        &mut Round::first(),
        &NoHold,
    );
    assert_eq!(take_prints(), on_device);
    let whole = picture(&gpu, &whole);
    // The frame open, then the film moved in a drag at a fit view.
    let (mut base, prints) = opened(&input, &mut gpu);
    assert_eq!(prints, on_device);
    gpu.as_ref().unwrap().note_film_seconds_per_megapixel(FAST);
    let mut round = Round::first_seen(Some(FIT));
    let drag = go(
        &input,
        &film_edit(0.5),
        &mut base,
        &mut gpu,
        &mut round,
        &NoHold,
    );
    assert_eq!(
        take_prints(),
        on_device,
        "the frame's own print, on the device"
    );
    assert!(
        round.quick.is_none(),
        "no settle follows: the drag's is at rest"
    );
    assert!(!round.gave_way);
    assert!(
        picture(&gpu, &drag) == whole,
        "the drag's picture is the whole develop's"
    );
}

/// Without a device the drag makes the quick print on the CPU and asks
/// for the settle, which prints the frame's own, as before.
#[test]
fn a_drag_without_a_device_makes_the_quick_print() {
    let (input, full, quick) = frame();
    let mut gpu = None;
    let (mut base, prints) = opened(&input, &mut gpu);
    assert_eq!(prints, [(Print::OnCpu, full)]);
    let mut round = Round::first_seen(Some(FIT));
    go(
        &input,
        &film_edit(0.5),
        &mut base,
        &mut gpu,
        &mut round,
        &NoHold,
    );
    assert_eq!(take_prints(), [(Print::OnCpu, quick)]);
    assert!(round.quick.is_some(), "the settle follows");
    let mut round = Round::settle();
    go(
        &input,
        &film_edit(0.5),
        &mut base,
        &mut gpu,
        &mut round,
        &NoHold,
    );
    assert_eq!(take_prints(), [(Print::OnCpu, full)]);
    assert!(round.quick.is_none());
}

/// With the film's own shortage noted at the frame's size, the device
/// is not to print it: the drag makes the quick print on the CPU, as
/// before, and the settle follows.
#[test]
fn a_drag_with_the_films_shortage_noted_makes_the_quick_print() {
    let Some(ctx) = greycard_gpu::Context::own().ok() else {
        skipped("the film's shortage in a drag");
        return;
    };
    let (input, full, quick) = frame();
    let mut gpu = Some(ctx);
    let (mut base, prints) = opened(&input, &mut gpu);
    assert_eq!(
        prints,
        [(Print::AskedOfDevice, full), (Print::OnDevice, full)]
    );
    let ctx = gpu.as_ref().unwrap();
    ctx.note_film_seconds_per_megapixel(FAST);
    ctx.hold_shortage();
    ctx.film_short_of_memory(full.0, full.1);
    let mut round = Round::first_seen(Some(FIT));
    go(
        &input,
        &film_edit(0.5),
        &mut base,
        &mut gpu,
        &mut round,
        &NoHold,
    );
    let prints = take_prints();
    assert_eq!(prints.last(), Some(&(Print::OnCpu, quick)), "{prints:?}");
    assert!(
        !prints.iter().any(|(p, _)| *p == Print::OnDevice),
        "{prints:?}"
    );
    assert!(round.quick.is_some(), "the settle follows");
}

/// A hold that loses the device the first time the film asks it
/// whether to give way, and never gives way.
struct LoseDeviceInFilm {
    device: greycard_gpu::wgpu::Device,
    lost: std::cell::Cell<bool>,
}

impl Hold for LoseDeviceInFilm {
    fn give_way_inside(&self, stage: &Stage) -> bool {
        if matches!(stage, Stage::Film(_)) && !self.lost.replace(true) {
            self.device.destroy();
        }
        false
    }
}

/// The device lost while a drag's print of the whole frame is on it:
/// the CPU makes the quick print in its place, not the frame's own
/// (eight seconds at 24 MP), and the settle follows, printing the
/// frame's own.
#[test]
fn a_device_failing_in_a_drags_print_leaves_the_quick_print() {
    let Some(ctx) = greycard_gpu::Context::own().ok() else {
        skipped("the film's device failing in a drag");
        return;
    };
    let (input, full, quick) = frame();
    let mut gpu = Some(ctx);
    let (mut base, _) = opened(&input, &mut gpu);
    gpu.as_ref().unwrap().note_film_seconds_per_megapixel(FAST);
    let hold = LoseDeviceInFilm {
        device: gpu.as_ref().unwrap().device().clone(),
        lost: std::cell::Cell::new(false),
    };
    let mut round = Round::first_seen(Some(FIT)).superseded();
    let drag = go(
        &input,
        &film_edit(0.5),
        &mut base,
        &mut gpu,
        &mut round,
        &hold,
    );
    assert!(hold.lost.get(), "lost in the film");
    assert!(matches!(drag, Outcome::Developed { .. }));
    assert_eq!(
        take_prints(),
        [(Print::AskedOfDevice, full), (Print::OnCpu, quick)],
        "the device asked for the frame's own, the CPU's the quick one"
    );
    assert!(round.quick.is_some(), "the settle follows");
    let mut round = Round::settle();
    go(
        &input,
        &film_edit(0.5),
        &mut base,
        &mut gpu,
        &mut round,
        &NoHold,
    );
    assert_eq!(take_prints(), [(Print::OnCpu, full)]);
    assert!(
        gpu.is_none(),
        "a lost device's context goes, its rate with it"
    );
}

/// A drag on `gpu`'s frame `base` moving the film to exposure 0.5 at a
/// fit view: the round, and the prints it made.
fn drag(
    input: &Input,
    base: &mut Option<FrameKept>,
    gpu: &mut Option<greycard_gpu::Context>,
) -> (Round, Vec<Noted>) {
    take_prints();
    let mut round = Round::first_seen(Some(FIT));
    go(input, &film_edit(0.5), base, gpu, &mut round, &NoHold);
    (round, take_prints())
}

/// The frame opened without the film: nothing printed, so the device
/// knows no rate.
fn opened_plain(input: &Input, gpu: &mut Option<greycard_gpu::Context>) -> Option<FrameKept> {
    let mut base = None;
    go(
        input,
        &Edit::default(),
        &mut base,
        gpu,
        &mut Round::first(),
        &NoHold,
    );
    base
}

/// With no whole print's rate known on the device, a drag makes the
/// quick print, and the settle follows.
#[test]
fn a_drag_with_no_rate_known_makes_the_quick_print() {
    let Some(ctx) = greycard_gpu::Context::own().ok() else {
        skipped("the film's drag with no rate known");
        return;
    };
    let (input, _, quick) = frame();
    let mut gpu = Some(ctx);
    let mut base = opened_plain(&input, &mut gpu);
    assert!(gpu.as_ref().unwrap().film_seconds_per_megapixel().is_none());
    let (round, prints) = drag(&input, &mut base, &mut gpu);
    assert_eq!(
        prints,
        [(Print::AskedOfDevice, quick), (Print::OnDevice, quick)],
        "the quick print"
    );
    assert!(round.quick.is_some(), "the settle follows");
    assert!(
        gpu.as_ref().unwrap().film_seconds_per_megapixel().is_none(),
        "a quick print notes no rate"
    );
}

/// With the device's last whole print slow for this frame, a drag makes
/// the quick print; the settle prints the frame's own on the device and
/// notes its rate, the latest standing.
#[test]
fn a_drag_with_a_slow_rate_makes_the_quick_print_and_settles() {
    let Some(ctx) = greycard_gpu::Context::own().ok() else {
        skipped("the film's drag at a slow rate");
        return;
    };
    let (input, full, quick) = frame();
    let mut gpu = Some(ctx);
    let (mut base, _) = opened(&input, &mut gpu);
    gpu.as_ref().unwrap().note_film_seconds_per_megapixel(SLOW);
    let (round, prints) = drag(&input, &mut base, &mut gpu);
    assert_eq!(
        prints,
        [(Print::AskedOfDevice, quick), (Print::OnDevice, quick)],
        "the quick print"
    );
    assert!(round.quick.is_some(), "the settle follows");
    assert_eq!(
        gpu.as_ref().unwrap().film_seconds_per_megapixel(),
        Some(SLOW)
    );
    let mut round = Round::settle();
    go(
        &input,
        &film_edit(0.5),
        &mut base,
        &mut gpu,
        &mut round,
        &NoHold,
    );
    assert_eq!(
        take_prints(),
        [(Print::AskedOfDevice, full), (Print::OnDevice, full)]
    );
    let rate = gpu.as_ref().unwrap().film_seconds_per_megapixel();
    assert!(
        rate.is_some_and(|r| r != SLOW),
        "the settle's rate stands: {rate:?}"
    );
}

/// A decline for the card's room said at the frame's size: a drag does
/// not plan the device for the whole print, however quick its rate, and
/// makes the quick print.
#[test]
fn a_drag_after_a_room_decline_makes_the_quick_print() {
    let Some(ctx) = greycard_gpu::Context::own().ok() else {
        skipped("the film's drag after a room decline");
        return;
    };
    let (input, full, quick) = frame();
    let mut gpu = Some(ctx);
    let (mut base, _) = opened(&input, &mut gpu);
    let ctx = gpu.as_ref().unwrap();
    ctx.note_film_seconds_per_megapixel(FAST);
    *ctx.film_room_said().lock().unwrap() = Some(full.0 * full.1);
    let (round, prints) = drag(&input, &mut base, &mut gpu);
    assert_eq!(
        prints,
        [(Print::AskedOfDevice, quick), (Print::OnDevice, quick)]
    );
    assert!(round.quick.is_some(), "the settle follows");
    assert_eq!(
        *gpu.as_ref().unwrap().film_room_said().lock().unwrap(),
        Some(full.0 * full.1),
        "a quick print landing says nothing of the whole one's room"
    );
}

/// The card's room found short only in the walk (free when the drag
/// was planned, short when the print asks): the device declines the
/// whole print, the CPU makes the quick one in its place, and the
/// settle follows.
#[test]
fn a_room_decline_in_a_drags_walk_leaves_the_quick_print() {
    let Some(ctx) = greycard_gpu::Context::own().ok() else {
        skipped("the film's room decline in a drag");
        return;
    };
    let (input, full, quick) = frame();
    let mut gpu = Some(ctx);
    let (mut base, _) = opened(&input, &mut gpu);
    gpu.as_ref().unwrap().note_film_seconds_per_megapixel(FAST);
    // The plan's look finds room; the print's two find none.
    crate::ai::set_free_by_test(Some(vec![Some(u64::MAX), Some(0)]));
    let (round, prints) = drag(&input, &mut base, &mut gpu);
    crate::ai::set_free_by_test(None);
    assert_eq!(
        prints,
        [(Print::AskedOfDevice, full), (Print::OnCpu, quick)],
        "the device asked for the frame's own, the CPU's the quick one"
    );
    assert!(round.quick.is_some(), "the settle follows");
    assert!(gpu.is_some(), "a decline keeps the device");
}
