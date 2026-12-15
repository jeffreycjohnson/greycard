//! The capture sharpening on the GPU: the same deconvolution as
//! `greycard_core::develop::sharpen`, tile for tile and block for
//! block, so that the viewport shows what the export will hold.
//!
//! Four shaders: `sharpen_planes.wgsl` works the whole picture
//! (luminance, L*, the clip mask, the tile statistics behind the
//! automatic threshold, the blend mask and its blur); `sharpen_tiles.wgsl`
//! sets up, checks, and commits the Richardson–Lucy iterations in an
//! atlas of padded tiles (and holds the two-pass fallback for kernels too
//! wide for workgroup memory); `sharpen_iterate.wgsl`, specialized per
//! kernel half-width ([`iterate_source`]), runs each iteration in a single
//! fused pass; `sharpen_apply.wgsl` scales the channels by the result. What
//! the reference decides on the CPU between its
//! stages (which tile is flattest, and the threshold from it) is
//! decided on the CPU here too, from small read backs, with the
//! reference's own functions. With a guide, the picture before the
//! Detail section's local contrast, `guide_lstar` writes the guide's
//! L* over the picture's, so the threshold and the blend read what is
//! flat from it, as the reference's do.
//!
//! The picture's planes are R32Float textures rather than storage
//! buffers: a 45 MP plane is 180 MB, over the 128 MB a storage buffer
//! binding is allowed by default on the device the editor shares, and
//! a texture is limited by its side, not its bytes.
//!
//! How faithful, pass by pass. The deconvolution's blurs, the ratio
//! and the multiply, the blend blur, the contrast measure and the
//! sigmoid, the clip mask and its dilation, and the final scaling take
//! the reference's operations in the reference's order, so they are
//! the same to within the GPU compiler's freedom to fuse a multiply
//! and an add. Three places are not order-faithful: `l_star` uses a
//! power and a Newton step where the reference has `cbrt`; and the
//! tile statistics behind the automatic threshold and the row sums
//! behind the stats reduce a strided partial per thread and then a
//! tree, where the reference sums in sequence. A last-bit difference
//! is invisible in a pixel, but two decisions read it: a block's early
//! stop (an estimate a bit under half its blended start stops an
//! iteration earlier, and that block's picture is then a whole
//! iteration different) and the threshold search (the flattest tile,
//! and the threshold's 0.01 step). Neither has moved on any picture
//! tried; the tests hold the pictures to 1e-4 and the threshold to
//! equality, so if either ever does, the suite says so.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use greycard_core::develop::sharpen::{self as reference, SharpenOptions, SharpenStats, Threshold};
use greycard_core::image::WorkingImage;

use crate::plumbing::{
    PICTURE, PICTURE_OUT, SAMPLED, STORAGE_BUFFER, Uniforms, groups, layout, picture_texture,
    picture_view, pipeline, storage_texture, uniform,
};
use crate::{Context, Error, Image, Result};

/// The shaders' uniform, laid out as WGSL lays it out.
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    size: [u32; 2],
    tile: u32,
    border: u32,
    full: u32,
    cols: u32,
    rows: u32,
    c0: u32,
    b0: u32,
    iterations: u32,
    stop_early: u32,
    half: u32,
    taps: u32,
    threshold: f32,
    clip_level: f32,
    pedestal: f32,
    origin: [u32; 2],
    skip: u32,
    tsize: u32,
    count: [u32; 2],
    offset: u32,
    floor_pedestal: f32,
    level_scale: f32,
    /// The first row a whole-picture pass works: zero for the whole
    /// picture, a band's first under the background budget.
    row0: u32,
    pad: [u32; 2],
    /// The kernel's taps, `taps` of them: room for a merge's widest,
    /// `2 MOST_HALF + 1`.
    kernel: [[f32; 4]; 7],
}

const _: () = assert!(std::mem::size_of::<Params>() == 224);
const _: () = assert!(7 * 4 > 2 * reference::MOST_HALF);

/// The atlas's size, per plane: how many padded tiles are worked at
/// once. Larger is fewer batches; 96 MB is under a hundredth of a
/// second of traffic and holds a fifth of a 45 MP frame's tiles.
const ATLAS_BUDGET: u64 = 96 << 20;

/// The border an atlas slot is sized for on any frame of one pixel a
/// photosite: the widest `border_for` gives a kernel of up to
/// `HALF_CAP`, so one atlas made for a size fits any radius there. A
/// merge's wider kernel takes an atlas of its own border
/// ([`slot_border`]), so an ordinary frame pays nothing for it.
const BASE_BORDER: u32 = 8;

const _: () = assert!(reference::MOST_BORDER as u32 >= BASE_BORDER);

/// The border an atlas slot is sized for under a run whose tiles carry
/// `border`: [`BASE_BORDER`], or a merge's own when it is wider.
fn slot_border(border: u32) -> u32 {
    border.max(BASE_BORDER)
}

/// The atlas's layout for a `width` by `height` picture whose slots
/// carry `border`: the tile, the padded slot's side, and the slots
/// across and down.
fn atlas_shape(
    width: u32,
    height: u32,
    max_dimension: u32,
    atlas_budget: u64,
    border: u32,
) -> (u32, u32, u32, u32) {
    let tile = reference::tile_for(height as usize) as u32;
    let full_cap = tile + 2 * border;
    let tiles_across = width.div_ceil(tile);
    let bands = height.div_ceil(tile);
    let cap_cols = tiles_across.min(max_dimension / full_cap).max(1);
    let cap_tiles = (atlas_budget / (u64::from(full_cap) * u64::from(full_cap) * 4)).max(1);
    let cap_rows = (cap_tiles / u64::from(cap_cols)) as u32;
    let cap_rows = cap_rows.clamp(1, bands.min(max_dimension / full_cap).max(1));
    (tile, full_cap, cap_cols, cap_rows)
}

/// How long one submission of the sharpen's iterations is let run.
/// A driver resets a GPU whose one submission runs too long: Windows'
/// TDR after about 2 s, amdgpu's ring timeout after 10 s. An eighth of
/// the shorter leaves room for a measurement that came in low, a GPU
/// that slows as it warms, and the window's own frames queued behind;
/// and a quarter of a second between the window's chances to draw
/// keeps a slider drag live on a slow GPU.
pub const SUBMIT_BUDGET: Duration = Duration::from_millis(250);

/// How long one submission of a sharpen nobody waits on (the settle
/// after a first round that sharpened only what the window showed) is
/// let run: half a frame at 60 Hz. The window's frames share the queue
/// and wait behind whatever submission runs when they are sent; a pan
/// drawn while the settle runs stays smooth with this, and stuttered
/// at four frames a second under [`SUBMIT_BUDGET`] on a GPU whose
/// whole sharpen takes seconds.
pub const BACKGROUND_BUDGET: Duration = Duration::from_millis(8);

/// The iterations of the first submission on a context that has
/// timed none: one iteration over the first batch of tiles, a few
/// milliseconds on a discrete GPU and well under a second on the
/// slowest integrated one we know of.
const PROBE_ITERATIONS: u32 = 1;

/// How the sharpen's iterations are split into submissions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Batching {
    /// As many as [`SUBMIT_BUDGET`] holds at the rate the context
    /// last measured: the default.
    #[default]
    Paced,
    /// This many iterations of a batch of tiles a submission, for the
    /// tests: the planes must not depend on it.
    Every(u32),
    /// Every iteration in one submission, as before the budget: for
    /// measuring what the budget costs.
    Whole,
}

/// What the context has learned of its own speed, and how it splits.
pub(crate) struct Pace {
    batching: Mutex<Batching>,
    /// Seconds per padded pixel per iteration, as last measured: the
    /// next develop's first submission is sized from it.
    rate: Mutex<Option<f64>>,
    /// The pixel-iterations of the last submission timed: the next is
    /// never more than twice it, so a rate read fast (a chunk whose
    /// blocks had all stopped early, which skip the blurs) cannot
    /// oversize it by more than that.
    last: Mutex<Option<f64>>,
    /// The last run's submissions of its iterations.
    submits: AtomicU32,
    /// The atlas's bytes a plane, [`ATLAS_BUDGET`] but for a test that
    /// wants several batches of tiles from a small picture.
    atlas: Mutex<u64>,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            batching: Mutex::default(),
            rate: Mutex::default(),
            last: Mutex::default(),
            submits: AtomicU32::default(),
            atlas: Mutex::new(ATLAS_BUDGET),
        }
    }
}

/// The most submissions a run under [`BACKGROUND_BUDGET`] makes of its
/// iterations: on a device where one tile's iteration outlasts the
/// budget its batches hold more tiles and its submissions run longer
/// instead. Each is waited for (a tenth to half a millisecond of the
/// CPU's and the driver's), so two thousand cost under a second, where
/// a tile a submission would make some 125,000 at 102 MP.
const MOST_BACKGROUND_SUBMITS: f64 = 2000.0;

/// The pixel-iterations a submission may hold: what `budget` holds at
/// `rate`, at most twice the `last` submission timed; with no rate
/// yet, the `probe`.
fn cap_of(rate: Option<f64>, last: Option<f64>, probe: f64, budget: Duration) -> f64 {
    match rate {
        None => probe,
        Some(r) => {
            let cap = cap_for(r, budget);
            last.map_or(cap, |l| cap.min(2.0 * l))
        }
    }
}

/// The pixel-iterations that fit `budget` at `rate` seconds a
/// pixel-iteration.
fn cap_for(rate: f64, budget: Duration) -> f64 {
    budget.as_secs_f64() / rate.max(f64::MIN_POSITIVE)
}

/// The rate a submission of `queued` pixel-iterations that took
/// `took` shows.
fn rate_of(took: Duration, queued: f64) -> f64 {
    took.as_secs_f64() / queued.max(1.0)
}

/// The columns and rows of tiles of a batch: the atlas's `cap`, cut to
/// no more than the `fit` tiles one iteration of fits the budget in,
/// whole rows of the atlas's columns first, but to no fewer than
/// `fewest` (rounded up to whole rows, or to even pieces of a row), and
/// never to none.
fn batch_shape((cols, rows): (u32, u32), fit: f64, fewest: f64) -> (u32, u32) {
    let count = |v: f64| {
        if v.is_finite() {
            v.clamp(1.0, f64::from(u32::MAX)) as u32
        } else {
            u32::MAX
        }
    };
    let up = fewest.is_finite() && fewest > fit;
    let tiles = if up { count(fewest.ceil()) } else { count(fit) };
    if u64::from(cols) * u64::from(rows) <= u64::from(tiles) {
        (cols, rows)
    } else if tiles >= cols {
        let r = if up {
            tiles.div_ceil(cols)
        } else {
            tiles / cols
        };
        (cols, r.clamp(1, rows))
    } else if up {
        // Part of a row, cut evenly so that no piece is under the floor.
        let pieces = (cols / tiles).max(1);
        (cols.div_ceil(pieces), 1)
    } else {
        (tiles, 1)
    }
}

/// The iterations of a batch of `batch_px` padded pixels to record
/// next, `left` of them to go, into a submission already holding
/// `queued` pixel-iterations of a `cap`: as many as fit, and at least
/// one, since an iteration is not split.
fn chunk(cap: f64, queued: f64, batch_px: f64, left: u32) -> u32 {
    let room = ((cap - queued) / batch_px.max(1.0)).floor();
    let room = if room.is_finite() {
        room.clamp(1.0, f64::from(u32::MAX)) as u32
    } else {
        u32::MAX
    };
    room.min(left)
}

