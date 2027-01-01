//! DirectML, for the learned models on Windows on x86-64: offered only
//! where the ONNX Runtime loaded carries the provider, which greycard's
//! own does not. Windows ML's does, and it is the one loaded where
//! Windows has it, with Microsoft's WebGPU plugin beside it for the
//! models that want WebGPU ([`crate::windows_ml`]). To try another
//! library, `GREYCARD_ORT_DYLIB` names it and [`WEBGPU_PLUGIN_VAR`] a
//! plugin.
//!
//! [`crate::runtime::open`] times it against WebGPU, a denoiser on a
//! whole tile and a mask's model on its warm-up input, and keeps the
//! faster, as it times Core ML on a Mac; the race is remembered. The two
//! are on one card, where Core ML and the NPU have memory or a device of
//! their own, so they are opened there one at a time, and DirectML again
//! where it wins.
//!
//! The denoisers, the learned masks' models ([`offer`]) and the
//! generative remove, which is too large to be opened twice for a race
//! and is timed as it is used (`remove::which`). Not LaMa, which fails on
//! DirectML, nor the Depth model, left where it is. A denoiser's session
//! takes any tile, as WebGPU's does, and computes at the file's own fp32,
//! so its answers go under the same key in the disk cache.

use crate::runtime::Provider;

/// The variable that keeps DirectML off when set to anything but `0` or
/// empty: the models run where they ran before.
pub const OFF_VAR: &str = "GREYCARD_DIRECTML_OFF";

/// The variable that names Microsoft's WebGPU plugin
/// (`onnxruntime_providers_webgpu.dll`), for an ONNX Runtime without
/// WebGPU built in.
pub const WEBGPU_PLUGIN_VAR: &str = "GREYCARD_WEBGPU_PLUGIN";

/// Whether [`OFF_VAR`] keeps DirectML off this run.
pub fn off() -> bool {
    crate::runtime::switched_on(std::env::var_os(OFF_VAR).as_deref())
}

/// Whether this build can offer DirectML, the library aside.
pub(crate) const BUILT: bool = cfg!(all(
    feature = "directml",
    webgpu_ep,
    windows,
    target_arch = "x86_64"
));

/// Whether DirectML can be offered this run: this build has it,
/// [`OFF_VAR`] does not keep it off, and the library loaded carries it.
/// Not known before the library is loaded, and then said to be: a disk
/// cache's key is made without loading it, and is the same for DirectML
/// as for WebGPU. A load asks once it is loaded.
pub fn usable() -> bool {
    #[cfg(any(test, feature = "testing"))]
    if let Some(on) = by_test() {
        return on;
    }
    // A machine a test makes up has no DirectML but where it says so.
    #[cfg(any(test, feature = "testing"))]
    if crate::npu::by_test().is_some() {
        return false;
    }
    BUILT && !off() && (!crate::runtime::loaded() || carried())
}

/// [`usable`] with the library loaded, which this loads: for a load.
pub(crate) fn ready() -> bool {
    #[cfg(any(test, feature = "testing"))]
    if let Some(on) = by_test() {
        return on;
    }
    crate::runtime::init().is_ok() && usable()
}

/// Whether the library loaded carries the provider.
#[cfg(all(feature = "directml", windows, target_arch = "x86_64"))]
fn carried() -> bool {
    use ort::ep::ExecutionProvider as _;
    ort::ep::DirectML::default().is_available().unwrap_or(false)
}

#[cfg(not(all(feature = "directml", windows, target_arch = "x86_64")))]
fn carried() -> bool {
    false
}

/// `given` with DirectML just before WebGPU, where it is `usable`:
/// unchanged without WebGPU, which it is raced against, with the NPU or
/// Core ML, whose race with WebGPU it would take the place of, and with
/// CUDA, which opens first and leaves no race to run.
pub(crate) fn before_webgpu(given: &[Provider], usable: bool) -> Vec<Provider> {
    let mut out = given.to_vec();
    let ahead = [
        Provider::Cuda,
        Provider::Npu,
        Provider::CoreMl,
        Provider::DirectMl,
    ];
    if usable
        && !given.iter().any(|p| ahead.contains(p))
        && let Some(at) = given.iter().position(|&p| p == Provider::WebGpu)
    {
        out.insert(at, Provider::DirectMl);
    }
    out
}

