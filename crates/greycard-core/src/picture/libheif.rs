// SPDX-License-Identifier: GPL-3.0-or-later

//! A HEIF read through libheif where the system has one, on Linux and
//! Windows, as the Mac reads it through ImageIO (`imageio`): HEVC is
//! patent-encumbered, so nothing of ours carries a decoder for it, and
//! the library and its codecs are the system's. libheif is opened by
//! name the first time a HEIF is asked about, never linked, and never
//! from a path a file or a setting names: `libheif.so.1` through the
//! dynamic linker's own search on Linux; `heif.dll` or `libheif.dll`
//! on Windows, from beside greycard or the system's directory only,
//! never the working directory or `PATH`, where a planted library
//! would be run. It is refused older than [`ffi::OLDEST`], lacking a
//! function the read needs, or without an HEVC decoder; then HEIF's
//! extensions are not a picture's, and one line in the log says why,
//! once a process ([`status`]).
//!
//! libheif's plugins load at their defaults: [`Later::init`], where
//! the library has it (1.13 on), reads the directory named by
//! `LIBHEIF_PLUGIN_PATH` if set, else the one libheif was built with
//! (`/usr/lib/libheif` here, `.../lib/libheif/plugins` on others); a
//! Windows build has its codecs built in. Those are the system's
//! directories, writable only by whoever could replace libheif itself.
//!
//! The file is untrusted and libheif parses it in C, so: the picture
//! cap is set in libheif where it has one (1.19 on), and the primary
//! image's declared size is checked against [`super::within_cap`]
//! before a sample is asked for; every length libheif returns is
//! checked before a slice is made over it, and a plane's stride
//! honored; every object is held by a guard that frees it, so an early
//! return leaks nothing; and the reader libheif calls back into catches
//! any panic before it would cross back into C. A stance and a probe
//! read the file's structure and its EXIF only, through [`Reader`]
//! over the file: no sample is decoded, and the coded data is seeked
//! past, not read.
//!
//! Only the primary image is read; a sequence's other frames, the
//! depth and matte images, and an HDR gain map are left, as on the
//! Mac. libheif applies the file's rotation, mirror, and crop as it
//! decodes, so the samples come upright, and the picture is taken with
//! no further turn; the turn is still reported ([`Header::orientation`])
//! as the Mac's decoder reports it, the file's own, so a stance and an
//! XMP's orientation read the same on both. The samples are interleaved
//! RGB at 8 bits, or at 16 for a deeper file (scaled from its 10 or 12
//! bits), the alpha dropped. An ICC profile goes to the picture path as
//! a JPEG's does; an nclx one names sRGB (taken as no profile is) or
//! another space, whose samples are then taken to extended linear sRGB
//! floats here, as the Mac's decoder does for a space the picture path
//! cannot read, a PQ or HLG one's diffuse white at 1.0.

use std::ffi::{CStr, c_int, c_void};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::marker::PhantomData;
use std::path::Path;
use std::ptr::{NonNull, null, null_mut};
use std::sync::{Mutex, OnceLock};

use image::{DynamicImage, ImageBuffer, Rgb};
use rayon::prelude::*;

use super::libheif_ffi::{self as ffi, Api, HeifError, Later, Symbols};
use crate::error::{Error, Result};
use crate::raw::Orientation;

/// The library's names on this platform, tried in order.
const NAMES: &[&str] = if cfg!(windows) {
    &["heif.dll", "libheif.dll"]
} else {
    &["libheif.so.1"]
};

/// The largest ICC profile or EXIF block taken from a file.
const MOST_BYTES: usize = 16 << 20;

/// The libheif the HEIF read goes through.
pub(super) struct Loaded {
    api: Api,
    later: Later,
    version: (u32, u32, u32),
}

/// Why HEIF pictures are passed over here: one line for the log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Unavailable {
    /// No library under any of its names would open.
    NotFound { why: String },
    /// One opened, older than [`ffi::OLDEST`].
    TooOld { version: (u32, u32, u32) },
    /// One opened without a function the read needs.
    Missing {
        version: (u32, u32, u32),
        function: &'static str,
    },
    /// `heif_init` failed.
    Init {
        version: (u32, u32, u32),
        why: String,
    },
    /// One opened with no decoder for HEVC: built without libde265 and
    /// without the ffmpeg plugin, as some distributions ship it.
    NoHevc { version: (u32, u32, u32) },
}

fn said((a, b, c): (u32, u32, u32)) -> String {
    format!("{a}.{b}.{c}")
}

impl std::fmt::Display for Unavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HEIF pictures are passed over: ")?;
        match self {
            Unavailable::NotFound { why } => {
                write!(f, "no libheif found ({}: {why})", NAMES.join(" or "))
            }
            Unavailable::TooOld { version } => write!(
                f,
                "libheif {} is older than {}, the oldest greycard reads them through",
                said(*version),
                said(ffi::OLDEST)
            ),
            Unavailable::Missing { version, function } => {
                write!(f, "libheif {} has no {function}", said(*version))
            }
            Unavailable::Init { version, why } => {
                write!(f, "libheif {} would not start: {why}", said(*version))
            }
            Unavailable::NoHevc { version } => write!(
                f,
                "libheif {} loaded but has no HEVC decoder (libde265, or its ffmpeg plugin)",
                said(*version)
            ),
        }
    }
}

/// libheif, opened and checked once a process, and the line saying so
/// logged then; after that, the answer alone.
pub(super) fn status() -> std::result::Result<&'static Loaded, &'static Unavailable> {
    static LIBHEIF: OnceLock<std::result::Result<Loaded, Unavailable>> = OnceLock::new();
    LIBHEIF
        .get_or_init(|| {
            let loaded = open_first(NAMES, open).and_then(|(library, name)| {
                let checked = check(&library);
                // Never closed: libheif's plugins and its codecs stay
                // in the process, and `heif_deinit` must not run at
                // exit. A library refused is left mapped too, once.
                std::mem::forget(library);
                checked.inspect(|l| {
                    log::info!(
                        "HEIF pictures are read through libheif {} ({name})",
                        said(l.version)
                    );
                })
            });
            if let Err(why) = &loaded {
                log::info!("{why}");
            }
            loaded
        })
        .as_ref()
}

/// The first of `names` that `open` opens, and its name; else why the
/// last would not.
fn open_first<L>(
    names: &[&'static str],
    open: impl Fn(&str) -> std::result::Result<L, String>,
) -> std::result::Result<(L, &'static str), Unavailable> {
    let mut why = String::from("no name to look for");
    for name in names {
        match open(name) {
            Ok(library) => return Ok((library, name)),
            Err(e) => why = e,
        }
    }
    Err(Unavailable::NotFound { why })
}

/// The library of this name, through the platform's search: the
/// dynamic linker's on Linux; on Windows the executable's directory
/// and the system's, never the working directory or `PATH`.
fn open(name: &str) -> std::result::Result<libloading::Library, String> {
    // SAFETY: loading runs the library's initializers: libheif's, and
    // its codecs', which are the system's own.
    #[cfg(windows)]
    let library = unsafe {
        libloading::os::windows::Library::load_with_flags(
            name,
            libloading::os::windows::LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
        )
    }
    .map(libloading::Library::from);
    // SAFETY: as above.
    #[cfg(not(windows))]
    let library = unsafe { libloading::Library::new(name) };
    library.map_err(|e| chain(&e))
}

/// An error and the errors under it, as one line: libloading's says
/// the load failed, and why is the system's error it wraps.
fn chain(e: &dyn std::error::Error) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut next = Some(e);
    while let Some(e) = next {
        let line = e.to_string();
        if !parts.iter().any(|p| p.contains(&line)) {
            parts.push(line);
        }
        next = e.source();
    }
    parts.join(": ")
}

impl Symbols for libloading::Library {
    fn address(&self, name: &str) -> Option<*const c_void> {
        // SAFETY: the symbol's address only; it is called through the
        // signature `ffi` declares for its name.
        unsafe { self.get::<*const c_void>(name.as_bytes()) }
            .ok()
            .map(|s| *s)
    }
}

/// A library opened, checked: its version, then every function the
/// read needs, then its plugins loaded, then an HEVC decoder among
/// them. A test hands in a table of its own.
fn check(symbols: &dyn Symbols) -> std::result::Result<Loaded, Unavailable> {
    let Some(address) = symbols
        .address(ffi::GET_VERSION_NUMBER)
        .filter(|p| !p.is_null())
    else {
        return Err(Unavailable::Missing {
            version: (0, 0, 0),
            function: ffi::GET_VERSION_NUMBER,
        });
    };
    // SAFETY: the symbol is libheif's function of this name, of the
    // signature declared; it takes nothing and reads a constant.
    let number = unsafe { std::mem::transmute::<*const c_void, ffi::GetVersionNumber>(address)() };
    let version = ffi::version_of(number);
    if number < ffi::number_of(ffi::OLDEST) {
        return Err(Unavailable::TooOld { version });
    }
    let api =
        Api::look_up(symbols).map_err(|function| Unavailable::Missing { version, function })?;
    let later =
        Later::look_up(symbols).map_err(|function| Unavailable::Missing { version, function })?;
    if let Some(init) = later.init {
        // SAFETY: NULL asks for the defaults. Called once a process.
        let e = unsafe { init(null()) };
        if e.code != ffi::OK {
            return Err(Unavailable::Init {
                version,
                why: message(&e),
            });
        }
    }
    // SAFETY: a plain query of the registered decoders.
    if unsafe { (api.have_decoder_for_format)(ffi::COMPRESSION_HEVC) } == 0 {
        return Err(Unavailable::NoHevc { version });
    }
    Ok(Loaded {
        api,
        later,
        version,
    })
}

/// An error's message, copied out before the next call can free it.
fn message(e: &HeifError) -> String {
    if e.message.is_null() {
        return format!("error {}.{}", e.code, e.subcode);
    }
    // SAFETY: libheif's messages are NUL-terminated strings it keeps
    // until the next call on the object; this is before it.
    unsafe { CStr::from_ptr(e.message) }
        .to_string_lossy()
        .into_owned()
}

fn checked(e: HeifError, what: &str) -> Result<()> {
    if e.code == ffi::OK {
        Ok(())
    } else {
        Err(Error::Decode(format!("libheif {what}: {}", message(&e))))
    }
}

/// A file libheif reads through [`READER`]: the file and where in it
/// the next read starts, behind one lock.
///
/// Whether libheif calls the reader from more than one thread depends
/// on how it was built, so we assume nothing. In its source
/// (github.com/strukturag/libheif), tile decoding may use background
/// threads when built with `ENABLE_PARALLEL_TILE_DECODING` (1.12:
/// `libheif/heif_file.cc:509-510`, a per-file mutex around
/// `get_compressed_image_data`) or `ENABLE_MULTITHREADING_SUPPORT`
/// (current: `libheif/box.cc:1855-1857`, a process-wide mutex around
/// `Box_iloc::read_data`). It serializes only there, around the seek
/// and read of an item's data, and only in a build with the option; the
/// reads of the file's structure take no lock. So the callbacks may
/// meet, and each takes ours.
struct FileReader {
    len: u64,
    state: Mutex<ReadState>,
}

