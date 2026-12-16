//! The lens blur on the GPU: the twin of
//! `greycard_core::develop::lens_blur` (§873), with the edge-aware
//! upsample of the depth it reads (`develop::depth_edge`).
//!
//! Everything the reference does runs here, kernel for kernel: the
//! upsample (the guide's footprint means alone stay on the CPU, a pass
//! over the picture into a 504 px grid), the circle of confusion, the
//! foreground estimate level by level with its red-black solves, the
//! two push-pulls, Boost's crowd, each bin's layer averaged down in
//! frame-aligned blocks, its row sums from block starts, the disc's
//! gather from the same tap lists ([`DiscRows`]), the bilinear bring-up,
//! and the composite, in the reference's order. The sums run over the
//! same texels in the same order, so a picture differs from the
//! reference's only by a device's fused multiply-adds, its division
//! (WGSL lets it be off by 2.5 ULP), its `exp` and `log`, and the
//! estimate's start (the means of the sure foreground
//! and background, summed here in a tree within each 16 by 16 block and
//! in doubles across them).
//!
//! **Ported.** The foreground estimate's kernels are the reference's
//! port (`develop::foreground`, its header says what it changed) of the
//! fast multi-level foreground estimation of Thomas Germer, Tobias
//! Uelwer, Stefan Conrad, and Stefan Harmeling (ICPR 2020), from its
//! authors' PyMatting, `pymatting/foreground/estimate_foreground_ml.py`
//! at <https://github.com/pymatting/pymatting>, MIT License, Copyright
//! (c) 2020 PyMatting; ours here only in that they run on the device.
//! The push-pull is Gortler, Grzeszczuk, Szeliski, and Cohen's (The
//! Lumigraph, SIGGRAPH 1996), the upsample Kopf, Cohen, Lischinski, and
//! Uyttendaele's (Joint Bilateral Upsampling, SIGGRAPH 2007), each as
//! the reference has it.
//!
//! **Two halves**, as the reference's: [`Context::lens_blur_prepare`]
//! makes what the focus decides ([`Planes`], kept on the device: the
//! circle of confusion in floats, the background with its depth and
//! what the front hides in half floats, 20 bytes a pixel), and
//! [`Context::lens_blur_apply`] blurs from them at an Amount and a
//! Boost, by strips of rows, each read through the reference's margin.
//! A strip gives the whole frame's pixels to the bit, as the
//! reference's do: its blocks are aligned to the frame.
//!
//! **Time.** Every dispatch runs through [`Paced`]: cut into bands of
//! its workgroup rows, each submission held to [`crate::SUBMIT_BUDGET`]
//! at the rates the context measured, as the sharpen's are. A band's
//! invocations are the whole dispatch's (`banded` in the shader), so
//! the result does not depend on the bands.
//!
//! **Memory.** The prepare holds the picture (12 bytes a pixel) and the
//! circle of confusion (4) throughout. Through the estimate, every
//! level's `F` and `B` is held until their one submission: 24 bytes a
//! pixel at the frame's level and about 8 more for the coarser ones, 48
//! in all. Then the frame's level alone (24) with the push-pulls'
//! pyramids (about 13) and the kept planes (16): about 69 bytes a pixel
//! at its peak, 1.7 GB at 24 MP and 6.9 GB at 100 MP. The apply holds
//! the picture and the planes (32 bytes a pixel) and, for a strip, its
//! accumulation (16 bytes a pixel), its picture (12), Boost's crowd
//! over it and its margin (4), and an averaged grid, its row sums, and
//! a gathered grid (16 each) at the largest any of its layers needs,
//! the full size where a bin's disc is small enough to gather
//! unreduced: about 1 GB for a 12 MP strip, so 1.8 GB at 24 MP and 4.3
//! GB at 100 MP. Every texture is made inside
//! the op's scope, so a card with no room says so as
//! [`Error::OutOfMemory`].

use greycard_core::develop::depth_edge::{self, EdgeParams};
use greycard_core::develop::lens_blur::{
    self as reference, BINS, BOOST_CROWD, BOOST_KNEE, BOOST_MOST, BOOST_REACH, Blur, CEILING,
    DiscRows, FOCUS_BIN, Focus, LOW_RADIUS, MAX_RANGE, NEAREST_BACK, SPAN_BLOCK,
};
use greycard_core::develop::{foreground, local_contrast::LUMA};
use greycard_core::image::WorkingImage;

use crate::pace::{Paced, PacedRun};
use crate::plumbing::{
    PICTURE, PICTURE_OUT, SAMPLED, STORAGE_BUFFER, STORAGE_BUFFER_READ, groups, layout_at,
    picture_texture, pipeline, storage_texture, texture_bytes, uniform,
};
use crate::{Context, Error, Image, Result};

const _: () = assert!(FOCUS_BIN == 6 && NEAREST_BACK == 5 && SPAN_BLOCK == 32);

/// The shader's uniform, laid out as WGSL lays it out.
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    frame: [u32; 2],
    plane: [u32; 2],
    other: [u32; 2],
    origin: [i32; 2],
    ints: [i32; 4],
    ints2: [i32; 4],
    ints3: [i32; 4],
    focus: [f32; 4],
    blur: [f32; 4],
    est: [f32; 4],
    up: [f32; 4],
    luma: [f32; 4],
    consts: [f32; 4],
    bins: [[f32; 4]; 3],
    grid: [f32; 4],
    band: [u32; 4],
}

const _: () = assert!(std::mem::size_of::<Params>() == 256);

/// The shader's 2D workgroup edge.
const GROUP: u32 = 16;

/// The most a layer's row sums run past the frame's width ([`Grid`]):
/// a disc gathered unreduced, at most [`LOW_RADIUS`], reaches
/// `LOW_RADIUS + 0.5` texels past each side, and its sums run from the
/// start of a block of [`SPAN_BLOCK`] to its end. A disc gathered on a
/// grid taken down reaches no further past a grid as much narrower.
const SUMS_PAST: u32 = (LOW_RADIUS + 0.5) as u32 + 2 * SPAN_BLOCK as u32 - 1;

/// What a kernel binds at a slot.
#[derive(Clone, Copy)]
enum Bind {
    Uniform,
    Picture,
    Sampled,
    SampledArray,
    ReadWrite,
    ReadWriteArray,
    Half,
    Floats,
    PictureOut,
    Buffer,
    BufferRead,
}

impl Bind {
    fn ty(self) -> wgpu::BindingType {
        use wgpu::StorageTextureAccess::{ReadWrite, WriteOnly};
        use wgpu::TextureFormat::{R32Float, Rgba16Float, Rgba32Float};
        match self {
            Bind::Uniform => uniform(true),
            Bind::Picture => PICTURE,
            Bind::Sampled => SAMPLED,
            Bind::SampledArray => wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2Array,
                multisampled: false,
            },
            Bind::ReadWrite => storage_texture(R32Float, ReadWrite),
            Bind::ReadWriteArray => wgpu::BindingType::StorageTexture {
                access: ReadWrite,
                format: R32Float,
                view_dimension: wgpu::TextureViewDimension::D2Array,
            },
            Bind::Half => storage_texture(Rgba16Float, WriteOnly),
            Bind::Floats => storage_texture(Rgba32Float, WriteOnly),
            Bind::PictureOut => PICTURE_OUT,
            Bind::Buffer => STORAGE_BUFFER,
            Bind::BufferRead => STORAGE_BUFFER_READ,
        }
    }
}