/// Number of `f32` elements in `sharpen_iterate.wgsl`'s workgroup shared array
/// `mem`.
const PATCH_MEMORY: u32 = 4000;

/// Workgroup storage bytes required by `sharpen_iterate.wgsl`: `mem` (16,000 B)
/// plus the two 4-byte workgroup flags (`wg_flag`, `wg_under`), each rounded up
/// to a 16-byte WebGPU workgroup-variable alignment multiple (16,032 B total,
/// within the default 16 KiB WebGPU limit).
const PATCH_STORAGE_BYTES: u32 = PATCH_MEMORY * 4 + 32;

/// Minimum output patch side required to use the fused single-pass iteration.
/// Below this (e.g., extra-wide multi-frame merge kernels with `half >= 7`),
/// the halo-to-output ratio becomes unfavorable and the two-pass tile shader
/// (`sharpen_tiles.wgsl`) is faster.
const MIN_ONE_PASS_PATCH: u32 = 16;

/// Threads per workgroup for the fused iteration pass (16x16, the WebGPU default
/// maximum).
const PATCH_THREADS: u32 = 256;

/// Returns whether a `patch x patch` output region and its `2 * half` estimate
/// halo, horizontal-blur scratch, and `half` ratio halo fit in [`PATCH_MEMORY`].
fn patch_fits(half: u32, patch: u32) -> bool {
    let (a, b) = (patch + 4 * half, patch + 2 * half);
    a * a + a * b + b * b <= PATCH_MEMORY
}

/// Chooses the workgroup patch side for a padded tile of side `full` and kernel
/// radius `half`: picks the widest patch (up to `BLOCK` = 32 so each patch
/// overlaps at most 2x2 blocks for [`mark_block`]) that fits workgroup memory,
/// then shrinks it evenly across the required patch count to minimize wasted
/// edge overhang.
pub(crate) fn patch_for(half: u32, full: u32) -> u32 {
    let widest = (1..=reference::BLOCK as u32)
        .rev()
        .find(|&p| patch_fits(half, p))
        .unwrap_or(1);
    let across = full.div_ceil(widest).max(1);
    full.div_ceil(across).max(1)
}

/// Generates specialized WGSL for a single-pass Richardson-Lucy iteration at
/// kernel radius `half` and workgroup tile side `patch`.
///
/// Unrolls both the per-thread work loops (`@each`) and the 1D convolution tap
/// sums (`taps_along`, `taps_down`) so Naga does not emit per-iteration loop
/// guards. Each addition is wrapped in `pinned(...)` so fast-math compilers
/// preserve exact loop summation order while still fusing multiply-adds.
pub(crate) fn iterate_source(half: u32, patch: u32) -> String {
    let sum = |term: &dyn Fn(u32) -> String| {
        let mut lines = String::new();
        lines.push_str(&format!("    var acc = w.k[0] * mem[{}];\n", term(0)));
        for k in 1..=2 * half {
            lines.push_str(&format!(
                "    acc = pinned(acc + w.k[{k}] * mem[{}], w.zero);\n",
                term(k)
            ));
        }
        lines.push_str("    return acc;\n");
        lines
    };
    let threads = PATCH_THREADS;
    let (sa, sb) = (patch + 4 * half, patch + 2 * half);
    let mut body = String::new();
    let mut saw_taps = false;
    let mut each_count = 0usize;
    for line in include_str!("sharpen_iterate.wgsl").lines() {
        if line.trim() == "@taps" {
            saw_taps = true;
            for k in 0..=2 * half {
                body.push_str(&format!("    w.k[{k}] = p.kernel[{}][{}];\n", k / 4, k % 4));
            }
            continue;
        }
        let Some((count, statement)) = line
            .trim()
            .strip_prefix("@each(")
            .and_then(|rest| rest.split_once(") "))
        else {
            body.push_str(line);
            body.push('\n');
            continue;
        };
        each_count += 1;
        let n = match count {
            "SA * SA" => sa * sa,
            "SA * SB" => sa * sb,
            "SB * SB" => sb * sb,
            "SB * PATCH" => sb * patch,
            "PATCH * PATCH" => patch * patch,
            other => unreachable!("no count {other} in sharpen_iterate.wgsl"),
        };
        for round in 0..n.div_ceil(threads) {
            let i = format!("let i = li + {}u;", round * threads);
            if (round + 1) * threads <= n {
                body.push_str(&format!("    {{ {i} {statement} }}\n"));
            } else {
                body.push_str(&format!("    {{ {i} if i < {n}u {{ {statement} }} }}\n"));
            }
        }
    }
    assert!(saw_taps, "sharpen_iterate.wgsl missing @taps directive");
    assert!(
        each_count == 5,
        "sharpen_iterate.wgsl expected 5 @each directives, found {each_count}"
    );
    format!(
        "const HALF: u32 = {half}u;\nconst PATCH: u32 = {patch}u;\n{body}\n\
         fn taps_along(at: u32, w: Place) -> f32 {{\n{}}}\n\n\
         fn taps_down(at: u32, step: u32, w: Place) -> f32 {{\n{}}}\n",
        sum(&|k| format!("at + {k}u")),
        sum(&|k| format!("at + {k}u * step")),
    )
}

/// The op's pipelines, built once per device, and the working
/// textures kept between runs on a picture of the same size.
pub(crate) struct Pipelines {
    planes_layout: wgpu::BindGroupLayout,
    tiles_layout: wgpu::BindGroupLayout,
    iterate_layout: wgpu::BindGroupLayout,
    iterate_pl: wgpu::PipelineLayout,
    apply_layout: wgpu::BindGroupLayout,
    prepare: wgpu::ComputePipeline,
    guide_lstar: wgpu::ComputePipeline,
    row_sum: wgpu::ComputePipeline,
    tile_index: wgpu::ComputePipeline,
    dilate: wgpu::ComputePipeline,
    clip_blend: wgpu::ComputePipeline,
    blur_rows_six: wgpu::ComputePipeline,
    blur_cols_six: wgpu::ComputePipeline,
    blur_rows: wgpu::ComputePipeline,
    blur_cols: wgpu::ComputePipeline,
    init_sharpened: wgpu::ComputePipeline,
    setup_blocks: wgpu::ComputePipeline,
    fill_estimate: wgpu::ComputePipeline,
    blur_ratio: wgpu::ComputePipeline,
    blur_multiply: wgpu::ComputePipeline,
    /// Cached single-pass iteration pipelines keyed by `(half, patch)`.
    iterate: Mutex<Vec<((u32, u32), wgpu::ComputePipeline)>>,
    check: wgpu::ComputePipeline,
    check_marked: wgpu::ComputePipeline,
    commit_rest: wgpu::ComputePipeline,
    apply_half: wgpu::ComputePipeline,
    apply_full: wgpu::ComputePipeline,
    keep_half: wgpu::ComputePipeline,
    keep_full: wgpu::ComputePipeline,
    delta: wgpu::ComputePipeline,
    /// Stand-ins for the apply's outputs not in use.
    spare_half: wgpu::Texture,
    spare_full: wgpu::Texture,
    spare_mask: wgpu::Texture,
    spare_delta: wgpu::Texture,
    /// Shared with a [`crate::Releaser`], which may let it go from
    /// another hold of the context.
    work: Arc<Mutex<Option<Work>>>,
    /// Whether the working set is kept while the picture rests: on a
    /// discrete GPU, whose memory is its own; else it is kept through
    /// an interaction and let go at rest ([`Context::at_rest`]).
    keep: AtomicBool,
    /// How many working sets have been made: for the tests.
    made: Arc<AtomicU32>,
    pace: Pace,
}

impl Pipelines {
    /// Returns the cached single-pass iteration pipeline for `(half, patch)`,
    /// compiling it inside an error scope on first use so a failed build is
    /// never cached.
    fn iterate(
        &self,
        device: &wgpu::Device,
        half: u32,
        patch: u32,
    ) -> Result<wgpu::ComputePipeline> {
        let mut made = self.iterate.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, pipeline)) = made.iter().find(|(key, _)| *key == (half, patch)) {
            return Ok(pipeline.clone());
        }
        let built = crate::scoped(device, "building sharpen iterate pipeline", || {
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("sharpen iterate"),
                source: wgpu::ShaderSource::Wgsl(iterate_source(half, patch).into()),
            });
            Ok(pipeline(device, &module, &self.iterate_pl, "iterate"))
        })?;
        made.push(((half, patch), built.clone()));
        Ok(built)
    }

    pub(crate) fn new(device: &wgpu::Device, keep: bool) -> Self {
        let module = |label: &str, source: &str| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            })
        };
        let planes = module("sharpen planes", include_str!("sharpen_planes.wgsl"));
        let tiles = module("sharpen tiles", include_str!("sharpen_tiles.wgsl"));
        let apply = module("sharpen apply", with_halves!("sharpen_apply.wgsl"));
        use wgpu::StorageTextureAccess::{ReadWrite, WriteOnly};
        use wgpu::TextureFormat::{R32Float, Rgba16Float};
        let planes_layout = layout(
            device,
            "sharpen planes",
            &[
                uniform(true),
                PICTURE,
                storage_texture(R32Float, ReadWrite),
                storage_texture(R32Float, ReadWrite),
                storage_texture(R32Float, ReadWrite),
                storage_texture(R32Float, ReadWrite),
                STORAGE_BUFFER,
            ],
        );
        let tiles_layout = layout(
            device,
            "sharpen tiles",
            &[
                uniform(true),
                SAMPLED,
                SAMPLED,
                storage_texture(R32Float, ReadWrite),
                storage_texture(R32Float, ReadWrite),
                storage_texture(R32Float, ReadWrite),
                STORAGE_BUFFER,
                STORAGE_BUFFER,
            ],
        );
        let iterate_layout = layout(
            device,
            "sharpen iterate",
            &[
                uniform(true),
                SAMPLED,
                SAMPLED,
                // Bound `ReadWrite` even though `iterate` only writes `next`:
                // `check_marked` and `commit_rest` bind the same texture as
                // `ReadWrite` in the same pass, and wgpu's DX12 backend omits
                // the UAV barrier after `WriteOnly` (gfx-rs/wgpu#10632).
                storage_texture(R32Float, ReadWrite),
                STORAGE_BUFFER,
                STORAGE_BUFFER,
            ],
        );
        let apply_layout = layout(
            device,
            "sharpen apply",
            &[
                uniform(false),
                PICTURE,
                SAMPLED,
                SAMPLED,
                SAMPLED,
                storage_texture(Rgba16Float, WriteOnly),
                PICTURE_OUT,
                storage_texture(R32Float, WriteOnly),
                storage_texture(R32Float, WriteOnly),
            ],
        );
        let pipeline_layout = |label: &str, l: &wgpu::BindGroupLayout| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &[Some(l)],
                ..Default::default()
            })
        };
        let planes_pl = pipeline_layout("sharpen planes", &planes_layout);
        let tiles_pl = pipeline_layout("sharpen tiles", &tiles_layout);
        let iterate_pl = pipeline_layout("sharpen iterate", &iterate_layout);
        let apply_pl = pipeline_layout("sharpen apply", &apply_layout);
        let spare = |label: &str, format: wgpu::TextureFormat| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::STORAGE_BINDING,
                view_formats: &[],
            })
        };
        Self {
            prepare: pipeline(device, &planes, &planes_pl, "prepare"),
            guide_lstar: pipeline(device, &planes, &planes_pl, "guide_lstar"),
            row_sum: pipeline(device, &planes, &planes_pl, "row_sum"),
            tile_index: pipeline(device, &planes, &planes_pl, "tile_index"),
            dilate: pipeline(device, &planes, &planes_pl, "dilate"),
            clip_blend: pipeline(device, &planes, &planes_pl, "clip_blend"),
            blur_rows_six: pipeline(device, &planes, &planes_pl, "blur_rows_six"),
            blur_cols_six: pipeline(device, &planes, &planes_pl, "blur_cols_six"),
            blur_rows: pipeline(device, &planes, &planes_pl, "blur_rows"),
            blur_cols: pipeline(device, &planes, &planes_pl, "blur_cols"),
            init_sharpened: pipeline(device, &planes, &planes_pl, "init_sharpened"),
            setup_blocks: pipeline(device, &tiles, &tiles_pl, "setup_blocks"),
            fill_estimate: pipeline(device, &tiles, &tiles_pl, "fill_estimate"),
            blur_ratio: pipeline(device, &tiles, &tiles_pl, "blur_ratio"),
            blur_multiply: pipeline(device, &tiles, &tiles_pl, "blur_multiply"),
            iterate: Mutex::default(),
            check: pipeline(device, &tiles, &tiles_pl, "check"),
            check_marked: pipeline(device, &tiles, &tiles_pl, "check_marked"),
            commit_rest: pipeline(device, &tiles, &tiles_pl, "commit_rest"),
            apply_half: pipeline(device, &apply, &apply_pl, "apply_half"),
            apply_full: pipeline(device, &apply, &apply_pl, "apply_full"),
            keep_half: pipeline(device, &apply, &apply_pl, "keep_half"),
            keep_full: pipeline(device, &apply, &apply_pl, "keep_full"),
            delta: pipeline(device, &apply, &apply_pl, "delta"),
            spare_half: spare("spare half", Rgba16Float),
            spare_full: picture_texture(
                device,
                "spare full",
                (1, 1),
                wgpu::TextureUsages::STORAGE_BINDING,
            ),
            spare_mask: spare("spare mask", R32Float),
            spare_delta: spare("spare delta", R32Float),
            planes_layout,
            tiles_layout,
            iterate_layout,
            iterate_pl,
            apply_layout,
            work: Arc::new(Mutex::new(None)),
            keep: AtomicBool::new(keep),
            made: Arc::default(),
            pace: Pace::default(),
        }
    }

    /// A hold of the working set's bytes and of how many were made.
    pub(crate) fn watch(&self) -> SharpenWatch {
        SharpenWatch {
            work: self.work.clone(),
            made: self.made.clone(),
        }
    }

    pub(crate) fn keeps(&self) -> bool {
        self.keep.load(Ordering::Relaxed)
    }

    pub(crate) fn set_keeps(&self, keep: bool) {
        self.keep.store(keep, Ordering::Relaxed);
        if !keep {
            self.release();
        }
    }

    /// Drop the working textures; see [`Context::release`].
    pub(crate) fn release(&self) {
        *self.work.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// A hold of the working textures that lets them go and says their
    /// bytes, for a [`crate::Releaser`].
    pub(crate) fn releaser(&self) -> crate::ReleaseOne {
        let work = self.work.clone();
        Box::new(move || {
            let mut guard = work.lock().unwrap_or_else(|e| e.into_inner());
            let bytes = guard.as_ref().map_or(0, Work::bytes);
            *guard = None;
            bytes
        })
    }

    /// The picture size the kept working set was made for, if one is
    /// kept; see [`Context::kept_sizes`].
    pub(crate) fn kept_size(&self) -> Option<(u32, u32)> {
        let guard = self.work.lock().unwrap_or_else(|e| e.into_inner());
        guard.as_ref().map(|w| (w.width, w.height))
    }

    /// The bytes the kept working textures and buffers take; see
    /// [`Context::kept_bytes`].
    pub(crate) fn kept_bytes(&self) -> u64 {
        let guard = self.work.lock().unwrap_or_else(|e| e.into_inner());
        guard.as_ref().map_or(0, Work::bytes)
    }
}