struct ReadState {
    file: File,
    pos: u64,
}

impl FileReader {
    /// The state, even if a callback panicked while holding it: a
    /// position and a file are valid whatever happened to the last read.
    fn lock(&self) -> std::sync::MutexGuard<'_, ReadState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// The reader every file context is given. Each callback runs inside
/// `catch_unwind`, so nothing unwinds into libheif.
static READER: ffi::Reader = ffi::Reader {
    reader_api_version: 1,
    get_position,
    read: read_into,
    seek,
    wait_for_file_size,
};

/// The reader behind `userdata`, which is always a live `FileReader`
/// of the context's own. Shared: every use goes through its lock.
///
/// # Safety
/// `userdata` is the pointer [`Ctx::from_file`] handed libheif.
unsafe fn reader<'a>(userdata: *mut c_void) -> &'a FileReader {
    // SAFETY: as the caller promises.
    unsafe { &*userdata.cast::<FileReader>() }
}

unsafe extern "C" fn get_position(userdata: *mut c_void) -> i64 {
    // SAFETY: libheif passes back the userdata it was given.
    let r = unsafe { reader(userdata) };
    i64::try_from(r.lock().pos).unwrap_or(i64::MAX)
}

unsafe extern "C" fn read_into(data: *mut c_void, size: usize, userdata: *mut c_void) -> c_int {
    if size == 0 {
        return 0;
    }
    if data.is_null() {
        return 1;
    }
    // SAFETY: libheif passes back its userdata and a buffer of `size`
    // bytes of its own to fill.
    let (r, buf) = unsafe {
        (
            reader(userdata),
            std::slice::from_raw_parts_mut(data.cast::<u8>(), size),
        )
    };
    let read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // One positioned read: the seek and the read under one lock.
        let mut s = r.lock();
        let at = s.pos;
        s.file.seek(SeekFrom::Start(at))?;
        s.file.read_exact(buf)?;
        s.pos = at + size as u64;
        Ok::<(), std::io::Error>(())
    }));
    match read {
        Ok(Ok(())) => 0,
        _ => 1,
    }
}

/// Moves the position only; each read seeks to it under its own lock.
unsafe extern "C" fn seek(position: i64, userdata: *mut c_void) -> c_int {
    // SAFETY: libheif passes back the userdata it was given.
    let r = unsafe { reader(userdata) };
    match u64::try_from(position) {
        Ok(to) if to <= r.len => {
            r.lock().pos = to;
            0
        }
        _ => 1,
    }
}

unsafe extern "C" fn wait_for_file_size(target: i64, userdata: *mut c_void) -> c_int {
    // SAFETY: libheif passes back the userdata it was given.
    let r = unsafe { reader(userdata) };
    match u64::try_from(target) {
        Ok(t) if t <= r.len => ffi::GROW_SIZE_REACHED,
        _ => ffi::GROW_SIZE_BEYOND_EOF,
    }
}

/// A context over a file's bytes or the file itself, freed when
/// dropped; the bytes, or the reader, outlive it.
struct Ctx<'a> {
    lib: &'a Loaded,
    ptr: NonNull<ffi::Context>,
    /// The file a reader context reads, from `Box::into_raw`, freed
    /// after the context; NULL for one over bytes.
    file: *mut FileReader,
    _bytes: PhantomData<&'a [u8]>,
}

impl Drop for Ctx<'_> {
    fn drop(&mut self) {
        // SAFETY: ours, freed once; every handle and image made from it
        // has gone first, as each borrows it.
        unsafe { (self.lib.api.context_free)(self.ptr.as_ptr()) }
        if !self.file.is_null() {
            // SAFETY: the box `new` gave up, taken back once, now that
            // nothing reads through it.
            drop(unsafe { Box::from_raw(self.file) });
        }
    }
}

impl<'a> Ctx<'a> {
    fn new(lib: &'a Loaded, file: Option<Box<FileReader>>) -> Result<Self> {
        // SAFETY: no arguments; NULL when out of memory.
        let ptr = NonNull::new(unsafe { (lib.api.context_alloc)() })
            .ok_or_else(|| Error::Decode("libheif made no context".into()))?;
        let ctx = Ctx {
            lib,
            ptr,
            file: file.map_or(null_mut(), Box::into_raw),
            _bytes: PhantomData,
        };
        // From 1.19 the limit is an area, the side squared: the picture
        // cap's. Before, it is a side, and libheif's own default (32768
        // a side) stands; the cap is then held by the check before the
        // decode alone.
        if lib.version >= (1, 19, 0)
            && let Some(limit) = lib.later.context_set_maximum_image_size_limit
        {
            let side = (super::MAX_PICTURE_PIXELS as f64).sqrt() as c_int;
            // SAFETY: a live context.
            unsafe { limit(ctx.ptr.as_ptr(), side) };
        }
        Ok(ctx)
    }

    /// The structure of a file held in memory, which outlives it.
    fn from_bytes(lib: &'a Loaded, bytes: &'a [u8]) -> Result<Self> {
        let ctx = Self::new(lib, None)?;
        // SAFETY: the bytes outlive the context (`'a`); NULL options.
        let e = unsafe {
            (lib.api.context_read_from_memory_without_copy)(
                ctx.ptr.as_ptr(),
                bytes.as_ptr().cast(),
                bytes.len(),
                null(),
            )
        };
        checked(e, "could not read the file")?;
        Ok(ctx)
    }

    /// The structure of the file at `path`, read as libheif asks: the
    /// coded data is not read until it is decoded.
    fn from_file(lib: &'a Loaded, path: &Path) -> Result<Self> {
        let file = File::open(path)?;
        let len = file.metadata()?.len();
        let ctx = Self::new(
            lib,
            Some(Box::new(FileReader {
                len,
                state: Mutex::new(ReadState { file, pos: 0 }),
            })),
        )?;
        // SAFETY: the reader is a static, and the userdata the boxed
        // file the context holds and frees after itself.
        let e = unsafe {
            (lib.api.context_read_from_reader)(ctx.ptr.as_ptr(), &READER, ctx.file.cast(), null())
        };
        checked(e, "could not read the file")?;
        Ok(ctx)
    }

    fn primary(&self) -> Result<Handle<'_>> {
        let mut out = null_mut();
        // SAFETY: a live context; `out` is written only on success.
        let e =
            unsafe { (self.lib.api.context_get_primary_image_handle)(self.ptr.as_ptr(), &mut out) };
        checked(e, "found no primary image")?;
        Handle::new(self.lib, out)
    }

    fn primary_id(&self) -> Option<ffi::ItemId> {
        let mut id = 0;
        // SAFETY: a live context; `id` written only on success.
        let e = unsafe { (self.lib.api.context_get_primary_image_ID)(self.ptr.as_ptr(), &mut id) };
        (e.code == ffi::OK).then_some(id)
    }

    /// The primary image's turn, from its rotation and mirror
    /// properties in the order they apply; none where the library
    /// cannot list them (before 1.18) or one is not a quarter turn.
    fn turn(&self) -> Option<Orientation> {
        let l = &self.lib.later;
        let (list, kind, rotation, mirror) = (
            l.item_get_transformation_properties?,
            l.item_get_property_type?,
            l.item_get_property_transform_rotation_ccw?,
            l.item_get_property_transform_mirror?,
        );
        let id = self.primary_id()?;
        let mut ids = [0 as ffi::PropertyId; 16];
        // SAFETY: a live context and a buffer of the count given.
        let n = unsafe { list(self.ptr.as_ptr(), id, ids.as_mut_ptr(), ids.len() as c_int) };
        let n = usize::try_from(n).ok().filter(|&n| n <= ids.len())?;
        let mut turn = Orientation::Normal;
        for &property in &ids[..n] {
            let ctx = self.ptr.as_ptr();
            // SAFETY: a live context, an item, and one of its own
            // property numbers, as listed.
            let kind = unsafe { kind(ctx, id, property) };
            if kind == ffi::PROPERTY_IROT {
                // SAFETY: as above.
                let ccw = unsafe { rotation(ctx, id, property) };
                if ccw < 0 || ccw % 90 != 0 {
                    return None;
                }
                turn = turn.turned(-(ccw / 90));
            } else if kind == ffi::PROPERTY_IMIR {
                // SAFETY: as above.
                turn = mirrored(turn, unsafe { mirror(ctx, id, property) })?;
            }
        }
        Some(turn)
    }
}

/// `turn`, then a mirror in libheif's direction: left to right
/// (horizontal) or top to bottom (vertical). An orientation is an
/// optional left-to-right mirror and then quarter turns clockwise
/// ([`Orientation::turned`]); a mirror after a turn undoes the turn's
/// sense, so the turns count back, and a top-to-bottom mirror is a
/// left-to-right one and a half turn.
fn mirrored(turn: Orientation, direction: c_int) -> Option<Orientation> {
    use Orientation::*;
    let (mirror, at) = match turn {
        Normal => (false, 0),
        Rotate90 => (false, 1),
        Rotate180 => (false, 2),
        Rotate270 => (false, 3),
        FlipHorizontal => (true, 0),
        Transverse => (true, 1),
        FlipVertical => (true, 2),
        Transpose => (true, 3),
    };
    let half = match direction {
        ffi::MIRROR_HORIZONTAL => 0,
        ffi::MIRROR_VERTICAL => 2,
        _ => return None,
    };
    let base = if mirror { Normal } else { FlipHorizontal };
    Some(base.turned(half - at))
}

/// An image handle, released when dropped.
struct Handle<'c> {
    lib: &'c Loaded,
    ptr: NonNull<ffi::ImageHandle>,
}

impl Drop for Handle<'_> {
    fn drop(&mut self) {
        // SAFETY: ours, released once.
        unsafe { (self.lib.api.image_handle_release)(self.ptr.as_ptr()) }
    }
}

impl<'c> Handle<'c> {
    fn new(lib: &'c Loaded, ptr: *mut ffi::ImageHandle) -> Result<Self> {
        NonNull::new(ptr)
            .map(|ptr| Handle { lib, ptr })
            .ok_or_else(|| Error::Decode("libheif gave no image".into()))
    }

    fn raw(&self) -> *const ffi::ImageHandle {
        self.ptr.as_ptr()
    }

    /// The size the image declares, upright; none for a size libheif
    /// will not give.
    fn size(&self) -> Option<(u32, u32)> {
        // SAFETY: a live handle.
        let (w, h) = unsafe {
            (
                (self.lib.api.image_handle_get_width)(self.raw()),
                (self.lib.api.image_handle_get_height)(self.raw()),
            )
        };
        match (u32::try_from(w), u32::try_from(h)) {
            (Ok(w), Ok(h)) if w > 0 && h > 0 => Some((w, h)),
            _ => None,
        }
    }

    /// Whether its samples are deeper than 8 bits.
    fn deep(&self) -> bool {
        // SAFETY: a live handle.
        unsafe { (self.lib.api.image_handle_get_luma_bits_per_pixel)(self.raw()) > 8 }
    }

