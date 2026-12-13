//! The lateral chromatic aberration correction on an X-Trans mosaic,
//! on the GPU: the stages of `greycard_core::develop::ca_xtrans`, the
//! reference, with its decisions on the CPU. That reference carries
//! RawTherapee's `rtengine/CA_correct_RT.cc` (copyright 2008-2010 Emil
//! Martinec; 2018 Ingo Weyrich for the iterated correction and the
//! color-shift avoidance; GPL-3.0-or-later) to X-Trans: the tiles, the
//! votes, the fit, the resample's guards and the color-shift avoidance
//! are theirs, the stand-in mosaic, the reads and the 3x3 cells are the
//! reference's own.
//!
//! A pass runs `ca_xtrans.wgsl`'s green at every site and the stand-in
//! Bayer mosaic, then the Bayer correction's own green and votes
//! (`ca.wgsl`) on that mosaic, which is what the reference does with
//! its own Bayer measure. `ca_edges.wgsl` measures the edges the lens
//! is fitted to, a workgroup a cell of the reference's
//! `ca_xtrans::edges`, and writes each cell's edge and its colors'
//! profiles. The votes and the cells are read back, the reference's
//! `edges` keeps the edges that read cleanly, and its `fit_votes`
//! decides on the votes and fits the lens's shift to the edges, or to
//! the votes where there are too few. The resample
//! then runs on the device with what the CPU makes from the fit by the
//! reference's own code: each tile's shift, each tile's reads (a read
//! for each site of the period, its weights solved in double), and the
//! reads that replace a tile's within [`READ_REACH`] of the frame's
//! edge, where some of its sites fall outside. The avoidance's factors
//! and multiply are this shader's, on 3x3 cells; its blur is the Bayer
//! port's running sum on the cells' planes.
//!
//! The planes: the mosaic and its two corrected versions, the X-Trans
//! green and the Bayer correction's padded green, all full size (the
//! stand-in mosaic is written to the plane the pass's resample writes
//! next, and read from there before it is), and the factors at a
//! ninth: 0.8 GB at 40 MP, made for the run and dropped at its end.
//! The reads uploaded are 148 bytes a site of the period a tile and a
//! site of the edge band, about 45 MB a pass at 40 MP; the cells read
//! back 80 bytes a cell of 24x24 sites, 5.4 MB a pass at 40 MP.

use bytemuck::Zeroable;
use greycard_core::develop::ca::{self as reference, BlockVote, CaOptions, CaStats, Fit};
use greycard_core::develop::ca_xtrans::edges::{self, Candidate, Measured, Profile};
use greycard_core::develop::ca_xtrans::{self as xtrans, MAX_TAPS, READ_REACH, Read, Reads};
use greycard_core::develop::sites::interpolation;
use greycard_core::raw::CfaPattern;
use rayon::prelude::*;

use crate::ca::{Follower, bayer_params, blur_params, plane_texture};
use crate::plumbing::{
    SAMPLED, STORAGE_BUFFER, STORAGE_BUFFER_READ, Uniforms, groups, layout_at, pipeline,
    storage_texture, uniform,
};
use crate::{Context, Error, Result};

/// The shader's uniform, laid out as WGSL lays it out.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    size: [u32; 2],
    tiles: [u32; 2],
    cells: [u32; 2],
    reach: u32,
    _pad: u32,
    colors: [[u32; 4]; 9],
}

const _: () = assert!(std::mem::size_of::<Params>() == 176);

/// The edges shader's uniform, laid out as WGSL lays it out.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct EdgeParams {
    size: [u32; 2],
    cells: [u32; 2],
    colors: [[u32; 4]; 9],
}

const _: () = assert!(std::mem::size_of::<EdgeParams>() == 160);

/// A cell's edge as the edges shader writes it (its `Cell`).
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct EdgeCell {
    /// The normal (column, row), out, and the radius.
    at: [f32; 4],
    /// Row, column, and whether the cell has an edge.
    site: [u32; 4],
    /// Each color's position, contrast, noise, and whether it read.
    profiles: [[f32; 4]; 3],
}

const _: () = assert!(std::mem::size_of::<EdgeCell>() == 80);