/// The kernels, each with the bindings it reads and writes.
#[derive(Clone, Copy)]
enum Kernel {
    Upsample,
    Coc,
    Tally,
    EstInit,
    EstSolve,
    PpFrame,
    PpDown,
    PpTop,
    PpUp,
    PpOut,
    BinFlags,
    LayerLow,
    RowSums,
    Gather,
    UpOver,
    DirectOver,
    UpCrowd,
    DirectCrowd,
    Composite,
    WriteOut,
}

const KERNELS: [(&str, &[(u32, Bind)]); 20] = {
    use Bind::*;
    [
        (
            "upsample",
            &[(0, Uniform), (1, Picture), (25, BufferRead), (3, ReadWrite)],
        ),
        ("coc", &[(0, Uniform), (3, ReadWrite)]),
        (
            "tally",
            &[(0, Uniform), (1, Picture), (2, Sampled), (23, Buffer)],
        ),
        (
            "est_init",
            &[(0, Uniform), (5, SampledArray), (4, ReadWriteArray)],
        ),
        (
            "est_solve",
            &[
                (0, Uniform),
                (1, Picture),
                (2, Sampled),
                (4, ReadWriteArray),
            ],
        ),
        (
            "pp_frame",
            &[
                (0, Uniform),
                (1, Picture),
                (2, Sampled),
                (5, SampledArray),
                (6, ReadWriteArray),
            ],
        ),
        (
            "pp_down",
            &[(0, Uniform), (7, SampledArray), (6, ReadWriteArray)],
        ),
        ("pp_top", &[(0, Uniform), (6, ReadWriteArray)]),
        (
            "pp_up",
            &[(0, Uniform), (7, SampledArray), (6, ReadWriteArray)],
        ),
        (
            "pp_out",
            &[
                (0, Uniform),
                (1, Picture),
                (2, Sampled),
                (5, SampledArray),
                (7, SampledArray),
                (8, Half),
                (9, Half),
            ],
        ),
        (
            "bin_flags",
            &[(0, Uniform), (2, Sampled), (10, Sampled), (24, Buffer)],
        ),
        (
            "layer_low",
            &[
                (0, Uniform),
                (1, Picture),
                (2, Sampled),
                (10, Sampled),
                (19, Sampled),
                (12, Floats),
            ],
        ),
        ("row_sums", &[(0, Uniform), (13, Sampled), (14, Floats)]),
        (
            "gather",
            &[
                (0, Uniform),
                (13, Sampled),
                (15, Sampled),
                (22, BufferRead),
                (16, Floats),
            ],
        ),
        (
            "up_over",
            &[(0, Uniform), (17, Sampled), (20, ReadWriteArray)],
        ),
        (
            "direct_over",
            &[
                (0, Uniform),
                (1, Picture),
                (2, Sampled),
                (10, Sampled),
                (19, Sampled),
                (20, ReadWriteArray),
            ],
        ),
        ("up_crowd", &[(0, Uniform), (17, Sampled), (18, ReadWrite)]),
        (
            "direct_crowd",
            &[
                (0, Uniform),
                (1, Picture),
                (2, Sampled),
                (10, Sampled),
                (19, Sampled),
                (18, ReadWrite),
            ],
        ),
        (
            "composite",
            &[
                (0, Uniform),
                (1, Picture),
                (2, Sampled),
                (10, Sampled),
                (11, Sampled),
                (20, ReadWriteArray),
            ],
        ),
        (
            "write_out",
            &[(0, Uniform), (20, ReadWriteArray), (21, PictureOut)],
        ),
    ]
};

/// The op's pipelines, built on their first use.
pub(crate) struct Pipelines {
    kernels: Vec<(wgpu::BindGroupLayout, wgpu::ComputePipeline)>,
    /// A stand-in for the crowd where a layer reads none.
    no_crowd: wgpu::Texture,
}

impl Pipelines {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("lens blur"),
            source: wgpu::ShaderSource::Wgsl(with_halves!("lens_blur.wgsl").into()),
        });
        let kernels = KERNELS
            .iter()
            .map(|(entry, binds)| {
                let at: Vec<(u32, wgpu::BindingType)> =
                    binds.iter().map(|(b, kind)| (*b, kind.ty())).collect();
                let layout = layout_at(device, entry, &at);
                let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some(entry),
                    bind_group_layouts: &[Some(&layout)],
                    ..Default::default()
                });
                let p = pipeline(device, &module, &pl, entry);
                (layout, p)
            })
            .collect();
        let no_crowd = plain_texture(
            device,
            "lens blur no crowd",
            (1, 1),
            1,
            wgpu::TextureFormat::R32Float,
            wgpu::TextureUsages::TEXTURE_BINDING,
        );
        Self { kernels, no_crowd }
    }
}

fn plain_texture(
    device: &wgpu::Device,
    label: &str,
    (width, height): (u32, u32),
    layers: u32,
    format: wgpu::TextureFormat,
    usage: wgpu::TextureUsages,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: layers,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    })
}

/// A plane's view: an array where the texture has layers.
fn view(texture: &wgpu::Texture, array: bool) -> wgpu::TextureView {
    texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(if array {
            wgpu::TextureViewDimension::D2Array
        } else {
            wgpu::TextureViewDimension::D2
        }),
        ..Default::default()
    })
}

/// The depth the prepare reads: the disparity at the picture's size, or
/// the model's low-resolution one to bring up on the device.
pub enum Depth<'a> {
    /// One disparity a pixel.
    Full(&'a [f32]),
    /// The model's disparity, `size` texels, brought up by
    /// `depth_edge`'s upsample at `params`.
    Low {
        q: &'a [f32],
        size: (usize, usize),
        params: EdgeParams,
    },
}

/// What the focus decides, kept on the device ([`Context::lens_blur_prepare`]).
pub struct Planes {
    frame: (u32, u32),
    coc: wgpu::Texture,
    bg: wgpu::Texture,
    under: wgpu::Texture,
}

impl Planes {
    /// The frame's size.
    pub fn frame(&self) -> (u32, u32) {
        self.frame
    }

    /// The bytes these planes hold on the device.
    pub fn bytes(&self) -> u64 {
        texture_bytes(&self.coc) + texture_bytes(&self.bg) + texture_bytes(&self.under)
    }
}

/// The settings every dispatch shares.
fn base(frame: (u32, u32)) -> Params {
    let b = |k: usize| [BINS[k], BINS[k + 1], BINS[k + 2], BINS[k + 3]];
    Params {
        frame: [frame.0, frame.1],
        consts: [BOOST_KNEE, BOOST_MOST, BOOST_CROWD, CEILING],
        bins: [b(0), b(4), b(8)],
        ..Default::default()
    }
}

/// The focus as the shader reads it: `q_f`, its range, `hinge(1,
/// range)`, and whether `q_f` is a number, made as the reference's
/// `relative_coc` makes them.
fn focus_params(focus: &Focus) -> [f32; 4] {
    let qf = focus.disparity;
    let range = if focus.range.is_finite() {
        focus.range.clamp(0.0, MAX_RANGE)
    } else {
        0.0
    };
    [
        qf.max(1e-4),
        range,
        reference::hinge(1.0, range),
        if qf.is_finite() { 1.0 } else { 0.0 },
    ]
}

