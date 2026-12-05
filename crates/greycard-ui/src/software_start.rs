//! A window whose device was refused, started again on the next rung
//! of one launch's ladder (issue 288).
//!
//! Slint's select only looks at the adapters; the window's device and
//! surface are made later, in the event loop, as the window is first
//! shown. A select that comes back on a GPU whose driver then refuses
//! the device (an old Intel on Windows) ends the loop in Slint's error,
//! or in a panic where the surface is refused, and Slint 1.19 cannot
//! select again in the same process. So we start greycard again on the
//! next rung: DX12 on Windows where it lists a GPU and has not been
//! refused, else the software adapter, which greycard finds and makes
//! the device on itself (WARP, lavapipe) and hands Slint whole
//! (`WGPUConfiguration::Manual`). There the window draws in software
//! and the engine's ops run on the CPU.
//!
//! The ladder lives in one launch's chain alone, carried to each start
//! again in [`CHAIN_RUNG`] and [`CHAIN_REFUSED`]; nothing of it is kept.
//! A launch starts where the GPU marker says, as always, and the next
//! launch knows nothing of this one's refusals: a machine whose GPU
//! refuses pays a refused start or two at every launch, and one that
//! met a passing refusal has its GPU back at the next. The GPU marker
//! hears of the refused launch exactly what it would have heard had
//! we not caught it: a refusal that came as the loop's error ends as
//! that error (`gpu_marker::run_ended`), and one that came as a panic
//! is settled as the death it would have been
//! (`gpu_marker::setup_panicked`). A start again writes nothing to it.
//!
//! The start again waits for this process to end before it claims the
//! single instance (`gpu_lost::wait_for_the_last_run`); this process
//! has let its socket and the marker's lock go by then. No start again
//! where the adapter or the backends were asked for by hand, in a run
//! the command line owns (`open_note::scripted`), which fails as
//! before, or on a Mac, whose Metal has no software adapter; at most
//! [`MOST_RESTARTS`] in a chain.
//!
//! [`TEST_FAIL_DEVICE`] makes the window's device fail for a test:
//! `gpu` on the GPU rungs, `all` on the software rung too. It is read
//! in a debug build alone.

use std::ffi::OsString;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use greycard_gpu::wgpu;
use slint::wgpu_30::{WGPUConfiguration, WGPUSettings};

/// The rung a start again is on.
const CHAIN_RUNG: &str = "GREYCARD_CHAIN_RUNG";

/// The rungs refused earlier in the chain, by name, comma separated.
const CHAIN_REFUSED: &str = "GREYCARD_CHAIN_REFUSED";

/// The test switch: `gpu` or `all`.
const TEST_FAIL_DEVICE: &str = "GREYCARD_TEST_FAIL_DEVICE";

/// The variable wgpu, and so Slint, reads for the backends.
const WGPU_BACKEND: &str = "WGPU_BACKEND";

/// The GPU marker's sign beside a `WGPU_BACKEND` a greycard set, so a
/// greycard started from the DX12 rung does not take it as by hand.
const BACKEND_OURS: &str = "GREYCARD_SET_WGPU_BACKEND";

/// Starts again in one chain: the default, DX12, and the software
/// adapter are three rungs, so two.
const MOST_RESTARTS: usize = 2;

/// Whether a refused device starts again here: not on a Mac.
const RESTARTS_HERE: bool = !cfg!(target_vendor = "apple");

/// Slint's error where the window's wgpu setup failed.
const SLINT_INIT_FAILED: &str = "WGPU initialization failed";

/// wgpu's default handler's panic, the one a device error before
/// `gpu_errors::install` makes.
const WGPU_ERROR: &str = "wgpu error: ";

/// A rung of the ladder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Rung {
    /// The backends Slint chooses, or what the GPU marker set.
    Default,
    /// DX12 alone, on a GPU.
    Dx12,
    /// The software adapter.
    Software,
}