impl EdgeCell {
    /// The reference's reading of the cell.
    fn measured(&self) -> Option<Measured> {
        (self.site[2] != 0).then(|| Measured {
            at: Candidate {
                y: self.site[0],
                x: self.site[1],
                normal: [self.at[0], self.at[1]],
                out: self.at[2],
                radius: self.at[3],
            },
            profiles: self.profiles.map(|[position, contrast, noise, read]| {
                (read != 0.0).then_some(Profile {
                    position,
                    contrast,
                    noise,
                })
            }),
        })
    }
}

/// A weighted read of the mosaic, as the shader reads it.
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct Tap {
    dy: i32,
    dx: i32,
    w: f32,
}

/// The most taps an estimate of a color at a site takes: the color's
/// sites in the 5x5 round it, six at most on X-Trans.
const MAX_ESTIMATE: usize = 16;

/// An estimate of one color at one site of the period.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Estimate {
    n: u32,
    taps: [Tap; MAX_ESTIMATE],
}

const _: () = assert!(std::mem::size_of::<Estimate>() == 196);

/// A read of the color difference, the reference's [`Read`].
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct ReadTaps {
    n: u32,
    taps: [Tap; MAX_TAPS],
}

const _: () = assert!(std::mem::size_of::<ReadTaps>() == 148);

impl ReadTaps {
    /// An edge band entry that keeps its tile's read.
    const KEEP: Self = Self {
        n: u32::MAX,
        taps: [Tap {
            dy: 0,
            dx: 0,
            w: 0.0,
        }; MAX_TAPS],
    };
}

impl From<&Read> for ReadTaps {
    fn from(read: &Read) -> Self {
        let mut out = Self::zeroed();
        for (slot, &(dy, dx, w)) in out.taps.iter_mut().zip(read.taps()) {
            *slot = Tap {
                dy: dy as i32,
                dx: dx as i32,
                w,
            };
            out.n += 1;
        }
        out
    }
}

/// The op's pipelines, built once per device, on the first run
/// (`Context::ca_xtrans_pipelines`).
pub(crate) struct Pipelines {
    /// The green, stand-in and resample kernels' bindings. The
    /// avoidance's take the Bayer guard's layout, whose blur runs
    /// between them.
    layout: wgpu::BindGroupLayout,
    green: wgpu::ComputePipeline,
    standin: wgpu::ComputePipeline,
    correct: wgpu::ComputePipeline,
    factors: wgpu::ComputePipeline,
    apply_factors: wgpu::ComputePipeline,
    /// The edges' kernel and its bindings.
    edges_layout: wgpu::BindGroupLayout,
    edges: wgpu::ComputePipeline,
}

impl Pipelines {
    pub(crate) fn new(device: &wgpu::Device, guard_layout: &wgpu::BindGroupLayout) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ca x-trans"),
            source: wgpu::ShaderSource::Wgsl(include_str!("ca_xtrans.wgsl").into()),
        });
        let plane = storage_texture(
            wgpu::TextureFormat::R32Float,
            wgpu::StorageTextureAccess::ReadWrite,
        );
        let layout = layout_at(
            device,
            "ca x-trans pass",
            &[
                (0, uniform(true)),
                (2, SAMPLED),
                (3, plane),
                (4, plane),
                (10, STORAGE_BUFFER_READ),
                (11, STORAGE_BUFFER_READ),
                (12, STORAGE_BUFFER_READ),
                (13, STORAGE_BUFFER_READ),
            ],
        );
        let pipeline_layout = |label: &str, l: &wgpu::BindGroupLayout| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &[Some(l)],
                ..Default::default()
            })
        };
        let pass_pl = pipeline_layout("ca x-trans pass", &layout);
        let guard_pl = pipeline_layout("ca x-trans guard", guard_layout);
        let edges_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ca x-trans edges"),
            source: wgpu::ShaderSource::Wgsl(include_str!("ca_edges.wgsl").into()),
        });
        let edges_layout = layout_at(
            device,
            "ca x-trans edges",
            &[(0, uniform(true)), (1, SAMPLED), (2, STORAGE_BUFFER)],
        );
        let edges_pl = pipeline_layout("ca x-trans edges", &edges_layout);
        Self {
            edges: pipeline(device, &edges_module, &edges_pl, "edges"),
            edges_layout,
            green: pipeline(device, &module, &pass_pl, "green_plane"),
            standin: pipeline(device, &module, &pass_pl, "standin"),
            correct: pipeline(device, &module, &pass_pl, "correct"),
            factors: pipeline(device, &module, &guard_pl, "factors"),
            apply_factors: pipeline(device, &module, &guard_pl, "apply_factors"),
            layout,
        }
    }
}