/// The frame's level sizes of the foreground estimate, coarse to fine,
/// and the iterations each runs: `foreground::estimate`'s schedule.
fn estimate_levels(
    w0: usize,
    h0: usize,
    options: &foreground::Options,
) -> Vec<(usize, usize, usize)> {
    let long = w0.max(h0);
    let levels = if long > 1 {
        (long as f64).log2().ceil() as usize
    } else {
        0
    };
    (0..=levels)
        .map(|level| {
            let (w, h) = if levels == 0 {
                (w0, h0)
            } else {
                let t = level as f64 / levels as f64;
                (
                    ((w0 as f64).powf(t).round() as usize).max(1),
                    ((h0 as f64).powf(t).round() as usize).max(1),
                )
            };
            let iterations = if w <= options.small_size && h <= options.small_size {
                options.small_iterations
            } else {
                options.big_iterations
            };
            (w, h, iterations)
        })
        .collect()
}

/// The push-pull's pyramid sizes from half the frame up to one texel.
fn pyramid(w: usize, h: usize) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let (mut lw, mut lh) = (w, h);
    while lw > 1 || lh > 1 {
        (lw, lh) = (lw.div_ceil(2), lh.div_ceil(2));
        out.push((lw, lh));
    }
    out
}

/// `t` mirrored into `0..n`, the reference's.
fn mirror(t: i64, n: usize) -> usize {
    let n = n as i64;
    let period = 2 * n;
    let mut t = t.rem_euclid(period);
    if t >= n {
        t = period - 1 - t;
    }
    t as usize
}

/// A dispatch's binding: a texture's view or a buffer.
enum Res<'a> {
    View(wgpu::TextureView),
    Buffer(&'a wgpu::Buffer),
}

/// One run's dispatches, in submissions paced to
/// [`crate::SUBMIT_BUDGET`] ([`Paced`]): each dispatch over more rows
/// of workgroups than one fits is cut into bands of them.
struct Run<'a> {
    ctx: &'a Context,
    p: &'a Pipelines,
    paced: Paced<'a>,
}

impl<'a> Run<'a> {
    fn new(ctx: &'a Context, p: &'a Pipelines, label: &'static str, slots: u64) -> Self {
        Self {
            ctx,
            p,
            paced: Paced::new(ctx, label, &ctx.lens_blur_pace, KERNELS.len(), slots),
        }
    }

    fn dispatch(
        &mut self,
        kernel: Kernel,
        params: &Params,
        binds: Vec<(u32, Res<'_>)>,
        n: (u32, u32, u32),
    ) -> Result<()> {
        if n.0 == 0 || n.1 == 0 || n.2 == 0 {
            return Ok(());
        }
        let (layout, pipeline) = &self.p.kernels[kernel as usize];
        let (rows_a_group, per_group) = kernel.shape(params);
        let device = &self.ctx.device;
        let queue = &self.ctx.queue;
        let per_row = f64::from(n.0) * f64::from(n.2) * per_group;
        self.paced.rows(
            kernel as usize,
            n.1,
            per_row,
            &mut |encoder, uniforms, first, count| {
                let offset = uniforms.push(
                    queue,
                    &Params {
                        band: [first * rows_a_group, first, 0, 0],
                        ..*params
                    },
                );
                let mut entries = vec![wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniforms.binding(),
                }];
                for (binding, res) in &binds {
                    entries.push(wgpu::BindGroupEntry {
                        binding: *binding,
                        resource: match res {
                            Res::View(v) => wgpu::BindingResource::TextureView(v),
                            Res::Buffer(b) => b.as_entire_binding(),
                        },
                    });
                }
                let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some(KERNELS[kernel as usize].0),
                    layout,
                    entries: &entries,
                });
                let mut pass = encoder.begin_compute_pass(&Default::default());
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, &group, &[offset]);
                pass.dispatch_workgroups(n.0, count, n.2);
            },
        )
    }

    fn submit(self) -> wgpu::SubmissionIndex {
        self.paced.submit()
    }
}

impl Kernel {
    /// A kernel's invocation rows a row of its workgroups, and the
    /// units of work a workgroup does as [`Paced`] counts them: its
    /// invocations, each the pixels or taps it reads where that number
    /// changes with the dispatch, so that one rate a kernel holds.
    fn shape(self, params: &Params) -> (u32, f64) {
        let square = f64::from(GROUP * GROUP);
        match self {
            Kernel::Upsample => {
                let taps = f64::from(2 * params.ints[0].max(0) + 1);
                (GROUP, square * taps * taps)
            }
            Kernel::LayerLow => {
                let s = f64::from(params.ints[2].max(1));
                (GROUP, square * s * s)
            }
            Kernel::Gather => (GROUP, square * f64::from(params.ints3[0].max(1))),
            // A row a workgroup row, 64 blocks across, each a block's
            // run of texels.
            Kernel::RowSums => (1, 64.0 * f64::from(SPAN_BLOCK as u32)),
            Kernel::PpTop => (1, 1.0),
            _ => (GROUP, square),
        }
    }
}

fn tiles(w: u32, h: u32) -> (u32, u32, u32) {
    (groups(w, GROUP), groups(h, GROUP), 1)
}

impl Context {
    fn lens_blur_pipelines(&self) -> Result<&Pipelines> {
        crate::build_once(
            &self.lens_blur,
            &self.device,
            "building the lens blur's pipelines",
            || Pipelines::new(&self.device),
        )
    }

    /// Every band of the lens blur's dispatches `rows` rows of
    /// workgroups, each alone in its submission (none: as many as
    /// [`crate::SUBMIT_BUDGET`] holds), for a test: the picture must not
    /// depend on them.
    #[doc(hidden)]
    pub fn lens_blur_rows_a_submission(&self, rows: Option<u32>) {
        self.lens_blur_pace.force_rows(rows);
    }

    /// How the lens blur's runs since the last call were split.
    #[doc(hidden)]
    pub fn take_lens_blur_run(&self) -> PacedRun {
        self.lens_blur_pace.take_run()
    }

    fn lens_blur_texture(
        &self,
        label: &str,
        size: (u32, u32),
        layers: u32,
        format: wgpu::TextureFormat,
        usage: wgpu::TextureUsages,
    ) -> wgpu::Texture {
        plain_texture(&self.device, label, size, layers, format, usage)
    }

    /// `greycard_core::develop::lens_blur::lens_blur` of a picture in
    /// memory with its full-resolution disparity `q`, no matte: the
    /// reference's own signature, for the tests and a caller with the
    /// disparity in hand. Strips of `rows` rows where given.
    pub fn lens_blur_image(
        &self,
        image: &WorkingImage,
        q: &[f32],
        focus: &Focus,
        blur: &Blur,
        rows: Option<usize>,
    ) -> Result<WorkingImage> {
        self.lens_blur_of(image, Depth::Full(q), focus, blur, rows)
    }

    /// The lens blur of a picture in memory from `depth`: uploaded,
    /// prepared, blurred by strips of `rows` rows (the whole at none),
    /// and read back. Amount 0 at this size is the picture itself.
    pub fn lens_blur_of(
        &self,
        image: &WorkingImage,
        depth: Depth<'_>,
        focus: &Focus,
        blur: &Blur,
        rows: Option<usize>,
    ) -> Result<WorkingImage> {
        let blur = blur.sane((image.width, image.height));
        if BINS.iter().all(|b| blur.radius * b.abs() < 0.5) {
            return Ok(image.clone());
        }
        self.lens_blur_fits(image.width, image.height)?;
        let uploaded = self.upload(image)?;
        let planes = self.lens_blur_prepare(&uploaded, image, depth, focus)?;
        self.lens_blur_apply(&uploaded, &planes, &blur, rows.unwrap_or(image.height))
    }