    /// Its ICC profile or its nclx one; none without either, or for an
    /// ICC one past [`MOST_BYTES`].
    fn profile(&self) -> Profile {
        let api = &self.lib.api;
        // SAFETY: a live handle.
        let len = unsafe { (api.image_handle_get_raw_color_profile_size)(self.raw()) };
        if len > 0 && len <= MOST_BYTES {
            let mut icc = vec![0u8; len];
            // SAFETY: a buffer of exactly the size libheif gave.
            let e = unsafe {
                (api.image_handle_get_raw_color_profile)(self.raw(), icc.as_mut_ptr().cast())
            };
            if e.code == ffi::OK {
                return Profile::Icc(icc);
            }
            log::warn!("a HEIF's profile could not be read: {}", message(&e));
        } else if len > MOST_BYTES {
            log::warn!("a HEIF's profile of {len} bytes is passed over");
        }
        // SAFETY: a live handle.
        if unsafe { (api.image_handle_get_color_profile_type)(self.raw()) } != ffi::PROFILE_NCLX {
            return Profile::None;
        }
        let mut nclx = null_mut();
        // SAFETY: a live handle; `nclx` written only on success, and
        // then ours to free.
        let e = unsafe { (api.image_handle_get_nclx_color_profile)(self.raw(), &mut nclx) };
        if e.code != ffi::OK || nclx.is_null() {
            return Profile::None;
        }
        // SAFETY: libheif's own profile, read once and freed.
        let (primaries, transfer) = unsafe {
            let p = &*nclx;
            let read = (p.color_primaries, p.transfer_characteristics);
            (api.nclx_color_profile_free)(nclx);
            read
        };
        Profile::Nclx {
            primaries,
            transfer,
        }
    }

    /// The EXIF's TIFF structure: the first EXIF block, its offset
    /// header skipped; none without one, or for one past
    /// [`MOST_BYTES`] or not a TIFF structure.
    fn exif(&self) -> Option<Vec<u8>> {
        let api = &self.lib.api;
        let filter = c"Exif".as_ptr();
        // SAFETY: a live handle and a NUL-terminated filter.
        let n = unsafe { (api.image_handle_get_number_of_metadata_blocks)(self.raw(), filter) };
        if n <= 0 {
            return None;
        }
        let mut ids = [0 as ffi::ItemId; 8];
        let count = n.min(ids.len() as c_int);
        // SAFETY: a buffer of `count` IDs.
        let got = unsafe {
            (api.image_handle_get_list_of_metadata_block_IDs)(
                self.raw(),
                filter,
                ids.as_mut_ptr(),
                count,
            )
        };
        if got <= 0 || got > count {
            return None;
        }
        let id = ids[0];
        // SAFETY: a live handle and one of its own block IDs.
        let len = unsafe { (api.image_handle_get_metadata_size)(self.raw(), id) };
        if !(4..=MOST_BYTES).contains(&len) {
            return None;
        }
        let mut block = vec![0u8; len];
        // SAFETY: a buffer of exactly the size libheif gave.
        let e =
            unsafe { (api.image_handle_get_metadata)(self.raw(), id, block.as_mut_ptr().cast()) };
        if e.code != ffi::OK {
            log::warn!("a HEIF's EXIF could not be read: {}", message(&e));
            return None;
        }
        tiff_of_exif(&block)
    }

    /// Its thumbnails, as handles.
    fn thumbnails(&self) -> Vec<Handle<'c>> {
        let api = &self.lib.api;
        // SAFETY: a live handle.
        let n = unsafe { (api.image_handle_get_number_of_thumbnails)(self.raw()) };
        if n <= 0 {
            return Vec::new();
        }
        let mut ids = [0 as ffi::ItemId; 8];
        let count = n.min(ids.len() as c_int);
        // SAFETY: a buffer of `count` IDs.
        let got = unsafe {
            (api.image_handle_get_list_of_thumbnail_IDs)(self.raw(), ids.as_mut_ptr(), count)
        };
        let got = usize::try_from(got).unwrap_or(0).min(count as usize);
        ids[..got]
            .iter()
            .filter_map(|&id| {
                let mut out = null_mut();
                // SAFETY: a live handle and one of its thumbnails' IDs;
                // `out` is ours on success.
                let e = unsafe { (api.image_handle_get_thumbnail)(self.raw(), id, &mut out) };
                if e.code == ffi::OK {
                    Handle::new(self.lib, out).ok()
                } else {
                    None
                }
            })
            .collect()
    }

    /// The image decoded, upright, as interleaved RGB at 8 bits or, for
    /// a deeper file, 16; its declared size held to the picture cap
    /// before a sample is asked for.
    fn decode(&self) -> Result<DynamicImage> {
        let (w, h) = self
            .size()
            .ok_or_else(|| Error::Decode("a HEIF that gives no size".into()))?;
        super::within_cap(w, h)?;
        let deep = self.deep();
        let chroma = if deep {
            ffi::CHROMA_RRGGBB_LE
        } else {
            ffi::CHROMA_RGB
        };
        let mut out = null_mut();
        // SAFETY: a live handle; NULL options are libheif's defaults;
        // `out` is ours on success.
        let e = unsafe {
            (self.lib.api.decode_image)(self.raw(), &mut out, ffi::COLORSPACE_RGB, chroma, null())
        };
        checked(e, "could not decode the image")?;
        let image = Img {
            lib: self.lib,
            ptr: NonNull::new(out)
                .ok_or_else(|| Error::Decode("libheif decoded nothing".into()))?,
        };
        image.samples(deep)
    }
}

/// A decoded image, released when dropped.
struct Img<'c> {
    lib: &'c Loaded,
    ptr: NonNull<ffi::Image>,
}

impl Drop for Img<'_> {
    fn drop(&mut self) {
        // SAFETY: ours, released once, after its plane is read.
        unsafe { (self.lib.api.image_release)(self.ptr.as_ptr()) }
    }
}

impl Img<'_> {
    /// The interleaved plane's samples, three a pixel, rows end to end:
    /// bytes for an 8-bit image, and for a deeper one 16-bit words
    /// scaled from its depth to the whole range.
    fn samples(&self, deep: bool) -> Result<DynamicImage> {
        let api = &self.lib.api;
        let img = self.ptr.as_ptr();
        let channel = ffi::CHANNEL_INTERLEAVED;
        // SAFETY: a live image.
        let (w, h) = unsafe {
            (
                (api.image_get_width)(img, channel),
                (api.image_get_height)(img, channel),
            )
        };
        let (Ok(w), Ok(h)) = (u32::try_from(w), u32::try_from(h)) else {
            return Err(Error::Decode("libheif decoded no RGB plane".into()));
        };
        if w == 0 || h == 0 {
            return Err(Error::Unsupported("an empty picture".into()));
        }
        super::within_cap(w, h)?;
        let mut stride: c_int = 0;
        // SAFETY: a live image; the plane is its own, read while it is
        // held.
        let base = unsafe { (api.image_get_plane_readonly)(img, channel, &mut stride) };
        let too_large = || Error::Unsupported(format!("a {w} by {h} picture is too large to hold"));
        let row = (w as usize)
            .checked_mul(if deep { 6 } else { 3 })
            .ok_or_else(too_large)?;
        let stride = usize::try_from(stride).unwrap_or(0);
        if base.is_null() || stride < row {
            return Err(Error::Decode(
                "libheif gave a plane shorter than its rows".into(),
            ));
        }
        let span = stride
            .checked_mul(h as usize - 1)
            .and_then(|s| s.checked_add(row))
            .ok_or_else(too_large)?;
        // SAFETY: libheif's plane holds `h` rows `stride` bytes apart,
        // each at least `row` long (checked above), and stays put while
        // the image is held, which is past this function.
        let plane = unsafe { std::slice::from_raw_parts(base, span) };
        let rows = (0..h as usize).map(|y| &plane[y * stride..][..row]);
        if !deep {
            let mut px = Vec::new();
            px.try_reserve_exact(row * h as usize)
                .map_err(|_| too_large())?;
            rows.for_each(|r| px.extend_from_slice(r));
            return ImageBuffer::<Rgb<u8>, _>::from_raw(w, h, px)
                .map(DynamicImage::ImageRgb8)
                .ok_or_else(too_large);
        }
        // SAFETY: a live image.
        let bits = unsafe { (api.image_get_bits_per_pixel_range)(img, channel) };
        if !(9..=16).contains(&bits) {
            return Err(Error::Unsupported(format!(
                "a HEIF of {bits} bits a sample"
            )));
        }
        let top = (1u32 << bits) - 1;
        let words = 3 * w as usize;
        let mut px: Vec<u16> = Vec::new();
        px.try_reserve_exact(words * h as usize)
            .map_err(|_| too_large())?;
        px.resize(words * h as usize, 0);
        px.par_chunks_mut(words)
            .zip(rows.collect::<Vec<_>>())
            .for_each(|(out, r)| {
                for (o, b) in out.iter_mut().zip(r.as_chunks::<2>().0) {
                    let v = u32::from(u16::from_le_bytes(*b)).min(top);
                    *o = ((v * 65535 + top / 2) / top) as u16;
                }
            });
        ImageBuffer::<Rgb<u16>, _>::from_raw(w, h, px)
            .map(DynamicImage::ImageRgb16)
            .ok_or_else(too_large)
    }
}

/// A HEIF's EXIF block as its TIFF structure: the 4-byte big-endian
/// offset to the TIFF header skipped, and an `Exif\0\0` before it, as
/// some writers leave with an offset of 0. None for a block too short
/// or whose structure does not open as a TIFF's.
fn tiff_of_exif(block: &[u8]) -> Option<Vec<u8>> {
    let offset = u32::from_be_bytes(block.get(..4)?.try_into().ok()?);
    let start = 4usize.checked_add(usize::try_from(offset).ok()?)?;
    let mut tiff = block.get(start..)?;
    if let Some(rest) = tiff.strip_prefix(b"Exif\0\0") {
        tiff = rest;
    }
    (tiff.starts_with(b"II*\0") || tiff.starts_with(b"MM\0*")).then(|| tiff.to_vec())
}

/// A HEIF's color: an ICC profile, an nclx one's code points (ITU-T
/// H.273), or neither.
#[derive(Debug, Clone, PartialEq)]
enum Profile {
    Icc(Vec<u8>),
    Nclx { primaries: c_int, transfer: c_int },
    None,
}

/// An nclx transfer, to linear light where 1.0 is the diffuse white.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Transfer {
    Srgb,
    /// BT.709's, and BT.601's and BT.2020's, which are the same curve:
    /// the camera's encoding, undone.
    Bt709,
    Linear,
    Gamma(f32),
    /// SMPTE ST 2084, its 203 cd/m² (BT.2408's diffuse white) at 1.0.
    Pq,
    /// ARIB STD-B67, through BT.2100's display transform at 1000 cd/m²,
    /// which puts its 75% signal at 203 cd/m², then as PQ's.
    Hlg,
}

/// The diffuse white of BT.2408, in cd/m².
const DIFFUSE_WHITE: f32 = 203.0;

impl Transfer {
    /// The code point's curve; none for one not known here.
    fn of(code: c_int) -> Option<Transfer> {
        Some(match code {
            // Unspecified: taken as sRGB, as a JPEG without a profile is.
            2 | 13 => Transfer::Srgb,
            1 | 6 | 14 | 15 => Transfer::Bt709,
            4 => Transfer::Gamma(2.2),
            5 => Transfer::Gamma(2.8),
            8 => Transfer::Linear,
            16 => Transfer::Pq,
            18 => Transfer::Hlg,
            _ => return None,
        })
    }