/// The number of sites in the edge band of a `w` by `h` frame: the top
/// and bottom [`READ_REACH`] rows, and that many columns at each side
/// of the rows between.
fn band_len(w: usize, h: usize) -> usize {
    let r = READ_REACH;
    2 * r * w + (h - 2 * r) * 2 * r
}

/// The sites of the edge band in the shader's order (`band_index`).
fn band_sites(w: usize, h: usize) -> Vec<(usize, usize)> {
    let r = READ_REACH;
    let rows = |ys: std::ops::Range<usize>| ys.flat_map(move |y| (0..w).map(move |x| (y, x)));
    let sides = (r..h - r).flat_map(move |y| (0..r).chain(w - r..w).map(move |x| (y, x)));
    rows(0..r).chain(rows(h - r..h)).chain(sides).collect()
}

/// The working textures and buffers for one run on a mosaic.
struct Work {
    width: u32,
    height: u32,
    /// Tiles across and down.
    tiles: [u32; 2],
    /// The avoidance's 3x3 cells across and down.
    cells: [u32; 2],
    /// The mosaic as uploaded.
    original: wgpu::Texture,
    /// The passes' results, alternating; each first holds the pass's
    /// stand-in mosaic.
    planes: [wgpu::Texture; 2],
    /// Green at every site.
    green: wgpu::Texture,
    /// The Bayer measure's green of the stand-in, padded by its border.
    padded: wgpu::Texture,
    /// The avoidance's factors, red and blue, and the blur's scratch,
    /// a 3x3 cell each.
    factor: [wgpu::Texture; 2],
    tmp: wgpu::Texture,
    /// The Bayer measure's twelve sums a tile, and the resample
    /// parameters its bindings name and the measure does not read.
    sums: wgpu::Buffer,
    unused: wgpu::Buffer,
    /// The estimates, a tile's shifts, a tile's reads, the edge band's.
    estimates: wgpu::Buffer,
    shifts: wgpu::Buffer,
    reads: wgpu::Buffer,
    band: wgpu::Buffer,
    /// Each cell's edge, as the edges shader writes it.
    edge_cells: wgpu::Buffer,
}

