//! Windows ML's shared ONNX Runtime, asked of Windows by name: a
//! prototype, used where Windows has it unless [`VAR`] says not to.
//!
//! Windows ML is installed as packages every program shares, in folders
//! named for their version, so no path to one lasts. Windows 11's dynamic
//! dependencies (`TryCreatePackageDependency`, `AddPackageDependency`)
//! answer with one installed that is new enough, and keep it from being
//! removed while this process has it: the newest, but where another
//! process of this user's holds an older one, that one. Microsoft
//! documents them for programs that are not packages, as greycard is not;
//! it does not document loading the runtime's library through them from
//! Rust.
//!
//! Two packages are wanted, and both or neither: the Windows App Runtime,
//! whose ONNX Runtime has DirectML and no WebGPU, and Microsoft's WebGPU
//! plugin, without which the models DirectML is not offered for would run
//! on the CPU. Where either is missing greycard's own library is used,
//! though `GREYCARD_WEBGPU_PLUGIN` names a plugin: it takes the place of
//! the package's, not of the package.
//!
//! Where the runtime is there and the plugin is not, Windows can install
//! the plugin, through the runtime's own catalog of providers
//! (`catalog`). It is a download, so nothing here starts it: whoever uses
//! this crate asks the user first ([`installable`], [`install`]). It is
//! for the next start, since a process keeps the library it began with.
//! The runtime itself is not installed from here: that takes Microsoft's
//! installer.
//!
//! Where either library is there and will not load, both are put aside for
//! greycard's own ([`crate::runtime`]'s `init`). Not covered: a plugin that
//! loads and then will not register, or has no device for the card, leaves
//! those models on the CPU.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// The variable that keeps greycard on its own library when set to `0`,
/// and Windows from being asked to install anything. In tests it is the
/// other way, off unless set to `1`, so that none depends on what this
/// machine has or has Windows download. `GREYCARD_ORT_DYLIB` comes before
/// it.
pub const VAR: &str = "GREYCARD_WINDOWS_ML";

/// The two libraries, in the packages' folders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Libraries {
    pub runtime: PathBuf,
    pub webgpu: PathBuf,
}

/// Whether Windows' copy is to be used this run, where there is one: for
/// DirectML, which is what it has over greycard's own, so not where that
/// is off or not built, nor where the models are kept on the CPU.
pub(crate) fn wanted() -> bool {
    !ASIDE.load(Ordering::SeqCst)
        && crate::directml::BUILT
        && !crate::directml::off()
        && !crate::runtime::models_on_cpu()
        && wants(
            std::env::var_os(VAR).as_deref(),
            cfg!(any(test, feature = "testing")),
        )
}

/// [`VAR`]'s reading: its value, where it has one, or the default, which
/// is on but in tests.
fn wants(value: Option<&OsStr>, testing: bool) -> bool {
    match value.filter(|v| !v.is_empty()) {
        Some(value) => crate::runtime::switched_on(Some(value)),
        None => !testing,
    }
}

/// Whether Windows' copy was found and would not load, either library.
static ASIDE: AtomicBool = AtomicBool::new(false);

/// Leave Windows' copy out from here on.
pub(crate) fn put_aside() {
    ASIDE.store(true, Ordering::SeqCst);
}

/// A package asked for: its family, the oldest version that will do, and
/// the library in it.
#[cfg_attr(
    not(all(windows, target_arch = "x86_64")),
    allow(dead_code, reason = "asked for on Windows alone")
)]
struct Package {
    family: &'static str,
    /// Major, minor, build, revision.
    least: [u16; 4],
    library: &'static str,
}

/// 2.6.4 is the first seen with ONNX Runtime 1.27, the oldest `ort` takes
/// as it is built here (`api-27`).
#[cfg(any(all(windows, target_arch = "x86_64"), test))]
const RUNTIME: Package = Package {
    family: "Microsoft.WindowsAppRuntime.2_8wekyb3d8bbwe",
    least: [2, 6, 4, 0],
    library: "onnxruntime.dll",
};

/// The version this was tried with.
#[cfg(all(windows, target_arch = "x86_64"))]
const WEBGPU: Package = Package {
    family: "Microsoft.WinML.ONNX.WebGPU.EP.2_8wekyb3d8bbwe",
    least: [0, 6, 0, 0],
    library: r"ExecutionProvider\onnxruntime_providers_webgpu.dll",
};