    fn name(self) -> &'static str {
        match self {
            Transfer::Srgb => "sRGB",
            Transfer::Bt709 => "BT.709",
            Transfer::Linear => "linear",
            Transfer::Gamma(_) => "gamma",
            Transfer::Pq => "PQ",
            Transfer::Hlg => "HLG",
        }
    }

    /// An encoded value, 0 to 1, as linear light. HLG's here is its
    /// scene light alone; [`hlg_display`] makes it the display's.
    fn linear(self, v: f32) -> f32 {
        let v = v.clamp(0.0, 1.0);
        match self {
            Transfer::Srgb => crate::color::srgb_decode(v),
            Transfer::Bt709 => {
                if v < 0.081 {
                    v / 4.5
                } else {
                    ((v + 0.099) / 1.099).powf(1.0 / 0.45)
                }
            }
            Transfer::Linear => v,
            Transfer::Gamma(g) => v.powf(g),
            Transfer::Pq => {
                let (m1, m2) = (2610.0 / 16384.0, 2523.0 / 4096.0 * 128.0);
                let (c1, c2, c3) = (
                    3424.0 / 4096.0,
                    2413.0 / 4096.0 * 32.0,
                    2392.0 / 4096.0 * 32.0,
                );
                let p = v.powf(1.0 / m2);
                let nits = 10000.0 * ((p - c1).max(0.0) / (c2 - c3 * p)).powf(1.0 / m1);
                nits / DIFFUSE_WHITE
            }
            Transfer::Hlg => {
                let (a, b, c) = (0.178_832_77, 0.284_668_92, 0.559_910_7);
                if v <= 0.5 {
                    v * v / 3.0
                } else {
                    (((v - c) / a).exp() + b) / 12.0
                }
            }
        }
    }
}

/// HLG's scene light, three channels, as the display's at 1000 cd/m²
/// (BT.2100's OOTF, system gamma 1.2), over the diffuse white.
fn hlg_display(rgb: [f32; 3]) -> [f32; 3] {
    let y = 0.2627 * rgb[0] + 0.678 * rgb[1] + 0.0593 * rgb[2];
    let gain = 1000.0 * y.max(0.0).powf(0.2) / DIFFUSE_WHITE;
    rgb.map(|c| c * gain)
}

/// The nclx primaries' space and its name; none for one not known
/// here.
fn primaries_of(code: c_int) -> Option<(rawcolor::RgbSpace, &'static str)> {
    Some(match code {
        // Unspecified: taken as sRGB's.
        1 | 2 => (rawcolor::RgbSpace::SRGB, SRGB_PRIMARIES),
        9 => (rawcolor::RgbSpace::REC2020, "BT.2020"),
        12 => (rawcolor::RgbSpace::DISPLAY_P3, "Display P3"),
        _ => return None,
    })
}

/// sRGB's primaries' name, which are BT.709's.
const SRGB_PRIMARIES: &str = "BT.709";

/// Samples in an nclx profile's space taken to what the picture path
/// reads: as they are, with no profile, for sRGB's own; else extended
/// linear sRGB floats, and the space they came from named. A code point
/// not known here is taken as sRGB's, and said in the log.
fn by_nclx(
    samples: DynamicImage,
    primaries: c_int,
    transfer: c_int,
) -> Result<(DynamicImage, Option<String>)> {
    let space = primaries_of(primaries);
    let curve = Transfer::of(transfer);
    let (Some((space, space_name)), Some(curve)) = (space, curve) else {
        log::warn!(
            "a HEIF's nclx profile ({primaries}, {transfer}) is not one known here; taken as sRGB"
        );
        return Ok((samples, None));
    };
    if space_name == SRGB_PRIMARIES && curve == Transfer::Srgb {
        return Ok((samples, None));
    }
    let m = super::rows(
        &space
            .to_space_matrix(&rawcolor::RgbSpace::SRGB, crate::color::CAT)
            .ok_or(Error::NoCalibration)?,
    );
    let (w, h) = (samples.width(), samples.height());
    let sixteen = super::is_sixteen(&samples);
    let levels = if sixteen { 65536 } else { 256 };
    let lut: Vec<f32> = (0..levels)
        .map(|i| curve.linear(i as f32 / (levels - 1) as f32))
        .collect();
    let convert = |px: [usize; 3]| -> [f32; 3] {
        let mut lin = px.map(|i| lut[i]);
        if curve == Transfer::Hlg {
            lin = hlg_display(lin);
        }
        [0, 1, 2].map(|i| m[i][0] * lin[0] + m[i][1] * lin[1] + m[i][2] * lin[2])
    };
    let mut out = vec![0f32; w as usize * h as usize * 3];
    if sixteen {
        let px = samples.into_rgb16();
        out.par_chunks_mut(3)
            .zip(px.as_raw().par_chunks(3))
            .for_each(|(o, p)| o.copy_from_slice(&convert([0, 1, 2].map(|i| p[i] as usize))));
    } else {
        let px = samples.into_rgb8();
        out.par_chunks_mut(3)
            .zip(px.as_raw().par_chunks(3))
            .for_each(|(o, p)| o.copy_from_slice(&convert([0, 1, 2].map(|i| p[i] as usize))));
    }
    let image = ImageBuffer::<Rgb<f32>, _>::from_raw(w, h, out)
        .ok_or_else(|| Error::Unsupported("a picture too large to hold".into()))?;
    Ok((
        DynamicImage::ImageRgb32F(image),
        Some(format!(
            "{space_name} primaries with the {} curve",
            curve.name()
        )),
    ))
}

/// What a HEIF's structure says without a sample decoded.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Header {
    /// The primary image's size, upright: its rotation and crop
    /// applied, as libheif decodes it.
    pub size: Option<(u32, u32)>,
    /// The turn the file applies to its stored samples, as an EXIF tag
    /// would say it: from its rotation and mirror properties where the
    /// library lists them, else the EXIF's own tag.
    pub orientation: Orientation,
    /// The EXIF's TIFF structure.
    pub exif: Option<Vec<u8>>,
}

impl Header {
    /// The stance a JPEG's would be: the file's turn, and the size
    /// before it, which is what the Mac's decoder reports.
    pub fn stance(&self) -> super::Stance {
        use Orientation::*;
        let sideways = matches!(
            self.orientation,
            Rotate90 | Rotate270 | Transpose | Transverse
        );
        let size = self
            .size
            .map(|(w, h)| if sideways { (h, w) } else { (w, h) });
        (self.orientation, size)
    }

    /// The EXIF's tags as a JPEG's are read, its orientation tag the
    /// file's turn ([`Header::orientation`]) as the Mac's decoder
    /// reports it, and the picture taken unturned: libheif has turned
    /// its samples already.
    pub fn tags(&self) -> super::Tags {
        let mut tags = self
            .exif
            .as_deref()
            .and_then(super::read_tags)
            .unwrap_or_else(|| super::Tags {
                metadata: super::blank_metadata(),
                orientation: Orientation::Normal,
                make: String::new(),
                model: String::new(),
            });
        tags.metadata.exif.orientation = Some(self.orientation.to_exif());
        tags.orientation = Orientation::Normal;
        tags
    }
}

/// What a HEIF decoded to.
pub(super) struct Decoded {
    pub header: Header,
    /// Upright: libheif has applied the file's turn.
    pub samples: DynamicImage,
    /// The ICC profile the samples are in; none for sRGB's, or when
    /// they were converted ([`Decoded::converted_from`]).
    pub icc: Option<Vec<u8>>,
    /// The space the samples were taken from to extended linear sRGB,
    /// when they were.
    pub converted_from: Option<String>,
}

fn library() -> Result<&'static Loaded> {
    status().map_err(|why| Error::Unsupported(why.to_string()))
}

fn header_of(ctx: &Ctx<'_>, primary: &Handle<'_>) -> Header {
    let exif = primary.exif();
    let orientation = ctx
        .turn()
        .or_else(|| {
            exif.as_deref()
                .and_then(super::read_tags)
                .map(|t| t.orientation)
        })
        .unwrap_or_default();
    Header {
        size: primary.size(),
        orientation,
        exif,
    }
}

/// The header of the file at `path`: its structure and its EXIF read,
/// no sample.
pub(super) fn header_path(path: &Path) -> Result<Header> {
    let ctx = Ctx::from_file(library()?, path)?;
    let primary = ctx.primary()?;
    Ok(header_of(&ctx, &primary))
}

/// The primary image of a HEIF held in memory, decoded whole.
pub(super) fn decode(bytes: &[u8]) -> Result<Decoded> {
    let ctx = Ctx::from_bytes(library()?, bytes)?;
    let primary = ctx.primary()?;
    decoded(header_of(&ctx, &primary), &primary, primary.profile())
}

/// The file at `path` decoded whole, or with `long_edge` its embedded
/// thumbnail where it has one that long or longer and of the same
/// shape, read alone: the coded data of the image is then not read.
pub(super) fn decode_path_at(path: &Path, long_edge: Option<u32>) -> Result<Decoded> {
    let ctx = Ctx::from_file(library()?, path)?;
    let primary = ctx.primary()?;
    let header = header_of(&ctx, &primary);
    if let (Some(edge), Some(size)) = (long_edge, header.size)
        && let Some(small) = thumbnail_for(&primary, size, edge)
    {
        let profile = match small.profile() {
            Profile::None => primary.profile(),
            own => own,
        };
        // A thumbnail that will not decode is no reason to lose the
        // picture: we say why once, and read the image itself.
        match decoded(header.clone(), &small, profile) {
            Ok(thumb) => return Ok(thumb),
            Err(e) => log::warn!(
                "a HEIF's thumbnail of {} could not be read, so its image is: {e}",
                path.file_name().unwrap_or_default().to_string_lossy()
            ),
        }
    }
    decoded(header, &primary, primary.profile())
}

/// The smallest of the image's thumbnails `edge` or longer on its long
/// side whose shape is the image's (`size`), to a hundredth.
fn thumbnail_for<'c>(primary: &Handle<'c>, size: (u32, u32), edge: u32) -> Option<Handle<'c>> {
    let aspect = |(w, h): (u32, u32)| f64::from(w) / f64::from(h);
    primary
        .thumbnails()
        .into_iter()
        .filter_map(|t| Some((t.size()?, t)))
        .filter(|&((w, h), _)| {
            w.max(h) >= edge && (aspect((w, h)) / aspect(size) - 1.0).abs() < 0.01
        })
        .min_by_key(|&((w, h), _)| u64::from(w) * u64::from(h))
        .map(|(_, t)| t)
}

