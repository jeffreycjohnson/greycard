//! Which of WebGPU and DirectML a removal runs on. The UNet is 5 GB and
//! takes most of ten seconds to open, so the two are not opened one after
//! the other for a race, as the other models are ([`crate::runtime::open`]):
//! each is timed at the removals the user asks for. DirectML runs the
//! first, WebGPU the next one that opens a UNet, and the faster a UNet
//! call every one after it, for as long as the card, its driver, and the
//! build stay as they were. The times go in the same record as the races'
//! (`runtime::record`), under the 25-step UNet at the size: the 4-step one
//! is the same network with other weights.

use std::path::Path;

use super::{Error, Provider, REMOVE, Steps, Store, file, runtime, unet_path};
use crate::directml;
use crate::runtime::record;
use crate::store::HeldRoot;

/// The two, as the record's build names them.
const RACED: [Provider; 2] = [Provider::DirectMl, Provider::WebGpu];

/// What the machine must be able to give for DirectML to open the UNet:
/// about 5 GB of the process's went to it on the RX 9070 XT, beside the
/// card's.
const SYSTEM_ROOM: u64 = 6 << 30;

/// What is on record of a provider and the UNet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Known {
    Nothing,
    Failed,
    /// A UNet call's microseconds.
    Took(u64),
}

/// The provider for the next removal that opens its UNet, by what is
/// known of each. WebGPU's failures are not kept: it is what is left.
fn pick(directml: Known, webgpu: Known) -> Provider {
    match (directml, webgpu) {
        (Known::Failed, _) | (Known::Took(_), Known::Nothing | Known::Failed) => Provider::WebGpu,
        (Known::Took(d), Known::Took(w)) if w < d => Provider::WebGpu,
        _ => Provider::DirectMl,
    }
}

/// The hash the two are on record under for removals at `size`.
fn hash(size: usize) -> &'static str {
    file(&format!("unet-{size}.onnx")).sha256
}

fn known(entries: &[record::Entry], hash: &str, on: Provider, adapter: &str, build: &str) -> Known {
    match record::find(entries, hash, on).filter(|e| record::valid(e, adapter, build)) {
        None => Known::Nothing,
        Some(e) => match (&e.outcome, &e.race) {
            (record::Outcome::Failed { .. }, _) => Known::Failed,
            (record::Outcome::Worked, Some(race)) => Known::Took(race.run_us),
            (record::Outcome::Worked, None) => Known::Nothing,
        },
    }
}

/// Whether DirectML may run a removal here now: this run has it, on a card
/// of its own memory, and the machine has the memory for its copies. What
/// the card has free was asked for WebGPU's peak, and DirectML's is no
/// more one session at a time (6.4 GiB at 1024 to its 7.4).
fn offered() -> bool {
    directml::ready()
        && directml::has_room(0)
        && crate::ram::available().is_some_and(|free| free >= SYSTEM_ROOM)
}

/// The provider a removal at `size` opens its UNet on.
pub(super) fn choose(store: &Store, size: usize) -> Provider {
    if !offered() {
        return Provider::WebGpu;
    }
    let entries = record::read(store.root());
    let build = record::build_fingerprint(&RACED);
    let of = |p: Provider| {
        p.adapter_identity()
            .map(|adapter| known(&entries, hash(size), p, &adapter, &build))
    };
    // One whose card cannot be named has nothing kept of it, and would
    // be tried at every removal.
    let (Some(dml), Some(webgpu)) = (of(Provider::DirectMl), of(Provider::WebGpu)) else {
        return Provider::WebGpu;
    };
    // With no WebGPU in the library there is nothing to time it against.
    let on = if dml != Known::Failed && !directml::has_rival() {
        Provider::DirectMl
    } else {
        pick(dml, webgpu)
    };
    log::info!(
        "remove: the UNet at {size} on {}: a call on record as {dml:?} on DirectML, {webgpu:?} on WebGPU",
        on.name()
    );
    on
}

/// The seconds a UNet call takes, by those of one removal's calls: their
/// median but the first, which compiles; none with fewer than two after it.
fn call_seconds(took: &[f64]) -> Option<f64> {
    let mut rest = took.get(1..)?.to_vec();
    if rest.len() < 2 {
        return None;
    }
    rest.sort_by(f64::total_cmp);
    Some(rest[(rest.len() - 1) / 2])
}

/// A removal's UNet calls on `on` put on record, `took` seconds each,
/// where they are quicker than what is there: a card busy with something
/// else only ever makes them slower.
pub(super) fn timed(root: &HeldRoot, size: usize, on: Provider, took: &[f64]) {
    if !RACED.contains(&on) || !directml::usable() {
        return;
    }
    let Some(seconds) = call_seconds(took) else {
        return;
    };
    let run_us = (seconds * 1e6).round() as u64;
    write(&root.now(), size, on, |before| match before {
        Known::Took(us) if us <= run_us => None,
        _ => Some((
            record::Outcome::Worked,
            Some(record::Race {
                shape: String::new(),
                run_us,
            }),
        )),
    });
}

/// DirectML put on record as failing removals at `size`.
pub(super) fn failed(root: &HeldRoot, size: usize, why: &str) {
    write(&root.now(), size, Provider::DirectMl, |_| {
        Some((
            record::Outcome::Failed {
                reason: why.lines().next().unwrap_or_default().to_string(),
            },
            None,
        ))
    });
}