/// A version as Windows packs it, the major part highest.
#[cfg(any(all(windows, target_arch = "x86_64"), test))]
fn packed(version: [u16; 4]) -> u64 {
    version
        .iter()
        .fold(0, |packed, &part| packed << 16 | u64::from(part))
}

/// What [`find`] found, once a process.
static FOUND: std::sync::OnceLock<Option<Libraries>> = std::sync::OnceLock::new();

/// Windows' copy, added to this process the first time it is asked for
/// and kept until it ends; `None` where it cannot be had, the reason
/// logged.
pub(crate) fn find() -> Option<&'static Libraries> {
    FOUND
        .get_or_init(|| match add() {
            Ok(found) => {
                log::info!(
                    "Windows ML: {} and {}",
                    found.runtime.display(),
                    found.webgpu.display()
                );
                Some(found)
            }
            Err(why) => {
                log::info!("Windows ML cannot be used, so greycard's own ONNX Runtime is: {why}");
                None
            }
        })
        .as_ref()
}

/// The WebGPU plugin that goes with the runtime, where [`find`] was asked
/// and had it: not where a library named by hand came first.
#[cfg(all(webgpu_ep, windows, target_arch = "x86_64"))]
pub(crate) fn webgpu() -> Option<PathBuf> {
    if ASIDE.load(Ordering::SeqCst) {
        return None;
    }
    FOUND.get()?.as_ref().map(|found| found.webgpu.clone())
}