impl Rung {
    fn name(self) -> &'static str {
        match self {
            Rung::Default => "default",
            Rung::Dx12 => "dx12",
            Rung::Software => "software",
        }
    }

    fn parse(name: &str) -> Option<Self> {
        match name {
            "default" => Some(Rung::Default),
            "dx12" => Some(Rung::Dx12),
            "software" => Some(Rung::Software),
            _ => None,
        }
    }
}

/// This start's place in its chain.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Chain {
    /// The rung a start again is on; none for a launch.
    rung: Option<Rung>,
    /// The rungs refused before it.
    refused: Vec<Rung>,
}

static CHAIN: Mutex<Option<Chain>> = Mutex::new(None);

/// The window's rendering setup has begun: from here our own handler
/// and our own GPU code run, and a failure is no driver's refusal.
static BEGUN: AtomicBool = AtomicBool::new(false);

/// A panic in femtovg's wgpu setup before the rendering setup began:
/// the surface refused (no configuration the adapter takes).
static SURFACE_PANIC: AtomicBool = AtomicBool::new(false);

/// This start again on the DX12 rung was given `WGPU_BACKEND` by its
/// chain: taken off what it starts in turn.
static BACKEND_SET: AtomicBool = AtomicBool::new(false);

/// The chain the environment `var` reads carries: none without a rung
/// that reads, whatever else is there.
fn chain_in(var: &dyn Fn(&str) -> Option<OsString>) -> Chain {
    let text = |name| var(name).and_then(|v| v.into_string().ok());
    let Some(rung) = text(CHAIN_RUNG).as_deref().and_then(Rung::parse) else {
        return Chain::default();
    };
    Chain {
        rung: Some(rung),
        refused: text(CHAIN_REFUSED)
            .map(|t| t.split(',').filter_map(Rung::parse).collect())
            .unwrap_or_default(),
    }
}

fn chain() -> Chain {
    CHAIN
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .unwrap_or_default()
}

/// The first thing a run does, before any thread: its place in a
/// chain, kept for the run and taken off the environment so nothing we
/// start inherits it.
pub(crate) fn take() {
    let found = chain_in(&|name| std::env::var_os(name));
    // SAFETY: the process's first step, before any thread starts.
    unsafe {
        std::env::remove_var(CHAIN_RUNG);
        std::env::remove_var(CHAIN_REFUSED);
    }
    BACKEND_SET.store(found.rung == Some(Rung::Dx12), Ordering::Relaxed);
    *CHAIN.lock().unwrap_or_else(|e| e.into_inner()) = Some(found);
}

/// A command we start, without what a chain set: its variables, and
/// on the DX12 rung the backend it was given. Our own start again sets
/// its chain's anew after this (`command`).
pub(crate) fn scrub(command: &mut std::process::Command) -> &mut std::process::Command {
    scrub_as(command, BACKEND_SET.load(Ordering::Relaxed))
}

fn scrub_as(command: &mut std::process::Command, backend_set: bool) -> &mut std::process::Command {
    command.env_remove(CHAIN_RUNG).env_remove(CHAIN_REFUSED);
    if backend_set {
        command.env_remove(WGPU_BACKEND).env_remove(BACKEND_OURS);
    }
    command
}

/// Whether this run is a start again in a chain: it leaves the GPU
/// marker alone.
pub(crate) fn is_restart() -> bool {
    chain().rung.is_some()
}

/// Whether this start is on the software rung.
pub(crate) fn software() -> bool {
    chain().rung == Some(Rung::Software)
}

/// First thing in the window's rendering setup, before our error
/// handler is installed or any of our GPU code runs.
pub(crate) fn setup_begun() {
    BEGUN.store(true, Ordering::Relaxed);
}

/// The test switch's value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Inject {
    Gpu,
    All,
}

fn inject_of(value: Option<&str>) -> Option<Inject> {
    match value? {
        "gpu" => Some(Inject::Gpu),
        "all" => Some(Inject::All),
        _ => None,
    }
}