/// What a learned mask's model is opened on ([`offer`]).
pub(crate) struct Offer {
    /// The providers it is tried on, DirectML among them where this run
    /// has it, whatever the card has free: the record of outcomes is kept
    /// under them, so a moment's shortage does not race it afresh.
    pub providers: Vec<Provider>,
    /// Those left unopened this once.
    pub skip: Vec<Provider>,
}

/// The providers a model is raced on, of those `given`: DirectML before
/// WebGPU, but left out this once where the card has not `peak` free,
/// what the model takes of it there. Its caller made room for WebGPU's
/// peak alone, and WebGPU is what runs in that room.
pub(crate) fn offer(given: &[Provider], peak: u64) -> Offer {
    let providers = before_webgpu(given, ready());
    let skip = if providers.contains(&Provider::DirectMl) && !has_room(peak) {
        log::info!(
            "DirectML left out: the card has not the {:.1} GiB free the model takes there",
            peak as f64 / (1u64 << 30) as f64
        );
        vec![Provider::DirectMl]
    } else {
        Vec::new()
    };
    Offer { providers, skip }
}

/// Whether a card of its own memory has `peak` free, and a margin.
pub(crate) fn has_room(peak: u64) -> bool {
    #[cfg(any(test, feature = "testing"))]
    if by_test().is_some() {
        return fits(Some(false), FREE_BY_TEST.with(|f| f.get()), peak);
    }
    fits(
        crate::runtime::webgpu_unified(),
        crate::runtime::webgpu_free_memory().map(|(free, _)| free),
        peak,
    )
}

/// [`has_room`], of a GPU sharing the machine's memory (`unified`) and
/// what it has `free`. Not on shared memory, where DirectML's copies in
/// the system's memory come out of the same, nor where either is unknown.
fn fits(unified: Option<bool>, free: Option<u64>, peak: u64) -> bool {
    unified == Some(false)
        && free.is_some_and(|f| f >= peak.saturating_add(crate::remove::CARD_MARGIN))
}

/// `given` without DirectML.
pub(crate) fn without(given: &[Provider]) -> Vec<Provider> {
    given
        .iter()
        .copied()
        .filter(|&p| p != Provider::DirectMl)
        .collect()
}

#[cfg(any(test, feature = "testing"))]
thread_local! {
    static BY_TEST: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    /// What the card of a test's machine has free, for [`has_room`].
    static FREE_BY_TEST: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// What this thread's card has free, as a test has it, where
/// [`set_by_test`] says whether it has DirectML.
#[cfg(test)]
pub(crate) fn set_free_by_test(free: Option<u64>) {
    FREE_BY_TEST.with(|f| f.set(free));
}

/// Whether this thread's machine has DirectML, as a test has it; none
/// for the machine itself.
#[cfg(any(test, feature = "testing"))]
pub fn set_by_test(on: Option<bool>) {
    BY_TEST.with(|b| b.set(on));
}

#[cfg(any(test, feature = "testing"))]
pub(crate) fn by_test() -> Option<bool> {
    BY_TEST.with(|b| b.get())
}

/// What the provider record adds to WebGPU's adapter where WebGPU is the
/// plugin's: the file, its size and its date, so what one plugin failed
/// or was timed at is not held against another, nor against none. `None`
/// where the library has WebGPU built in. Asked once the library is
/// loaded.
#[cfg(webgpu_ep)]
pub(crate) fn webgpu_plugin_identity() -> Option<String> {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        use ort::ep::ExecutionProvider as _;
        if ort::ep::WebGPU::default().is_available().unwrap_or(false) {
            return None;
        }
        Some(plugin_said(webgpu_plugin_library().as_deref()))
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    None
}

/// The plugin [`WEBGPU_PLUGIN_VAR`] names, or the one that goes with
/// Windows ML's runtime where that is what was loaded.
#[cfg(all(webgpu_ep, windows, target_arch = "x86_64"))]
fn webgpu_plugin_library() -> Option<std::path::PathBuf> {
    std::env::var_os(WEBGPU_PLUGIN_VAR)
        .filter(|v| !v.is_empty())
        .map(Into::into)
        .or_else(crate::windows_ml::webgpu)
}

/// [`webgpu_plugin_identity`] of the plugin at `library`.
#[cfg(any(all(webgpu_ep, windows, target_arch = "x86_64"), test))]
fn plugin_said(library: Option<&std::path::Path>) -> String {
    let Some(library) = library else {
        return "no plugin".into();
    };
    let file = std::fs::metadata(library).ok();
    let dated = file
        .as_ref()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());
    format!(
        "plugin {} {} {dated}",
        library.display(),
        file.map_or(0, |m| m.len())
    )
}