/// What the sharpen's working set holds and how many were made, read
/// without the context in hand: for the tests and for measuring.
#[derive(Clone)]
pub struct SharpenWatch {
    work: Arc<Mutex<Option<Work>>>,
    made: Arc<AtomicU32>,
}

impl SharpenWatch {
    /// The bytes the working set holds now.
    pub fn bytes(&self) -> u64 {
        let guard = self.work.lock().unwrap_or_else(|e| e.into_inner());
        guard.as_ref().map_or(0, Work::bytes)
    }

    /// How many working sets the context has made.
    pub fn sets_made(&self) -> u32 {
        self.made.load(Ordering::Relaxed)
    }
}

/// The working textures and buffers for a picture of one size: the
/// four planes, the tile atlas, and the small buffers beside them.
/// Kept between runs, since a slider re-run is on the same picture.
struct Work {
    width: u32,
    height: u32,
    /// The border the atlas's slots are sized for ([`slot_border`]).
    border: u32,
    tile: u32,
    lum: wgpu::Texture,
    lstar: wgpu::Texture,
    blend: wgpu::Texture,
    /// The blur's scratch, then the sharpened luminance.
    tmp: wgpu::Texture,
    estimate: wgpu::Texture,
    ratio: wgpu::Texture,
    /// The atlas's capacity: padded tiles across and down.
    cap_cols: u32,
    cap_rows: u32,
    settled: wgpu::Buffer,
    left: wgpu::Buffer,
    /// Row sums of the clip mask, then of the blend mask, then the
    /// tile indices of a threshold search.
    partials: wgpu::Buffer,
}

impl Work {
    fn bytes(&self) -> u64 {
        [
            &self.lum,
            &self.lstar,
            &self.blend,
            &self.tmp,
            &self.estimate,
            &self.ratio,
        ]
        .into_iter()
        .map(crate::plumbing::texture_bytes)
        .sum::<u64>()
            + self.settled.size()
            + self.left.size()
            + self.partials.size()
    }

    fn new(
        device: &wgpu::Device,
        max_dimension: u32,
        width: u32,
        height: u32,
        atlas_budget: u64,
        border: u32,
    ) -> Self {
        let plane = |label: &str, w: u32, h: u32| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::R32Float,
                usage: wgpu::TextureUsages::STORAGE_BINDING
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_SRC
                    | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            })
        };
        let (tile, full_cap, cap_cols, cap_rows) =
            atlas_shape(width, height, max_dimension, atlas_budget, border);
        let blocks = tile / reference::BLOCK as u32;
        let buffer = |label: &str, size: u64| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: size.max(4),
                usage: wgpu::BufferUsages::STORAGE
                    | wgpu::BufferUsages::COPY_SRC
                    | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        // The row sums of two planes, then the largest of the three
        // threshold searches: the coarse grid, the fine grid, or the
        // search around the fine grid's best, which is every offset
        // within a step and so has a size of its own on a small
        // picture, where it outnumbers both grids.
        let skip = reference::FINE_SKIP as u32;
        let coarse = reference::COARSE_TILE as u32;
        let around = (2 * skip + 1) * (2 * skip + 1);
        let searches = [
            (width / coarse) * (height / coarse),
            (width / skip) * (height / skip),
            around,
        ]
        .into_iter()
        .max()
        .unwrap_or(around);
        Self {
            width,
            height,
            border,
            tile,
            lum: plane("sharpen luminance", width, height),
            lstar: plane("sharpen L*", width, height),
            blend: plane("sharpen blend", width, height),
            tmp: plane("sharpen scratch", width, height),
            estimate: plane("sharpen estimate", cap_cols * full_cap, cap_rows * full_cap),
            ratio: plane("sharpen ratio", cap_cols * full_cap, cap_rows * full_cap),
            cap_cols,
            cap_rows,
            // First half holds per-block settled flags; second half holds
            // per-block candidate marks set by `sharpen_iterate.wgsl` for
            // `check_marked` on the following iteration.
            settled: buffer(
                "sharpen settled",
                u64::from(cap_cols * cap_rows * blocks * blocks) * 8,
            ),
            left: buffer("sharpen left", u64::from(cap_cols * cap_rows) * 4),
            partials: buffer("sharpen partials", u64::from(2 * height + searches) * 4),
        }
    }
}

/// The most bands a whole-picture pass is cut into under the background
/// budget: on a device too slow for a band of a few rows in it, the
/// bands grow taller instead, so a run's plane passes make no more
/// than this many submissions each.
const MOST_PLANE_BANDS: u32 = 64;

/// The rows a whole-picture pass of a `w` by `h` picture works a
/// submission: all of them (none), or under the background budget as
/// many as fit it at `rate`, a multiple of the workgroup's sixteen, no
/// fewer than [`MOST_PLANE_BANDS`] allows, and none when that is every
/// row. A pass's pixel costs about one iteration's, which the rate
/// measures.
fn band_rows(
    background: bool,
    rate: Option<f64>,
    budget: Duration,
    (w, h): (u32, u32),
) -> Option<u32> {
    let rate = rate.filter(|_| background)?;
    let fit = (cap_for(rate, budget) / f64::from(w.max(1))).floor();
    let fit = if fit.is_finite() {
        fit.clamp(0.0, f64::from(h)) as u32
    } else {
        h
    };
    let fewest = h.div_ceil(MOST_PLANE_BANDS);
    let rows = (fit / 16 * 16).max(fewest.div_ceil(16) * 16).max(16);
    (rows < h).then_some(rows)
}

/// How a whole-picture pass is bound: the planes' group at a dynamic
/// offset, or a group made for the slot (the apply's).
enum Bind<'a> {
    Dynamic(&'a wgpu::BindGroup),
    Made(&'a dyn Fn(u32) -> wgpu::BindGroup),
}

/// A whole-picture pass of the sharpen. Each reads planes other than
/// the one it writes, a pixel an invocation (a row a workgroup for the
/// row sums), so a band of its rows is the whole pass's to the bit.
enum PlanePass<'a> {
    /// A pixel an invocation, sixteen by sixteen a workgroup.
    Pixels(&'a wgpu::ComputePipeline, Bind<'a>, Params),
    /// A row a workgroup.
    Rows(&'a wgpu::ComputePipeline, Bind<'a>, Params),
}

/// Where the result goes: the viewport's half-float texture, or full
/// floats and the mask apart for a read back.
enum Output<'a> {
    Half(&'a wgpu::Texture),
    Full {
        rgb: &'a wgpu::Texture,
        mask: &'a wgpu::Texture,
    },
    /// No picture: the delta alone, for a picture left as it was.
    /// The apply pass writes to the spares.
    Nothing,
}

/// What the run writes beside its output: whether the picture is
/// sharpened or left as it was, and the delta's plane when one is
/// asked for.
#[derive(Clone, Copy)]
struct Also<'a> {
    apply: bool,
    delta: Option<&'a wgpu::Texture>,
}

impl Also<'_> {
    const SHARPEN: Self = Self {
        apply: true,
        delta: None,
    };
}

/// A grid of tiles for the threshold search: tiles of side `size`
/// from `origin`, stepping by `skip`, `count` along each axis.
#[derive(Clone, Copy)]
struct Grid {
    origin: [u32; 2],
    skip: u32,
    size: u32,
    count: [u32; 2],
}

/// The first finite minimum of a search's indices, in the order the
/// reference walks its grid, with its index.
fn flattest(indices: &[f32]) -> Option<(usize, f32)> {
    let mut best: Option<(usize, f32)> = None;
    for (i, &v) in indices.iter().enumerate() {
        if v.is_finite() && best.is_none_or(|(_, b)| v < b) {
            best = Some((i, v));
        }
    }
    best
}