/// Whether the test switch fails the device on a start, `software`
/// where it is on the software rung.
fn fails_here(inject: Option<Inject>, software: bool) -> bool {
    matches!(
        (inject, software),
        (Some(Inject::All), _) | (Some(Inject::Gpu), false)
    )
}

/// `limits` made impossible where `fails`: no adapter has that many
/// bind groups, so the device is refused where a driver's refusal
/// comes.
fn limits_failing(limits: wgpu::Limits, fails: bool) -> wgpu::Limits {
    if fails {
        tracing::warn!("{TEST_FAIL_DEVICE}: the window's device is made to fail");
        wgpu::Limits {
            max_bind_groups: u32::MAX,
            ..limits
        }
    } else {
        limits
    }
}

/// [`limits_failing`] as the test switch has it for this start. Read in
/// a debug build only: a release has no switch.
pub(crate) fn limits_for_test(limits: wgpu::Limits) -> wgpu::Limits {
    #[cfg(debug_assertions)]
    let value = std::env::var(TEST_FAIL_DEVICE).ok();
    #[cfg(not(debug_assertions))]
    let value: Option<String> = None;
    let inject = inject_of(value.as_deref());
    limits_failing(limits, fails_here(inject, software()))
}

/// The one backend the software adapter is on here: WARP on DX12,
/// lavapipe on Vulkan.
fn software_backend() -> wgpu::Backends {
    if cfg!(target_family = "windows") {
        wgpu::Backends::DX12
    } else {
        wgpu::Backends::VULKAN
    }
}

/// The software rung's configuration: the software adapter, and its
/// device made to `settings` as Slint makes one, or why there is none.
/// Called on the window's thread before the select, once.
pub(crate) fn software_config(settings: &WGPUSettings) -> Result<WGPUConfiguration, String> {
    // Slint's check takes a CPU adapter only with its variable set:
    // before the instance, whose drivers may start threads.
    crate::adapter::allow_cpu();
    let limits = limits_for_test(settings.device_required_limits.clone());
    software_device(settings, limits)
}

/// [`software_config`] without the variable, on `limits`.
fn software_device(
    settings: &WGPUSettings,
    limits: wgpu::Limits,
) -> Result<WGPUConfiguration, String> {
    let backends = software_backend();
    let instance = greycard_gpu::instance_on(backends);
    let adapter = pollster::block_on(instance.enumerate_adapters(backends))
        .into_iter()
        .find(|a| a.get_info().device_type == wgpu::DeviceType::Cpu)
        .ok_or_else(crate::adapter::nothing_error)?;
    let info = adapter.get_info();
    tracing::info!(
        "software rung: on {} ({:?}, {:?})",
        info.name,
        info.backend,
        info.device_type
    );
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: settings.device_label.as_deref(),
        required_features: settings.device_required_features
            | (adapter.features() - wgpu::Features::all_experimental_mask()),
        required_limits: limits.using_resolution(adapter.limits()),
        experimental_features: settings.device_experimental_features,
        memory_hints: settings.device_memory_hints.clone(),
        trace: wgpu::Trace::default(),
    }))
    .map_err(|e| format!("the software adapter's device: {e}"))?;
    Ok(WGPUConfiguration::Manual {
        instance,
        adapter,
        device,
        queue,
    })
}

/// The panic of an `Option::unwrap` on none, the standard library's.
const UNWRAP_NONE: &str = "called `Option::unwrap()` on a `None` value";

/// Whether a panic at `file` saying `message` is femtovg's surface
/// refused: an unwrap on none in its wgpu setup, where the adapter
/// offers the surface no configuration (`get_default_config`). Its
/// other panics there (the suspended backend's, a canvas's error) are
/// not.
fn surface_refusal(file: &str, message: &str) -> bool {
    let file = file.replace('\\', "/");
    file.contains("i-slint-renderer-femtovg")
        && file.ends_with("/wgpu.rs")
        && message == UNWRAP_NONE
}