    /// The disparity at `image`'s size from the model's `q` (`size`
    /// texels), brought up on the device by `depth_edge`'s upsample and
    /// read back: for the tests of the upsample.
    pub fn depth_upsample(
        &self,
        image: &WorkingImage,
        q: &[f32],
        size: (usize, usize),
        params: &EdgeParams,
    ) -> Result<Vec<f32>> {
        let (w, h) = self.fits(image.width, image.height)?;
        let uploaded = self.upload(image)?;
        let p = self.lens_blur_pipelines()?;
        self.scoped("the depth's upsample", || {
            let plane = self.lens_blur_texture(
                "lens blur disparity",
                (w, h),
                1,
                wgpu::TextureFormat::R32Float,
                wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC,
            );
            let low = self.lens_blur_low(image, q, size)?;
            let mut run = Run::new(self, p, "the depth's upsample", 1);
            run.dispatch(
                Kernel::Upsample,
                &upsample_params((w, h), size, params),
                vec![
                    (
                        1,
                        Res::View(crate::plumbing::picture_view(&uploaded.texture)),
                    ),
                    (25, Res::Buffer(&low)),
                    (3, Res::View(view(&plane, false))),
                ],
                tiles(w, h),
            )?;
            run.submit();
            self.read_plane(&plane, (0, 0), (w, h))
        })
    }