/// What an error of the plugin's own begins with: it did not register,
/// or has no device, so no model failed.
const PLUGIN_FAILED: &str = "the WebGPU plugin is not usable";

/// Whether an open failed for the plugin, not for its model: not for the
/// provider record.
pub(crate) fn plugin_failed(error: &str) -> bool {
    error.contains(PLUGIN_FAILED)
}

/// Whether a race against WebGPU can be run at all: it is built in, or
/// its plugin is there and registers, which this has it do. Where not,
/// DirectML runs unraced: a race left for want of room would leave
/// DirectML out for a WebGPU that cannot open. Asked once the library is
/// loaded.
pub(crate) fn has_rival() -> bool {
    #[cfg(any(test, feature = "testing"))]
    if by_test().is_some() {
        return true;
    }
    #[cfg(all(webgpu_ep, windows, target_arch = "x86_64"))]
    {
        use ort::ep::ExecutionProvider as _;
        ort::ep::WebGPU::default().is_available().unwrap_or(false)
            || registered().is_some_and(|r| r.is_ok())
    }
    #[cfg(not(all(webgpu_ep, windows, target_arch = "x86_64")))]
    true
}

/// ONNX Runtime's name for the plugin's provider.
#[cfg(all(webgpu_ep, windows, target_arch = "x86_64"))]
const EP: &str = "WebGpuExecutionProvider";

/// The plugin of [`webgpu_plugin_library`] registered, once a process, or
/// why it would not be; `None` where there is none.
#[cfg(all(webgpu_ep, windows, target_arch = "x86_64"))]
fn registered() -> Option<Result<(), String>> {
    use std::sync::{Mutex, PoisonError};

    /// The registration, made once a process and kept.
    static REGISTERED: Mutex<Option<Result<ort::ep::ExecutionProviderLibrary, String>>> =
        Mutex::new(None);

    let library = webgpu_plugin_library()?;
    let mut held = REGISTERED.lock().unwrap_or_else(PoisonError::into_inner);
    let made = held.get_or_insert_with(|| {
        let made = ort::environment::Environment::current()
            .and_then(|env| env.register_ep_library(EP, &library))
            .map_err(|e| e.to_string());
        match &made {
            Ok(_) => log::info!("{EP} registered from {}", library.display()),
            Err(why) => log::warn!("{EP} would not register from {}: {why}", library.display()),
        }
        made
    });
    Some(made.as_ref().map(|_| ()).map_err(String::clone))
}