/// Before the event loop: a panic hook, beside the log's, that notes
/// femtovg's surface refused before the rendering setup began.
pub(crate) fn watch_surface() {
    if !RESTARTS_HERE {
        return;
    }
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let message = info
            .payload()
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| info.payload().downcast_ref::<String>().map(String::as_str))
            .unwrap_or("");
        if !BEGUN.load(Ordering::Relaxed)
            && info
                .location()
                .is_some_and(|l| surface_refusal(l.file(), message))
        {
            SURFACE_PANIC.store(true, Ordering::Relaxed);
        }
        before(info);
    }));
}

/// Whether an error's text is the window's device or surface refused:
/// Slint's failed wgpu setup, wgpu's default handler's panic, or the
/// surface's ([`survive_with`] words it so).
fn device_failure(text: &str) -> bool {
    text.contains(SLINT_INIT_FAILED)
        || text.starts_with(WGPU_ERROR)
        || text.starts_with(SURFACE_REFUSED)
}

/// How a surface's panic is said as the loop's error.
const SURFACE_REFUSED: &str = "the window's surface was refused: ";

/// Whether a failure now may start again: not on a Mac, not in a run
/// the command line owns, not with the adapter or backends asked for
/// by hand, and only before the rendering setup began.
fn may_count(owned: bool, by_hand: bool, begun: bool) -> bool {
    RESTARTS_HERE && !owned && !by_hand && !begun
}

/// `run`, the window's event loop: a panic of wgpu's own handler, or
/// one in femtovg's surface setup (`surface`), that a start again may
/// follow (`may`) is caught, said, and taken for the loop's error. Any
/// other panic goes on as it was.
fn survive_with(
    run: impl FnOnce() -> Result<(), slint::PlatformError>,
    surface: impl FnOnce() -> bool,
    may: impl FnOnce() -> bool,
) -> Result<(), slint::PlatformError> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)) {
        Ok(ran) => ran,
        Err(payload) => {
            let message = greycard_gpu::panic_message(payload.as_ref());
            let message = message.trim_end();
            let said = if message.starts_with(WGPU_ERROR) {
                message.to_string()
            } else if surface() {
                format!("{SURFACE_REFUSED}{message}")
            } else {
                std::panic::resume_unwind(payload);
            };
            if !may() {
                std::panic::resume_unwind(payload);
            }
            tracing::warn!("the window's setup panicked: {said}");
            // The GPU marker hears the panic as it would have uncaught:
            // a death, its setup line left. Its loop's end is then no
            // news to it.
            crate::gpu_marker::setup_panicked();
            Err(slint::PlatformError::from(said))
        }
    }
}

/// Whether the backends or the adapter were asked for by hand: a
/// `WGPU_BACKEND` the GPU marker did not set, or `adapter::asked`.
pub(crate) fn by_hand(adapter_asked: bool) -> bool {
    adapter_asked
        || (std::env::var_os(WGPU_BACKEND).is_some() && std::env::var_os(BACKEND_OURS).is_none())
}

/// [`survive_with`] for this run.
pub(crate) fn survive_setup(
    run: impl FnOnce() -> Result<(), slint::PlatformError>,
    owned: bool,
    by_hand: bool,
) -> Result<(), slint::PlatformError> {
    survive_with(
        run,
        || SURFACE_PANIC.load(Ordering::Relaxed),
        || may_count(owned, by_hand, BEGUN.load(Ordering::Relaxed)),
    )
}

/// The next rung after `current` was refused, `before` refused earlier
/// in the chain: DX12 on Windows where it lists a GPU (`dx12_listed`,
/// asked only then) and was not refused, else the software adapter
/// where it was not; none past [`MOST_RESTARTS`]. A DX12 pinned by the
/// GPU marker and refused goes straight to the software adapter in
/// this launch: the default is not tried, as the pin says it failed
/// here before, and the next launch reads the marker as always.
fn next_rung(
    current: Rung,
    before: &[Rung],
    windows: bool,
    dx12_listed: impl FnOnce() -> bool,
) -> Option<(Rung, Vec<Rung>)> {
    let mut refused = before.to_vec();
    if !refused.contains(&current) {
        refused.push(current);
    }
    if refused.len() > MOST_RESTARTS {
        return None;
    }
    let next = if windows && !refused.contains(&Rung::Dx12) && dx12_listed() {
        Rung::Dx12
    } else if !refused.contains(&Rung::Software) {
        Rung::Software
    } else {
        return None;
    };
    Some((next, refused))
}