fn decoded(header: Header, image: &Handle<'_>, profile: Profile) -> Result<Decoded> {
    let samples = image.decode()?;
    let (samples, icc, converted_from) = match profile {
        Profile::Icc(icc) => (samples, Some(icc), None),
        Profile::None => (samples, None, None),
        Profile::Nclx {
            primaries,
            transfer,
        } => {
            let (samples, from) = by_nclx(samples, primaries, transfer)?;
            (samples, None, from)
        }
    };
    Ok(Decoded {
        header,
        samples,
        icc,
        converted_from,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// A library of the test's own: each name to a function, the ones
    /// never called to one that would fail the test.
    struct Table(HashMap<&'static str, *const c_void>);

    impl Symbols for Table {
        fn address(&self, name: &str) -> Option<*const c_void> {
            self.0.get(name).copied()
        }
    }

    extern "C" fn never() {
        panic!("a function the check does not call was called");
    }
    extern "C" fn v1_11() -> u32 {
        0x010B_0300
    }
    extern "C" fn v1_17() -> u32 {
        0x0111_0600
    }
    extern "C" fn hevc_yes(_: c_int) -> c_int {
        1
    }
    extern "C" fn hevc_no(_: c_int) -> c_int {
        0
    }

    /// Every function [`Api`] needs, the version and the decoder query
    /// as given.
    fn table(version: extern "C" fn() -> u32, hevc: extern "C" fn(c_int) -> c_int) -> Table {
        let mut t: HashMap<&'static str, *const c_void> = Api::NAMES
            .iter()
            .map(|&n| (n, never as *const c_void))
            .collect();
        t.insert("heif_get_version_number", version as *const c_void);
        t.insert("heif_have_decoder_for_format", hevc as *const c_void);
        Table(t)
    }

    /// The loader's every way off, each a line of its own, and its one
    /// way on, through a table that stands in for the library.
    #[test]
    fn the_loader_refuses_an_old_a_short_and_an_hevc_less_library() {
        let on = check(&table(v1_17, hevc_yes)).unwrap();
        assert_eq!(on.version, (1, 17, 6));
        assert!(on.later.init.is_none());

        let old = check(&table(v1_11, hevc_yes)).err().unwrap();
        assert_eq!(
            old,
            Unavailable::TooOld {
                version: (1, 11, 3)
            }
        );
        let line = old.to_string();
        assert!(line.contains("1.11.3") && line.contains("1.12.0"), "{line}");

        let mut short = table(v1_17, hevc_yes);
        short.0.remove("heif_decode_image");
        assert_eq!(
            check(&short).err().unwrap(),
            Unavailable::Missing {
                version: (1, 17, 6),
                function: "heif_decode_image"
            }
        );
        let mut versionless = table(v1_17, hevc_yes);
        versionless.0.remove("heif_get_version_number");
        assert!(matches!(
            check(&versionless),
            Err(Unavailable::Missing { .. })
        ));

        let bare = check(&table(v1_17, hevc_no)).err().unwrap();
        assert_eq!(
            bare,
            Unavailable::NoHevc {
                version: (1, 17, 6)
            }
        );
        let line = bare.to_string();
        assert!(line.contains("loaded but has no HEVC decoder"), "{line}");
        for line in [line, old.to_string()] {
            assert!(
                line.starts_with("HEIF pictures are passed over: "),
                "{line}"
            );
            assert!(!line.contains('\n'));
        }
    }

    /// No library under any name: the last one's reason, said, through
    /// the real loader on a name no system has.
    #[test]
    fn an_absent_library_is_said_with_why() {
        let gone = open_first(&["libheif-greycard-absent.so.9"], open)
            .err()
            .unwrap();
        let Unavailable::NotFound { why } = &gone else {
            panic!("{gone:?}");
        };
        assert!(!why.is_empty());
        assert!(gone.to_string().contains("no libheif found"), "{gone}");
        // The first that opens is taken, and its name said.
        let first = open_first(&["a", "b", "c"], |n| {
            if n == "a" {
                Err("no".into())
            } else {
                Ok(n.len())
            }
        });
        assert_eq!(first.unwrap(), (1, "b"));
        assert!(matches!(
            open_first(&[], |_| Ok(())),
            Err(Unavailable::NotFound { .. })
        ));
    }

    /// A mirror after a turn, against the eight symmetries composed by
    /// hand on a picture of four distinct corners.
    #[test]
    fn a_mirror_after_a_turn_is_the_tag_that_does_both() {
        // A corner's place after a symmetry: (x, y) in -1..=1.
        type P = (i32, i32);
        let cw = |(x, y): P| (-y, x);
        let h = |(x, y): P| (-x, y);
        let v = |(x, y): P| (x, -y);
        let apply = |o: Orientation, p: P| {
            let (m, q) = match o {
                Orientation::Normal => (false, 0),
                Orientation::Rotate90 => (false, 1),
                Orientation::Rotate180 => (false, 2),
                Orientation::Rotate270 => (false, 3),
                Orientation::FlipHorizontal => (true, 0),
                Orientation::Transverse => (true, 1),
                Orientation::FlipVertical => (true, 2),
                Orientation::Transpose => (true, 3),
            };
            let mut p = if m { h(p) } else { p };
            for _ in 0..q {
                p = cw(p);
            }
            p
        };
        let corners: [P; 2] = [(-1, -1), (1, -1)];
        for code in 1..=8 {
            let o = Orientation::from_exif(code).unwrap();
            for (dir, flip) in [
                (ffi::MIRROR_HORIZONTAL, h as fn(P) -> P),
                (ffi::MIRROR_VERTICAL, v),
            ] {
                let got = mirrored(o, dir).unwrap();
                for c in corners {
                    assert_eq!(apply(got, c), flip(apply(o, c)), "{o:?} then {dir}");
                }
            }
        }
        assert_eq!(mirrored(Orientation::Normal, 7), None);
    }

    #[test]
    fn an_exif_block_is_its_tiff_structure() {
        let tiff = b"MM\0*\0\0\0\x08".to_vec();
        let at = |offset: u32, pre: &[u8]| [&offset.to_be_bytes()[..], pre, &tiff].concat();
        assert_eq!(tiff_of_exif(&at(0, b"")), Some(tiff.clone()));
        assert_eq!(tiff_of_exif(&at(6, b"Exif\0\0")), Some(tiff.clone()));
        assert_eq!(tiff_of_exif(&at(0, b"Exif\0\0")), Some(tiff.clone()));
        assert_eq!(tiff_of_exif(&at(u32::MAX, b"")), None);
        assert_eq!(tiff_of_exif(&at(2, b"")), None);
        assert_eq!(tiff_of_exif(&[0, 0]), None);
        assert_eq!(tiff_of_exif(&at(0, b"junk")), None);
    }

    /// The curves at the points their standards fix.
    #[test]
    fn the_nclx_curves_meet_their_standards() {
        let near = |a: f32, b: f32| (a - b).abs() < 2e-3 * b.max(1.0);
        assert!(near(Transfer::Srgb.linear(0.5), 0.214));
        assert!(near(Transfer::Bt709.linear(0.5), 0.2596));
        assert!(near(Transfer::Bt709.linear(0.081), 0.018));
        // PQ: 0.58 is 203 cd/m², 1.0 is 10000.
        assert!(
            near(Transfer::Pq.linear(0.5807), 1.0),
            "{}",
            Transfer::Pq.linear(0.5807)
        );
        assert!(near(Transfer::Pq.linear(1.0), 10000.0 / DIFFUSE_WHITE));
        assert_eq!(Transfer::Pq.linear(0.0), 0.0);
        // HLG: 75% grey is the diffuse white on a 1000 cd/m² display.
        let grey = Transfer::Hlg.linear(0.75);
        let shown = hlg_display([grey; 3]);
        assert!(near(shown[0], 1.0), "{shown:?}");
        assert!(near(Transfer::Hlg.linear(0.5), 1.0 / 12.0));
        assert_eq!(Transfer::of(99), None);
        assert_eq!(primaries_of(5), None);
    }

    /// The tables name no function twice.
    #[test]
    fn the_tables_are_apart() {
        for name in Later::NAMES {
            assert!(!Api::NAMES.contains(name), "{name}");
        }
        assert!(!Api::NAMES.contains(&ffi::GET_VERSION_NUMBER));
    }

    /// An nclx sRGB image stays as it is; a Display P3 one becomes
    /// linear sRGB floats, its red beyond sRGB's, and said.
    #[test]
    fn nclx_samples_are_taken_to_linear_srgb() {
        let px = |rgb: [u8; 3]| DynamicImage::ImageRgb8(ImageBuffer::from_pixel(2, 1, Rgb(rgb)));
        let (same, from) = by_nclx(px([200, 10, 10]), 1, 13).unwrap();
        assert!(matches!(same, DynamicImage::ImageRgb8(_)) && from.is_none());
        let (same, _) = by_nclx(px([200, 10, 10]), 77, 13).unwrap();
        assert!(matches!(same, DynamicImage::ImageRgb8(_)));
        let (p3, from) = by_nclx(px([255, 0, 0]), 12, 13).unwrap();
        assert_eq!(
            from.as_deref(),
            Some("Display P3 primaries with the sRGB curve")
        );
        let red = p3.to_rgb32f().get_pixel(0, 0).0;
        assert!(red[0] > 1.0 && red[1] < 0.0, "{red:?}");
        // White stays white whatever the primaries.
        let (white, _) = by_nclx(px([255; 3]), 9, 1).unwrap();
        let w = white.to_rgb32f().get_pixel(1, 0).0;
        assert!(w.iter().all(|c| (c - 1.0).abs() < 1e-3), "{w:?}");
    }
}

/// HEIFs made here through libheif's own encoder and read back; each
/// test says it is skipped and passes where libheif does not load or
/// has no HEVC encoder, since there is then nothing to read back. No
/// file a camera made is used.
#[cfg(test)]
mod made_here {
    use super::super::heif_colr::boxes;
    use super::*;
    use crate::image::WorkingImage;
    use ::rawler::formats::tiff::{DirectoryWriter, TiffWriter};
    use ::rawler::tags::{ExifTag, TiffCommonTag};
    use ffi::{Context, Image, ImageHandle};
    use std::ffi::{CString, c_char};

    ffi::table! {
        /// The encoder's functions, for the tests alone.
        struct Enc (Required) {
            context_get_encoder_for_format: fn(ctx: *mut Context, format: c_int, out: *mut *mut c_void) -> HeifError;
            encoder_release: fn(encoder: *mut c_void);
            encoder_set_lossy_quality: fn(encoder: *mut c_void, quality: c_int) -> HeifError;
            image_create: fn(w: c_int, h: c_int, colorspace: c_int, chroma: c_int, out: *mut *mut Image) -> HeifError;
            image_add_plane: fn(image: *mut Image, channel: c_int, w: c_int, h: c_int, depth: c_int) -> HeifError;
            image_get_plane: fn(image: *mut Image, channel: c_int, stride: *mut c_int) -> *mut u8;
            image_set_raw_color_profile:
                fn(image: *mut Image, kind: *const c_char, data: *const c_void, size: usize) -> HeifError;
            encoding_options_alloc: fn() -> *mut u8;
            encoding_options_free: fn(options: *mut u8);
            context_encode_image: fn(
                ctx: *mut Context,
                image: *const Image,
                encoder: *mut c_void,
                options: *const u8,
                out: *mut *mut ImageHandle
            ) -> HeifError;
            context_encode_thumbnail: fn(
                ctx: *mut Context,
                image: *const Image,
                master: *const ImageHandle,
                encoder: *mut c_void,
                options: *const u8,
                bbox: c_int,
                out: *mut *mut ImageHandle
            ) -> HeifError;
            context_add_exif_metadata:
                fn(ctx: *mut Context, handle: *const ImageHandle, data: *const c_void, size: c_int) -> HeifError;
            context_write_to_file: fn(ctx: *mut Context, name: *const c_char) -> HeifError;
            nclx_color_profile_alloc: fn() -> *mut ffi::Nclx;
            image_set_nclx_color_profile: fn(image: *mut Image, nclx: *const ffi::Nclx) -> HeifError;
        }
    }

    const W: usize = 48;
    const H: usize = 32;

    /// The gradient's sample at a pixel, 16 bits: red across, green
    /// down, blue a constant.
    fn gradient(x: usize, y: usize) -> [u16; 3] {
        [
            (x * 65535 / (W - 1)) as u16,
            (y * 65535 / (H - 1)) as u16,
            0x6000,
        ]
    }

    /// The library and its encoder's table; none, said, where either
    /// is missing.
    fn encoder() -> Option<(&'static Loaded, Enc)> {
        let lib = match status() {
            Ok(lib) => lib,
            Err(why) => {
                eprintln!("skipped: {why}");
                return None;
            }
        };
        let (library, _) = open_first(NAMES, open).ok()?;
        let enc = Enc::look_up(&library);
        // The same library the status opened, mapped once: never closed.
        std::mem::forget(library);
        match enc {
            Ok(enc) => Some((lib, enc)),
            Err(missing) => {
                eprintln!("skipped: libheif has no {missing}");
                None
            }
        }
    }

    /// What to write.
    struct Make<'a> {
        bits: c_int,
        /// The EXIF orientation libheif is asked to store as rotation
        /// and mirror properties.
        orientation: c_int,
        icc: Option<&'a [u8]>,
        exif: Option<&'a [u8]>,
        /// A thumbnail this long on its long side.
        thumbnail: Option<c_int>,
        /// An nclx profile's primaries and transfer code points.
        nclx: Option<(c_int, c_int)>,
    }

    /// The gradient written as a HEIC at `path`; false, said, where
    /// libheif will not.
    fn write(lib: &Loaded, enc: &Enc, make: &Make<'_>, path: &Path) -> bool {
        let ok = |e: HeifError, what: &str| {
            if e.code != ffi::OK {
                eprintln!("skipped: libheif could not {what}: {}", message(&e));
            }
            e.code == ffi::OK
        };
        let ctx = Ctx::new(lib, None).unwrap();
        let mut encoder = null_mut();
        // SAFETY: a live context; the encoder is ours on success.
        if !ok(
            unsafe {
                (enc.context_get_encoder_for_format)(
                    ctx.ptr.as_ptr(),
                    ffi::COMPRESSION_HEVC,
                    &mut encoder,
                )
            },
            "make an HEVC encoder",
        ) {
            return false;
        }
        let deep = make.bits > 8;
        let chroma = if deep {
            ffi::CHROMA_RRGGBB_LE
        } else {
            ffi::CHROMA_RGB
        };
        let mut image = null_mut();
        // SAFETY: each call on objects made here and live; every one is
        // released below.
        unsafe {
            (enc.encoder_set_lossy_quality)(encoder, 100);
            let made = ok(
                (enc.image_create)(
                    W as c_int,
                    H as c_int,
                    ffi::COLORSPACE_RGB,
                    chroma,
                    &mut image,
                ),
                "make an image",
            ) && ok(
                (enc.image_add_plane)(
                    image,
                    ffi::CHANNEL_INTERLEAVED,
                    W as c_int,
                    H as c_int,
                    make.bits,
                ),
                "add a plane",
            );
            let mut stride = 0;
            let plane = if made {
                (enc.image_get_plane)(image, ffi::CHANNEL_INTERLEAVED, &mut stride)
            } else {
                null_mut()
            };
            if !plane.is_null() {
                let top = (1u32 << make.bits) - 1;
                for y in 0..H {
                    let row = plane.add(y * stride as usize);
                    for x in 0..W {
                        let g = gradient(x, y);
                        for (c, &s) in g.iter().enumerate() {
                            let v = (u32::from(s) * top + 32767) / 65535;
                            if deep {
                                let le = (v as u16).to_le_bytes();
                                *row.add((x * 3 + c) * 2) = le[0];
                                *row.add((x * 3 + c) * 2 + 1) = le[1];
                            } else {
                                *row.add(x * 3 + c) = v as u8;
                            }
                        }
                    }
                }
            }
            let profiled = match make.icc {
                Some(icc) if !plane.is_null() => ok(
                    (enc.image_set_raw_color_profile)(
                        image,
                        c"prof".as_ptr(),
                        icc.as_ptr().cast(),
                        icc.len(),
                    ),
                    "set the profile",
                ),
                _ => !plane.is_null(),
            };
            let profiled = match make.nclx {
                Some((primaries, transfer)) if profiled => {
                    let nclx = (enc.nclx_color_profile_alloc)();
                    // Version 1's fields, read back above the same way;
                    // the matrix is BT.709's and the range full.
                    (*nclx).color_primaries = primaries;
                    (*nclx).transfer_characteristics = transfer;
                    (*nclx).matrix_coefficients = 1;
                    (*nclx).full_range_flag = 1;
                    let set = ok(
                        (enc.image_set_nclx_color_profile)(image, nclx),
                        "set the nclx profile",
                    );
                    (lib.api.nclx_color_profile_free)(nclx);
                    set
                }
                _ => profiled,
            };
            let options = (enc.encoding_options_alloc)();
            // Version 5 on: the orientation, an enum after three bytes,
            // a byte, a pointer, and a byte.
            if !options.is_null() && *options >= 5 {
                options
                    .add(20)
                    .cast::<c_int>()
                    .write_unaligned(make.orientation);
            }
            let mut handle = null_mut();
            let encoded = profiled
                && ok(
                    (enc.context_encode_image)(
                        ctx.ptr.as_ptr(),
                        image,
                        encoder,
                        options,
                        &mut handle,
                    ),
                    "encode",
                );
            let thumbed = match make.thumbnail {
                Some(bbox) if encoded => {
                    let mut thumb = null_mut();
                    let done = ok(
                        (enc.context_encode_thumbnail)(
                            ctx.ptr.as_ptr(),
                            image,
                            handle,
                            encoder,
                            options,
                            bbox,
                            &mut thumb,
                        ),
                        "encode a thumbnail",
                    );
                    (lib.api.image_handle_release)(thumb);
                    done
                }
                _ => encoded,
            };
            let tagged = match make.exif {
                Some(exif) if thumbed => ok(
                    (enc.context_add_exif_metadata)(
                        ctx.ptr.as_ptr(),
                        handle,
                        exif.as_ptr().cast(),
                        exif.len() as c_int,
                    ),
                    "add the EXIF",
                ),
                _ => thumbed,
            };
            let name = CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
            let written = tagged
                && ok(
                    (enc.context_write_to_file)(ctx.ptr.as_ptr(), name.as_ptr()),
                    "write",
                );
            (lib.api.image_handle_release)(handle);
            (enc.encoding_options_free)(options);
            (lib.api.image_release)(image);
            (enc.encoder_release)(encoder);
            written
        }
    }

    /// An EXIF structure with a camera, a time, and an orientation tag.
    fn exif(orientation: u16) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        {
            let mut tiff = TiffWriter::new(&mut out).unwrap();
            let mut root = DirectoryWriter::new();
            let mut sub = DirectoryWriter::new();
            root.add_tag(ExifTag::Make, "Apple");
            root.add_tag(ExifTag::Model, "iPhone 15 Pro");
            root.add_tag(ExifTag::Orientation, orientation);
            sub.add_tag(ExifTag::DateTimeOriginal, "2026:05:01 10:20:30");
            sub.add_tag(ExifTag::LensModel, "iPhone 15 Pro back camera");
            sub.add_tag(ExifTag::ISOSpeedRatings, 80u16);
            let off = sub.build(&mut tiff).unwrap();
            root.add_tag(TiffCommonTag::ExifIFDPointer, off);
            tiff.build(root).unwrap();
        }
        out.into_inner()
    }

    fn p3() -> Vec<u8> {
        super::super::tests::profile(
            [0.5151, 0.2412, -0.0011],
            [0.2920, 0.6922, 0.0419],
            [0.1571, 0.0666, 0.7841],
            "Display P3",
        )
    }

    /// The gradient as stored, turned as `o` says, against `got`: the
    /// worst and the mean difference, as fractions of the range.
    fn off(got: &DynamicImage, o: Orientation) -> (f64, f64) {
        let mut stored = WorkingImage::new(W, H);
        for y in 0..H {
            for x in 0..W {
                let g = gradient(x, y).map(|v| f32::from(v) / 65535.0);
                stored.data[(y * W + x) * 3..][..3].copy_from_slice(&g);
            }
        }
        let want = crate::develop::orient(stored, o);
        let got = got.to_rgb32f();
        assert_eq!(
            (got.width() as usize, got.height() as usize),
            (want.width, want.height)
        );
        let (mut worst, mut sum) = (0f64, 0f64);
        for (a, b) in got.as_raw().iter().zip(&want.data) {
            let d = f64::from((a - b).abs());
            worst = worst.max(d);
            sum += d;
        }
        (worst, sum / want.data.len() as f64)
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        super::super::tests::scratch(name)
    }

    /// An 8-bit HEIC on its side, in Display P3, with EXIF: read back
    /// upright, its profile and tags as a JPEG's, and the stance, the
    /// probe, the samples, and the decode all agree, the turn reported
    /// as the Mac's decoder reports it.
    #[test]
    fn a_heic_made_here_reads_back_upright_with_its_profile_and_tags() {
        let Some((lib, enc)) = encoder() else { return };
        let path = scratch("portrait.heic");
        let (icc, tags) = (p3(), exif(6));
        let make = Make {
            bits: 8,
            orientation: 6,
            icc: Some(&icc),
            exif: Some(&tags),
            thumbnail: None,
            nclx: None,
        };
        if !write(lib, &enc, &make, &path) {
            return;
        }
        let bytes = std::fs::read(&path).unwrap();
        assert!(super::super::is_heif(&bytes));

        let heif = decode(&bytes).unwrap();
        assert_eq!(heif.header.orientation, Orientation::Rotate90);
        assert_eq!(heif.header.size, Some((H as u32, W as u32)));
        assert_eq!(heif.icc.as_deref(), Some(icc.as_slice()));
        assert!(matches!(heif.samples, DynamicImage::ImageRgb8(_)));
        let (worst, mean) = off(&heif.samples, Orientation::Rotate90);
        assert!(worst < 0.06 && mean < 0.01, "worst {worst}, mean {mean}");

        let picture = super::super::decode_picture(&bytes).unwrap();
        assert_eq!((picture.image.width, picture.image.height), (H, W));
        assert_eq!(picture.space, "Display P3");
        assert_eq!(
            (picture.make.as_str(), picture.model.as_str()),
            ("Apple", "iPhone 15 Pro")
        );
        assert_eq!(picture.metadata.exif.orientation, Some(6));
        assert_eq!(picture.shot.iso, Some(80));

        assert_eq!(
            super::super::stance_path(&path).unwrap(),
            (Orientation::Rotate90, Some((W as u32, H as u32)))
        );
        let probe = super::super::probe_path(&path).unwrap();
        assert_eq!(probe.orientation, Orientation::Rotate90);
        assert_eq!(probe.taken.as_deref(), Some("2026:05:01 10:20:30"));
        assert_eq!(probe.iso, Some(80));
        let (samples, sample_icc, turn) = super::super::heif_samples_path(&path, None).unwrap();
        assert_eq!((samples.width(), samples.height()), (H as u32, W as u32));
        assert_eq!(turn, Orientation::Normal);
        assert_eq!(sample_icc, Some(icc.clone()));
        assert!(crate::decode::is_frame_path(&path));
        assert!(super::super::is_picture_path(&path));

        // Where libheif cannot list the properties (before 1.18), the
        // EXIF's tag says the turn, here the same.
        let older = Loaded {
            later: Later {
                item_get_transformation_properties: None,
                ..lib.later
            },
            ..*lib
        };
        let ctx = Ctx::from_bytes(&older, &bytes).unwrap();
        let primary = ctx.primary().unwrap();
        assert_eq!(ctx.turn(), None);
        assert_eq!(header_of(&ctx, &primary).orientation, Orientation::Rotate90);
        drop(primary);
        drop(ctx);
        crate::testing::remove_dir_retry(path.parent().unwrap());
    }

    /// A 10-bit HEIC comes back at 16 bits, scaled to the whole range.
    #[test]
    fn a_ten_bit_heic_comes_back_at_sixteen_bits() {
        let Some((lib, enc)) = encoder() else { return };
        let path = scratch("deep.heic");
        let make = Make {
            bits: 10,
            orientation: 1,
            icc: None,
            exif: None,
            thumbnail: None,
            nclx: None,
        };
        if !write(lib, &enc, &make, &path) {
            return;
        }
        let heif = decode(&std::fs::read(&path).unwrap()).unwrap();
        assert!(matches!(heif.samples, DynamicImage::ImageRgb16(_)));
        assert_eq!(heif.header.orientation, Orientation::Normal);
        assert_eq!(heif.icc, None);
        let (worst, mean) = off(&heif.samples, Orientation::Normal);
        assert!(worst < 0.06 && mean < 0.01, "worst {worst}, mean {mean}");
        // The scale reaches the top: the reddest column is near white.
        let top = heif.samples.to_rgb16().get_pixel(W as u32 - 1, 0).0[0];
        assert!(top > 60000, "{top}");
        let picture = super::super::decode_picture_path(&path).unwrap();
        assert_eq!(picture.bits, 16);
        crate::testing::remove_dir_retry(path.parent().unwrap());
    }

    /// A camera's `.hif` with an sRGB nclx opens every way; with PQ and
    /// with HLG, whatever it is named, it is refused every way: by its
    /// bytes, by its path, in a stance, a probe and the samples, and it
    /// is not listed.
    #[test]
    fn a_hif_opens_by_its_transfer() {
        let Some((lib, enc)) = encoder() else { return };
        // BT.709 primaries with the transfer: sRGB, PQ, then HLG.
        for (name, transfer, opens) in [
            ("srgb.hif", 13, true),
            ("pq.hif", 16, false),
            ("hlg.HIF", 18, false),
            ("pq.heic", 16, false),
        ] {
            let path = scratch(name);
            let make = Make {
                bits: 10,
                orientation: 1,
                icc: None,
                exif: None,
                thumbnail: None,
                nclx: Some((1, transfer)),
            };
            if !write(lib, &enc, &make, &path) {
                return;
            }
            let bytes = std::fs::read(&path).unwrap();
            assert_eq!(
                super::super::heif_colr::transfer(&bytes),
                Some(transfer as u16)
            );
            let refused = |e: Error| {
                assert!(
                    matches!(&e, Error::Unsupported(m) if m.contains("PQ or HLG")),
                    "{name}: {e}"
                );
            };
            assert!(super::super::is_picture_path(&path), "{name}");
            assert!(crate::decode::is_frame_path(&path), "{name}");
            assert_eq!(super::super::is_hdr_heif_file(&path), !opens, "{name}");
            let by_bytes = super::super::decode_picture(&bytes);
            let by_path = super::super::decode_picture_path(&path);
            let stance = super::super::stance_path(&path);
            let probe = super::super::probe_path(&path);
            let whole = super::super::heif_samples_path(&path, None);
            let small = super::super::heif_samples_path(&path, Some(16));
            if opens {
                assert_eq!(by_bytes.unwrap().bits, 16);
                assert_eq!(by_path.unwrap().bits, 16);
                stance.unwrap();
                probe.unwrap();
                assert!(matches!(whole.unwrap().0, DynamicImage::ImageRgb16(_)));
                small.unwrap();
            } else {
                refused(by_bytes.err().unwrap());
                refused(by_path.err().unwrap());
                refused(stance.err().unwrap());
                refused(probe.err().unwrap());
                refused(whole.err().unwrap());
                refused(small.err().unwrap());
            }
            crate::testing::remove_dir_retry(path.parent().unwrap());
        }
    }

    /// Every turn and mirror libheif writes is read back as the tag
    /// that says it, and the samples come upright by it.
    #[test]
    fn every_turn_and_mirror_reads_back_as_its_tag() {
        let Some((lib, enc)) = encoder() else { return };
        for code in 1..=8u16 {
            let path = scratch(&format!("turn-{code}.heic"));
            let make = Make {
                bits: 8,
                orientation: c_int::from(code),
                icc: None,
                exif: None,
                thumbnail: None,
                nclx: None,
            };
            if !write(lib, &enc, &make, &path) {
                return;
            }
            let want = Orientation::from_exif(code).unwrap();
            let header = header_path(&path).unwrap();
            assert_eq!(header.orientation, want, "{code}");
            let heif = decode(&std::fs::read(&path).unwrap()).unwrap();
            let (worst, mean) = off(&heif.samples, want);
            assert!(
                worst < 0.06 && mean < 0.01,
                "{code}: worst {worst}, mean {mean}"
            );
            crate::testing::remove_dir_retry(path.parent().unwrap());
        }
    }

    /// A thumbnail the file carries is taken for a small picture when
    /// it is long enough, and the image itself otherwise.
    #[test]
    fn a_thumbnail_the_file_carries_serves_a_small_picture() {
        let Some((lib, enc)) = encoder() else { return };
        let path = scratch("thumbed.heic");
        let icc = p3();
        let make = Make {
            bits: 8,
            orientation: 6,
            icc: Some(&icc),
            exif: None,
            thumbnail: Some(24),
            nclx: None,
        };
        if !write(lib, &enc, &make, &path) {
            return;
        }
        let small = decode_path_at(&path, Some(16)).unwrap();
        let size = (small.samples.width(), small.samples.height());
        assert_eq!(size, (16, 24), "the thumbnail, upright");
        assert_eq!(small.icc.as_deref(), Some(icc.as_slice()));
        assert_eq!(small.header.orientation, Orientation::Rotate90);
        // Longer than the thumbnail: the image.
        let whole = decode_path_at(&path, Some(40)).unwrap();
        assert_eq!(
            (whole.samples.width(), whole.samples.height()),
            (H as u32, W as u32)
        );
        let (samples, _, turn) = super::super::heif_samples_path(&path, Some(20)).unwrap();
        assert_eq!(
            (samples.width(), samples.height(), turn),
            (16, 24, Orientation::Normal)
        );
        crate::testing::remove_dir_retry(path.parent().unwrap());
    }

    /// `n` bytes at `*at` of `buf`, big-endian, moved past.
    fn number(buf: &[u8], at: &mut usize, n: usize) -> Option<u64> {
        let mut value = 0;
        for b in buf.get(*at..*at + n)? {
            value = (value << 8) | u64::from(*b);
        }
        *at += n;
        Some(value)
    }

    /// Every item extent of a HEIF's `iloc`, as (item id, offset, len).
    fn item_extents(file: &[u8]) -> Vec<(u32, usize, usize)> {
        let meta = boxes(file).find(|b| &b.kind == b"meta").unwrap();
        let iloc = boxes(meta.body.get(4..).unwrap())
            .find(|b| &b.kind == b"iloc")
            .unwrap();
        let b = iloc.body;
        let version = b[0];
        let mut at = 4;
        let sizes = b[at];
        at += 1;
        let (offset_size, length_size) = ((sizes >> 4) as usize, (sizes & 0xf) as usize);
        let sizes = b[at];
        at += 1;
        let base_size = (sizes >> 4) as usize;
        let index_size = if version >= 1 {
            (sizes & 0xf) as usize
        } else {
            0
        };
        let count = if version < 2 {
            number(b, &mut at, 2).unwrap() as usize
        } else {
            number(b, &mut at, 4).unwrap() as usize
        };
        let mut extents = Vec::new();
        for _ in 0..count {
            let id = if version < 2 {
                number(b, &mut at, 2).unwrap() as u32
            } else {
                number(b, &mut at, 4).unwrap() as u32
            };
            if version == 1 || version == 2 {
                at += 2;
            }
            at += 2;
            let base = number(b, &mut at, base_size).unwrap();
            let n = number(b, &mut at, 2).unwrap();
            for _ in 0..n {
                at += index_size;
                let offset = base + number(b, &mut at, offset_size).unwrap();
                let len = number(b, &mut at, length_size).unwrap();
                extents.push((id, offset as usize, len as usize));
            }
        }
        extents
    }

    /// The item a HEIF's `pitm` names as its primary.
    fn primary_item(file: &[u8]) -> u32 {
        let meta = boxes(file).find(|b| &b.kind == b"meta").unwrap();
        let pitm = boxes(meta.body.get(4..).unwrap())
            .find(|b| &b.kind == b"pitm")
            .unwrap();
        let mut at = 4;
        match pitm.body[0] {
            0 => number(pitm.body, &mut at, 2).unwrap() as u32,
            _ => number(pitm.body, &mut at, 4).unwrap() as u32,
        }
    }

    /// The one extent of the item that is not `primary`.
    fn other_extent(file: &[u8], primary: u32) -> (usize, usize) {
        let mut others: Vec<_> = item_extents(file)
            .into_iter()
            .filter(|&(id, _, _)| id != primary)
            .map(|(_, at, len)| (at, len))
            .collect();
        assert_eq!(others.len(), 1, "one thumbnail item");
        others.pop().unwrap()
    }

    /// A thumbnail that will not decode gives the image itself, as it
    /// would with no thumbnail; the image that will not decode is still
    /// the call's error. The thumbnail's coded extent, found in `iloc`,
    /// is overwritten, which no HEVC length prefix survives.
    #[test]
    fn a_thumbnail_that_will_not_decode_falls_back_to_the_image() {
        let Some((lib, enc)) = encoder() else { return };
        let path = scratch("broken-thumb.heic");
        let make = Make {
            bits: 8,
            orientation: 0,
            icc: None,
            exif: None,
            thumbnail: Some(24),
            nclx: None,
        };
        if !write(lib, &enc, &make, &path) {
            return;
        }
        let good = std::fs::read(&path).unwrap();
        let primary = primary_item(&good);
        let (at, len) = other_extent(&good, primary);
        assert!(at + len <= good.len() && len >= 16, "a coded thumbnail");
        let mut broken = good.clone();
        broken[at..at + len].fill(0xFF);
        std::fs::write(&path, &broken).unwrap();
        // The precondition: the thumbnail alone really fails here.
        {
            let ctx = Ctx::from_file(library().unwrap(), &path).unwrap();
            let primary = ctx.primary().unwrap();
            let thumbs = primary.thumbnails();
            assert_eq!(thumbs.len(), 1);
            assert!(thumbs[0].decode().is_err(), "the thumbnail must not decode");
        }
        let got = decode_path_at(&path, Some(16)).unwrap();
        assert_eq!(
            (got.samples.width(), got.samples.height()),
            (W as u32, H as u32),
            "the image, not the thumbnail"
        );
        let whole = decode_path_at(&path, None).unwrap();
        assert_eq!(got.samples.to_rgb8(), whole.samples.to_rgb8());
        // The picture cap still holds on the image the fallback reads:
        // the primary's declared size is made past the cap, in the
        // thumbnail's own shape, so the thumbnail is still the one
        // chosen and the image is refused.
        let ispes: Vec<usize> = broken
            .windows(4)
            .enumerate()
            .filter(|&(_, w)| w == b"ispe")
            .map(|(at, _)| at)
            .collect();
        assert_eq!(ispes.len(), 1);
        broken[ispes[0] + 8..ispes[0] + 16]
            .copy_from_slice(&[60000u32.to_be_bytes(), 40000u32.to_be_bytes()].concat());
        let claps: Vec<usize> = broken
            .windows(4)
            .enumerate()
            .filter(|&(_, w)| w == b"clap")
            .map(|(at, _)| at)
            .collect();
        assert_eq!(claps.len(), 2);
        broken[claps[0] + 4..claps[0] + 8].copy_from_slice(&60000u32.to_be_bytes());
        broken[claps[0] + 12..claps[0] + 16].copy_from_slice(&40000u32.to_be_bytes());
        std::fs::write(&path, &broken).unwrap();
        let err = decode_path_at(&path, Some(16)).err().unwrap();
        assert!(err.to_string().contains("megapixels"), "{err}");
        crate::testing::remove_dir_retry(path.parent().unwrap());
    }

    /// A thumbnail that decodes is read alone: the primary's coded
    /// extent is spoiled, and a long-edge read still gives the
    /// thumbnail, its size and its profile.
    #[test]
    fn a_thumbnail_is_read_without_the_image() {
        let Some((lib, enc)) = encoder() else { return };
        let path = scratch("thumb-alone.heic");
        let icc = p3();
        let make = Make {
            bits: 8,
            orientation: 1,
            icc: Some(&icc),
            exif: None,
            thumbnail: Some(24),
            nclx: None,
        };
        if !write(lib, &enc, &make, &path) {
            return;
        }
        let good = std::fs::read(&path).unwrap();
        let primary = primary_item(&good);
        let extents = item_extents(&good);
        let (_, at, len) = extents.iter().find(|&&(id, _, _)| id == primary).unwrap();
        let mut broken = good.clone();
        broken[*at..*at + *len].fill(0xFF);
        std::fs::write(&path, &broken).unwrap();
        let small = decode_path_at(&path, Some(16)).unwrap();
        assert_eq!(
            (small.samples.width(), small.samples.height()),
            (24, 16),
            "the thumbnail"
        );
        assert_eq!(small.icc.as_deref(), Some(icc.as_slice()));
        assert!(decode_path_at(&path, None).is_err(), "the image is spoiled");
        crate::testing::remove_dir_retry(path.parent().unwrap());
    }

    /// The reader libheif is given may be called from several threads
    /// at once: reads that race each take their own bytes, none twice
    /// and none missed. Needs no libheif.
    #[test]
    fn the_file_reader_serves_threads_without_a_race() {
        const WORDS: u64 = 4096;
        let path = scratch("words.bin");
        let bytes: Vec<u8> = (0..WORDS).flat_map(u64::to_le_bytes).collect();
        std::fs::write(&path, &bytes).unwrap();
        let reader = FileReader {
            len: bytes.len() as u64,
            state: Mutex::new(ReadState {
                file: File::open(&path).unwrap(),
                pos: 0,
            }),
        };
        let userdata = std::ptr::from_ref(&reader).cast_mut().cast::<c_void>() as usize;
        let mut seen: Vec<u64> = std::thread::scope(|s| {
            let threads: Vec<_> = (0..4)
                .map(|_| {
                    s.spawn(move || {
                        let mut got = Vec::new();
                        loop {
                            let mut word = [0u8; 8];
                            // SAFETY: a live reader, a buffer of its size.
                            let status = unsafe {
                                read_into(word.as_mut_ptr().cast(), 8, userdata as *mut c_void)
                            };
                            if status != 0 {
                                return got;
                            }
                            got.push(u64::from_le_bytes(word));
                        }
                    })
                })
                .collect();
            threads
                .into_iter()
                .flat_map(|t| t.join().unwrap())
                .collect()
        });
        seen.sort_unstable();
        assert_eq!(seen, (0..WORDS).collect::<Vec<_>>());
        // SAFETY: as above.
        assert_eq!(
            unsafe { get_position(userdata as *mut c_void) },
            bytes.len() as i64
        );
        // A seek past the end is refused and moves nothing.
        assert_eq!(
            unsafe { seek(bytes.len() as i64 + 1, userdata as *mut c_void) },
            1
        );
        assert_eq!(unsafe { seek(8, userdata as *mut c_void) }, 0);
        assert_eq!(unsafe { get_position(userdata as *mut c_void) }, 8);
        crate::testing::remove_dir_retry(path.parent().unwrap());
    }

    /// A file cut short anywhere, and one whose image claims a size far
    /// past the cap, are refused, never a crash.
    #[test]
    fn a_cut_file_and_a_huge_one_are_refused() {
        let Some((lib, enc)) = encoder() else { return };
        let path = scratch("whole.heic");
        let tags = exif(1);
        let make = Make {
            bits: 8,
            orientation: 1,
            icc: None,
            exif: Some(&tags),
            thumbnail: None,
            nclx: None,
        };
        if !write(lib, &enc, &make, &path) {
            return;
        }
        let bytes = std::fs::read(&path).unwrap();
        // A file with no EXIF ends in the coded image, so a cut of one
        // byte takes some of it; with EXIF (which libheif reads only
        // when asked) the last bytes are the tags, and the image reads.
        let bare_path = scratch("bare.heic");
        let bare_make = Make {
            bits: 8,
            orientation: 1,
            icc: None,
            exif: None,
            thumbnail: None,
            nclx: None,
        };
        if !write(lib, &enc, &bare_make, &bare_path) {
            return;
        }
        let bare = std::fs::read(&bare_path).unwrap();
        // Cut at a tenth, a half, and one byte short: each is refused,
        // by bytes and by path, as libheif checks every extent of
        // `iloc` against the file's end.
        let cuts = [
            (&bytes, bytes.len() / 10),
            (&bytes, bytes.len() / 2),
            (&bare, bare.len() / 10),
            (&bare, bare.len() / 2),
            (&bare, bare.len() - 1),
        ];
        for (whole, n) in cuts {
            let said = format!("{n} of {}", whole.len());
            assert!(decode(&whole[..n]).is_err(), "{said}");
            let cut = path.with_file_name(format!("cut-{n}-of-{}.heic", whole.len()));
            std::fs::write(&cut, &whole[..n]).unwrap();
            assert!(decode_path_at(&cut, None).is_err(), "{said}");
            // Not a crash, whatever it says.
            let _ = header_path(&cut);
        }
        // The image's declared size, its `ispe`, made 60000 square.
        let at = bytes.windows(4).position(|w| w == b"ispe").unwrap() + 8;
        let mut huge = bytes.clone();
        huge[at..at + 8]
            .copy_from_slice(&[60000u32.to_be_bytes(), 60000u32.to_be_bytes()].concat());
        let refused = decode(&huge).err().expect("refused");
        assert!(!refused.to_string().is_empty());
        crate::testing::remove_dir_retry(bare_path.parent().unwrap());
        crate::testing::remove_dir_retry(path.parent().unwrap());
    }

    /// A HEIF from a camera or a phone, named by `GREYCARD_HEIC_SAMPLE`
    /// (never one in the repository), read every way and timed; with
    /// `GREYCARD_HEIC_REFERENCE`, a PNG `heif-dec` made of it, compared
    /// sample for sample. Run by hand.
    #[test]
    #[ignore = "a sample file by hand"]
    fn a_sample_from_a_camera() {
        let Some(sample) = std::env::var_os("GREYCARD_HEIC_SAMPLE") else {
            eprintln!("skipped: GREYCARD_HEIC_SAMPLE names no file");
            return;
        };
        let path = std::path::PathBuf::from(sample);
        let t = std::time::Instant::now();
        let lib = status().unwrap();
        println!("libheif {} loaded in {:?}", said(lib.version), t.elapsed());
        let t = std::time::Instant::now();
        let stance = super::super::stance_path(&path).unwrap();
        println!("stance {stance:?} in {:?}", t.elapsed());
        let t = std::time::Instant::now();
        let probe = super::super::probe_path(&path).unwrap();
        println!("probe in {:?}: {probe:?}", t.elapsed());
        let t = std::time::Instant::now();
        let small = decode_path_at(&path, Some(256)).unwrap();
        println!(
            "thumbnail {}x{} in {:?}, profile {} bytes",
            small.samples.width(),
            small.samples.height(),
            t.elapsed(),
            small.icc.as_ref().map_or(0, Vec::len)
        );
        let t = std::time::Instant::now();
        let bytes = std::fs::read(&path).unwrap();
        let head = &bytes[..bytes.len().min(super::super::PROBE_HEAD)];
        println!(
            "transfer in the head: {:?}",
            super::super::heif_colr::transfer(head)
        );
        let heif = decode(&bytes).unwrap();
        println!(
            "decode {}x{} {:?} in {:?}; turn {:?}; converted {:?}",
            heif.samples.width(),
            heif.samples.height(),
            heif.samples.color(),
            t.elapsed(),
            heif.header.orientation,
            heif.converted_from
        );
        let t = std::time::Instant::now();
        let picture = super::super::decode_picture(&bytes).unwrap();
        println!(
            "picture {}x{} in {:?}: {} {}, space {:?}, white {:?}, shot {:?}",
            picture.image.width,
            picture.image.height,
            t.elapsed(),
            picture.make,
            picture.model,
            picture.space,
            picture.white,
            picture.shot
        );
        if let Some(reference) = std::env::var_os("GREYCARD_HEIC_REFERENCE") {
            let want = image::open(reference).unwrap().to_rgb8();
            let got = heif.samples.to_rgb8();
            assert_eq!(want.dimensions(), got.dimensions());
            let (mut worst, mut sum) = (0u8, 0u64);
            for (a, b) in got.as_raw().iter().zip(want.as_raw()) {
                let d = a.abs_diff(*b);
                worst = worst.max(d);
                sum += u64::from(d);
            }
            println!(
                "against the reference: worst {worst} levels, mean {:.4}",
                sum as f64 / got.as_raw().len() as f64
            );
        }
    }
}
