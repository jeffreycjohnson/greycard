//! The profiled denoise on the GPU: `greycard_core::develop::denoise`
//! and its non-local means, `greycard_core::develop::nlm`, ported from
//! darktable's `src/iop/denoiseprofile.c`, `src/common/eaw.c` and
//! `src/common/nlmeans_core.c` (copyright 2011-2024 darktable
//! developers: the wavelet path by Johannes Hanika, the profiled
//! transform and the patch scattering by Rawfiner, the sliding patch
//! comparison by Ralph Giles; GPL-3.0-or-later). The kernels are in
//! `denoise.wgsl`; what they run, every setting and threshold, is the
//! reference's own [`Plan`], resolved on the CPU from the same values.
//!
//! A run holds three pictures the frame's size: the upload, which ends
//! as the wavelets' sums, and two the means and the à trous scales
//! write in turn. The means transform as they load, and write luma and
//! chroma for the wavelets or, alone, the answer; the pyramid's levels
//! make the variance grids a scale at a time; each scale blurs one
//! picture into the other and adds its shrunk detail to the sums; the
//! last kernel sums, rotates back and leaves the stabilized space.
//!
//! The answer is the reference's to rounding. Where the reference sums
//! a patch with running sums, adds a tile's variance in double, and
//! takes its weights in its own order, these sum directly in single
//! precision, so a weight can differ in its last bits; the tests bound
//! the difference.

use greycard_core::develop::denoise::{DenoiseOptions, DenoiseStats, Plan, VARIANCE_TILE};
use greycard_core::develop::noise::NoiseModel;

use crate::plumbing::{
    PICTURE, PICTURE_OUT, STORAGE_BUFFER, STORAGE_BUFFER_READ, Uniforms, groups, layout_at,
    picture_texture, picture_view, pipeline,
};
use crate::{Context, Error, Result};

/// The shader's uniform, laid out as WGSL lays it out.
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    size: [u32; 2],
    mode: u32,
    mult: u32,
    vst_a: [f32; 4],
    vst_s0: [f32; 4],
    gain: [f32; 4],
    noise: f32,
    floor: f32,
    inv_sigma2: f32,
    norm: f32,
    center: f32,
    search: u32,
    radius: u32,
    tile: u32,
    tiles: [u32; 2],
    grid_base: u32,
    y0: u32,
    next_size: [u32; 2],
    first: u32,
    pad: u32,
}

const _: () = assert!(std::mem::size_of::<Params>() == 128);

/// The means' tile, and the reach either side of it the shader holds:
/// the search radius and the patch radius together.
const MEANS_TILE: u32 = 16;
const HALO: usize = 8;
/// The squared differences' map of a tile and its patch margin.
const DMAP: usize = 576;
/// The other kernels' workgroup side.
const SIDE: u32 = 16;
/// Rows of the means' tiles a submission takes, so no one submission
/// runs long enough for a driver's watchdog: a frame's 225 offsets on a
/// band of 64 tile rows, about a thousand pixel rows.
const MEANS_BAND: u32 = 64;

/// The kernels' bindings: the uniform, a picture read, a picture
/// written, the sums read and written, the grids read and written.
const READ: u32 = 1;
const WRITE: u32 = 2;
const SUMS: u32 = 3;
const GRIDS: u32 = 4;
const GRIDS_OUT: u32 = 5;

/// The op's pipelines, built once per device.
pub(crate) struct Pipelines {
    means_layout: wgpu::BindGroupLayout,
    pyramid_layout: wgpu::BindGroupLayout,
    atrous_layout: wgpu::BindGroupLayout,
    finish_layout: wgpu::BindGroupLayout,
    means: wgpu::ComputePipeline,
    stabilize: wgpu::ComputePipeline,
    pyramid: wgpu::ComputePipeline,
    atrous: wgpu::ComputePipeline,
    finish: wgpu::ComputePipeline,
}

/// The sums, read and written by the same kernel.
const SUMS_TYPE: wgpu::BindingType = wgpu::BindingType::StorageTexture {
    access: wgpu::StorageTextureAccess::ReadWrite,
    format: wgpu::TextureFormat::R32Float,
    view_dimension: wgpu::TextureViewDimension::D2Array,
};