/// Whether DX12 lists a GPU here.
fn dx12_lists_a_gpu() -> bool {
    greycard_gpu::adapters(wgpu::Backends::DX12)
        .iter()
        .any(|i| i.device_type != wgpu::DeviceType::Cpu)
}

/// The rung this start was on: the chain's, else DX12 where the GPU
/// marker set it, else the default.
fn current_rung() -> Rung {
    chain().rung.unwrap_or_else(|| {
        let ours = std::env::var_os(BACKEND_OURS).is_some();
        match std::env::var(WGPU_BACKEND) {
            Ok(b) if ours && b.eq_ignore_ascii_case("dx12") => Rung::Dx12,
            _ => Rung::Default,
        }
    })
}

/// After the event loop: where it ended in the device or surface
/// refused before the rendering setup began, and a start again may
/// follow, the rung to start again on and the chain's refusals so far.
pub(crate) fn refused(
    ran: &Result<(), slint::PlatformError>,
    owned: bool,
    by_hand: bool,
) -> Option<(Rung, Vec<Rung>)> {
    let Err(e) = ran else {
        return None;
    };
    if !may_count(owned, by_hand, BEGUN.load(Ordering::Relaxed)) || !device_failure(&e.to_string())
    {
        return None;
    }
    let current = current_rung();
    let next = next_rung(
        current,
        &chain().refused,
        cfg!(target_family = "windows"),
        dx12_lists_a_gpu,
    );
    if next.is_none() {
        tracing::error!(
            "the window's device was refused on {}, the last rung left to this launch; \
             greycard ends",
            current.name()
        );
    }
    next
}

/// The arguments and environment of the start again on `rung`.
fn command(
    program: &Path,
    args: &[OsString],
    rung: Rung,
    refused: &[Rung],
) -> std::process::Command {
    let mut command = std::process::Command::new(program);
    command.args(args);
    crate::adapter::scrub(&mut command);
    let refused: Vec<_> = refused.iter().map(|r| r.name()).collect();
    command
        .env(CHAIN_RUNG, rung.name())
        .env(CHAIN_REFUSED, refused.join(","))
        .env(crate::gpu_lost::STARTED_AGAIN, "1")
        .stdin(std::process::Stdio::piped());
    match rung {
        Rung::Dx12 => {
            command.env(WGPU_BACKEND, "dx12").env(BACKEND_OURS, "1");
        }
        Rung::Default | Rung::Software => {}
    }
    command
}