/// Whether what [`find`] found can be loaded: asked before `ort` is given
/// it, since what `ort` loads is the process's for good.
pub(crate) fn loads() -> Result<(), String> {
    let found = find().ok_or("Windows has not both of its libraries")?;
    // The plugin first: where it fails, Windows' runtime is not left in
    // the process beside greycard's.
    a_plugin(&found.webgpu)?;
    an_onnx_runtime(&found.runtime)
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
fn an_onnx_runtime(_: &Path) -> Result<(), String> {
    Err("it is for Windows on x86-64".into())
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
fn a_plugin(_: &Path) -> Result<(), String> {
    Err("it is for Windows on x86-64".into())
}

/// Whether the library at `path` is an ONNX Runtime `ort` can use, as
/// `ort` goes on to ask it.
#[cfg(all(windows, target_arch = "x86_64"))]
fn an_onnx_runtime(path: &Path) -> Result<(), String> {
    let base = windows::export(path, c"OrtGetApiBase")?;
    // SAFETY: the signature ONNX Runtime gives that name; the library
    // stays loaded, and what it answers with is its own, or null.
    let api = unsafe {
        let base = std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            unsafe extern "system" fn() -> *const ort::sys::OrtApiBase,
        >(base);
        base()
            .as_ref()
            .map(|base| (base.GetApi)(ort::sys::ORT_API_VERSION))
    };
    if api.is_none_or(|api| api.is_null()) {
        return Err(format!(
            "{} has not version {} of the API",
            path.display(),
            ort::sys::ORT_API_VERSION
        ));
    }
    Ok(())
}

/// Whether the library at `path` loads and is a provider's plugin. Not
/// whether it will register or has a device for this card, which takes an
/// ONNX Runtime.
#[cfg(all(windows, target_arch = "x86_64"))]
fn a_plugin(path: &Path) -> Result<(), String> {
    windows::export(path, c"CreateEpFactories").map(drop)
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
fn add() -> Result<Libraries, String> {
    Err("it is for Windows on x86-64".into())
}

/// Both or neither: a package added puts its folder among those this
/// process finds libraries in, so the first is taken out again where the
/// second cannot be had. [`install`] adds the runtime's again, while
/// greycard's own library is loaded: that one is loaded by its full path,
/// and neither package has a library of a name it looks for where Windows
/// would look (2.7.2 and 0.6.0).
#[cfg(all(windows, target_arch = "x86_64"))]
fn add() -> Result<Libraries, String> {
    let api = windows::Api::find()?;
    let runtime = api.resolve(&RUNTIME)?;
    let webgpu = api
        .resolve(&WEBGPU)
        .inspect_err(|_| LACKS_PLUGIN.store(api.would_install(&WEBGPU), Ordering::SeqCst))?;
    let runtime = api.add(&RUNTIME, &runtime)?;
    let webgpu = api.add(&WEBGPU, &webgpu)?;
    Ok(Libraries {
        runtime: runtime.keep(),
        webgpu: webgpu.keep(),
    })
}

/// What the plugin takes: bytes to download, by the block map in the
/// package of 0.6.0, and kept once installed.
pub const PLUGIN_DOWNLOAD: u64 = 14_000_000;
pub const PLUGIN_KEPT: u64 = 32_000_000;

/// The plugin's license, on Microsoft's site.
pub const PLUGIN_LICENSE: &str =
    "https://learn.microsoft.com/windows/ai/new-windows-ml/webgpu-ep-license";

/// Whether Windows was found to have the runtime and not the plugin, and
/// would install it ([`windows::Api::would_install`]).
static LACKS_PLUGIN: AtomicBool = AtomicBool::new(false);

/// The first build of Windows whose catalog installs providers: Windows 11
/// 24H2, by Microsoft's list of them.
#[cfg(any(all(windows, target_arch = "x86_64"), test))]
const INSTALLS_FROM: u32 = 26100;

/// Whether Windows at `build` would install a package it has (`older`, too
/// old for us) or has not: one that is there is made ready as it is.
#[cfg(any(all(windows, target_arch = "x86_64"), test))]
fn would_install(build: u32, older: bool) -> bool {
    build >= INSTALLS_FROM && !older
}

/// Whether the plugin is all that is missing for Windows ML to be used
/// here, and Windows was not asked for it yet: false until a runtime was
/// looked for ([`crate::runtime::status`]), and where Windows ML is not
/// wanted at all ([`VAR`]).
pub fn installable() -> bool {
    LACKS_PLUGIN.load(Ordering::SeqCst) && !asked()
}

/// Have Windows download and install the plugin, for the next start, and
/// wait for it: seconds, or as long as the network takes, so not on a
/// window's thread. Only once the user said yes to it. A process that ends
/// first leaves Windows to finish.
pub fn install() -> Result<(), String> {
    ASKED.store(true, Ordering::SeqCst);
    let started = std::time::Instant::now();
    log::info!("asking Windows to install Microsoft's WebGPU plugin");
    let result = install_plugin();
    match &result {
        Ok(()) => log::info!(
            "Windows installed the WebGPU plugin in {:.1} s; it is used from the next start",
            started.elapsed().as_secs_f64()
        ),
        Err(why) => log::warn!("the WebGPU plugin is not to be had from Windows: {why}"),
    }
    result
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn install_plugin() -> Result<(), String> {
    // The catalog is not seen to load the plugin; in case it does.
    crate::runtime::no_uploads();
    catalog::install()
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
fn install_plugin() -> Result<(), String> {
    Err("it is for Windows on x86-64".into())
}

/// Whether Windows was asked to install something, which may be going on
/// still: the process is then to end without the exit handlers
/// ([`crate::runtime::leave`]).
static ASKED: AtomicBool = AtomicBool::new(false);

pub(crate) fn asked() -> bool {
    ASKED.load(Ordering::SeqCst)
}

/// Windows ML's catalog of providers, asked to install one. Its C API
/// (`WinMLEpCatalog.h`), in a library of the runtime's package.
#[cfg(all(windows, target_arch = "x86_64"))]
mod catalog {
    use std::ffi::{CStr, c_char, c_void};
    use std::path::Path;
    use std::ptr::null_mut;

    use windows_sys::Win32::Foundation::HMODULE;
    use windows_sys::Win32::System::LibraryLoader::{
        GetProcAddress, LOAD_WITH_ALTERED_SEARCH_PATH, LoadLibraryExW,
    };
    use windows_sys::core::HRESULT;

    use super::windows::{Api, wide};
    use super::{Package, RUNTIME, WEBGPU};

    /// The catalog's name for the plugin in [`WEBGPU`].
    const NAME: &CStr = c"WebGpuExecutionProvider";

    /// The runtime's package, for the catalog in it.
    const CATALOG: Package = Package {
        library: "Microsoft.Windows.AI.MachineLearning.dll",
        ..RUNTIME
    };

    /// The plugin installed by Windows, which this waits for.
    pub(super) fn install() -> Result<(), String> {
        let api = Api::find()?;
        // Kept: the catalog's library stays loaded from it.
        let library = api.add(&CATALOG, &api.resolve(&CATALOG)?)?.keep();
        ready(&library, NAME)?;
        // One installed already is made ready as it is, however old.
        api.resolve(&WEBGPU)
            .map(drop)
            .map_err(|why| format!("the one installed is too old: {why}"))
    }

    type Handle = *mut c_void;
    /// Returns whether to go on to the next.
    type Each = unsafe extern "system" fn(Handle, *const c_void, *mut c_void) -> i32;
    type Create = unsafe extern "system" fn(*mut Handle) -> HRESULT;
    type Enumerate = unsafe extern "system" fn(Handle, Each, *mut c_void) -> HRESULT;
    type Release = unsafe extern "system" fn(Handle);
    type NameSize = unsafe extern "system" fn(Handle, *mut usize) -> HRESULT;
    type Name = unsafe extern "system" fn(Handle, usize, *mut c_char, *mut usize) -> HRESULT;
    type EnsureReady = unsafe extern "system" fn(Handle) -> HRESULT;

    /// The provider looked for, and what came of it.
    struct Asked<'a> {
        name: &'a CStr,
        name_size: NameSize,
        name_of: Name,
        ensure_ready: EnsureReady,
        result: Option<HRESULT>,
        /// Why a provider's name could not be read, the last of them.
        unread: Option<HRESULT>,
    }

    /// The provider `name` of the catalog in `library` made ready:
    /// installed where it is not, and added to this process.
    pub(super) fn ready(library: &Path, name: &CStr) -> Result<(), String> {
        let path = wide(&library.to_string_lossy());
        // SAFETY: `path` is NUL-terminated. The library is never
        // unloaded, so the functions taken from it last.
        let module =
            unsafe { LoadLibraryExW(path.as_ptr(), null_mut(), LOAD_WITH_ALTERED_SEARCH_PATH) };
        if module.is_null() {
            let why = std::io::Error::last_os_error();
            return Err(format!("{}: {why}", library.display()));
        }
        // SAFETY: each is taken as the signature `WinMLEpCatalog.h` gives
        // its name.
        let (create, enumerate, release, mut asked) = unsafe {
            (
                function::<Create>(module, c"WinMLEpCatalogCreate")?,
                function::<Enumerate>(module, c"WinMLEpCatalogEnumProviders")?,
                function::<Release>(module, c"WinMLEpCatalogRelease")?,
                Asked {
                    name,
                    name_size: function(module, c"WinMLEpGetNameSize")?,
                    name_of: function(module, c"WinMLEpGetName")?,
                    ensure_ready: function(module, c"WinMLEpEnsureReady")?,
                    result: None,
                    unread: None,
                },
            )
        };
        let mut catalog = null_mut();
        // SAFETY: `catalog` is where the answer goes.
        let result = unsafe { create(&mut catalog) };
        if result < 0 {
            return Err(format!("its catalog would not open ({result:#010x})"));
        }
        // SAFETY: the catalog is open until it is released, once, after
        // the last use of it; `each` is handed the `Asked` it expects,
        // which outlives the call and is not touched during it.
        let listed = unsafe {
            let listed = enumerate(catalog, each, (&raw mut asked).cast());
            release(catalog);
            listed
        };
        match asked.result {
            Some(result) if result < 0 => Err(format!("it would not ({result:#010x})")),
            Some(_) => Ok(()),
            None if listed < 0 => Err(format!("its catalog would not be read ({listed:#010x})")),
            None if asked.unread.is_some() => Err(format!(
                "a name in its catalog would not be read ({:#010x})",
                asked.unread.unwrap_or_default()
            )),
            None => Err(format!(
                "its catalog has no {} for this computer",
                name.to_string_lossy()
            )),
        }
    }

    /// # Safety
    /// `T` is the type of the function `module` exports as `name`.
    unsafe fn function<T: Copy>(module: HMODULE, name: &CStr) -> Result<T, String> {
        const { assert!(size_of::<T>() == size_of::<usize>()) };
        // SAFETY: the module is loaded and the name NUL-terminated.
        let found = unsafe { GetProcAddress(module, name.as_ptr().cast()) }
            .ok_or_else(|| format!("its catalog has no {}", name.to_string_lossy()))?;
        // SAFETY: a function's address, of the type the caller vouches
        // for.
        Ok(unsafe { std::mem::transmute_copy(&found) })
    }

    /// A provider of the catalog's: made ready, and the last looked at,
    /// where it is the one.
    unsafe extern "system" fn each(provider: Handle, _: *const c_void, asked: *mut c_void) -> i32 {
        // SAFETY: the `Asked` `ready` handed over, which nothing else
        // touches meanwhile.
        let asked = unsafe { &mut *asked.cast::<Asked<'_>>() };
        let mut size = 0;
        // SAFETY: the provider is the catalog's, alive during this call,
        // and `size` is where the answer goes.
        let result = unsafe { (asked.name_size)(provider, &mut size) };
        if result < 0 {
            asked.unread = Some(result);
            return 1;
        }
        let mut name = vec![0u8; size + 1];
        let mut used = 0;
        // SAFETY: as above; `name` has more than `size` bytes, the last
        // of them a NUL the call does not reach.
        let result =
            unsafe { (asked.name_of)(provider, size, name.as_mut_ptr().cast(), &mut used) };
        if result < 0 {
            asked.unread = Some(result);
            return 1;
        }
        if CStr::from_bytes_until_nul(&name) != Ok(asked.name) {
            return 1;
        }
        // SAFETY: as above.
        asked.result = Some(unsafe { (asked.ensure_ready)(provider) });
        0
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// The catalog, where this machine has the runtime.
        fn here() -> Option<std::path::PathBuf> {
            let api = Api::find().ok()?;
            let id = api.resolve(&CATALOG).ok()?;
            Some(api.add(&CATALOG, &id).unwrap().keep())
        }

        #[test]
        fn a_provider_the_catalog_has_not_is_said_to_be_missing() {
            let _turn = crate::windows_ml::tests::packages();
            let Some(library) = here() else { return };
            // Not said where a name could not be read, so they were.
            let why = ready(&library, c"NoSuchExecutionProvider").unwrap_err();
            assert!(why.contains("no NoSuchExecutionProvider"), "{why}");
        }

        #[test]
        fn a_library_that_is_no_catalog_is_an_error() {
            let none = ready(Path::new(r"C:\no\such\catalog.dll"), NAME).unwrap_err();
            assert!(none.contains("catalog.dll"), "{none}");
            let other = ready(Path::new(r"C:\Windows\System32\kernel32.dll"), NAME).unwrap_err();
            assert!(other.contains("no WinMLEpCatalogCreate"), "{other}");
        }

        /// By hand: it has Windows download the plugin where it is not
        /// installed.
        #[test]
        #[ignore]
        fn windows_installs_the_plugin_when_asked() {
            let _turn = crate::windows_ml::tests::packages();
            install().unwrap();
        }
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
mod windows {
    use std::ffi::{CStr, OsString, c_void};
    use std::os::windows::ffi::OsStringExt as _;
    use std::path::{Path, PathBuf};
    use std::ptr::{null, null_mut};

    use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, FreeLibrary};
    use windows_sys::Win32::Storage::Packaging::Appx::GetPackagePathByFullName;
    use windows_sys::Win32::System::LibraryLoader::{
        GetModuleHandleW, GetProcAddress, LOAD_WITH_ALTERED_SEARCH_PATH, LoadLibraryExW,
    };
    use windows_sys::Win32::System::Memory::{GetProcessHeap, HeapFree};
    use windows_sys::Win32::System::SystemInformation::OSVERSIONINFOW;
    use windows_sys::core::{HRESULT, PCWSTR, PWSTR, s, w};

    use super::{Package, packed};

    /// `PACKAGE_VERSION` is a union of eight bytes, passed as a `u64` is.
    type TryCreate = unsafe extern "system" fn(
        user: *mut c_void,
        family: PCWSTR,
        least: u64,
        architectures: i32,
        lifetime: i32,
        artifact: PCWSTR,
        options: i32,
        id: *mut PWSTR,
    ) -> HRESULT;
    type Add = unsafe extern "system" fn(
        id: PCWSTR,
        rank: i32,
        options: i32,
        context: *mut *mut c_void,
        full_name: *mut PWSTR,
    ) -> HRESULT;

    type Remove = unsafe extern "system" fn(context: *mut c_void) -> HRESULT;

    /// `PackageDependencyProcessorArchitectures_X64`.
    const X64: i32 = 4;
    /// `PackageDependencyLifetimeKind_Process`.
    const THIS_PROCESS: i32 = 0;

    /// The calls, looked up as they are run: Windows 10 has none of them,
    /// and a program linked to them would not start there.
    pub(super) struct Api {
        try_create: TryCreate,
        add: Add,
        remove: Remove,
    }

    /// A package added to this process, taken out again when dropped
    /// unless it is kept.
    pub(super) struct Added {
        library: PathBuf,
        context: *mut c_void,
        remove: Remove,
    }

    impl Added {
        /// Its library, the package in the process until it ends.
        pub(super) fn keep(mut self) -> PathBuf {
            let library = std::mem::take(&mut self.library);
            std::mem::forget(self);
            library
        }
    }

    impl Drop for Added {
        fn drop(&mut self) {
            // SAFETY: the context `AddPackageDependency` gave, given back
            // once; nothing was loaded from the package yet.
            let result = unsafe { (self.remove)(self.context) };
            if result < 0 {
                log::warn!("a Windows package stays in this process ({result:#010x})");
            }
        }
    }

    /// Windows' build number; 0 where it will not say.
    fn build() -> u32 {
        let mut version = OSVERSIONINFOW {
            dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
            dwMajorVersion: 0,
            dwMinorVersion: 0,
            dwBuildNumber: 0,
            dwPlatformId: 0,
            szCSDVersion: [0; 128],
        };
        // SAFETY: `RtlGetVersion` takes the structure, its size filled in,
        // and every Windows has it; ntdll is in every process.
        unsafe {
            let ntdll = GetModuleHandleW(w!("ntdll.dll"));
            let Some(get) = GetProcAddress(ntdll, s!("RtlGetVersion")) else {
                return 0;
            };
            let get = std::mem::transmute::<
                unsafe extern "system" fn() -> isize,
                unsafe extern "system" fn(*mut OSVERSIONINFOW) -> i32,
            >(get);
            get(&mut version);
        }
        version.dwBuildNumber
    }

    impl Api {
        /// Whether Windows would install `package`, which [`Self::resolve`]
        /// did not find new enough.
        pub(super) fn would_install(&self, package: &Package) -> bool {
            let any = Package {
                least: [0; 4],
                ..*package
            };
            super::would_install(build(), self.resolve(&any).is_ok())
        }

        pub(super) fn find() -> Result<Self, String> {
            // SAFETY: kernelbase is in every process and is never
            // unloaded; the names are NUL-terminated, and each address is
            // taken as the signature `appmodel.h` gives that name.
            unsafe {
                let kernel = GetModuleHandleW(w!("kernelbase.dll"));
                let try_create = GetProcAddress(kernel, s!("TryCreatePackageDependency"));
                let add = GetProcAddress(kernel, s!("AddPackageDependency"));
                let remove = GetProcAddress(kernel, s!("RemovePackageDependency"));
                match (try_create, add, remove) {
                    (Some(try_create), Some(add), Some(remove)) => Ok(Self {
                        try_create: std::mem::transmute::<
                            unsafe extern "system" fn() -> isize,
                            TryCreate,
                        >(try_create),
                        remove: std::mem::transmute::<unsafe extern "system" fn() -> isize, Remove>(
                            remove,
                        ),
                        add: std::mem::transmute::<unsafe extern "system" fn() -> isize, Add>(add),
                    }),
                    _ => Err("this Windows cannot share packages with a program \
                              (Windows 11 can)"
                        .into()),
                }
            }
        }

        /// The dependency's id, where an installed package meets it.
        pub(super) fn resolve(&self, package: &Package) -> Result<Vec<u16>, String> {
            let family = wide(package.family);
            let mut id: PWSTR = null_mut();
            // SAFETY: `family` is NUL-terminated and outlives the call, no
            // user means this one, and `id` is where the answer goes.
            let result = unsafe {
                (self.try_create)(
                    null_mut(),
                    family.as_ptr(),
                    packed(package.least),
                    X64,
                    THIS_PROCESS,
                    null(),
                    0,
                    &mut id,
                )
            };
            // SAFETY: the call's own string, or null.
            let id = unsafe { taken(id) };
            if result < 0 {
                let [major, minor, build, _] = package.least;
                return Err(format!(
                    "no {} of {major}.{minor}.{build} or later ({result:#010x})",
                    package.family
                ));
            }
            id.ok_or_else(|| format!("{} was given no id", package.family))
        }

        /// The package `id` names added to this process, and its library.
        pub(super) fn add(&self, package: &Package, id: &[u16]) -> Result<Added, String> {
            let mut context: *mut c_void = null_mut();
            let mut name: PWSTR = null_mut();
            // SAFETY: `id` is NUL-terminated, from `resolve`, and the
            // other two are where the answers go.
            let result = unsafe { (self.add)(id.as_ptr(), 0, 0, &mut context, &mut name) };
            // SAFETY: the call's own string, or null.
            let name = unsafe { taken(name) };
            if result < 0 {
                return Err(format!(
                    "{} would not be added ({result:#010x})",
                    package.family
                ));
            }
            // From here on a return takes the package out again.
            let mut added = Added {
                library: PathBuf::new(),
                context,
                remove: self.remove,
            };
            let name = name.ok_or_else(|| format!("{} was given no name", package.family))?;
            added.library = folder(&name)?.join(package.library);
            if !added.library.is_file() {
                return Err(format!("{} is not there", added.library.display()));
            }
            Ok(added)
        }
    }

    /// The folder of the package of this full name, NUL-terminated.
    fn folder(name: &[u16]) -> Result<PathBuf, String> {
        let mut length = 0;
        // SAFETY: with no buffer the call only says how long one must be.
        let asked = unsafe { GetPackagePathByFullName(name.as_ptr(), &mut length, null_mut()) };
        if asked != ERROR_INSUFFICIENT_BUFFER {
            return Err(format!("a package's folder is not known (error {asked})"));
        }
        let mut path = vec![0u16; length as usize];
        // SAFETY: `path` has the `length` characters the call asked for.
        let got =
            unsafe { GetPackagePathByFullName(name.as_ptr(), &mut length, path.as_mut_ptr()) };
        if got != ERROR_SUCCESS {
            return Err(format!("a package's folder is not known (error {got})"));
        }
        let end = path.iter().position(|&c| c == 0).unwrap_or(path.len());
        Ok(OsString::from_wide(&path[..end]).into())
    }

    /// The function `name` of the library at `path`, an absolute one,
    /// loaded for it and kept loaded; not where it has none.
    pub(super) fn export(
        path: &Path,
        name: &CStr,
    ) -> Result<unsafe extern "system" fn() -> isize, String> {
        let file = wide(&path.to_string_lossy());
        // SAFETY: `file` and `name` are NUL-terminated, and the library is
        // let go of only where nothing of it is kept.
        unsafe {
            let module = LoadLibraryExW(file.as_ptr(), null_mut(), LOAD_WITH_ALTERED_SEARCH_PATH);
            if module.is_null() {
                let why = std::io::Error::last_os_error();
                return Err(format!("{} would not load: {why}", path.display()));
            }
            GetProcAddress(module, name.as_ptr().cast()).ok_or_else(|| {
                FreeLibrary(module);
                format!(
                    "{} does not export {}",
                    path.display(),
                    name.to_string_lossy()
                )
            })
        }
    }

    pub(super) fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    /// A string Windows allocated on the process heap, copied with its NUL
    /// and freed; `None` for null.
    ///
    /// # Safety
    /// `text` is null, or such a string, NUL-terminated, used by no one
    /// after this.
    unsafe fn taken(text: PWSTR) -> Option<Vec<u16>> {
        if text.is_null() {
            return None;
        }
        // SAFETY: as the caller says.
        unsafe {
            let mut length = 0;
            while *text.add(length) != 0 {
                length += 1;
            }
            let copy = std::slice::from_raw_parts(text, length + 1).to_vec();
            HeapFree(GetProcessHeap(), 0, text.cast());
            Some(copy)
        }
    }

    #[cfg(test)]
    mod tests {
        use windows_sys::Win32::Storage::Packaging::Appx::GetCurrentPackageInfo;

        use super::*;

        #[test]
        fn a_package_that_is_not_installed_is_said_to_be_missing() {
            // Windows 10 has not the calls, and says so instead.
            let Ok(api) = Api::find() else { return };
            let none = Package {
                family: "Greycard.NoSuchPackage_8wekyb3d8bbwe",
                least: [1, 2, 3, 0],
                library: "none.dll",
            };
            let why = api.resolve(&none).unwrap_err();
            assert!(why.contains("Greycard.NoSuchPackage"), "{why}");
            assert!(why.contains("1.2.3 or later"), "{why}");
        }

        #[test]
        fn a_package_without_its_library_is_taken_out_again() {
            let _turn = crate::windows_ml::tests::packages();
            let Ok(api) = Api::find() else { return };
            // Where the runtime is not installed there is nothing to add.
            let Ok(id) = api.resolve(&super::super::RUNTIME) else {
                return;
            };
            /// `PACKAGE_FILTER_DYNAMIC`: those added as it runs.
            const DYNAMIC: u32 = 0x0010_0000;
            let held = || {
                let mut length = 0;
                // SAFETY: with no buffer the call only counts.
                unsafe { GetCurrentPackageInfo(DYNAMIC, &mut length, null_mut(), null_mut()) };
                length
            };
            let before = held();
            let added = api.add(&super::super::RUNTIME, &id).unwrap();
            assert!(held() > before, "not seen in the process");
            drop(added);
            assert_eq!(held(), before);
            let without = Package {
                library: "none.dll",
                ..super::super::RUNTIME
            };
            let why = api.add(&without, &id).err().unwrap();
            assert!(why.contains("none.dll is not there"), "{why}");
            assert_eq!(held(), before);
        }

        #[test]
        fn one_installed_but_too_old_is_not_taken() {
            let Ok(api) = Api::find() else { return };
            let newer = Package {
                least: [u16::MAX; 4],
                ..super::super::RUNTIME
            };
            assert!(api.resolve(&newer).is_err());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Held by a test that adds packages to this process or counts them.
    #[cfg(all(windows, target_arch = "x86_64"))]
    pub(super) fn packages() -> std::sync::MutexGuard<'static, ()> {
        static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
        TURN.lock().unwrap_or_else(|e| e.into_inner())
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn what_is_no_runtime_is_told_before_ort_has_it() {
        let other = Path::new(r"C:\Windows\System32\version.dll");
        let none = Path::new(r"C:\no\such\onnxruntime.dll");
        for asked in [an_onnx_runtime, a_plugin] {
            let why = asked(other).unwrap_err();
            assert!(why.contains("version.dll does not export"), "{why}");
            let why = asked(none).unwrap_err();
            assert!(why.contains("onnxruntime.dll would not load"), "{why}");
        }
    }

    #[test]
    fn windows_ml_is_on_unless_turned_off_and_off_in_tests() {
        let value = |v: &'static str| Some(OsStr::new(v));
        for unset in [None, value("")] {
            assert!(wants(unset, false));
            assert!(!wants(unset, true));
        }
        for testing in [false, true] {
            assert!(wants(value("1"), testing));
            assert!(!wants(value("0"), testing));
        }
    }

    #[test]
    fn windows_installs_what_is_missing_from_24h2_on() {
        assert!(would_install(26100, false) && would_install(26300, false));
        assert!(!would_install(22631, false), "Windows 11 23H2");
        assert!(!would_install(0, false), "a build Windows will not say");
        // EnsureReady makes an old one ready as it is.
        assert!(!would_install(26300, true));
        // Nothing looked in a test, so nothing is to be offered.
        assert!(!installable());
    }

    #[test]
    fn a_version_is_packed_with_its_major_part_highest() {
        assert_eq!(packed([2, 6, 4, 0]), 0x0002_0006_0004_0000);
        assert!(packed([2, 7, 0, 0]) > packed(RUNTIME.least));
        assert!(packed([2, 5, 9, 9]) < packed(RUNTIME.least));
    }
}