fn write(
    root: &Path,
    size: usize,
    on: Provider,
    entry: impl FnOnce(Known) -> Option<(record::Outcome, Option<record::Race>)>,
) {
    let Some(adapter) = on.adapter_identity() else {
        return;
    };
    let build = record::build_fingerprint(&RACED);
    let mut entries = record::read(root);
    let before = known(&entries, hash(size), on, &adapter, &build);
    let Some((outcome, race)) = entry(before) else {
        return;
    };
    record::upsert(
        &mut entries,
        record::Entry {
            model: REMOVE.id.to_string(),
            hash: hash(size).to_string(),
            provider: on.name().to_string(),
            adapter,
            build,
            outcome,
            race,
        },
    );
    record::write(root, &entries);
}

/// Whether a removal on DirectML that ended in `e` is run again on
/// WebGPU: not one stopped, short of the card by its caller's word, or
/// without its files.
pub(super) fn runs_again(e: &Error) -> bool {
    matches!(
        e,
        Error::Ort(_) | Error::NoProvider { .. } | Error::Shape(_) | Error::Implausible(_)
    )
}

/// Whether `e` is the model's failing on DirectML, for the record, and not
/// the card's or the machine's memory, or the card gone, which another
/// removal need not meet. An answer that cannot be right may be either, and
/// is held against it once WebGPU's to the same removal is right.
pub(super) fn blamed(e: &Error) -> bool {
    if matches!(e, Error::Implausible(_)) {
        return false;
    }
    let text = e.to_string().to_lowercase();
    // E_OUTOFMEMORY, and DXGI's device removed, hung, and reset.
    let passing = [
        "8007000e", "887a0005", "887a0006", "887a0007", "memory", "alloc",
    ];
    !passing.iter().any(|p| text.contains(p)) && !runtime::says_device_lost(&e.to_string())
}

/// The provider the UNet for `steps` at `size` is held open on, once an
/// open in flight has landed; none where it is not held.
pub(super) fn held(store: &Store, steps: Steps, size: usize) -> Option<Provider> {
    let path = unet_path(store, steps, size);
    let slot = super::unet_slot();
    slot.wait_open(&path, super::OPEN_WAIT);
    slot.read(&path, |unet| unet.provider())
}

#[cfg(test)]
mod tests {
    use super::*;
    use Known::*;
    use Provider::{DirectMl, WebGpu};

    #[test]
    fn each_is_timed_once_and_the_quicker_kept() {
        assert_eq!(pick(Nothing, Nothing), DirectMl);
        assert_eq!(pick(Took(5), Nothing), WebGpu);
        assert_eq!(pick(Nothing, Took(5)), DirectMl);
        assert_eq!(pick(Took(5), Took(6)), DirectMl);
        assert_eq!(pick(Took(6), Took(5)), WebGpu);
        for webgpu in [Nothing, Failed, Took(5)] {
            assert_eq!(pick(Failed, webgpu), WebGpu);
        }
    }

    #[test]
    fn a_calls_time_leaves_out_the_first() {
        assert_eq!(call_seconds(&[]), None);
        assert_eq!(call_seconds(&[9.0, 1.0]), None);
        assert_eq!(call_seconds(&[9.0, 1.0, 2.0]), Some(1.0));
        assert_eq!(call_seconds(&[9.0, 3.0, 1.0, 2.0]), Some(2.0));
    }

    /// The record of one card, driver, and build is not another's.
    #[test]
    fn what_is_known_is_of_this_card_and_build() {
        let mut e = record::test_entry(
            REMOVE.id,
            hash(1024),
            DirectMl,
            "card",
            "build",
            record::Outcome::Worked,
        );
        let of = |e: &record::Entry, adapter, build| {
            known(
                std::slice::from_ref(e),
                hash(1024),
                DirectMl,
                adapter,
                build,
            )
        };
        assert_eq!(of(&e, "card", "build"), Nothing, "worked, but not timed");
        e.race = Some(record::Race {
            shape: String::new(),
            run_us: 7,
        });
        assert_eq!(of(&e, "card", "build"), Took(7));
        assert_eq!(of(&e, "other", "build"), Nothing);
        assert_eq!(of(&e, "card", "other"), Nothing);
        e.outcome = record::Outcome::Failed { reason: "x".into() };
        assert_eq!(of(&e, "card", "build"), Failed);
        assert_ne!(hash(512), hash(1024));
    }

    #[test]
    fn a_shortage_is_run_again_and_not_held_against_directml() {
        let no = |tried: &str| Error::NoProvider {
            model: "unet".into(),
            tried: tried.into(),
        };
        assert!(runs_again(&no("DirectML: 8007000E")) && !blamed(&no("DirectML: 8007000E")));
        assert!(!blamed(&no("DirectML: 887A0005 the device was removed")));
        assert!(!blamed(&Error::Implausible("not finite".into())));
        assert!(blamed(&no("DirectML: 80070057 The parameter is incorrect")));
        assert!(!runs_again(&Error::Stopped) && !runs_again(&Error::Short("x".into())));
    }
}