impl Context {
    /// [`greycard_core::develop::sharpen::sharpen_with_mask`] on a
    /// picture already on the GPU, the result into `out`, a texture
    /// from [`Context::viewport_texture`] of the picture's size, the
    /// blend mask in its alpha. The stats come back as the reference
    /// gives them; the picture and its mask stay on the GPU. `guide`,
    /// a picture of the same size, is what the sharpen reads what is
    /// flat from, as the reference's.
    pub fn sharpen(
        &self,
        image: &Image,
        guide: Option<&Image>,
        options: &SharpenOptions,
        measured: Option<f32>,
        clip_level: f32,
        out: &wgpu::Texture,
    ) -> Result<SharpenStats> {
        if out.width() != image.width || out.height() != image.height {
            return Err(Error::Unsupported(format!(
                "a {}x{} output for a {}x{} picture",
                out.width(),
                out.height(),
                image.width,
                image.height
            )));
        }
        self.scoped("sharpening", || {
            self.sharpen_into(
                image,
                guide,
                options,
                measured,
                clip_level,
                Output::Half(out),
                Also::SHARPEN,
                (SUBMIT_BUDGET, &|| false),
            )
        })
    }

    /// The viewport's sharpen: [`Context::sharpen`], or with `delta`
    /// [`Context::sharpen_with_delta`], the picture sharpened only with
    /// `apply`; its iterations in submissions of `budget` at most
    /// ([`SUBMIT_BUDGET`], or [`BACKGROUND_BUDGET`] for a sharpen
    /// nobody waits on), asking `give_way` after each whether to stop
    /// there, which it does with [`Error::GaveWay`] and `out` part
    /// written.
    // The picture, its guide, the reference's three, the output, the
    // two asks, and the pace.
    #[allow(clippy::too_many_arguments)]
    pub fn sharpen_or_give_way(
        &self,
        image: &Image,
        guide: Option<&Image>,
        options: &SharpenOptions,
        measured: Option<f32>,
        clip_level: f32,
        out: &wgpu::Texture,
        (delta, apply): (bool, bool),
        pace: (Duration, &dyn Fn() -> bool),
    ) -> Result<(SharpenStats, Option<Vec<f32>>)> {
        if out.width() != image.width || out.height() != image.height {
            return Err(Error::Unsupported(format!(
                "a {}x{} output for a {}x{} picture",
                out.width(),
                out.height(),
                image.width,
                image.height
            )));
        }
        let plane = delta
            .then(|| self.delta_texture(image.width, image.height))
            .transpose()?;
        let stats = self.scoped("sharpening", || {
            self.sharpen_into(
                image,
                guide,
                options,
                measured,
                clip_level,
                Output::Half(out),
                Also {
                    apply,
                    delta: plane.as_ref(),
                },
                pace,
            )
        })?;
        let delta = match &plane {
            Some(d) => Some(self.read_plane(d, (0, 0), (image.width, image.height))?),
            None => None,
        };
        Ok((stats, delta))
    }

    /// [`Context::sharpen`], and the sharpen's delta read back, a value
    /// a pixel in stops, as
    /// [`greycard_core::develop::sharpen::sharpen_with_delta`] makes
    /// it. Without `apply` the texture is the picture as it was, its
    /// alpha zero, and the delta what the sharpen would have done.
    // The picture, its guide, the reference's three, the output, and
    // whether to sharpen.
    #[allow(clippy::too_many_arguments)]
    pub fn sharpen_with_delta(
        &self,
        image: &Image,
        guide: Option<&Image>,
        options: &SharpenOptions,
        measured: Option<f32>,
        clip_level: f32,
        out: &wgpu::Texture,
        apply: bool,
    ) -> Result<(SharpenStats, Vec<f32>)> {
        if out.width() != image.width || out.height() != image.height {
            return Err(Error::Unsupported(format!(
                "a {}x{} output for a {}x{} picture",
                out.width(),
                out.height(),
                image.width,
                image.height
            )));
        }
        let delta = self.delta_texture(image.width, image.height)?;
        let stats = self.scoped("sharpening", || {
            self.sharpen_into(
                image,
                guide,
                options,
                measured,
                clip_level,
                Output::Half(out),
                Also {
                    apply,
                    delta: Some(&delta),
                },
                (SUBMIT_BUDGET, &|| false),
            )
        })?;
        Ok((
            stats,
            self.read_plane(&delta, (0, 0), (image.width, image.height))?,
        ))
    }

    /// A plane for the delta, `width` by `height`, to read back: made in
    /// a scope, so a card with no room for it says so as an error rather
    /// than through the device's uncaptured handler.
    fn delta_texture(&self, width: u32, height: u32) -> Result<wgpu::Texture> {
        self.scoped("making the sharpen's delta", || {
            Ok(self.delta_texture_unscoped(width, height))
        })
    }

    /// Make the sharpen's delta ask a texture past the device's side,
    /// which the device refuses: for a test that every way to it is in
    /// a scope.
    #[doc(hidden)]
    pub fn refuse_sharpen_delta(&self, refuse: bool) {
        self.delta_refused.store(refuse, Ordering::Relaxed);
    }