impl Pipelines {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("denoise"),
            source: wgpu::ShaderSource::Wgsl(include_str!("denoise.wgsl").into()),
        });
        let uniform = crate::plumbing::uniform(true);
        let means_layout = layout_at(
            device,
            "denoise means",
            &[(0, uniform), (READ, PICTURE), (WRITE, PICTURE_OUT)],
        );
        let pyramid_layout = layout_at(
            device,
            "denoise pyramid",
            &[
                (0, uniform),
                (READ, PICTURE),
                (WRITE, PICTURE_OUT),
                (GRIDS_OUT, STORAGE_BUFFER),
            ],
        );
        let atrous_layout = layout_at(
            device,
            "denoise atrous",
            &[
                (0, uniform),
                (READ, PICTURE),
                (WRITE, PICTURE_OUT),
                (SUMS, SUMS_TYPE),
                (GRIDS, STORAGE_BUFFER_READ),
            ],
        );
        let finish_layout = layout_at(
            device,
            "denoise finish",
            &[
                (0, uniform),
                (READ, PICTURE),
                (WRITE, PICTURE_OUT),
                (SUMS, SUMS_TYPE),
            ],
        );
        let made = |label: &str, l: &wgpu::BindGroupLayout, entry: &str| {
            let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &[Some(l)],
                ..Default::default()
            });
            pipeline(device, &module, &pl, entry)
        };
        Self {
            means: made("denoise means", &means_layout, "means"),
            stabilize: made("denoise stabilize", &means_layout, "stabilize"),
            pyramid: made("denoise pyramid", &pyramid_layout, "pyramid"),
            atrous: made("denoise atrous", &atrous_layout, "atrous"),
            finish: made("denoise finish", &finish_layout, "finish"),
            means_layout,
            pyramid_layout,
            atrous_layout,
            finish_layout,
        }
    }
}

/// Whether the shader's tiles hold the means `plan` runs: the dense
/// window, as the automatic scattering keeps it, its reach and the
/// patch's within the halo, and the patch's map within its array.
fn means_fit(plan: &Plan) -> std::result::Result<(), String> {
    let Some(kernel) = &plan.means else {
        return Ok(());
    };
    let stats = kernel.stats;
    let reach = stats.max_shift + stats.patch_radius;
    let side = MEANS_TILE as usize + 2 * stats.patch_radius;
    if stats.scattering > 0.0 {
        return Err(format!(
            "the means scattered at {}, a window wider than the tile",
            stats.scattering
        ));
    }
    if reach > HALO || side * side > DMAP {
        return Err(format!(
            "the means' search of {} and patch radius of {}, past the tile's reach",
            stats.max_shift, stats.patch_radius
        ));
    }
    Ok(())
}

impl Context {
    /// Make the next denoise fail with [`Error::Gpu`] once it has begun,
    /// as a card out of memory for its working set fails it: for a test
    /// of what a walk does then.
    #[doc(hidden)]
    pub fn fail_next_denoise(&self) {
        self.denoise_fails
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }

    /// [`greycard_core::develop::denoise::denoise_profiled`] on the
    /// GPU: interleaved RGB `width` by `height` uploaded, denoised by the
    /// reference's [`Plan`] and read back into a buffer of its own,
    /// which takes `rgb`'s place only once it is whole, with the
    /// reference's stats. An error leaves `rgb` as it was. A monochrome frame's one plane is the CPU's;
    /// so are means the shader's tile does not hold, and a picture
    /// wider or taller than the device takes, each
    /// [`Error::Unsupported`] before anything is changed.
    pub fn denoise_profiled(
        &self,
        rgb: &mut Vec<f32>,
        width: usize,
        height: usize,
        model: &NoiseModel,
        options: &DenoiseOptions,
    ) -> Result<DenoiseStats> {
        if rgb.len() != width * height * 3 {
            return Err(Error::Unsupported(
                "denoise: RGB buffer size mismatch".into(),
            ));
        }
        let (w, h) = self.fits(width, height)?;
        let plan = Plan::new(width, height, model, options);
        if plan.vst.is_none() {
            return Ok(plan.stats);
        }
        means_fit(&plan).map_err(Error::Unsupported)?;
        let pipelines = self.denoise_pipelines()?;
        let out = self.scoped("denoising", || {
            if self
                .denoise_fails
                .swap(false, std::sync::atomic::Ordering::Relaxed)
            {
                return Err(Error::Gpu {
                    what: "denoising",
                    error: "out of memory, as a test asked".into(),
                });
            }
            self.denoise_unscoped(pipelines, rgb, w, h, &plan)
        })?;
        *rgb = out;
        Ok(plan.stats)
    }