/// The quit's last step after a refusal ([`refused`]): greycard
/// started again on the next rung, the same arguments. True when it
/// was.
pub(crate) fn start_again(next: Option<(Rung, Vec<Rung>)>) -> bool {
    let Some((rung, refused)) = next else {
        return false;
    };
    let Some(program) = crate::gpu_lost::program() else {
        tracing::warn!("greycard not started again: its own path is not known");
        return false;
    };
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    match command(&program, &args, rung, &refused).spawn() {
        Ok(mut child) => {
            // Our end of its input, open until this process ends: the
            // start's sign that we are gone.
            std::mem::forget(child.stdin.take());
            tracing::warn!(
                "the window's device was refused on {}; greycard started again on {} as {} \
                 (pid {})",
                refused.last().map_or("", |r| r.name()),
                rung.name(),
                program.display(),
                child.id()
            );
            true
        }
        Err(e) => {
            tracing::warn!("greycard not started again: {e}");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Rung::{Default, Dx12, Software};

    /// The chain's table: each rung refused, on Windows with DX12
    /// listing a GPU and without, and elsewhere.
    #[test]
    fn the_chain_climbs_down_one_rung_at_a_time() {
        let next = |current, before: &[Rung], windows, listed| {
            next_rung(current, before, windows, || listed)
        };
        // Windows, DX12 listing a GPU.
        assert_eq!(next(Default, &[], true, true), Some((Dx12, vec![Default])));
        assert_eq!(
            next(Dx12, &[Default], true, true),
            Some((Software, vec![Default, Dx12]))
        );
        assert_eq!(next(Software, &[Default, Dx12], true, true), None);
        // A pinned DX12 refused: the software adapter.
        assert_eq!(next(Dx12, &[], true, true), Some((Software, vec![Dx12])));
        assert_eq!(next(Software, &[Dx12], true, true), None);
        // Windows with no GPU on DX12, and elsewhere: software next.
        for (windows, listed) in [(true, false), (false, true), (false, false)] {
            assert_eq!(
                next(Default, &[], windows, listed),
                Some((Software, vec![Default])),
                "{windows} {listed}"
            );
            assert_eq!(next(Software, &[Default], windows, listed), None);
        }
        // Never more than two starts again, whatever the chain says.
        assert_eq!(next(Software, &[Default, Dx12, Software], true, true), None);
    }

    /// DX12 is listed only when it would be the next rung.
    #[test]
    fn dx12_is_asked_for_only_on_windows_and_once() {
        let asked = std::cell::Cell::new(false);
        let _ = next_rung(Default, &[], false, || {
            asked.set(true);
            true
        });
        assert!(!asked.get());
        let _ = next_rung(Dx12, &[], true, || {
            asked.set(true);
            true
        });
        assert!(!asked.get(), "DX12 itself refused");
    }

    #[test]
    fn only_a_launch_of_ours_before_the_setup_counts() {
        assert_eq!(may_count(false, false, false), RESTARTS_HERE);
        assert!(!may_count(true, false, false), "owned by the command line");
        assert!(!may_count(false, true, false), "asked for by hand");
        assert!(!may_count(false, false, true), "the setup began");
    }

    #[test]
    fn the_test_switch_fails_the_gpu_rungs_or_all() {
        assert_eq!(inject_of(Some("gpu")), Some(Inject::Gpu));
        assert_eq!(inject_of(Some("all")), Some(Inject::All));
        assert_eq!(inject_of(Some("1")), None);
        assert_eq!(inject_of(None), None);
        assert!(fails_here(Some(Inject::Gpu), false));
        assert!(!fails_here(Some(Inject::Gpu), true));
        assert!(fails_here(Some(Inject::All), true));
        assert!(!fails_here(None, false));
        let limits = wgpu::Limits::default();
        assert_eq!(
            limits_failing(limits.clone(), true).max_bind_groups,
            u32::MAX
        );
        assert_eq!(limits_failing(limits.clone(), false), limits);
    }

    /// The start again carries its rung, the chain's refusals, and the
    /// wait, the same arguments; the chain reads back from what it
    /// sets, and DX12 comes with the marker's sign that it is ours.
    #[test]
    fn the_start_again_carries_the_chain() {
        let args = ["/no/such/IMG_1.CR3", "--grid"].map(OsString::from);
        for (rung, refused) in [(Dx12, vec![Default]), (Software, vec![Default, Dx12])] {
            let c = command(Path::new("/no/such/greycard"), &args, rung, &refused);
            let env = |name: &str| {
                c.get_envs()
                    .find(|(k, _)| *k == name)
                    .and_then(|(_, v)| v.map(OsString::from))
            };
            assert_eq!(
                chain_in(&env),
                Chain {
                    rung: Some(rung),
                    refused
                }
            );
            assert_eq!(
                env(crate::gpu_lost::STARTED_AGAIN).as_deref(),
                Some("1".as_ref())
            );
            assert_eq!(env(WGPU_BACKEND).is_some(), rung == Dx12);
            assert_eq!(env(BACKEND_OURS).is_some(), rung == Dx12);
            assert_eq!(
                c.get_args().collect::<Vec<_>>(),
                args.iter().collect::<Vec<_>>()
            );
        }
        // A launch carries nothing.
        assert_eq!(chain_in(&|_| None), Chain::default());
    }

    #[test]
    fn slints_wgpus_and_the_surfaces_refusals_and_nothing_else() {
        assert!(device_failure(
            "WGPU initialization failed: Failed to create device: Limit 'max_bind_groups'"
        ));
        assert!(device_failure("wgpu error: Validation Error"));
        assert!(device_failure(
            "the window's surface was refused: called `Option::unwrap()` on a `None` value"
        ));
        assert!(!device_failure("Error creating native window"));
        assert!(!device_failure("the compositor went away"));
    }

    /// femtovg's unwrap on the surface's missing configuration is the
    /// surface refused; its suspended backend's panic, its canvas's
    /// error, and an unwrap anywhere else are not.
    #[test]
    fn only_femtovgs_surface_unwrap_is_the_surface_refused() {
        let femtovg = "/home/x/vendor/i-slint-renderer-femtovg/wgpu.rs";
        assert!(surface_refusal(femtovg, UNWRAP_NONE));
        assert!(surface_refusal(
            "C:\\a\\vendor\\i-slint-renderer-femtovg\\wgpu.rs",
            UNWRAP_NONE
        ));
        assert!(!surface_refusal(
            femtovg,
            "Suspended backend not supported for WgpuTextureBackend (requires device/queue)"
        ));
        assert!(!surface_refusal(
            femtovg,
            "called `Result::unwrap()` on an `Err` value: ()"
        ));
        assert!(!surface_refusal(
            "/home/x/vendor/i-slint-renderer-femtovg/itemrenderer.rs",
            UNWRAP_NONE
        ));
        assert!(!surface_refusal(
            "crates/greycard-ui/src/panel/startup.rs",
            UNWRAP_NONE
        ));
        // The text is the standard library's own.
        let none = std::hint::black_box(None::<()>);
        let message = std::panic::catch_unwind(|| none.unwrap())
            .map_err(|p| greycard_gpu::panic_message(p.as_ref()))
            .expect_err("an unwrap on none panics");
        assert_eq!(message, UNWRAP_NONE);
    }

    /// A stray or garbled chain is no chain, and what a chain set is
    /// taken off every command we start; the DX12 rung's backend too.
    #[test]
    fn a_garbled_chain_is_none_and_the_chain_is_scrubbed() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |name: &str| {
                pairs
                    .iter()
                    .find(|(k, _)| *k == name)
                    .map(|(_, v)| OsString::from(v))
            }
        };
        assert_eq!(
            chain_in(&env(&[(CHAIN_REFUSED, "default")])),
            Chain::default()
        );
        assert_eq!(
            chain_in(&env(&[(CHAIN_RUNG, "metal"), (CHAIN_REFUSED, "default")])),
            Chain::default()
        );
        assert_eq!(
            chain_in(&env(&[
                (CHAIN_RUNG, "software"),
                (CHAIN_REFUSED, "x,default")
            ])),
            Chain {
                rung: Some(Software),
                refused: vec![Default]
            }
        );
        let removed = |c: &std::process::Command, name: &str| {
            c.get_envs().any(|(k, v)| k == name && v.is_none())
        };
        for backend_set in [false, true] {
            let mut c = std::process::Command::new("true");
            scrub_as(&mut c, backend_set);
            assert!(removed(&c, CHAIN_RUNG) && removed(&c, CHAIN_REFUSED));
            assert_eq!(removed(&c, WGPU_BACKEND), backend_set);
            assert_eq!(removed(&c, BACKEND_OURS), backend_set);
        }
    }

    /// wgpu's own panic, or femtovg's surface's, before the setup began
    /// is the loop's error; any other panic, or one where no start
    /// again may follow, goes on.
    #[test]
    fn only_a_device_or_surface_panic_is_caught() {
        type Run = Box<dyn FnOnce() -> Result<(), slint::PlatformError>>;
        let device = || -> Run { Box::new(|| panic!("wgpu error: Validation Error\n")) };
        let other = || -> Run { Box::new(|| panic!("a timer of ours")) };
        let caught = survive_with(device(), || false, || true);
        assert!(
            caught
                .as_ref()
                .is_err_and(|e| device_failure(&e.to_string())),
            "{caught:?}"
        );
        let surface = survive_with(other(), || true, || true);
        assert!(
            surface
                .as_ref()
                .is_err_and(|e| e.to_string().starts_with(SURFACE_REFUSED)),
            "{surface:?}"
        );
        for (run, surface, may) in [
            (other(), false, true),
            (device(), false, false),
            (other(), true, false),
        ] {
            let went_on = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                survive_with(run, || surface, || may)
            }));
            assert!(went_on.is_err(), "surface {surface}, may {may}");
        }
        assert!(survive_with(|| Ok(()), || false, || true).is_ok());
    }

    /// A device on the software adapter with no handler of ours, made
    /// to err: wgpu's own default handler panics, and its text is the
    /// one we take. A wgpu that changes it fails here. Under lavapipe
    /// (`GREYCARD_REQUIRE_GPU`); no variable is read. Not on a Mac,
    /// whose Metal has no software adapter and which never starts again.
    #[cfg(not(target_vendor = "apple"))]
    #[test]
    fn wgpus_own_panic_is_the_one_we_take() {
        // CI sets it empty where there is no software adapter.
        if std::env::var_os("GREYCARD_REQUIRE_GPU").is_none_or(|v| v.is_empty()) {
            eprintln!("skipped: no GREYCARD_REQUIRE_GPU");
            return;
        }
        let backends = software_backend();
        let instance = greycard_gpu::instance_on(backends);
        let adapter = pollster::block_on(instance.enumerate_adapters(backends))
            .into_iter()
            .find(|a| a.get_info().device_type == wgpu::DeviceType::Cpu)
            .expect("the software adapter under GREYCARD_REQUIRE_GPU");
        let (device, _queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
                .expect("a device");
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            // A texture with no size: a validation error.
            let _texture = device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d {
                    width: 0,
                    height: 0,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
        }));
        let payload = panicked.expect_err("wgpu's default handler panics");
        let message = greycard_gpu::panic_message(payload.as_ref());
        assert!(device_failure(&message), "{message}");
        let caught = survive_with(|| std::panic::resume_unwind(payload), || false, || true);
        assert!(caught.is_err());
    }

    /// The software rung's device: made, and refused under the switch's
    /// `all` as the failure it stands in for is. Under lavapipe. Not on
    /// a Mac, which has no software rung.
    #[cfg(not(target_vendor = "apple"))]
    #[test]
    fn the_software_device_is_made_and_the_switch_refuses_it() {
        // CI sets it empty where there is no software adapter.
        if std::env::var_os("GREYCARD_REQUIRE_GPU").is_none_or(|v| v.is_empty()) {
            eprintln!("skipped: no GREYCARD_REQUIRE_GPU");
            return;
        }
        let mut settings = WGPUSettings::default();
        settings.device_required_limits = wgpu::Limits {
            max_texture_dimension_2d: 16384,
            ..wgpu::Limits::default()
        };
        for (inject, made) in [(Some(Inject::Gpu), true), (Some(Inject::All), false)] {
            let limits = limits_failing(
                settings.device_required_limits.clone(),
                fails_here(inject, true),
            );
            match software_device(&settings, limits) {
                Ok(WGPUConfiguration::Manual { adapter, .. }) => {
                    assert!(made, "{inject:?}");
                    assert_eq!(adapter.get_info().device_type, wgpu::DeviceType::Cpu);
                }
                Ok(_) => panic!("not a manual configuration"),
                Err(e) => assert!(!made && e.contains("device"), "{inject:?}: {e}"),
            }
        }
    }
}