    /// The model's disparity and the guide's footprint means as the
    /// upsample reads them, `(q, ln luma, u, v)` a texel.
    fn lens_blur_low(
        &self,
        image: &WorkingImage,
        q: &[f32],
        (qw, qh): (usize, usize),
    ) -> Result<wgpu::Buffer> {
        if q.len() != qw * qh || qw == 0 || qh == 0 {
            return Err(Error::Unsupported(format!(
                "a depth of {} values for {qw}x{qh}",
                q.len()
            )));
        }
        let guide = depth_edge::footprint_means(image, qw, qh);
        let low: Vec<[f32; 4]> = q
            .iter()
            .zip(&guide)
            .map(|(&v, g)| [v, g[0], g[1], g[2]])
            .collect();
        let bytes: &[u8] = bytemuck::cast_slice(&low);
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lens blur low depth"),
            size: (bytes.len() as u64).max(16),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&buffer, 0, bytes);
        Ok(buffer)
    }

    /// Whether a `width` by `height` picture's lens blur may be asked
    /// of this device, before anything is made for it: a picture it
    /// takes, with room past the width for a layer's row sums
    /// ([`SUMS_PAST`]), which a strip would otherwise find too wide only
    /// after the prepare, and not held back by the lens blur's own
    /// shortage ([`Context::lens_blur_short_of_memory`]).
    pub fn lens_blur_fits(&self, width: usize, height: usize) -> Result<(u32, u32)> {
        let (w, h) = self.fits(width, height)?;
        self.memory.lens_blur_room(width, height)?;
        if w + SUMS_PAST > self.max_dimension {
            return Err(Error::Unsupported(format!(
                "a lens blur {w} wide, whose row sums run {SUMS_PAST} past it, on a device \
                 that takes {} a side",
                self.max_dimension
            )));
        }
        Ok((w, h))
    }

    /// What the focus decides for the picture `image` (on the device,
    /// `picture` its copy in memory, which the upsample's guide is read
    /// from) with its depth: the reference's `prepare`, no matte.
    pub fn lens_blur_prepare(
        &self,
        image: &Image,
        picture: &WorkingImage,
        depth: Depth<'_>,
        focus: &Focus,
    ) -> Result<Planes> {
        let (w, h) = self.lens_blur_fits(image.width as usize, image.height as usize)?;
        if (picture.width, picture.height) != (w as usize, h as usize) {
            return Err(Error::Unsupported("the picture is not the upload's".into()));
        }
        let p = self.lens_blur_pipelines()?;
        self.scoped("the lens blur's prepare", || {
            self.prepare_unscoped(p, image, picture, depth, focus, (w, h))
        })
    }

    fn prepare_unscoped(
        &self,
        p: &Pipelines,
        image: &Image,
        picture: &WorkingImage,
        depth: Depth<'_>,
        focus: &Focus,
        (w, h): (u32, u32),
    ) -> Result<Planes> {
        use wgpu::TextureFormat::{R32Float, Rgba16Float};
        use wgpu::TextureUsages as U;
        let n = w as usize * h as usize;
        let picture_view = || crate::plumbing::picture_view(&image.texture);
        let mut params = base((w, h));
        params.focus = focus_params(focus);
        // The circle of confusion, made in place over the disparity.
        let coc = self.lens_blur_texture(
            "lens blur circle of confusion",
            (w, h),
            1,
            R32Float,
            U::STORAGE_BINDING | U::TEXTURE_BINDING | U::COPY_DST | U::COPY_SRC,
        );
        let mut run = Run::new(self, p, "lens blur depth", 3);
        match depth {
            Depth::Full(q) => {
                if q.len() != n {
                    return Err(Error::Unsupported(format!(
                        "a disparity of {} values for {w}x{h}",
                        q.len()
                    )));
                }
                self.write_region(
                    &coc,
                    crate::transfer::Region::rows(w, 0, h, 1, 4),
                    q,
                    w as usize,
                    |row, out| out.copy_from_slice(bytemuck::cast_slice(row)),
                )?;
            }
            Depth::Low {
                q,
                size,
                params: edge,
            } => {
                let low = self.lens_blur_low(picture, q, size)?;
                run.dispatch(
                    Kernel::Upsample,
                    &Params {
                        focus: params.focus,
                        ..upsample_params((w, h), size, &edge)
                    },
                    vec![
                        (1, Res::View(picture_view())),
                        (25, Res::Buffer(&low)),
                        (3, Res::View(view(&coc, false))),
                    ],
                    tiles(w, h),
                )?;
            }
        }
        run.dispatch(
            Kernel::Coc,
            &params,
            vec![(3, Res::View(view(&coc, false)))],
            tiles(w, h),
        )?;
        // The estimate's start, the peak, and whether the frame has any
        // background, summed by blocks and read back.
        let (gx, gy, _) = tiles(w, h);
        let blocks = gx as u64 * gy as u64;
        let partial = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lens blur tally"),
            size: blocks * 64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        run.dispatch(
            Kernel::Tally,
            &params,
            vec![
                (1, Res::View(picture_view())),
                (2, Res::View(view(&coc, false))),
                (23, Res::Buffer(&partial)),
            ],
            (gx, gy, 1),
        )?;
        run.submit();
        let read = self.read_buffer(&partial, 0, blocks * 64)?;
        drop(partial);
        let sums: &[[f32; 4]] = bytemuck::cast_slice(&read);
        let mut total = [[0.0f64; 4]; 3];
        let mut peak = 0.0f32;
        let mut any_background = 0.0f64;
        for block in sums.as_chunks::<4>().0 {
            for k in 0..3 {
                for c in 0..4 {
                    total[k][c] += block[k][c] as f64;
                }
            }
            peak = peak.max(block[3][0]);
            any_background += block[3][1] as f64;
        }
        let peak = peak.max(1e-6);
        let none = any_background == 0.0;
        let mean_of = |k: usize| {
            let k = if total[k][3] > 0.0 { k } else { 2 };
            [0, 1, 2].map(|c| (total[k][c] / total[k][3]) as f32)
        };
        let options = foreground::Options::default();
        params.blur = [0.0, 0.0, 0.0, peak];
        params.est = [options.regularization, options.gradient_weight, 0.0, 0.0];
        params.ints3[3] = i32::from(none);

        // The estimate, level by level, coarse to fine.
        let levels = estimate_levels(w as usize, h as usize, &options);
        let est_usage = U::STORAGE_BINDING | U::TEXTURE_BINDING | U::COPY_DST;
        let mut prev =
            self.lens_blur_texture("lens blur estimate start", (1, 1), 6, R32Float, est_usage);
        let (f, b) = (mean_of(0), mean_of(1));
        for (l, v) in f.iter().chain(&b).enumerate() {
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &prev,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: l as u32,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                bytemuck::bytes_of(v),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(4),
                    rows_per_image: Some(1),
                },
                wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
            );
        }
        let mut prev_size = (1u32, 1u32);
        let slots: usize = levels.iter().map(|l| 1 + 2 * l.2).sum();
        let mut run = Run::new(self, p, "lens blur estimate", slots as u64);
        for &(lw, lh, iterations) in &levels {
            let (lw, lh) = (lw as u32, lh as u32);
            let cur =
                self.lens_blur_texture("lens blur estimate", (lw, lh), 6, R32Float, est_usage);
            let level = Params {
                plane: [lw, lh],
                other: [prev_size.0, prev_size.1],
                ..params
            };
            run.dispatch(
                Kernel::EstInit,
                &level,
                vec![
                    (5, Res::View(view(&prev, true))),
                    (4, Res::View(view(&cur, true))),
                ],
                tiles(lw, lh),
            )?;
            for _ in 0..iterations {
                for color in 0..2 {
                    let mut solve = level;
                    solve.ints[3] = color;
                    run.dispatch(
                        Kernel::EstSolve,
                        &solve,
                        vec![
                            (1, Res::View(picture_view())),
                            (2, Res::View(view(&coc, false))),
                            (4, Res::View(view(&cur, true))),
                        ],
                        tiles(lw.div_ceil(2), lh),
                    )?;
                }
            }
            prev = cur;
            prev_size = (lw, lh);
        }
        let done = run.submit();
        // The coarse levels are let go before the pyramids are made.
        self.wait_for(done)?;
        let est = prev;

        // Both push-pulls, the background with its depth and what the
        // front hides, through one pyramid of ten layers a level.
        let sizes = pyramid(w as usize, h as usize);
        let level_usage = U::STORAGE_BINDING | U::TEXTURE_BINDING;
        let level_textures: Vec<wgpu::Texture> = if sizes.is_empty() {
            // A frame of one pixel has no level: the frame's pull reads
            // a level of nothing.
            vec![self.lens_blur_texture("lens blur level", (1, 1), 10, R32Float, level_usage)]
        } else {
            sizes
                .iter()
                .map(|&(lw, lh)| {
                    self.lens_blur_texture(
                        "lens blur level",
                        (lw as u32, lh as u32),
                        10,
                        R32Float,
                        level_usage,
                    )
                })
                .collect()
        };
        let bg = self.lens_blur_texture(
            "lens blur background",
            (w, h),
            1,
            Rgba16Float,
            U::STORAGE_BINDING | U::TEXTURE_BINDING | U::COPY_SRC,
        );
        let under = self.lens_blur_texture(
            "lens blur under the front",
            (w, h),
            1,
            Rgba16Float,
            U::STORAGE_BINDING | U::TEXTURE_BINDING | U::COPY_SRC,
        );
        let mut run = Run::new(self, p, "lens blur fills", 2 * sizes.len() as u64 + 2);
        let size_of = |i: usize| -> [u32; 2] {
            sizes
                .get(i)
                .map_or([1, 1], |&(lw, lh)| [lw as u32, lh as u32])
        };
        if !sizes.is_empty() {
            let first = size_of(0);
            run.dispatch(
                Kernel::PpFrame,
                &Params {
                    plane: first,
                    ..params
                },
                vec![
                    (1, Res::View(picture_view())),
                    (2, Res::View(view(&coc, false))),
                    (5, Res::View(view(&est, true))),
                    (6, Res::View(view(&level_textures[0], true))),
                ],
                tiles(first[0], first[1]),
            )?;
            for i in 1..sizes.len() {
                let (to, from) = (size_of(i), size_of(i - 1));
                run.dispatch(
                    Kernel::PpDown,
                    &Params {
                        plane: to,
                        other: from,
                        ..params
                    },
                    vec![
                        (7, Res::View(view(&level_textures[i - 1], true))),
                        (6, Res::View(view(&level_textures[i], true))),
                    ],
                    tiles(to[0], to[1]),
                )?;
            }
            run.dispatch(
                Kernel::PpTop,
                &params,
                vec![(6, Res::View(view(&level_textures[sizes.len() - 1], true)))],
                (1, 1, 1),
            )?;
            for i in (0..sizes.len() - 1).rev() {
                let (at, coarse) = (size_of(i), size_of(i + 1));
                run.dispatch(
                    Kernel::PpUp,
                    &Params {
                        plane: at,
                        other: coarse,
                        ..params
                    },
                    vec![
                        (7, Res::View(view(&level_textures[i + 1], true))),
                        (6, Res::View(view(&level_textures[i], true))),
                    ],
                    tiles(at[0], at[1]),
                )?;
            }
        }
        run.dispatch(
            Kernel::PpOut,
            &Params {
                other: size_of(0),
                ..params
            },
            vec![
                (1, Res::View(picture_view())),
                (2, Res::View(view(&coc, false))),
                (5, Res::View(view(&est, true))),
                (7, Res::View(view(&level_textures[0], true))),
                (8, Res::View(view(&bg, false))),
                (9, Res::View(view(&under, false))),
            ],
            tiles(w, h),
        )?;
        run.submit();
        Ok(Planes {
            frame: (w, h),
            coc,
            bg,
            under,
        })
    }

    /// The kept planes read back, a pixel each: the background's color,
    /// its circle of confusion, what the front hides, and the circle of
    /// confusion. For the tests against the reference's.
    #[doc(hidden)]
    #[allow(clippy::type_complexity)]
    pub fn lens_blur_planes(
        &self,
        planes: &Planes,
    ) -> Result<(Vec<[f32; 4]>, Vec<[f32; 4]>, Vec<f32>)> {
        let (w, h) = planes.frame;
        let halves = |t: &wgpu::Texture| -> Result<Vec<[f32; 4]>> {
            let raw: Vec<u16> = self.read_texels(t, (0, 0), (w, h), 8)?;
            Ok(raw
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| c.map(half_to_f32))
                .collect())
        };
        Ok((
            halves(&planes.bg)?,
            halves(&planes.under)?,
            self.read_plane(&planes.coc, (0, 0), (w, h))?,
        ))
    }

    /// The lens blur from `planes` (made for `image`) at `blur`, by
    /// strips of `rows` rows, read back: the reference's `blur` of the
    /// whole frame, or its `blur_strips`. Where no bin's disc reaches
    /// half a pixel, the picture itself, as the reference's.
    pub fn lens_blur_apply(
        &self,
        image: &Image,
        planes: &Planes,
        blur: &Blur,
        rows: usize,
    ) -> Result<WorkingImage> {
        let (w, h) = (image.width, image.height);
        if planes.frame != (w, h) {
            return Err(Error::Unsupported(
                "the planes are not the picture's".into(),
            ));
        }
        self.lens_blur_fits(w as usize, h as usize)?;
        let blur = blur.sane((w as usize, h as usize));
        if BINS.iter().all(|b| blur.radius * b.abs() < 0.5) {
            return self.download(image);
        }
        let p = self.lens_blur_pipelines()?;
        let mut data = vec![0f32; w as usize * h as usize * 3];
        let rows = rows.max(1) as u32;
        self.scoped("the lens blur", || {
            let mut y = 0;
            while y < h {
                let oh = rows.min(h - y);
                let strip = &mut data[(y * w) as usize * 3..((y + oh) * w) as usize * 3];
                self.blur_strip(p, image, planes, &blur, (y, oh), strip)?;
                y += oh;
            }
            Ok(())
        })?;
        WorkingImage::from_data(w as usize, h as usize, data)
            .map_err(|e| Error::ReadBack(e.to_string()))
    }

    /// Rows `oy..oy + oh` of the blur into `out`.
    fn blur_strip(
        &self,
        p: &Pipelines,
        image: &Image,
        planes: &Planes,
        blur: &Blur,
        (oy, oh): (u32, u32),
        out: &mut [f32],
    ) -> Result<()> {
        use wgpu::TextureFormat::{R32Float, Rgba32Float};
        use wgpu::TextureUsages as U;
        let (fw, fh) = planes.frame;
        let picture_view = || crate::plumbing::picture_view(&image.texture);
        let mut params = base((fw, fh));
        params.blur = [blur.boost, blur.clip, 0.0, 0.0];
        let m = reference::margin(blur.radius) as u32;
        let (ny0, ny1) = (oy.saturating_sub(m), (oy + oh + m).min(fh));
        // Which bins have anything where the layers read.
        let flags = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lens blur bins"),
            size: 16,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut run = Run::new(self, p, "lens blur bins", 1);
        run.paced.encoder().clear_buffer(&flags, 0, None);
        run.dispatch(
            Kernel::BinFlags,
            &Params {
                ints3: [0, ny0 as i32, ny1 as i32, 0],
                ..params
            },
            vec![
                (2, Res::View(view(&planes.coc, false))),
                (10, Res::View(view(&planes.bg, false))),
                (24, Res::Buffer(&flags)),
            ],
            tiles(fw, ny1 - ny0),
        )?;
        run.submit();
        let bits = u32::from_le_bytes(
            self.read_buffer(&flags, 0, 4)?[..4]
                .try_into()
                .expect("four bytes"),
        );

        // Boost's crowd is read over the rows the layers read.
        let grow = m - reference::layer_margin(BOOST_REACH * blur.radius) as u32;
        let (ry0, ry1) = (oy.saturating_sub(grow), (oy + oh + grow).min(fh));
        // The working planes, made once for the strip at the largest
        // grid any of its layers gathers on.
        let radii = std::iter::once((
            blur.boost > 0.0,
            BOOST_REACH * blur.radius,
            (ry0, ry1 - ry0),
        ))
        .chain(BINS.iter().enumerate().map(|(k, b)| {
            (
                k != FOCUS_BIN && bits & (1 << k) != 0,
                blur.radius * b.abs(),
                (oy, oh),
            )
        }));
        let (mut low_size, mut sums_size, mut gathered_size) = ((1, 1), (1, 1), (1, 1));
        for (_, r, rows) in radii.filter(|l| l.0) {
            if let Some(g) = Grid::of(r, (fw, fh), rows) {
                let most = |(w, h): (u32, u32), (gw, gh): (u32, u32)| (w.max(gw), h.max(gh));
                low_size = most(low_size, (g.lw as u32, g.gh));
                sums_size = most(sums_size, (g.aw, g.gh));
                gathered_size = most(gathered_size, (g.lw as u32, g.bh));
            }
        }
        if sums_size.0 > self.max_dimension || sums_size.1 > self.max_dimension {
            return Err(Error::Unsupported(format!(
                "a lens blur's row sums {}x{} on a device that takes {} a side",
                sums_size.0, sums_size.1, self.max_dimension
            )));
        }
        let tex = |label: &str, size, layers, format, usage| {
            self.lens_blur_texture(label, size, layers, format, usage)
        };
        let acc = tex(
            "lens blur accumulation",
            (fw, oh),
            4,
            R32Float,
            U::STORAGE_BINDING,
        );
        let low = tex(
            "lens blur low",
            low_size,
            1,
            Rgba32Float,
            U::STORAGE_BINDING | U::TEXTURE_BINDING,
        );
        let sums = tex(
            "lens blur row sums",
            sums_size,
            1,
            Rgba32Float,
            U::STORAGE_BINDING | U::TEXTURE_BINDING,
        );
        let gathered = tex(
            "lens blur gathered",
            gathered_size,
            1,
            Rgba32Float,
            U::STORAGE_BINDING | U::TEXTURE_BINDING,
        );
        let mut taps_buffers = Vec::new();
        let mut run = Run::new(self, p, "lens blur", 64);
        let crowd = (blur.boost > 0.0).then(|| {
            tex(
                "lens blur crowd",
                (fw, ry1 - ry0),
                1,
                R32Float,
                U::STORAGE_BINDING | U::TEXTURE_BINDING,
            )
        });
        let ws = Working {
            low: &low,
            sums: &sums,
            gathered: &gathered,
        };
        if let Some(crowd) = &crowd {
            let layer = Params {
                ints: [0, 0, 0, 0],
                ..params
            };
            self.disc_layer(
                &mut run,
                &mut taps_buffers,
                &layer,
                BOOST_REACH * blur.radius,
                (ry0, ry1 - ry0),
                &ws,
                &Inputs {
                    picture: picture_view(),
                    planes,
                    crowd: None,
                    p,
                },
                Target::Crowd(crowd),
            )?;
        }
        let crowd_params = |mut q: Params| {
            if crowd.is_some() {
                q.ints2[2] = ry0 as i32;
                q.ints2[3] = 1;
            }
            q
        };
        let inputs = Inputs {
            picture: picture_view(),
            planes,
            crowd: crowd.as_ref(),
            p,
        };
        for (k, bin) in BINS.iter().enumerate().take(NEAREST_BACK + 1) {
            if bits & (1 << k) == 0 {
                continue;
            }
            let layer = crowd_params(Params {
                ints: [1, k as i32, 0, 0],
                ..params
            });
            self.disc_layer(
                &mut run,
                &mut taps_buffers,
                &layer,
                blur.radius * bin.abs(),
                (oy, oh),
                &ws,
                &inputs,
                Target::Acc(&acc),
            )?;
        }
        run.dispatch(
            Kernel::Composite,
            &Params {
                plane: [fw, oh],
                origin: [oy as i32, 0],
                ..params
            },
            vec![
                (1, Res::View(picture_view())),
                (2, Res::View(view(&planes.coc, false))),
                (10, Res::View(view(&planes.bg, false))),
                (11, Res::View(view(&planes.under, false))),
                (20, Res::View(view(&acc, true))),
            ],
            tiles(fw, oh),
        )?;
        for (k, bin) in BINS.iter().enumerate().skip(FOCUS_BIN + 1) {
            if bits & (1 << k) == 0 {
                continue;
            }
            let layer = crowd_params(Params {
                ints: [2, k as i32, 0, 0],
                ..params
            });
            self.disc_layer(
                &mut run,
                &mut taps_buffers,
                &layer,
                blur.radius * bin.abs(),
                (oy, oh),
                &ws,
                &inputs,
                Target::Acc(&acc),
            )?;
        }
        let strip = picture_texture(
            &self.device,
            "lens blur strip",
            (fw, oh),
            U::STORAGE_BINDING | U::COPY_SRC,
        );
        run.dispatch(
            Kernel::WriteOut,
            &Params {
                plane: [fw, oh],
                ..params
            },
            vec![
                (20, Res::View(view(&acc, true))),
                (21, Res::View(crate::plumbing::picture_view(&strip))),
            ],
            tiles(fw, oh),
        )?;
        run.submit();
        self.read_rows_into(&strip, fw, 0, out)
    }

    /// One layer (Boost's lights, or a bin) blurred by a disc of `r`
    /// pixels at rows `oy..oy + oh` and laid over the accumulation, or
    /// made the crowd: the reference's `disc_layer`.
    // The run, its taps, the layer, the disc, the rows, the planes, and
    // where it goes.
    #[allow(clippy::too_many_arguments)]
    fn disc_layer(
        &self,
        run: &mut Run<'_>,
        taps_buffers: &mut Vec<wgpu::Buffer>,
        layer: &Params,
        r: f32,
        (oy, oh): (u32, u32),
        ws: &Working<'_>,
        inputs: &Inputs<'_>,
        target: Target<'_>,
    ) -> Result<()> {
        let (fw, fh) = (layer.frame[0], layer.frame[1]);
        let crowd_view = || view(inputs.crowd.unwrap_or(&inputs.p.no_crowd), false);
        let reads = || {
            vec![
                (1, Res::View(inputs.picture.clone())),
                (2, Res::View(view(&inputs.planes.coc, false))),
                (10, Res::View(view(&inputs.planes.bg, false))),
                (19, Res::View(crowd_view())),
            ]
        };
        let put = |binds: &mut Vec<(u32, Res<'_>)>| match target {
            Target::Acc(acc) => binds.push((20, Res::View(view(acc, true)))),
            Target::Crowd(crowd) => binds.push((18, Res::View(view(crowd, false)))),
        };
        if r < 0.5 {
            let mut binds = reads();
            put(&mut binds);
            run.dispatch(
                match target {
                    Target::Acc(_) => Kernel::DirectOver,
                    Target::Crowd(_) => Kernel::DirectCrowd,
                },
                &Params {
                    plane: [fw, oh],
                    origin: [oy as i32, 0],
                    ..*layer
                },
                binds,
                tiles(fw, oh),
            )?;
            return Ok(());
        }
        let Grid {
            s,
            disc,
            lw,
            lh,
            by0,
            gy0,
            gh,
            ax0,
            aw,
            bh,
        } = Grid::of(r, (fw, fh), (oy, oh)).expect("a disc of half a pixel or more");
        if aw > ws.sums.width()
            || gh > ws.low.height()
            || gh > ws.sums.height()
            || bh > ws.gathered.height()
        {
            return Err(Error::Unsupported(format!(
                "a lens blur layer of {lw}x{gh} texels past its planes"
            )));
        }
        let lw32 = lw as u32;
        let layer = Params {
            ints: [layer.ints[0], layer.ints[1], s as i32, 0],
            ..*layer
        };
        let mut binds = reads();
        binds.push((12, Res::View(view(ws.low, false))));
        run.dispatch(
            Kernel::LayerLow,
            &Params {
                plane: [lw32, gh],
                origin: [gy0 as i32, 0],
                ..layer
            },
            binds,
            tiles(lw32, gh),
        )?;
        run.dispatch(
            Kernel::RowSums,
            &Params {
                plane: [aw, gh],
                other: [lw32, lh as u32],
                ints2: [ax0 as i32, 0, layer.ints2[2], layer.ints2[3]],
                ..layer
            },
            vec![
                (13, Res::View(view(ws.low, false))),
                (14, Res::View(view(ws.sums, false))),
            ],
            (groups(aw / SPAN_BLOCK as u32, 64), gh, 1),
        )?;
        // The disc's rows, then its rim's taps.
        let mut taps: Vec<[i32; 4]> = Vec::new();
        let rim_count: usize = disc.rows.iter().map(|r| r.rim.len()).sum();
        let mut next = disc.rows.len();
        for row in &disc.rows {
            taps.push([
                row.dy,
                row.full.unwrap_or(-1),
                next as i32,
                row.rim.len() as i32,
            ]);
            next += row.rim.len();
        }
        for row in &disc.rows {
            for &(dx, wt) in &row.rim {
                taps.push([dx, wt.to_bits() as i32, 0, 0]);
            }
        }
        debug_assert_eq!(taps.len(), disc.rows.len() + rim_count);
        let bytes: &[u8] = bytemuck::cast_slice(&taps);
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lens blur taps"),
            size: (bytes.len() as u64).max(16),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&buffer, 0, bytes);
        taps_buffers.push(buffer);
        let buffer = taps_buffers.last().expect("pushed");
        run.dispatch(
            Kernel::Gather,
            &Params {
                plane: [lw32, bh],
                other: [lw32, lh as u32],
                origin: [0, gy0 as i32],
                ints2: [ax0 as i32, by0 as i32, layer.ints2[2], layer.ints2[3]],
                ints3: [disc.rows.len() as i32, 0, 0, layer.ints3[3]],
                blur: [layer.blur[0], layer.blur[1], disc.scale, layer.blur[3]],
                ..layer
            },
            vec![
                (13, Res::View(view(ws.low, false))),
                (15, Res::View(view(ws.sums, false))),
                (22, Res::Buffer(buffer)),
                (16, Res::View(view(ws.gathered, false))),
            ],
            tiles(lw32, bh),
        )?;
        let mut binds = vec![(17, Res::View(view(ws.gathered, false)))];
        put(&mut binds);
        run.dispatch(
            match target {
                Target::Acc(_) => Kernel::UpOver,
                Target::Crowd(_) => Kernel::UpCrowd,
            },
            &Params {
                plane: [fw, oh],
                other: [lw32, lh as u32],
                origin: [oy as i32, 0],
                ints2: [ax0 as i32, by0 as i32, layer.ints2[2], layer.ints2[3]],
                grid: [reference::up_unit(s), 0.0, 0.0, 0.0],
                ..layer
            },
            binds,
            tiles(fw, oh),
        )?;
        Ok(())
    }
}