    fn denoise_unscoped(
        &self,
        k: &Pipelines,
        rgb: &[f32],
        w: u32,
        h: u32,
        plan: &Plan,
    ) -> Result<Vec<f32>> {
        let mut out = vec![0f32; rgb.len()];
        let vst = plan.vst.expect("a plan that runs");
        let mut vst_a = [0f32; 4];
        let mut vst_s0 = [0f32; 4];
        for c in 0..3 {
            vst_a[c] = vst[c].a();
            vst_s0[c] = vst[c].s0();
        }
        let base = Params {
            size: [w, h],
            vst_a,
            vst_s0,
            ..Default::default()
        };
        let usage = wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::STORAGE_BINDING
            | wgpu::TextureUsages::COPY_SRC;
        let input = self.upload_data(rgb, w, h, usage | wgpu::TextureUsages::COPY_DST)?;
        let pictures: [wgpu::Texture; 2] =
            std::array::from_fn(|_| picture_texture(&self.device, "denoise", (w, h), usage));
        let views = [picture_view(&pictures[0]), picture_view(&pictures[1])];
        let input_view = picture_view(&input.texture);

        let scales = plan.wavelets.map_or(0, |wv| wv.scales);
        // Pyramid levels past the first: the level a scale reads its
        // grid from is the picture decimated that many times.
        let mut sizes = vec![(w, h)];
        for _ in 1..scales {
            let (lw, lh) = *sizes.last().expect("a level");
            sizes.push((lw.div_ceil(2), lh.div_ceil(2)));
        }
        let tile = VARIANCE_TILE as u32;
        let tiles: Vec<(u32, u32)> = sizes
            .iter()
            .map(|&(lw, lh)| (lw.div_ceil(tile), lh.div_ceil(tile)))
            .collect();
        let mut grid_base = Vec::with_capacity(scales);
        let mut grid_len = 0u32;
        for &(tx, ty) in &tiles {
            grid_base.push(grid_len);
            grid_len += tx * ty * 3;
        }
        let means_bands = h.div_ceil(MEANS_TILE).div_ceil(MEANS_BAND);
        let uniforms = Uniforms::new(
            &self.device,
            "denoise params",
            u64::from(means_bands) + 2 * scales as u64 + 2,
        );
        let bind = |layout: &wgpu::BindGroupLayout, entries: &[(u32, wgpu::BindingResource)]| {
            let mut all = vec![wgpu::BindGroupEntry {
                binding: 0,
                resource: uniforms.binding(),
            }];
            all.extend(
                entries
                    .iter()
                    .map(|(binding, resource)| wgpu::BindGroupEntry {
                        binding: *binding,
                        resource: resource.clone(),
                    }),
            );
            self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("denoise"),
                layout,
                entries: &all,
            })
        };
        let tex = wgpu::BindingResource::TextureView;
        let dispatch = |pipeline: &wgpu::ComputePipeline,
                        group: &wgpu::BindGroup,
                        slot: u32,
                        (gx, gy): (u32, u32)| {
            let mut encoder = self.encoder("denoise");
            {
                let mut pass = encoder.begin_compute_pass(&Default::default());
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, group, &[slot]);
                pass.dispatch_workgroups(gx, gy, 1);
            }
            self.queue.submit(Some(encoder.finish()));
        };
        let whole = (groups(w, SIDE), groups(h, SIDE));
        let mode = if plan.wavelets.is_some() { 1 } else { 0 };

        // Into the stabilized space: through the means, or straight.
        match &plan.means {
            Some(kernel) => {
                let group = bind(
                    &k.means_layout,
                    &[(READ, tex(&input_view)), (WRITE, tex(&views[0]))],
                );
                let params = Params {
                    mode,
                    norm: kernel.norm,
                    center: kernel.center,
                    search: kernel.stats.max_shift as u32,
                    radius: kernel.stats.patch_radius as u32,
                    ..base
                };
                let rows = groups(h, MEANS_TILE);
                for band in 0..means_bands {
                    let y0 = band * MEANS_BAND;
                    let slot = uniforms.push(&self.queue, &Params { y0, ..params });
                    let n = MEANS_BAND.min(rows - y0);
                    dispatch(&k.means, &group, slot, (groups(w, MEANS_TILE), n));
                    // One band at a time to the device, for the watchdog.
                    self.wait()?;
                }
            }
            None => {
                let group = bind(
                    &k.means_layout,
                    &[(READ, tex(&input_view)), (WRITE, tex(&views[0]))],
                );
                let slot = uniforms.push(
                    &self.queue,
                    &Params {
                        mode: if mode == 1 { 1 } else { 2 },
                        ..base
                    },
                );
                dispatch(&k.stabilize, &group, slot, whole);
            }
        }
        let Some(wavelets) = plan.wavelets else {
            self.download_into(&pictures[0], w, h, &mut out)?;
            return Ok(out);
        };

        // The variance grids, a pyramid level a scale.
        let grids = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("denoise grids"),
            size: u64::from(grid_len.max(1)) * 4,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let levels: Vec<wgpu::Texture> = sizes[1..]
            .iter()
            .map(|&size| picture_texture(&self.device, "denoise pyramid", size, usage))
            .collect();
        let level_views: Vec<wgpu::TextureView> = levels.iter().map(picture_view).collect();
        // A level's next where there is none: written to no pixel.
        let spare = picture_texture(&self.device, "denoise pyramid end", (1, 1), usage);
        let spare_view = picture_view(&spare);
        for scale in 0..scales {
            let from = if scale == 0 {
                &views[0]
            } else {
                &level_views[scale - 1]
            };
            let last = scale + 1 == scales;
            let to = if last {
                &spare_view
            } else {
                &level_views[scale]
            };
            let group = bind(
                &k.pyramid_layout,
                &[
                    (READ, tex(from)),
                    (WRITE, tex(to)),
                    (GRIDS_OUT, grids.as_entire_binding()),
                ],
            );
            let (lw, lh) = sizes[scale];
            let slot = uniforms.push(
                &self.queue,
                &Params {
                    size: [lw, lh],
                    mode: u32::from(!last),
                    tiles: [tiles[scale].0, tiles[scale].1],
                    grid_base: grid_base[scale],
                    ..base
                },
            );
            dispatch(&k.pyramid, &group, slot, tiles[scale]);
        }

        // The scales: each blurs one picture into the other and adds
        // its detail, shrunk, to the sums, which the upload becomes.
        let mut cur = 0;
        for scale in 0..scales {
            let band = wavelets.band(scale);
            let group = bind(
                &k.atrous_layout,
                &[
                    (READ, tex(&views[cur])),
                    (WRITE, tex(&views[1 - cur])),
                    (SUMS, tex(&input_view)),
                    (GRIDS, grids.as_entire_binding()),
                ],
            );
            let slot = uniforms.push(
                &self.queue,
                &Params {
                    mult: 1 << scale,
                    gain: [band.gain[0], band.gain[1], band.gain[2], 0.0],
                    noise: band.noise,
                    floor: band.floor,
                    // darktable's guard: exp2(-max(0, distance^2 * 0.02
                    // / sigma_band^2 - 9)).
                    inv_sigma2: 0.02 / band.noise,
                    tile: tile << scale,
                    tiles: [tiles[scale].0, tiles[scale].1],
                    grid_base: grid_base[scale],
                    first: u32::from(scale == 0),
                    ..base
                },
            );
            dispatch(&k.atrous, &group, slot, whole);
            cur = 1 - cur;
        }
        let group = bind(
            &k.finish_layout,
            &[
                (READ, tex(&views[cur])),
                (WRITE, tex(&views[1 - cur])),
                (SUMS, tex(&input_view)),
            ],
        );
        let slot = uniforms.push(&self.queue, &base);
        dispatch(&k.finish, &group, slot, whole);
        self.download_into(&pictures[1 - cur], w, h, &mut out)?;
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    /// The shader parses and validates without a device.
    #[test]
    fn the_shader_parses_and_validates() {
        let source = include_str!("denoise.wgsl");
        let module = naga::front::wgsl::parse_str(source)
            .unwrap_or_else(|e| panic!("denoise.wgsl:\n{}", e.emit_to_string(source)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap_or_else(|e| panic!("denoise.wgsl: {e:?}"));
    }

    /// The uniform sits where the WGSL puts it.
    #[test]
    fn the_params_are_laid_out_as_the_shader_reads_them() {
        use super::Params;
        use std::mem::offset_of;
        assert_eq!(offset_of!(Params, vst_a), 16);
        assert_eq!(offset_of!(Params, vst_s0), 32);
        assert_eq!(offset_of!(Params, gain), 48);
        assert_eq!(offset_of!(Params, noise), 64);
        assert_eq!(offset_of!(Params, search), 84);
        assert_eq!(offset_of!(Params, tile), 92);
        assert_eq!(offset_of!(Params, tiles), 96);
        assert_eq!(offset_of!(Params, grid_base), 104);
        assert_eq!(offset_of!(Params, y0), 108);
        assert_eq!(offset_of!(Params, next_size), 112);
        assert_eq!(offset_of!(Params, first), 120);
    }

    /// The means' default tile holds the reference's default window.
    #[test]
    fn the_default_means_fit_the_tile() {
        use greycard_core::develop::denoise::{DenoiseOptions, Plan};
        use greycard_core::develop::noise::NoiseModel;
        let model = NoiseModel {
            a: [1e-4; 3],
            b: [1e-6; 3],
        };
        let plan = Plan::new(800, 600, &model, &DenoiseOptions::default());
        assert!(plan.means.is_some() && plan.wavelets.is_some());
        super::means_fit(&plan).unwrap();
    }
}