impl Work {
    fn new(ctx: &Context, width: u32, height: u32, pattern: &CfaPattern) -> Self {
        use wgpu::TextureUsages as U;
        let device = &ctx.device;
        let plane = |label: &str, w: u32, h: u32, usage: wgpu::TextureUsages| {
            plane_texture(device, label, w, h, usage)
        };
        let tiles = [
            reference::origins(width as usize).len() as u32,
            reference::origins(height as usize).len() as u32,
        ];
        let cells = [width.div_ceil(3), height.div_ceil(3)];
        let n = u64::from(tiles[0]) * u64::from(tiles[1]);
        let buffer = |label: &str, size: u64, usage: wgpu::BufferUsages| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: size.max(256),
                usage,
                mapped_at_creation: false,
            })
        };
        let input = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST;
        let corrected = U::STORAGE_BINDING | U::TEXTURE_BINDING | U::COPY_SRC;
        // The blur reads its source sampled and writes its destination.
        let blurred = U::STORAGE_BINDING | U::TEXTURE_BINDING;
        let border = reference::BORDER as u32;
        let size_of = |n: usize| n as u64;
        let work = Self {
            width,
            height,
            tiles,
            cells,
            original: plane(
                "ca x-trans mosaic",
                width,
                height,
                U::TEXTURE_BINDING | U::COPY_DST,
            ),
            planes: [
                plane("ca x-trans corrected a", width, height, corrected),
                plane("ca x-trans corrected b", width, height, corrected),
            ],
            green: plane("ca x-trans green", width, height, U::STORAGE_BINDING),
            padded: plane(
                "ca x-trans stand-in green",
                width + 2 * border,
                height + 2 * border,
                U::STORAGE_BINDING,
            ),
            factor: [
                plane("ca x-trans factor red", cells[0], cells[1], blurred),
                plane("ca x-trans factor blue", cells[0], cells[1], blurred),
            ],
            tmp: plane("ca x-trans blur scratch", cells[0], cells[1], blurred),
            sums: buffer(
                "ca x-trans sums",
                n * 12 * 4,
                wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            ),
            unused: buffer("ca x-trans no resample", 64, wgpu::BufferUsages::STORAGE),
            estimates: buffer(
                "ca x-trans estimates",
                size_of(36 * 3 * std::mem::size_of::<Estimate>()),
                input,
            ),
            shifts: buffer("ca x-trans shifts", n * 16, input),
            reads: buffer(
                "ca x-trans reads",
                n * 36 * std::mem::size_of::<ReadTaps>() as u64,
                input,
            ),
            edge_cells: buffer(
                "ca x-trans edges",
                edge_cell_count(width, height) * std::mem::size_of::<EdgeCell>() as u64,
                wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            ),
            band: buffer(
                "ca x-trans edge reads",
                size_of(
                    band_len(width as usize, height as usize) * std::mem::size_of::<ReadTaps>(),
                ),
                input,
            ),
        };
        ctx.queue.write_buffer(
            &work.estimates,
            0,
            bytemuck::cast_slice(&estimates(pattern)),
        );
        work
    }

    /// The bytes of its textures and buffers, all R32Float.
    fn held(&self) -> u64 {
        let textures = [
            &self.original,
            &self.planes[0],
            &self.planes[1],
            &self.green,
            &self.padded,
            &self.factor[0],
            &self.factor[1],
            &self.tmp,
        ];
        let buffers = [
            &self.sums,
            &self.unused,
            &self.estimates,
            &self.shifts,
            &self.reads,
            &self.band,
            &self.edge_cells,
        ];
        textures
            .iter()
            .map(|t| u64::from(t.width()) * u64::from(t.height()) * 4)
            .chain(buffers.iter().map(|b| b.size()))
            .sum()
    }

    /// The shader's uniform.
    fn params(&self, pattern: &CfaPattern) -> Params {
        let mut colors = [[0u32; 4]; 9];
        for k in 0..36 {
            colors[k / 4][k % 4] = pattern
                .color_at(k / 6, k % 6)
                .rgb_index()
                .expect("X-Trans is RGB") as u32;
        }
        Params {
            size: [self.width, self.height],
            tiles: self.tiles,
            cells: self.cells,
            reach: READ_REACH as u32,
            _pad: 0,
            colors,
        }
    }

    /// The edges shader's uniform.
    fn edge_params(&self, pattern: &CfaPattern) -> EdgeParams {
        let (across, down) = edges::cells(self.width as usize, self.height as usize);
        EdgeParams {
            size: [self.width, self.height],
            cells: [across as u32, down as u32],
            colors: self.params(pattern).colors,
        }
    }
}

/// The edges' cells on a `width` by `height` mosaic.
fn edge_cell_count(width: u32, height: u32) -> u64 {
    let (across, down) = edges::cells(width as usize, height as usize);
    (across * down) as u64
}

/// The reference's interpolation table, `[site of the period][color]`.
fn estimates(pattern: &CfaPattern) -> Vec<Estimate> {
    let table = interpolation(pattern);
    (0..36)
        .flat_map(|k| (0..3).map(move |c| (k, c)))
        .map(|(k, c)| {
            let taps = &table.at(k / 6, k % 6)[c];
            assert!(taps.len() <= MAX_ESTIMATE, "{} taps", taps.len());
            let mut out = Estimate::zeroed();
            for (slot, &(dy, dx, w)) in out.taps.iter_mut().zip(taps) {
                *slot = Tap {
                    dy: dy as i32,
                    dx: dx as i32,
                    w,
                };
            }
            out.n = taps.len() as u32;
            out
        })
        .collect()
}