    fn delta_texture_unscoped(&self, width: u32, height: u32) -> wgpu::Texture {
        let width = if self.delta_refused.load(Ordering::Relaxed) {
            self.device.limits().max_texture_dimension_2d + 1
        } else {
            width
        };
        self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("sharpen delta"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R32Float,
            usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        })
    }

    /// How the sharpen splits its iterations into submissions from
    /// now on; [`Batching::Paced`] unless told otherwise.
    pub fn set_sharpen_batching(&self, batching: Batching) {
        *self
            .sharpen
            .pace
            .batching
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = batching;
    }

    /// The bytes a plane of the sharpen's atlas of tiles takes, and so
    /// how many tiles a batch holds: for a test that wants several
    /// batches from a small picture. The working textures are let go,
    /// to be made at the new size.
    pub fn set_sharpen_atlas_budget(&self, bytes: u64) {
        *self
            .sharpen
            .pace
            .atlas
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = bytes.max(1);
        self.sharpen.release();
    }

    /// The submissions the last sharpen's iterations took.
    pub fn sharpen_submissions(&self) -> u32 {
        self.sharpen.pace.submits.load(Ordering::Relaxed)
    }

    /// What the next sharpen is paced from: the rate last measured, a
    /// second a pixel-iteration, and the pixel-iterations of the last
    /// submission timed. For the tests.
    pub fn sharpen_pace(&self) -> (Option<f64>, Option<f64>) {
        let pace = &self.sharpen.pace;
        (
            *pace.rate.lock().unwrap_or_else(|e| e.into_inner()),
            *pace.last.lock().unwrap_or_else(|e| e.into_inner()),
        )
    }

    /// The reference's own signature: sharpen a working image in
    /// place and hand back the stats and the mask. Uploads, runs and
    /// reads back, so it is for the CLI and the tests, not a slider.
    pub fn sharpen_image(
        &self,
        image: &mut WorkingImage,
        options: &SharpenOptions,
        measured: Option<f32>,
        clip_level: f32,
    ) -> Result<(SharpenStats, Vec<f32>)> {
        self.sharpen_image_into(image, None, options, measured, clip_level, true, false)
            .map(|(stats, mask, _)| (stats, mask))
    }

    /// [`Context::sharpen_image_with_delta`] reading what is flat from
    /// `guide`, as the reference's
    /// [`greycard_core::develop::sharpen::sharpen_with_delta`] with a
    /// guide. For the tests.
    pub fn sharpen_image_guided(
        &self,
        image: &mut WorkingImage,
        guide: &WorkingImage,
        options: &SharpenOptions,
        measured: Option<f32>,
        clip_level: f32,
        apply: bool,
    ) -> Result<(SharpenStats, Vec<f32>, Vec<f32>)> {
        self.sharpen_image_into(
            image,
            Some(guide),
            options,
            measured,
            clip_level,
            apply,
            true,
        )
    }

    /// [`Context::sharpen_image`] with the delta read back too, the
    /// picture sharpened only with `apply`: the reference's
    /// [`greycard_core::develop::sharpen::sharpen_with_delta`]. For the
    /// tests.
    pub fn sharpen_image_with_delta(
        &self,
        image: &mut WorkingImage,
        options: &SharpenOptions,
        measured: Option<f32>,
        clip_level: f32,
        apply: bool,
    ) -> Result<(SharpenStats, Vec<f32>, Vec<f32>)> {
        self.sharpen_image_into(image, None, options, measured, clip_level, apply, true)
    }

    /// [`Context::sharpen`] in full floats: the result a new [`Image`]
    /// to read back or work on, as the reference makes it, for a
    /// develop that finishes on the CPU. Without `apply` there is no
    /// new picture, the one given being the picture, and the delta is
    /// what the sharpen would have done; the delta is read back only
    /// `with_delta`. The blend mask is not kept: only the viewport
    /// paints it.
    // The picture, its guide, the reference's three, and the two asks.
    #[allow(clippy::too_many_arguments)]
    pub fn sharpen_to_image(
        &self,
        image: &Image,
        guide: Option<&Image>,
        options: &SharpenOptions,
        measured: Option<f32>,
        clip_level: f32,
        apply: bool,
        with_delta: bool,
    ) -> Result<(Option<Image>, SharpenStats, Option<Vec<f32>>)> {
        let delta = with_delta
            .then(|| self.delta_texture(image.width, image.height))
            .transpose()?;
        let also = Also {
            apply,
            delta: delta.as_ref(),
        };
        let (rgb, stats) = if apply {
            let (rgb, _, stats) =
                self.sharpen_full(image, guide, options, measured, clip_level, also)?;
            (Some(rgb), stats)
        } else {
            let stats = self.scoped("sharpening", || {
                self.sharpen_into(
                    image,
                    guide,
                    options,
                    measured,
                    clip_level,
                    Output::Nothing,
                    also,
                    (SUBMIT_BUDGET, &|| false),
                )
            })?;
            (None, stats)
        };
        let delta = match &delta {
            Some(d) => Some(self.read_plane(d, (0, 0), (image.width, image.height))?),
            None => None,
        };
        let out = rgb.map(|texture| Image {
            texture,
            width: image.width,
            height: image.height,
            threshold: std::sync::OnceLock::new(),
        });
        Ok((out, stats, delta))
    }

    /// The sharpen of `image` into a full-float picture and mask of
    /// its size, made here.
    fn sharpen_full(
        &self,
        image: &Image,
        guide: Option<&Image>,
        options: &SharpenOptions,
        measured: Option<f32>,
        clip_level: f32,
        also: Also<'_>,
    ) -> Result<(wgpu::Texture, wgpu::Texture, SharpenStats)> {
        let (w, h) = (image.width, image.height);
        let make = |label: &str, format: wgpu::TextureFormat| {
            self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::STORAGE_BINDING
                    | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            })
        };
        self.scoped("sharpening", || {
            let rgb = picture_texture(
                &self.device,
                "sharpened, full floats",
                (w, h),
                wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::STORAGE_BINDING
                    | wgpu::TextureUsages::COPY_SRC,
            );
            let mask = make("sharpen mask", wgpu::TextureFormat::R32Float);
            let stats = self.sharpen_into(
                image,
                guide,
                options,
                measured,
                clip_level,
                Output::Full {
                    rgb: &rgb,
                    mask: &mask,
                },
                also,
                (SUBMIT_BUDGET, &|| false),
            )?;
            Ok((rgb, mask, stats))
        })
    }

    // The picture, its guide, the reference's three, and the two asks.
    #[allow(clippy::too_many_arguments)]
    fn sharpen_image_into(
        &self,
        image: &mut WorkingImage,
        guide: Option<&WorkingImage>,
        options: &SharpenOptions,
        measured: Option<f32>,
        clip_level: f32,
        apply: bool,
        with_delta: bool,
    ) -> Result<(SharpenStats, Vec<f32>, Vec<f32>)> {
        let uploaded = self.upload(image)?;
        let guide = guide.map(|g| self.upload(g)).transpose()?;
        let (w, h) = (uploaded.width, uploaded.height);
        let delta = with_delta.then(|| self.delta_texture(w, h)).transpose()?;
        let (rgb, mask, stats) = self.sharpen_full(
            &uploaded,
            guide.as_ref(),
            options,
            measured,
            clip_level,
            Also {
                apply,
                delta: delta.as_ref(),
            },
        )?;
        *image = self.download(&Image {
            texture: rgb,
            width: w,
            height: h,
            threshold: std::sync::OnceLock::new(),
        })?;
        let mask = self.read_plane(&mask, (0, 0), (w, h))?;
        let delta = match &delta {
            Some(d) => self.read_plane(d, (0, 0), (w, h))?,
            None => Vec::new(),
        };
        Ok((stats, mask, delta))
    }

    /// Record `passes` in order over a `w` by `h` picture: each over
    /// every row into `encoder`; or with `band` rows (under the
    /// background budget) what `encoder` holds submitted first, then
    /// each pass band by band, each band submitted alone and waited for,
    /// so that the window's frames queued behind are drawn between, and
    /// asking `give_way` after each whether to stop there
    /// ([`Error::GaveWay`]).
    fn plane_passes(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        uniforms: &Uniforms,
        (w, h): (u32, u32),
        band: (Option<u32>, &dyn Fn() -> bool),
        passes: &[PlanePass<'_>],
    ) -> Result<()> {
        let (band, give_way) = band;
        let record = |encoder: &mut wgpu::CommandEncoder, pass: &PlanePass<'_>, row0, rows| {
            let (pipeline, bind, params, by_rows) = match pass {
                PlanePass::Pixels(pipeline, bind, params) => (pipeline, bind, params, false),
                PlanePass::Rows(pipeline, bind, params) => (pipeline, bind, params, true),
            };
            let slot = uniforms.push(&self.queue, &Params { row0, ..*params });
            let made = match bind {
                Bind::Made(make) => Some(make(slot)),
                Bind::Dynamic(_) => None,
            };
            let mut cp = encoder.begin_compute_pass(&Default::default());
            cp.set_pipeline(pipeline);
            match (bind, &made) {
                (Bind::Dynamic(group), _) => cp.set_bind_group(0, *group, &[slot]),
                (Bind::Made(_), Some(group)) => cp.set_bind_group(0, group, &[]),
                (Bind::Made(_), None) => unreachable!("made above"),
            }
            if by_rows {
                cp.dispatch_workgroups(rows, 1, 1);
            } else {
                cp.dispatch_workgroups(groups(w, 16), groups(rows, 16), 1);
            }
        };
        let Some(band) = band else {
            for pass in passes {
                record(encoder, pass, 0, h);
            }
            return Ok(());
        };
        let held = std::mem::replace(encoder, self.encoder("sharpen"));
        self.queue.submit(Some(held.finish()));
        self.wait()?;
        for pass in passes {
            for row0 in (0..h).step_by(band as usize) {
                let mut e = self.encoder("sharpen band");
                record(&mut e, pass, row0, band.min(h - row0));
                self.queue.submit(Some(e.finish()));
                self.wait()?;
                if give_way() {
                    return Err(Error::GaveWay);
                }
            }
        }
        Ok(())
    }

    // The picture, its guide, the reference's three, the outputs, and
    // the give-way.
    #[allow(clippy::too_many_arguments)]
    fn sharpen_into(
        &self,
        image: &Image,
        guide: Option<&Image>,
        options: &SharpenOptions,
        measured: Option<f32>,
        clip_level: f32,
        out: Output<'_>,
        also: Also<'_>,
        (budget, give_way): (Duration, &dyn Fn() -> bool),
    ) -> Result<SharpenStats> {
        let p = &self.sharpen;
        let (w, h) = (image.width, image.height);
        if let Some(g) = guide
            && (g.width, g.height) != (w, h)
        {
            return Err(Error::Unsupported(format!(
                "a {}x{} guide for a {w}x{h} picture",
                g.width, g.height
            )));
        }
        let n = f64::from(w) * f64::from(h);
        let radius = options.sigma(measured);

        // The working set for this size, kept from the last run: on a
        // discrete GPU for good, else until the picture rests
        // ([`Context::at_rest`]). A set of another size goes before
        // this one is made, so two are never held at once.
        // The deconvolution's tiling, the reference's.
        let kernel = options.kernel(measured);
        let half = (kernel.len() / 2) as u32;
        let border = reference::border_for(half as usize, options.iterations) as u32;
        let slot = slot_border(border);

        // The working set for this size and slot, kept from the last
        // run: on a discrete GPU for good, else until the picture rests
        // ([`Context::at_rest`]). A set of another size goes before
        // this one is made, so two are never held at once.
        let atlas = *p.pace.atlas.lock().unwrap_or_else(|e| e.into_inner());
        let mut guard = p.work.lock().unwrap_or_else(|e| e.into_inner());
        match guard.as_ref() {
            Some(work) if work.width == w && work.height == h && work.border == slot => {}
            _ => {
                *guard = None;
                *guard = Some(Work::new(
                    &self.device,
                    self.max_dimension,
                    w,
                    h,
                    atlas,
                    slot,
                ));
                p.made.fetch_add(1, Ordering::Relaxed);
            }
        }
        let work: &Work = guard.as_ref().expect("made, or kept");
        let tile = work.tile;
        let full = tile + 2 * border;
        // Use the single-pass fused iteration when a sufficiently wide patch
        // fits within the device's workgroup storage limit; extra-wide merge
        // kernels (`half >= 7`) and constrained devices fall back to the
        // two-pass `sharpen_tiles.wgsl` kernels.
        let one_pass = patch_fits(half, MIN_ONE_PASS_PATCH)
            && self.device.limits().max_compute_workgroup_storage_size >= PATCH_STORAGE_BYTES;
        let patch = if one_pass { patch_for(half, full) } else { 1 };
        let tiles_across = w.div_ceil(tile);
        let bands = h.div_ceil(tile);
        let blocks = tile / reference::BLOCK as u32;
        // The tiles worked: every one, or those the part touches, as
        // the reference picks them.
        let (cols, rows) = match options.part {
            Some(part) => {
                let (c, r) = part.tiles(w as usize, h as usize, tile as usize);
                (c.start as u32..c.end as u32, r.start as u32..r.end as u32)
            }
            None => (0..tiles_across, 0..bands),
        };
        // The pace: how the iterations are split into submissions.
        let batching = *p.pace.batching.lock().unwrap_or_else(|e| e.into_inner());
        let mut rate = *p.pace.rate.lock().unwrap_or_else(|e| e.into_inner());
        let mut last = *p.pace.last.lock().unwrap_or_else(|e| e.into_inner());
        let px = f64::from(full) * f64::from(full);
        // The atlas's batches; under the background budget no more
        // tiles than one iteration of fits it at the rate last measured,
        // since an iteration of a batch is never split, yet never so few
        // that the run makes more than `MOST_BACKGROUND_SUBMITS`. A tile
        // is worked alike in any batch.
        let background = budget < SUBMIT_BUDGET;
        let (batch_cols, batch_rows) = match (batching, rate) {
            (Batching::Paced, Some(r)) if background => {
                let tiles = f64::from(cols.end - cols.start) * f64::from(rows.end - rows.start);
                let fewest = (tiles * options.iterations as f64 / MOST_BACKGROUND_SUBMITS).ceil();
                batch_shape(
                    (work.cap_cols, work.cap_rows),
                    (cap_for(r, budget) / px).floor(),
                    fewest,
                )
            }
            _ => (work.cap_cols, work.cap_rows),
        };
        let mut batches = Vec::new();
        for c0 in cols.clone().step_by(batch_cols as usize) {
            for b0 in rows.clone().step_by(batch_rows as usize) {
                batches.push((
                    c0,
                    b0,
                    batch_cols.min(cols.end - c0),
                    batch_rows.min(rows.end - b0),
                ));
            }
        }
        // The whole-picture passes' bands: every row at once but under
        // the background budget.
        let band = match batching {
            Batching::Paced => band_rows(background, rate, budget, (w, h)),
            _ => None,
        };
        let bands = u64::from(band.map_or(1, |b| h.div_ceil(b)));
        let uniforms = Uniforms::new(
            &self.device,
            "sharpen params",
            16 + batches.len() as u64 + 12 * bands,
        );
        let mut deconv = [[0f32; 4]; 7];
        for (i, k) in kernel.iter().enumerate() {
            deconv[i / 4][i % 4] = *k;
        }
        let base = Params {
            size: [w, h],
            tile,
            border,
            full,
            iterations: options.iterations as u32,
            stop_early: options.stop_early as u32,
            half,
            taps: kernel.len() as u32,
            clip_level,
            pedestal: options.pedestal(),
            floor_pedestal: options.pedestal() * reference::FLOOR_PEDESTAL,
            level_scale: options.level_scale,
            kernel: deconv,
            ..Default::default()
        };

        let view = |t: &wgpu::Texture| t.create_view(&Default::default());
        let planes_group_of =
            |label: &str, picture: &wgpu::Texture, blend: &wgpu::Texture, tmp: &wgpu::Texture| {
                self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some(label),
                    layout: &p.planes_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: uniforms.binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(&picture_view(picture)),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::TextureView(&view(&work.lum)),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: wgpu::BindingResource::TextureView(&view(&work.lstar)),
                        },
                        wgpu::BindGroupEntry {
                            binding: 4,
                            resource: wgpu::BindingResource::TextureView(&view(blend)),
                        },
                        wgpu::BindGroupEntry {
                            binding: 5,
                            resource: wgpu::BindingResource::TextureView(&view(tmp)),
                        },
                        wgpu::BindGroupEntry {
                            binding: 6,
                            resource: work.partials.as_entire_binding(),
                        },
                    ],
                })
            };
        let planes_group =
            planes_group_of("sharpen planes", &image.texture, &work.blend, &work.tmp);
        // Bind `work.tmp` as slot 4 (`blend`) and `work.blend` as slot 5 (`tmp`)
        // so `prepare` writes the raw clip mask into `work.tmp`. `clip_blend`
        // (or `dilate` when threshold == 0) then reads from `work.tmp` and
        // writes directly to `work.blend`, avoiding a separate dilation pass or copy.
        let swapped_group =
            planes_group_of("sharpen planes", &image.texture, &work.tmp, &work.blend);

        // Phase one: luminance, L* and the clip mask, and the clip
        // mask's row sums; the guide's L* over the picture's, so the
        // threshold and the blend read what is flat from it.
        let mut encoder = self.encoder("sharpen");
        let guide_group = guide
            .map(|guide| planes_group_of("sharpen guide", &guide.texture, &work.blend, &work.tmp));
        let mut first = vec![
            PlanePass::Pixels(&p.prepare, Bind::Dynamic(&swapped_group), base),
            PlanePass::Rows(
                &p.row_sum,
                Bind::Dynamic(&swapped_group),
                Params { offset: 0, ..base },
            ),
        ];
        if let Some(group) = &guide_group {
            first.push(PlanePass::Pixels(
                &p.guide_lstar,
                Bind::Dynamic(group),
                base,
            ));
        }
        self.plane_passes(&mut encoder, &uniforms, (w, h), (band, give_way), &first)?;
        self.queue.submit(Some(encoder.finish()));

        // The contrast threshold: fixed, remembered, or searched for;
        // remembered with the picture it was read from.
        let decides = guide.unwrap_or(image);
        let threshold = match options.contrast {
            Threshold::Fixed(t) => t.max(0.0),
            Threshold::Auto => match decides.threshold.get() {
                Some(t) => *t,
                None => {
                    let t = self.auto_threshold(work, &planes_group, &uniforms, &base)?;
                    let _ = decides.threshold.set(t);
                    t
                }
            },
        };

        // Phase two: the blend mask, its row sums, the sharpened
        // luminance's start, the iterations batch by batch, and the
        // result.
        // Ping-pong bind groups for `estimate` and `ratio`: the single-pass
        // iteration reads one texture and writes the other on alternating
        // iterations, so `check_marked` and `commit_rest` bind whichever
        // texture holds the relevant estimate.
        let tiles_group_of = |estimate: &wgpu::Texture, ratio: &wgpu::Texture| {
            self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("sharpen tiles"),
                layout: &p.tiles_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: uniforms.binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&view(&work.lum)),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&view(&work.blend)),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(&view(&work.tmp)),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::TextureView(&view(estimate)),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: wgpu::BindingResource::TextureView(&view(ratio)),
                    },
                    wgpu::BindGroupEntry {
                        binding: 6,
                        resource: work.settled.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 7,
                        resource: work.left.as_entire_binding(),
                    },
                ],
            })
        };
        let tiles_groups = [
            tiles_group_of(&work.estimate, &work.ratio),
            tiles_group_of(&work.ratio, &work.estimate),
        ];
        let iterate_group_of = |estimate: &wgpu::Texture, next: &wgpu::Texture| {
            self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("sharpen iterate"),
                layout: &p.iterate_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: uniforms.binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&view(&work.lum)),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&view(estimate)),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(&view(next)),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: work.settled.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: work.left.as_entire_binding(),
                    },
                ],
            })
        };
        let iterate_groups = one_pass.then(|| {
            [
                iterate_group_of(&work.estimate, &work.ratio),
                iterate_group_of(&work.ratio, &work.estimate),
            ]
        });
        let iterate = if one_pass {
            Some(p.iterate(&self.device, half, patch)?)
        } else {
            None
        };
        let group_after = |after: u32| &tiles_groups[if one_pass { after as usize % 2 } else { 0 }];
        let (out_half, out_full, out_mask) = match out {
            Output::Half(t) => (t, &p.spare_full, &p.spare_mask),
            Output::Full { rgb, mask } => (&p.spare_half, rgb, mask),
            Output::Nothing => (&p.spare_half, &p.spare_full, &p.spare_mask),
        };
        let apply_group = |slot: u32| {
            self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("sharpen apply"),
                layout: &p.apply_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &uniforms.buffer,
                            offset: u64::from(slot),
                            size: Some(std::num::NonZeroU64::new(crate::plumbing::SLOT).unwrap()),
                        }),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&picture_view(&image.texture)),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&view(&work.lum)),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(&view(&work.tmp)),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::TextureView(&view(&work.blend)),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: wgpu::BindingResource::TextureView(&view(out_half)),
                    },
                    wgpu::BindGroupEntry {
                        binding: 6,
                        resource: wgpu::BindingResource::TextureView(&picture_view(out_full)),
                    },
                    wgpu::BindGroupEntry {
                        binding: 7,
                        resource: wgpu::BindingResource::TextureView(&view(out_mask)),
                    },
                    wgpu::BindGroupEntry {
                        binding: 8,
                        resource: wgpu::BindingResource::TextureView(&view(
                            also.delta.unwrap_or(&p.spare_delta),
                        )),
                    },
                ],
            })
        };

        let mut encoder = self.encoder("sharpen");
        // Build the blend mask: when a contrast threshold is active, fuse clip
        // dilation and contrast weighting into `clip_blend`, then blur with the
        // unrolled 6-tap Gaussian passes. Otherwise dilate the clip mask from
        // `work.tmp` directly into `work.blend`.
        let soft = threshold > 0.0 && w >= 5 && h >= 5;
        let mut second = Vec::new();
        if soft {
            second.push(PlanePass::Pixels(
                &p.clip_blend,
                Bind::Dynamic(&planes_group),
                Params { threshold, ..base },
            ));
            // The blend's blur, one side of its kernel.
            let sigma = reference::BLEND_BLUR_SIGMA;
            let reach = (3.0 * sigma).ceil() as usize;
            let mut side: Vec<f32> = (0..=reach)
                .map(|i| (-(i as f32 * i as f32) / (2.0 * sigma * sigma)).exp())
                .collect();
            let norm = side[0] + 2.0 * side[1..].iter().sum::<f32>();
            for k in &mut side {
                *k /= norm;
            }
            let mut taps = [[0f32; 4]; 7];
            for (i, k) in side.iter().enumerate() {
                taps[i / 4][i % 4] = *k;
            }
            let blur = Params {
                half: reach as u32,
                taps: side.len() as u32,
                kernel: taps,
                ..base
            };
            let (rows, cols) = if reach == 6 {
                (&p.blur_rows_six, &p.blur_cols_six)
            } else {
                (&p.blur_rows, &p.blur_cols)
            };
            second.push(PlanePass::Pixels(rows, Bind::Dynamic(&planes_group), blur));
            second.push(PlanePass::Pixels(cols, Bind::Dynamic(&planes_group), blur));
        } else {
            second.push(PlanePass::Pixels(
                &p.dilate,
                Bind::Dynamic(&swapped_group),
                base,
            ));
        }
        second.push(PlanePass::Rows(
            &p.row_sum,
            Bind::Dynamic(&planes_group),
            Params { offset: h, ..base },
        ));
        second.push(PlanePass::Pixels(
            &p.init_sharpened,
            Bind::Dynamic(&planes_group),
            base,
        ));
        self.plane_passes(&mut encoder, &uniforms, (w, h), (band, give_way), &second)?;
        // The iterations, batch by batch of tiles, in submissions of a
        // bounded length (see `SUBMIT_BUDGET`): each submission is
        // waited for and timed, and the time sizes the next.
        let mut submits = 1u32;
        let mut longest = std::time::Duration::ZERO;
        let iterations = options.iterations as u32;
        let mut queued = 0f64;
        let last_batch = batches.len().saturating_sub(1);
        for (i, &(c0, b0, cols, rows)) in batches.iter().enumerate() {
            let tiles = cols * rows;
            let batch_px = px * f64::from(tiles);
            let slot = uniforms.push(
                &self.queue,
                &Params {
                    cols,
                    rows,
                    c0,
                    b0,
                    ..base
                },
            );
            encoder.clear_buffer(&work.left, 0, None);
            // Clear the candidate-mark half of `settled` (`setup_blocks` writes
            // the settled-flag first half).
            encoder.clear_buffer(&work.settled, work.settled.size() / 2, None);
            let mut done = 0u32;
            loop {
                let k = match batching {
                    Batching::Paced => {
                        let probe = f64::from(PROBE_ITERATIONS) * batch_px;
                        let cap = cap_of(rate, last, probe, budget);
                        chunk(cap, queued, batch_px, iterations - done)
                    }
                    Batching::Every(n) => n.max(1).min(iterations - done),
                    Batching::Whole => iterations - done,
                };
                {
                    let mut pass = encoder.begin_compute_pass(&Default::default());
                    let padded = (groups(full, 16), groups(full, 16), tiles);
                    let patches = (groups(full, patch), groups(full, patch), tiles);
                    if done == 0 {
                        pass.set_bind_group(0, group_after(0), &[slot]);
                        pass.set_pipeline(&p.setup_blocks);
                        pass.dispatch_workgroups(blocks, blocks, tiles);
                        pass.set_pipeline(&p.fill_estimate);
                        pass.dispatch_workgroups(padded.0, padded.1, padded.2);
                    }
                    for iteration in done..done + k {
                        if let (Some(iterate), Some(iterate_groups)) = (&iterate, &iterate_groups) {
                            let planes = &iterate_groups[iteration as usize % 2];
                            pass.set_bind_group(0, planes, &[slot]);
                            pass.set_pipeline(iterate);
                            pass.dispatch_workgroups(patches.0, patches.1, patches.2);
                            // `iterate` flags blocks whose input estimate (from
                            // `iteration - 1`) may have dipped below the floor.
                            // That estimate is still intact in `group_after(iteration)`.
                            if options.stop_early && iteration > 0 {
                                pass.set_bind_group(0, group_after(iteration), &[slot]);
                                pass.set_pipeline(&p.check_marked);
                                pass.dispatch_workgroups(blocks, blocks, tiles);
                            }
                        } else {
                            pass.set_bind_group(0, group_after(iteration), &[slot]);
                            pass.set_pipeline(&p.blur_ratio);
                            pass.dispatch_workgroups(padded.0, padded.1, padded.2);
                            pass.set_pipeline(&p.blur_multiply);
                            pass.dispatch_workgroups(padded.0, padded.1, padded.2);
                            if options.stop_early && iteration + 1 < iterations {
                                pass.set_pipeline(&p.check);
                                pass.dispatch_workgroups(blocks, blocks, tiles);
                            }
                        }
                    }
                    done += k;
                    if done == iterations {
                        pass.set_bind_group(0, group_after(iterations), &[slot]);
                        pass.set_pipeline(&p.commit_rest);
                        pass.dispatch_workgroups(tile / 16, tile / 16, tiles);
                    }
                }
                queued += f64::from(k) * batch_px;
                let end = i == last_batch && done == iterations;
                let flush = match batching {
                    Batching::Paced => {
                        let probe = f64::from(PROBE_ITERATIONS) * batch_px;
                        let cap = cap_of(rate, last, probe, budget);
                        queued + batch_px > cap
                    }
                    Batching::Every(_) => true,
                    Batching::Whole => false,
                };
                if flush && !end {
                    let started = std::time::Instant::now();
                    let full_encoder = std::mem::replace(&mut encoder, self.encoder("sharpen"));
                    self.queue.submit(Some(full_encoder.finish()));
                    self.wait()?;
                    if give_way() {
                        return Err(Error::GaveWay);
                    }
                    let took = started.elapsed();
                    longest = longest.max(took);
                    submits += 1;
                    rate = Some(rate_of(took, queued));
                    last = Some(queued);
                    queued = 0.0;
                }
                if done == iterations {
                    break;
                }
            }
        }
        let apply = match (&out, also.apply) {
            (Output::Half(_), true) => Some(&p.apply_half),
            (Output::Full { .. }, true) => Some(&p.apply_full),
            (Output::Half(_), false) => Some(&p.keep_half),
            (Output::Full { .. }, false) => Some(&p.keep_full),
            (Output::Nothing, _) => None,
        };
        let mut last_passes = Vec::new();
        if let Some(pipeline) = apply {
            last_passes.push(PlanePass::Pixels(pipeline, Bind::Made(&apply_group), base));
        }
        if also.delta.is_some() {
            last_passes.push(PlanePass::Pixels(&p.delta, Bind::Made(&apply_group), base));
        }
        self.plane_passes(
            &mut encoder,
            &uniforms,
            (w, h),
            (band, give_way),
            &last_passes,
        )?;
        let started = std::time::Instant::now();
        self.queue.submit(Some(encoder.finish()));

        // The stats: the row sums, totaled in double as the reference
        // totals its planes.
        let sums = self.read_buffer(&work.partials, 0, u64::from(2 * h) * 4)?;
        // The last submission timed too, the read back's wait being
        // its end, so that a GPU whose iterations all fit in one is
        // still measured; but not a short tail, whose fixed costs (the
        // apply, the read back) would overstate the rate.
        if batching == Batching::Paced && queued > 0.0 {
            let took = started.elapsed();
            longest = longest.max(took);
            let cap = cap_of(rate, last, 0.0, budget);
            if submits == 1 || queued * 2.0 >= cap {
                rate = Some(rate_of(took, queued));
                last = Some(queued);
            }
            // A background run's timing holds the window's frames it
            // waited behind, and its submissions say nothing of how far
            // the default's may grow: the next run is paced from the last
            // run under the default, as if the background's never ran.
            if !background {
                *p.pace.rate.lock().unwrap_or_else(|e| e.into_inner()) = rate;
                *p.pace.last.lock().unwrap_or_else(|e| e.into_inner()) = last;
            }
        }
        if submits > 1 {
            log::debug!(
                "the sharpen's {iterations} iterations in {submits} submissions, \
                 the longest {:.0} ms",
                longest.as_secs_f64() * 1e3
            );
        }
        p.pace.submits.store(submits, Ordering::Relaxed);
        let sums: &[f32] = bytemuck::cast_slice(&sums);
        let total = |rows: &[f32]| rows.iter().map(|&v| f64::from(v)).sum::<f64>();
        // Rounded as the reference rounds: the mean to single, then
        // the subtraction in single.
        let clipped = 1.0 - (total(&sums[..h as usize]) / n) as f32;
        let blend_mean = (total(&sums[h as usize..]) / n) as f32;
        Ok(SharpenStats {
            radius,
            threshold,
            blend_mean,
            clipped,
            iterations: options.iterations,
        })
    }

    /// The tile indices of a grid of tiles, in the reference's
    /// row-major order; a tile off the picture is infinite.
    fn tile_indices(
        &self,
        work: &Work,
        group: &wgpu::BindGroup,
        uniforms: &Uniforms,
        base: &Params,
        grid: Grid,
    ) -> Result<Vec<f32>> {
        let Grid {
            origin,
            skip,
            size,
            count,
        } = grid;
        let n = u64::from(count[0]) * u64::from(count[1]);
        if n == 0 {
            return Ok(Vec::new());
        }
        let offset = 2 * work.height;
        let mut encoder = self.encoder("sharpen");
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&self.sharpen.tile_index);
            pass.set_bind_group(
                0,
                group,
                &[uniforms.push(
                    &self.queue,
                    &Params {
                        origin,
                        skip,
                        tsize: size,
                        count,
                        offset,
                        ..*base
                    },
                )],
            );
            pass.dispatch_workgroups(count[0], count[1], 1);
        }
        self.queue.submit(Some(encoder.finish()));
        let bytes = self.read_buffer(&work.partials, u64::from(offset) * 4, n * 4)?;
        Ok(bytemuck::cast_slice(&bytes).to_vec())
    }

    /// The reference's `contrast_threshold` on one tile of L*, read
    /// back.
    fn threshold_of_tile(&self, work: &Work, x: u32, y: u32, size: u32) -> Result<f32> {
        let tile = self.read_plane(&work.lstar, (x, y), (size, size))?;
        let tile: &[f32] = &tile;
        Ok(reference::contrast_threshold(
            tile,
            size as usize,
            0,
            0,
            size as usize,
        ))
    }

    /// RawTherapee's automatic contrast threshold, the reference's
    /// `auto_threshold` with the tile statistics made on the GPU: the
    /// flattest tile of a coarse grid if one is flat enough, else the
    /// flattest of a finer grid and of every offset around it.
    fn auto_threshold(
        &self,
        work: &Work,
        group: &wgpu::BindGroup,
        uniforms: &Uniforms,
        base: &Params,
    ) -> Result<f32> {
        let (w, h) = (work.width, work.height);
        let coarse = reference::COARSE_TILE as u32;
        let count = [w / coarse, h / coarse];
        let grid = Grid {
            origin: [0, 0],
            skip: coarse,
            size: coarse,
            count,
        };
        let indices = self.tile_indices(work, group, uniforms, base, grid)?;
        if let Some((i, index)) = flattest(&indices)
            && index <= reference::FLAT_ENOUGH
        {
            let (x, y) = (
                (i as u32 % count[0]) * coarse,
                (i as u32 / count[0]) * coarse,
            );
            return self.threshold_of_tile(work, x, y, coarse);
        }
        let fine = reference::FINE_TILE as u32;
        let skip = reference::FINE_SKIP as u32;
        let count = [(w / skip).saturating_sub(3), (h / skip).saturating_sub(3)];
        let grid = Grid {
            origin: [0, 0],
            skip,
            size: fine,
            count,
        };
        let indices = self.tile_indices(work, group, uniforms, base, grid)?;
        let Some((i, _)) = flattest(&indices) else {
            return Ok(0.0);
        };
        let (bx, by) = ((i as u32 % count[0]) * skip, (i as u32 / count[0]) * skip);
        let x0 = bx.saturating_sub(skip);
        let y0 = by.saturating_sub(skip);
        let x1 = (bx + skip).min(w.saturating_sub(fine));
        let y1 = (by + skip).min(h.saturating_sub(fine));
        let count = [x1 - x0 + 1, y1 - y0 + 1];
        let grid = Grid {
            origin: [x0, y0],
            skip: 1,
            size: fine,
            count,
        };
        let indices = self.tile_indices(work, group, uniforms, base, grid)?;
        match flattest(&indices) {
            Some((i, index)) if index <= reference::FLAT_ENOUGH_SECOND_PASS => {
                let (x, y) = (x0 + i as u32 % count[0], y0 + i as u32 / count[0]);
                self.threshold_of_tile(work, x, y, fine)
            }
            _ => Ok(0.0),
        }
    }
}