/// `builder` on WebGPU through the plugin of [`webgpu_plugin_library`],
/// or `None` where the library has WebGPU built in or there is none.
#[cfg(all(webgpu_ep, windows, target_arch = "x86_64"))]
pub(crate) fn webgpu_plugin(
    builder: &ort::session::builder::SessionBuilder,
) -> Option<ort::Result<ort::session::builder::SessionBuilder>> {
    use ort::ep::ExecutionProvider as _;

    if ort::ep::WebGPU::default().is_available().unwrap_or(false) {
        return None;
    }
    let made = registered()?;
    let open = || {
        if let Err(why) = made {
            return Err(ort::Error::new(format!("{PLUGIN_FAILED}: {why}")));
        }
        let env = ort::environment::Environment::current()?;
        // One device, as the plugin lists each adapter: the one the
        // card's memory is asked of, which is the powerful one, as
        // DirectML's is, but where `WGPU_POWER_PREF` asks for another.
        // No other stands in for one that is known: a tile and a race
        // would be of two cards. Two cards of one model are not told
        // apart.
        let card = crate::runtime::webgpu_device_id();
        let device = env
            .devices()
            .find(|d| {
                let on = d.hardware_device();
                d.ep().is_ok_and(|name| name == EP)
                    && on.ty() == ort::memory::DeviceType::GPU
                    && card.is_none_or(|id| on.id() == id)
            })
            .ok_or_else(|| ort::Error::new(format!("{PLUGIN_FAILED}: it does not list the GPU")))?;
        builder
            .clone()
            .with_devices([device], None)
            .map_err(|e| ort::Error::new(format!("{PLUGIN_FAILED}: {e}")))
    };
    Some(open())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directml_goes_just_before_webgpu_and_nowhere_else() {
        use Provider::*;
        assert_eq!(before_webgpu(&[WebGpu, Cpu], true), [DirectMl, WebGpu, Cpu]);
        for given in [
            vec![Cpu],
            vec![Cuda, WebGpu, Cpu],
            vec![Npu, WebGpu, Cpu],
            vec![CoreMl, WebGpu, Cpu],
            vec![DirectMl, WebGpu, Cpu],
        ] {
            assert_eq!(before_webgpu(&given, true), given);
        }
        assert_eq!(before_webgpu(&[WebGpu, Cpu], false), [WebGpu, Cpu]);
        assert_eq!(without(&[DirectMl, WebGpu, Cpu]), [WebGpu, Cpu]);
        assert!(
            !Provider::all().contains(&DirectMl),
            "each model asks for it"
        );
    }

    /// A card with WebGPU's peak free and not DirectML's keeps to WebGPU,
    /// the record's providers the same.
    #[test]
    fn a_card_short_of_directmls_peak_leaves_it_out_this_once() {
        use Provider::*;
        const GIB: u64 = 1 << 30;
        let given = [WebGpu, Cpu];
        set_by_test(Some(true));
        set_free_by_test(Some(9 * GIB));
        let roomy = offer(&given, 8 * GIB);
        set_free_by_test(Some(8 * GIB));
        let short = offer(&given, 8 * GIB);
        set_by_test(Some(false));
        let without = offer(&given, 8 * GIB);
        set_by_test(None);
        set_free_by_test(None);
        assert_eq!(roomy.providers, [DirectMl, WebGpu, Cpu]);
        assert!(roomy.skip.is_empty());
        assert_eq!(short.providers, roomy.providers);
        assert_eq!(short.skip, [DirectMl]);
        assert_eq!(without.providers, given);
        assert!(without.skip.is_empty());
    }

    #[test]
    fn shared_or_unknown_memory_has_no_room() {
        assert!(fits(Some(false), Some(1 << 40), 1));
        assert!(!fits(Some(true), Some(1 << 40), 1));
        assert!(!fits(None, Some(1 << 40), 1));
        assert!(!fits(Some(false), None, 1));
    }

    /// Another plugin, or one put right, is asked afresh, and a plugin's
    /// own failure is no model's.
    #[test]
    fn a_plugin_is_part_of_what_is_on_record() {
        let dir = std::env::temp_dir().join(format!("greycard-plugin-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.dll");
        let missing = plugin_said(Some(&file));
        std::fs::write(&file, b"one").unwrap();
        let one = plugin_said(Some(&file));
        std::fs::write(&file, b"another").unwrap();
        let another = plugin_said(Some(&file));
        std::fs::remove_dir_all(&dir).unwrap();
        let said = [plugin_said(None), missing, one, another];
        for (i, a) in said.iter().enumerate() {
            assert!(said[i + 1..].iter().all(|b| a != b), "{said:?}");
        }
        assert!(plugin_failed(&format!("{PLUGIN_FAILED}: no such file")));
        assert!(!plugin_failed("Reshape node: the shape is wrong"));
    }
}