impl Context {
    /// The reference's `ca_xtrans::fit_ca` on `samples` and, when
    /// `follow` is given, its `apply_ca` of that fit to `follow`, on
    /// the GPU: [`Context::correct_ca`] and
    /// [`Context::correct_ca_measured_on`] on an X-Trans mosaic.
    pub(crate) fn correct_ca_xtrans(
        &self,
        samples: &[f32],
        follow: Option<&[f32]>,
        (width, height): (usize, usize),
        pattern: &CfaPattern,
        options: &CaOptions,
    ) -> Result<(Vec<f32>, CaStats)> {
        let n = width * height;
        if samples.len() != n || follow.is_some_and(|f| f.len() != n) {
            return Err(Error::Unsupported(format!(
                "{width}x{height} mosaic with {} samples",
                samples.len()
            )));
        }
        if width < reference::MIN_SIDE || height < reference::MIN_SIDE {
            return Ok((follow.unwrap_or(samples).to_vec(), CaStats::default()));
        }
        let (w, h) = self.ca_fits(width, height)?;
        let p = self.ca_xtrans_pipelines()?;
        self.scoped("correcting chromatic aberration", || {
            self.correct_ca_xtrans_unscoped(p, samples, follow, (w, h), pattern, options)
        })
    }

    /// The bytes a run on an X-Trans mosaic of `width` by `height`
    /// holds on the device at once, its follower's three planes
    /// included when `follow`: the sizes of what it makes, for the
    /// tests that hold the engine's figure to them. The read-back's
    /// bands are 64 MB at most and not counted.
    #[doc(hidden)]
    pub fn ca_xtrans_held(&self, width: u32, height: u32, follow: bool) -> u64 {
        let work = Work::new(self, width, height, &CfaPattern::xtrans());
        let follower = u64::from(follow) * 3 * u64::from(width) * u64::from(height) * 4;
        work.held() + follower
    }

    /// The first pass's votes on an X-Trans mosaic, for a check tile by
    /// tile against the reference's `ca_xtrans::standin_votes`.
    pub(crate) fn ca_votes_xtrans(
        &self,
        samples: &[f32],
        (width, height): (usize, usize),
        pattern: &CfaPattern,
    ) -> Result<Vec<BlockVote>> {
        if samples.len() != width * height {
            return Err(Error::Unsupported(format!(
                "{width}x{height} mosaic with {} samples",
                samples.len()
            )));
        }
        let (w, h) = self.ca_fits(width, height)?;
        let p = self.ca_xtrans_pipelines()?;
        self.scoped("measuring chromatic aberration", || {
            let work = Work::new(self, w, h, pattern);
            self.upload_mosaic(&work.original, samples, w, h)?;
            let uniforms = Uniforms::new(&self.device, "ca x-trans params", 2);
            let slot = uniforms.push(&self.queue, &work.params(pattern));
            let bind = self.xtrans_group(p, &work, &uniforms, &work.original, &work.planes[0]);
            self.xtrans_votes(p, &work, &bind, &uniforms, slot, 0)
        })
    }

    /// The first pass's edges on an X-Trans mosaic, one a cell in
    /// row-major order, for a check cell by cell against the
    /// reference's `ca_xtrans::edges::measure`.
    pub fn ca_edges(
        &self,
        samples: &[f32],
        width: usize,
        height: usize,
        pattern: &CfaPattern,
    ) -> Result<Vec<Option<Measured>>> {
        if !pattern.is_xtrans() || samples.len() != width * height {
            return Err(Error::Unsupported(format!(
                "{width}x{height} {pattern} mosaic with {} samples",
                samples.len()
            )));
        }
        let (w, h) = self.ca_fits(width, height)?;
        let p = self.ca_xtrans_pipelines()?;
        self.scoped("measuring chromatic aberration", || {
            let work = Work::new(self, w, h, pattern);
            self.upload_mosaic(&work.original, samples, w, h)?;
            let uniforms = Uniforms::new(&self.device, "ca x-trans edges params", 1);
            self.xtrans_edges(p, &work, &uniforms, pattern, &work.original)
        })
    }