#[cfg(test)]
mod tests {
    /// The shaders parse and validate without a device, so a typo is
    /// found by the suite and not by a black viewport.
    #[test]
    fn the_shaders_parse_and_validate() {
        let mut sources = vec![
            (
                "sharpen_planes.wgsl".to_string(),
                include_str!("sharpen_planes.wgsl").to_string(),
            ),
            (
                "sharpen_tiles.wgsl".to_string(),
                include_str!("sharpen_tiles.wgsl").to_string(),
            ),
            (
                "sharpen_apply.wgsl".to_string(),
                with_halves!("sharpen_apply.wgsl").to_string(),
            ),
        ];
        for (half, full) in super::tests::kernels_and_tiles() {
            let patch = super::patch_for(half, full);
            sources.push((
                format!("sharpen_iterate.wgsl (half={half}, patch={patch})"),
                super::iterate_source(half, patch),
            ));
        }
        for (name, source) in &sources {
            let module = naga::front::wgsl::parse_str(source)
                .unwrap_or_else(|e| panic!("{name}:\n{}", e.emit_to_string(source)));
            naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::all(),
            )
            .validate(&module)
            .unwrap_or_else(|e| panic!("{name}: {e:?}"));
        }
    }

    /// Collects all distinct `(half, full)` pairs eligible for the fused
    /// single-pass iteration across standard and multi-frame merge kernels,
    /// tile sizes, and iteration counts.
    fn kernels_and_tiles() -> Vec<(u32, u32)> {
        use greycard_core::develop::sharpen::{
            BLOCK, MAX_RADIUS, MIN_RADIUS, Radius, SharpenOptions, border_for, tile_for,
        };
        use greycard_core::raw::MOST_PIXELS_PER_SITE;
        let mut all = Vec::new();
        for i in 0..=160 {
            let radius = MIN_RADIUS + (MAX_RADIUS - MIN_RADIUS) * i as f32 / 160.0;
            for scale in [1.0, 1.25, 1.574, 1.8, MOST_PIXELS_PER_SITE] {
                let options = SharpenOptions {
                    radius: Radius::Fixed(radius),
                    ..Default::default()
                }
                .at_pixels_per_site(scale);
                let half = (options.kernel(None).len() / 2) as u32;
                if !super::patch_fits(half, super::MIN_ONE_PASS_PATCH) {
                    continue;
                }
                for height in [1, 40 * BLOCK, 80 * BLOCK, 8000] {
                    for iterations in [20, 60] {
                        let full = tile_for(height) + 2 * border_for(half as usize, iterations);
                        let pair = (half, full as u32);
                        if !all.contains(&pair) {
                            all.push(pair);
                        }
                    }
                }
            }
        }
        all
    }

    /// Verifies that every eligible `(half, full)` patch fits within the
    /// default 16 KiB WebGPU workgroup storage limit, stays <= 32 pixels wide
    /// (matching `mark_block`'s 2x2 block assumption), and tiles `full`
    /// completely.
    #[test]
    fn a_patch_fits_its_workgroup_and_covers_the_tile() {
        use super::{
            MIN_ONE_PASS_PATCH, PATCH_MEMORY, PATCH_STORAGE_BYTES, PATCH_THREADS, patch_fits,
            patch_for,
        };
        let source = include_str!("sharpen_iterate.wgsl");
        assert!(source.contains(&format!("var<workgroup> mem: array<f32, {PATCH_MEMORY}>;")));
        assert!(source.contains("@compute @workgroup_size(16, 16, 1)"));
        assert_eq!(PATCH_THREADS, 16 * 16);
        let limits = wgpu::Limits::default();
        assert!(PATCH_STORAGE_BYTES <= limits.max_compute_workgroup_storage_size);
        assert!(PATCH_THREADS <= limits.max_compute_invocations_per_workgroup);
        assert!(patch_fits(6, MIN_ONE_PASS_PATCH));
        assert!(!patch_fits(7, MIN_ONE_PASS_PATCH));
        let all = kernels_and_tiles();
        assert!(all.iter().any(|&(half, _)| half == 6));
        for (half, full) in all {
            let patch = patch_for(half, full);
            assert!(patch_fits(half, patch), "half {half}, tile {full}: {patch}");
            assert!(patch <= 32, "half {half}, tile {full}: {patch}");
            assert!(patch * full.div_ceil(patch) >= full);
        }
        assert_eq!(patch_for(2, 138), 28);
    }

    /// The tile shader's workgroup memory reaches as far as the widest
    /// kernel any radius the host allows makes: its `region` and
    /// `rowblur` are filled `REACH` past the tile each way, and a blur
    /// reads `half` past it, so a `half` over `REACH` would read
    /// outside what was written, which the pipelines no longer zero
    /// (`plumbing::pipeline`).
    #[test]
    fn the_tiles_reach_the_widest_kernel() {
        use greycard_core::develop::sharpen::{
            MAX_RADIUS, MIN_RADIUS, MOST_HALF, Radius, SharpenOptions,
        };
        use greycard_core::raw::MOST_PIXELS_PER_SITE;
        let source = include_str!("sharpen_tiles.wgsl");
        let reach: usize = source
            .lines()
            .find_map(|l| l.trim().strip_prefix("const REACH: u32 = "))
            .and_then(|v| v.trim_end_matches(';').trim_end_matches('u').parse().ok())
            .expect("the shader declares REACH");
        let steps = 160;
        for i in 0..=steps {
            let radius = MIN_RADIUS + (MAX_RADIUS - MIN_RADIUS) * i as f32 / steps as f32;
            for s in [1.0, 1.25, 1.574, 1.8, MOST_PIXELS_PER_SITE] {
                let options = SharpenOptions {
                    radius: Radius::Fixed(radius),
                    ..Default::default()
                }
                .at_pixels_per_site(s);
                let half = options.kernel(None).len() / 2;
                assert!(
                    half <= reach,
                    "radius {radius} at {s}: half {half} over REACH {reach}"
                );
            }
        }
        assert_eq!(reach, MOST_HALF);
        let region = 16 + 2 * reach;
        assert!(source.contains(&format!(
            "var<workgroup> region: array<f32, {}>;",
            region * region
        )));
        assert!(source.contains(&format!(
            "var<workgroup> rowblur: array<f32, {}>;",
            region * 16
        )));
    }

    /// A frame of one pixel a photosite lays its atlas out as before
    /// a merge's kernel could be wider: every border its kernels take
    /// sizes the slot at 8, and a 24 and a 45 MP picture take the same
    /// tile, slot, and slots across and down as then, so the same
    /// batches and dispatches. A tripod's merge at the panel's widest
    /// takes a slot of its own.
    #[test]
    fn an_ordinary_frames_atlas_is_as_it_was() {
        use super::{BASE_BORDER, atlas_shape, slot_border};
        use greycard_core::develop::sharpen::{
            HALF_CAP, MAX_RADIUS, MIN_RADIUS, MOST_BORDER, Radius, SharpenOptions, border_for,
        };
        assert_eq!(BASE_BORDER, 8);
        for half in 1..=HALF_CAP {
            for iterations in [5, 10, 30, 31, 50] {
                let border = border_for(half, iterations) as u32;
                assert_eq!(slot_border(border), 8, "{half} {iterations}");
            }
        }
        for i in 0..=40 {
            let r = MIN_RADIUS + (MAX_RADIUS - MIN_RADIUS) * i as f32 / 40.0;
            for radius in [Radius::Fixed(r), Radius::Auto] {
                let options = SharpenOptions {
                    radius,
                    ..Default::default()
                };
                let half = options.kernel(Some(r)).len() / 2;
                assert_eq!(slot_border(border_for(half, 50) as u32), 8);
            }
        }
        let budget = 96 << 20;
        // Before: tile 128, slot 128 + 2 x 8, and the atlas's budget
        // over a slot's floats.
        assert_eq!(atlas_shape(6000, 4000, 8192, budget, 8), (128, 144, 47, 25));
        assert_eq!(atlas_shape(8192, 5464, 8192, budget, 8), (128, 144, 56, 21));
        let tripod = SharpenOptions {
            radius: Radius::Fixed(MAX_RADIUS),
            ..Default::default()
        }
        .at_pixels_per_site(2.0);
        let half = tripod.kernel(None).len() / 2;
        assert_eq!(slot_border(border_for(half, 10) as u32), MOST_BORDER as u32);
        assert_eq!(
            atlas_shape(6000, 4000, 8192, budget, 16),
            (128, 160, 47, 20)
        );
    }

    /// The uniform's fields sit where the WGSL `Params` puts them:
    /// vec2s on 8, the vec4 array on 16, and nothing shifted by a
    /// field added in one place and not the other.
    #[test]
    fn the_params_are_laid_out_as_the_shaders_read_them() {
        use super::Params;
        use std::mem::offset_of;
        assert_eq!(offset_of!(Params, size), 0);
        assert_eq!(offset_of!(Params, tile), 8);
        assert_eq!(offset_of!(Params, border), 12);
        assert_eq!(offset_of!(Params, full), 16);
        assert_eq!(offset_of!(Params, cols), 20);
        assert_eq!(offset_of!(Params, rows), 24);
        assert_eq!(offset_of!(Params, c0), 28);
        assert_eq!(offset_of!(Params, b0), 32);
        assert_eq!(offset_of!(Params, iterations), 36);
        assert_eq!(offset_of!(Params, stop_early), 40);
        assert_eq!(offset_of!(Params, half), 44);
        assert_eq!(offset_of!(Params, taps), 48);
        assert_eq!(offset_of!(Params, threshold), 52);
        assert_eq!(offset_of!(Params, clip_level), 56);
        assert_eq!(offset_of!(Params, pedestal), 60);
        assert_eq!(offset_of!(Params, origin), 64);
        assert_eq!(offset_of!(Params, skip), 72);
        assert_eq!(offset_of!(Params, tsize), 76);
        assert_eq!(offset_of!(Params, count), 80);
        assert_eq!(offset_of!(Params, offset), 88);
        assert_eq!(offset_of!(Params, floor_pedestal), 92);
        assert_eq!(offset_of!(Params, level_scale), 96);
        assert_eq!(offset_of!(Params, kernel), 112);
        assert_eq!(std::mem::size_of::<Params>(), 224);
    }

    /// The budget is well under the shortest watchdog we know of,
    /// Windows' two seconds, and long enough that a fast GPU's whole
    /// sharpen is one submission.
    #[test]
    fn the_budget_is_well_under_the_watchdogs() {
        use super::SUBMIT_BUDGET;
        use std::time::Duration;
        assert!(SUBMIT_BUDGET * 4 <= Duration::from_secs(2));
        assert!(SUBMIT_BUDGET >= Duration::from_millis(100));
    }

    /// A submission measured sizes the next to the budget: 10
    /// iterations of a batch taking 100 ms is 10 ms an iteration, so
    /// 25 fit in 250 ms.
    #[test]
    fn the_next_submission_is_sized_from_the_last_measured() {
        use super::{cap_for, chunk, rate_of};
        use std::time::Duration;
        let batch = 4.0e6;
        let rate = rate_of(Duration::from_millis(100), 10.0 * batch);
        let cap = cap_for(rate, Duration::from_millis(250));
        assert_eq!(chunk(cap, 0.0, batch, 50), 25);
        // Fewer left than fit: what is left.
        assert_eq!(chunk(cap, 0.0, batch, 7), 7);
        // Part of the submission taken: the rest of the room.
        assert_eq!(chunk(cap, 20.0 * batch, batch, 50), 5);
        // No room, or one iteration over the budget: one all the
        // same, since an iteration is not split.
        assert_eq!(chunk(cap, cap, batch, 50), 1);
        assert_eq!(
            chunk(cap_for(rate, Duration::from_millis(5)), 0.0, batch, 50),
            1
        );
        // A GPU so fast it measured nothing: everything at once.
        assert_eq!(
            chunk(cap_for(0.0, Duration::from_millis(250)), 0.0, batch, 50),
            50
        );
        assert_eq!(chunk(cap, 0.0, batch, 0), 0);
    }

    /// A rate that reads fast grows the next submission to twice the
    /// last at most; no rate yet is the probe.
    #[test]
    fn a_submission_grows_to_twice_the_last_at_most() {
        use super::{SUBMIT_BUDGET, cap_for, cap_of};
        let fast = 1e-12;
        let b = SUBMIT_BUDGET;
        assert_eq!(cap_of(None, Some(5.0), 7.0, b), 7.0);
        assert_eq!(cap_of(Some(fast), Some(1e6), 7.0, b), 2e6);
        assert_eq!(cap_of(Some(fast), None, 7.0, b), cap_for(fast, b));
        let slow = 1e-3;
        assert_eq!(cap_of(Some(slow), Some(1e9), 7.0, b), cap_for(slow, b));
        let short = super::BACKGROUND_BUDGET;
        assert_eq!(
            cap_of(Some(slow), Some(1e9), 7.0, short),
            cap_for(slow, short)
        );
    }

    /// A batch holds the atlas's tiles, or no more than one iteration
    /// of fits the budget: whole rows of the atlas's columns first,
    /// then part of a row, and never no tile; but no fewer than the
    /// floor, rounded up to whole rows.
    #[test]
    fn a_batch_holds_what_an_iteration_of_fits() {
        use super::batch_shape;
        let none = 0.0;
        assert_eq!(batch_shape((10, 6), 1e9, none), (10, 6));
        assert_eq!(batch_shape((10, 6), f64::INFINITY, none), (10, 6));
        assert_eq!(batch_shape((10, 6), 60.0, none), (10, 6));
        assert_eq!(batch_shape((10, 6), 59.0, none), (10, 5));
        assert_eq!(batch_shape((10, 6), 10.0, none), (10, 1));
        assert_eq!(batch_shape((10, 6), 4.5, none), (4, 1));
        assert_eq!(batch_shape((10, 6), 0.2, none), (1, 1));
        assert_eq!(batch_shape((10, 6), f64::NAN, none), (10, 6));
        // The floor wins over a budget too short for it.
        assert_eq!(batch_shape((10, 6), 0.2, 3.0), (4, 1));
        assert_eq!(batch_shape((10, 6), 0.2, 6.0), (10, 1));
        assert_eq!(batch_shape((10, 6), 0.2, 21.0), (10, 3));
        assert_eq!(batch_shape((10, 6), 30.0, 21.0), (10, 3));
        assert_eq!(batch_shape((10, 6), 0.2, 1e9), (10, 6));
    }

    /// A whole-picture pass is whole under the default budget, with no
    /// rate, or on a device quick enough for it; under the background
    /// budget it is cut into bands of whole workgroups' rows, never more
    /// than the most.
    #[test]
    fn a_plane_pass_is_banded_only_under_the_background_budget() {
        use super::{BACKGROUND_BUDGET, MOST_PLANE_BANDS, SUBMIT_BUDGET, band_rows};
        let size = (11648, 8736);
        let slow = 6e-9;
        assert_eq!(band_rows(false, Some(slow), SUBMIT_BUDGET, size), None);
        assert_eq!(band_rows(true, None, BACKGROUND_BUDGET, size), None);
        assert_eq!(band_rows(true, Some(1e-15), BACKGROUND_BUDGET, size), None);
        let rows = band_rows(true, Some(slow), BACKGROUND_BUDGET, size).expect("bands");
        assert_eq!(rows % 16, 0);
        assert!(size.1.div_ceil(rows) <= MOST_PLANE_BANDS, "{rows}");
        let crawl = band_rows(true, Some(1.0), BACKGROUND_BUDGET, size).expect("bands");
        assert!(size.1.div_ceil(crawl) <= MOST_PLANE_BANDS, "{crawl}");
        assert_eq!(
            band_rows(true, Some(1.0), BACKGROUND_BUDGET, (100, 12)),
            None
        );
    }

    /// A background run's submissions at the floor: never more than the
    /// most, for any count of tiles and iterations, a tile's iteration
    /// outlasting the budget.
    #[test]
    fn a_background_run_makes_a_bounded_count_of_submissions() {
        use super::{MOST_BACKGROUND_SUBMITS, batch_shape};
        for (cols, rows, cap, iterations) in [
            (91u32, 69u32, (91u32, 13u32), 20u32),
            (91, 69, (91, 13), 8),
            (150, 100, (113, 4), 20),
            (5, 4, (5, 4), 20),
        ] {
            let tiles = f64::from(cols) * f64::from(rows);
            let fewest = (tiles * f64::from(iterations) / MOST_BACKGROUND_SUBMITS).ceil();
            let (bc, br) = batch_shape(cap, 0.0, fewest);
            let batches = cols.div_ceil(bc) * rows.div_ceil(br);
            let submits = batches * iterations;
            assert!(
                f64::from(submits) <= MOST_BACKGROUND_SUBMITS * 1.1,
                "{cols}x{rows} at {iterations}: {submits}"
            );
        }
    }

    #[test]
    fn the_flattest_is_the_first_finite_minimum() {
        let inf = f32::INFINITY;
        assert_eq!(super::flattest(&[inf, 2.0, 1.0, 1.0, inf]), Some((2, 1.0)));
        assert_eq!(super::flattest(&[inf, inf]), None);
        assert_eq!(super::flattest(&[]), None);
    }
}