/// Where one layer's disc is gathered, as the reference's `disc_layer`
/// lays it for rows `oy..oy + oh` of the frame: the step, the disc,
/// the averaged grid's size, the gathered rows `by0..by0 + bh`, the
/// grid rows they read `gy0..gy0 + gh`, and the row sums' columns from
/// `ax0`, `aw` of them, whole blocks of the grid's own.
struct Grid {
    s: usize,
    disc: DiscRows,
    lw: usize,
    lh: usize,
    by0: usize,
    gy0: usize,
    gh: u32,
    ax0: i64,
    aw: u32,
    bh: u32,
}

impl Grid {
    /// None for a disc under half a pixel, which is not gathered.
    fn of(r: f32, (fw, fh): (u32, u32), (oy, oh): (u32, u32)) -> Option<Grid> {
        if r < 0.5 || oh == 0 {
            return None;
        }
        let s = reference::step_of(r);
        let disc = DiscRows::of(r / s as f32);
        let reach = disc.reach as i64;
        let (lw, lh) = ((fw as usize).div_ceil(s), (fh as usize).div_ceil(s));
        let low_of = |x: usize, n: usize| reference::up_tap(x, s, n).0;
        let by0 = low_of(oy as usize, lh);
        let by1 = (low_of((oy + oh - 1) as usize, lh) + 1).min(lh - 1);
        let (gy0, gy1) = (by0 as i64 - reach..=by1 as i64 + reach)
            .map(|t| mirror(t, lh))
            .fold((lh, 0), |(lo, hi), t| (lo.min(t), hi.max(t)));
        let b = SPAN_BLOCK as i64;
        let ax0 = (-reach).div_euclid(b) * b;
        let ax1 = ((lw as i64 - 1 + reach).div_euclid(b) + 1) * b - 1;
        Some(Grid {
            s,
            disc,
            lw,
            lh,
            by0,
            gy0,
            gh: (gy1 - gy0 + 1) as u32,
            ax0,
            aw: (ax1 - ax0 + 1) as u32,
            bh: (by1 - by0 + 1) as u32,
        })
    }
}