    /// Each cell's edge on the mosaic `cur`, measured and read back.
    fn xtrans_edges(
        &self,
        p: &Pipelines,
        work: &Work,
        uniforms: &Uniforms,
        pattern: &CfaPattern,
        cur: &wgpu::Texture,
    ) -> Result<Vec<Option<Measured>>> {
        let params = work.edge_params(pattern);
        let slot = uniforms.push(&self.queue, &params);
        let view = cur.create_view(&Default::default());
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ca x-trans edges"),
            layout: &p.edges_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniforms.binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: work.edge_cells.as_entire_binding(),
                },
            ],
        });
        let [across, down] = params.cells;
        let mut encoder = self.encoder("ca x-trans edges");
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_bind_group(0, &bind, &[slot]);
            pass.set_pipeline(&p.edges);
            pass.dispatch_workgroups(across, down, 1);
        }
        self.queue.submit(Some(encoder.finish()));
        let len = u64::from(across) * u64::from(down) * std::mem::size_of::<EdgeCell>() as u64;
        let bytes = self.read_buffer(&work.edge_cells, 0, len)?;
        Ok(bytemuck::pod_collect_to_vec::<u8, EdgeCell>(&bytes)
            .iter()
            .map(EdgeCell::measured)
            .collect())
    }

    /// The pass's bindings: the mosaic it reads and the plane it writes.
    fn xtrans_group(
        &self,
        p: &Pipelines,
        work: &Work,
        uniforms: &Uniforms,
        cur: &wgpu::Texture,
        next: &wgpu::Texture,
    ) -> wgpu::BindGroup {
        let view = |t: &wgpu::Texture| t.create_view(&Default::default());
        let views = [view(cur), view(next), view(&work.green)];
        fn texture(binding: u32, v: &wgpu::TextureView) -> wgpu::BindGroupEntry<'_> {
            wgpu::BindGroupEntry {
                binding,
                resource: wgpu::BindingResource::TextureView(v),
            }
        }
        fn buffer(binding: u32, b: &wgpu::Buffer) -> wgpu::BindGroupEntry<'_> {
            wgpu::BindGroupEntry {
                binding,
                resource: b.as_entire_binding(),
            }
        }
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ca x-trans pass"),
            layout: &p.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniforms.binding(),
                },
                texture(2, &views[0]),
                texture(3, &views[1]),
                texture(4, &views[2]),
                buffer(10, &work.estimates),
                buffer(11, &work.shifts),
                buffer(12, &work.reads),
                buffer(13, &work.band),
            ],
        })
    }

    /// The green and the stand-in mosaic of the mosaic `bind` reads,
    /// the stand-in into `planes[next]`, and the Bayer measure's votes
    /// on it, read back.
    fn xtrans_votes(
        &self,
        p: &Pipelines,
        work: &Work,
        bind: &wgpu::BindGroup,
        uniforms: &Uniforms,
        slot: u32,
        next: usize,
    ) -> Result<Vec<BlockVote>> {
        let (w, h) = (work.width, work.height);
        let mut encoder = self.encoder("ca x-trans");
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_bind_group(0, bind, &[slot]);
            pass.set_pipeline(&p.green);
            pass.dispatch_workgroups(groups(w, 16), groups(h, 16), 1);
            pass.set_pipeline(&p.standin);
            pass.dispatch_workgroups(groups(w, 16), groups(h, 16), 1);
        }
        self.queue.submit(Some(encoder.finish()));
        // The Bayer measure on the stand-in; the other plane fills the
        // binding it writes when it resamples, which the measure does
        // not.
        let planes = [&work.planes[next], &work.planes[1 - next], &work.padded];
        let vote_bind = self.pass_group(uniforms, planes, &work.sums, &work.unused);
        let base = bayer_params(w, h, work.tiles, &CfaPattern::rggb());
        Ok(self
            .measure_sums((w, h), work.tiles, &work.sums, &vote_bind, uniforms, &base)?
            .into_iter()
            .map(reference::vote_of)
            .collect())
    }

    /// What the resample takes from `fit`, uploaded: each tile's
    /// shift, each tile's reads, and the edge band's reads.
    fn upload_reads(&self, work: &Work, reads: &Reads, fit: &Fit) {
        let [across, down] = work.tiles.map(|n| n as usize);
        let (w, h) = (work.width as usize, work.height as usize);
        let shifts: Vec<[[f64; 2]; 2]> = (0..down * across)
            .map(|i| fit.shift_at(i / across + 1, i % across + 1))
            .collect();
        let tiles: Vec<[Read; 36]> = shifts.par_iter().map(|&s| reads.tile(s)).collect();
        let shifts: Vec<[f32; 4]> = shifts
            .iter()
            .map(|[r, b]| [r[0] as f32, r[1] as f32, b[0] as f32, b[1] as f32])
            .collect();
        let tile_reads: Vec<ReadTaps> = tiles.iter().flatten().map(ReadTaps::from).collect();
        let step = reference::STEP;
        let band: Vec<ReadTaps> = band_sites(w, h)
            .into_par_iter()
            .map(|(y, x)| {
                let read = &tiles[(y / step) * across + x / step][(y % 6) * 6 + x % 6];
                reads
                    .at_edge(read, (y, x), (w, h))
                    .as_ref()
                    .map_or(ReadTaps::KEEP, ReadTaps::from)
            })
            .collect();
        self.queue
            .write_buffer(&work.shifts, 0, bytemuck::cast_slice(&shifts));
        self.queue
            .write_buffer(&work.reads, 0, bytemuck::cast_slice(&tile_reads));
        self.queue
            .write_buffer(&work.band, 0, bytemuck::cast_slice(&band));
    }

    /// The passes on `samples`, and when `follow` is given, each
    /// pass's fit resampled onto it too and the factors multiplying
    /// it: the result is then `follow` corrected.
    fn correct_ca_xtrans_unscoped(
        &self,
        p: &Pipelines,
        samples: &[f32],
        follow: Option<&[f32]>,
        (w, h): (u32, u32),
        pattern: &CfaPattern,
        options: &CaOptions,
    ) -> Result<(Vec<f32>, CaStats)> {
        let work = &Work::new(self, w, h, pattern);
        self.upload_mosaic(&work.original, samples, w, h)?;
        let follower = follow
            .map(|f| {
                let fw = Follower::new(&self.device, w, h);
                self.upload_mosaic(&fw.original, f, w, h)?;
                Ok::<_, Error>(fw)
            })
            .transpose()?;
        let iterations = options.iterations.max(1);
        // The shader's uniform once, the measure's and the edges' a
        // pass, the blur's two.
        let uniforms = Uniforms::new(&self.device, "ca x-trans params", 3 + 2 * iterations as u64);
        let slot = uniforms.push(&self.queue, &work.params(pattern));
        let reads = Reads::new(pattern);

        let mut stats = CaStats::default();
        let mut current: Option<usize> = None;
        for it in 0..iterations {
            let cur = current.map_or(&work.original, |i| &work.planes[i]);
            let next_i = current.map_or(0, |i| 1 - i);
            let bind = self.xtrans_group(p, work, &uniforms, cur, &work.planes[next_i]);
            let votes = self.xtrans_votes(p, work, &bind, &uniforms, slot, next_i)?;
            let found = edges::edges(&self.xtrans_edges(p, work, &uniforms, pattern, cur)?);
            let fit = match xtrans::fit_votes(&votes, &found, w as usize, h as usize) {
                Ok(fit) => fit,
                Err(no) => {
                    stats.corrected = false;
                    stats.blocks = no.blocks();
                    stats.order = 0;
                    break;
                }
            };
            self.upload_reads(work, &reads, &fit);
            // The follower's pass reads its own green, made after the
            // measured mosaic's resample is done with it.
            let follow_bind = follower.as_ref().map(|f| {
                let cur = current.map_or(&f.original, |i| &f.planes[i]);
                self.xtrans_group(p, work, &uniforms, cur, &f.planes[next_i])
            });
            let mut encoder = self.encoder("ca x-trans");
            {
                let mut pass = encoder.begin_compute_pass(&Default::default());
                pass.set_bind_group(0, &bind, &[slot]);
                pass.set_pipeline(&p.correct);
                pass.dispatch_workgroups(groups(w, 16), groups(h, 16), 1);
                if let Some(follow_bind) = &follow_bind {
                    pass.set_bind_group(0, follow_bind, &[slot]);
                    pass.set_pipeline(&p.green);
                    pass.dispatch_workgroups(groups(w, 16), groups(h, 16), 1);
                    pass.set_pipeline(&p.correct);
                    pass.dispatch_workgroups(groups(w, 16), groups(h, 16), 1);
                }
            }
            self.queue.submit(Some(encoder.finish()));
            if it == 0 {
                stats.max_shift = fit.max_shift;
            }
            stats.corrected = true;
            stats.blocks = fit.blocks;
            stats.order = fit.order;
            current = Some(next_i);
        }

        let Some(cur_i) = current else {
            // No pass corrected: the mosaic as it came.
            return Ok((follow.unwrap_or(samples).to_vec(), stats));
        };

        if options.avoid_color_shift && stats.corrected {
            let [r, b] = &work.factor;
            let guard = |corrected| self.guard_group(&uniforms, [&work.original, corrected, r, b]);
            // The factors from the measured mosaic, multiplying the
            // follower when there is one.
            let bind = guard(&work.planes[cur_i]);
            let follow_guard = follower.as_ref().map(|f| guard(&f.planes[cur_i]));
            let blur = blur_params(work.cells, reference::SHIFT_BLUR_SIGMA * 2.0 / 3.0);
            let mut encoder = self.encoder("ca x-trans");
            {
                let mut pass = encoder.begin_compute_pass(&Default::default());
                pass.set_bind_group(0, &bind, &[slot]);
                pass.set_pipeline(&p.factors);
                pass.dispatch_workgroups(groups(work.cells[0], 16), groups(work.cells[1], 16), 1);
                self.blur_factors(&mut pass, &uniforms, &blur, &work.factor, &work.tmp);
                pass.set_bind_group(0, follow_guard.as_ref().unwrap_or(&bind), &[slot]);
                pass.set_pipeline(&p.apply_factors);
                pass.dispatch_workgroups(groups(w, 16), groups(h, 16), 1);
            }
            self.queue.submit(Some(encoder.finish()));
        }

        let out = follower
            .as_ref()
            .map_or(&work.planes[cur_i], |f| &f.planes[cur_i]);
        Ok((self.read_plane(out, (0, 0), (w, h))?, stats))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shaders parse and validate without a device.
    #[test]
    fn the_shaders_parse_and_validate() {
        for (name, source) in [
            ("ca_xtrans.wgsl", include_str!("ca_xtrans.wgsl")),
            ("ca_edges.wgsl", include_str!("ca_edges.wgsl")),
        ] {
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

    /// The uniform and the tables sit where the WGSL puts them.
    #[test]
    fn the_params_are_laid_out_as_the_shader_reads_them() {
        use std::mem::offset_of;
        assert_eq!(offset_of!(Params, size), 0);
        assert_eq!(offset_of!(Params, tiles), 8);
        assert_eq!(offset_of!(Params, cells), 16);
        assert_eq!(offset_of!(Params, reach), 24);
        assert_eq!(offset_of!(Params, colors), 32);
        assert_eq!(offset_of!(Estimate, taps), 4);
        assert_eq!(offset_of!(ReadTaps, taps), 4);
        assert_eq!(std::mem::size_of::<Tap>(), 12);
    }

    /// Every estimate of every phase fits the table the shader reads.
    #[test]
    fn every_estimate_fits_its_slot() {
        for (dx, dy) in [(0, 0), (1, 0), (2, 3), (5, 5)] {
            let e = estimates(&CfaPattern::xtrans().shifted(dx, dy));
            assert_eq!(e.len(), 108);
            assert!(e.iter().all(|e| e.n >= 1));
        }
    }

    /// The edge band's sites are each once, in the shader's order,
    /// every site within the reach of an edge and no other.
    #[test]
    fn the_edge_band_is_every_site_near_an_edge_once() {
        let (w, h) = (40, 31);
        let r = READ_REACH;
        let sites = band_sites(w, h);
        assert_eq!(sites.len(), band_len(w, h));
        let index = |y: usize, x: usize| {
            if y < r {
                y * w + x
            } else if y >= h - r {
                (r + y - (h - r)) * w + x
            } else {
                let k = if x < r { x } else { r + x - (w - r) };
                2 * r * w + (y - r) * 2 * r + k
            }
        };
        for (i, &(y, x)) in sites.iter().enumerate() {
            assert_eq!(index(y, x), i, "({y}, {x})");
        }
        let near = (0..h)
            .flat_map(|y| (0..w).map(move |x| (y, x)))
            .filter(|&(y, x)| y < r || x < r || y >= h - r || x >= w - r)
            .count();
        assert_eq!(near, sites.len());
    }
}