/// The working planes a strip's layers share.
struct Working<'a> {
    low: &'a wgpu::Texture,
    sums: &'a wgpu::Texture,
    gathered: &'a wgpu::Texture,
}

/// What a layer reads.
struct Inputs<'a> {
    picture: wgpu::TextureView,
    planes: &'a Planes,
    crowd: Option<&'a wgpu::Texture>,
    p: &'a Pipelines,
}

/// Where a layer goes.
#[derive(Clone, Copy)]
enum Target<'a> {
    Acc(&'a wgpu::Texture),
    Crowd(&'a wgpu::Texture),
}

/// The upsample's settings, made as `depth_edge::upsample` makes them.
fn upsample_params((w, h): (u32, u32), (qw, qh): (usize, usize), edge: &EdgeParams) -> Params {
    let sx = qw as f32 / w as f32;
    let sy = qh as f32 / h as f32;
    let ks = 1.0 / (2.0 * edge.sigma_space * edge.sigma_space);
    let kr = 1.0 / (2.0 * edge.sigma_range * edge.sigma_range);
    Params {
        other: [qw as u32, qh as u32],
        ints: [edge.reach as i32, 0, 0, 0],
        est: [0.0, 0.0, sx, sy],
        up: [ks, kr, 0.0, depth_edge::LUMA_FLOOR],
        luma: [LUMA[0], LUMA[1], LUMA[2], depth_edge::CHROMA_FLOOR],
        ..base((w, h))
    }
}

/// A half float's bits as an f32.
fn half_to_f32(h: u16) -> f32 {
    let sign = ((h >> 15) as u32) << 31;
    let exp = ((h >> 10) & 0x1f) as u32;
    let mant = (h & 0x3ff) as u32;
    let bits = match exp {
        0 if mant == 0 => sign,
        0 => {
            let v = mant as f32 * 2f32.powi(-24);
            return if sign != 0 { -v } else { v };
        }
        0x1f => sign | 0x7f80_0000 | (mant << 13),
        e => sign | ((e + 112) << 23) | (mant << 13),
    };
    f32::from_bits(bits)
}

#[cfg(test)]
mod tests {
    /// The shader parses and validates without a device.
    #[test]
    fn the_shader_parses_and_validates() {
        let source = with_halves!("lens_blur.wgsl");
        let module = naga::front::wgsl::parse_str(source)
            .unwrap_or_else(|e| panic!("lens_blur.wgsl:\n{}", e.emit_to_string(source)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap_or_else(|e| panic!("lens_blur.wgsl: {e:?}"));
    }

    /// The uniform's fields sit where the WGSL struct puts them.
    #[test]
    fn the_params_are_laid_out_as_the_shader_reads_them() {
        use super::Params;
        use std::mem::offset_of;
        let module = naga::front::wgsl::parse_str(with_halves!("lens_blur.wgsl")).unwrap();
        let (_, ty) = module
            .types
            .iter()
            .find(|(_, t)| t.name.as_deref() == Some("Params"))
            .expect("lens_blur.wgsl has Params");
        let naga::TypeInner::Struct { members, span } = &ty.inner else {
            panic!("Params is not a struct");
        };
        assert_eq!(*span as usize, std::mem::size_of::<Params>());
        for (field, offset) in [
            ("frame", offset_of!(Params, frame)),
            ("plane", offset_of!(Params, plane)),
            ("other", offset_of!(Params, other)),
            ("origin", offset_of!(Params, origin)),
            ("ints", offset_of!(Params, ints)),
            ("ints2", offset_of!(Params, ints2)),
            ("ints3", offset_of!(Params, ints3)),
            ("focus", offset_of!(Params, focus)),
            ("blur", offset_of!(Params, blur)),
            ("est", offset_of!(Params, est)),
            ("up", offset_of!(Params, up)),
            ("luma", offset_of!(Params, luma)),
            ("consts", offset_of!(Params, consts)),
            ("bins", offset_of!(Params, bins)),
            ("grid", offset_of!(Params, grid)),
            ("band", offset_of!(Params, band)),
        ] {
            let member = members
                .iter()
                .find(|m| m.name.as_deref() == Some(field))
                .unwrap_or_else(|| panic!("Params.{field}"));
            assert_eq!(member.offset as usize, offset, "Params.{field}");
        }
    }

    /// Every kernel the table names is one the shader has, at the
    /// table's place.
    #[test]
    fn the_kernels_are_the_shaders() {
        let module = naga::front::wgsl::parse_str(with_halves!("lens_blur.wgsl")).unwrap();
        for (i, (entry, _)) in super::KERNELS.iter().enumerate() {
            assert!(
                module.entry_points.iter().any(|e| e.name == *entry),
                "{entry}"
            );
            let _ = i;
        }
        assert_eq!(super::Kernel::WriteOut as usize, super::KERNELS.len() - 1);
    }

    /// No layer's row sums run further past the frame's width than
    /// [`super::SUMS_PAST`], at any step, and an unreduced disc's reach
    /// that far.
    #[test]
    fn the_row_sums_run_at_most_sums_past_the_width() {
        use super::{Grid, SUMS_PAST};
        let mut most = 0;
        for fw in (1..200).chain([1000, 4095, 4096, 4097, 16_000]) {
            for k in 2..=400 {
                let r = k as f32 * 0.25;
                let g = Grid::of(r, (fw, 50), (0, 50)).expect("a disc");
                let past = g.aw - (fw as usize).div_ceil(g.s) as u32;
                assert!(past <= SUMS_PAST, "{fw} wide, r {r}: {past} past");
                most = most.max(past);
            }
        }
        assert_eq!(most, SUMS_PAST);
    }

    #[test]
    fn halves_read_back_as_their_values() {
        for v in [
            0.0f32,
            1.0,
            -2.5,
            65504.0,
            6.1035156e-5,
            5.9604645e-8,
            -0.33325195,
        ] {
            let h = half::f16::from_f32(v);
            assert_eq!(super::half_to_f32(h.to_bits()), h.to_f32(), "{v}");
        }
    }
}
