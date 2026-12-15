//! The grain past 1:1 drawn once a picture pixel (issue 597). Past
//! 1:1 the view reads the grain at picture pixels' centers, as the
//! export does: one under the blocks, the bilinear of four without
//! them. Read where each target pixel is drawn, the four cost a 4K
//! view at 400% four times the grain's field a pixel. So a pass first
//! draws the field once a picture pixel over the part of the frame the
//! draw shows, a pixel past it each side for the bilinear's taps, into
//! a texture a sixteenth of the target's size at 400%; the draw then
//! loads it, one texel under the blocks and four without. A tap the
//! texture does not hold, past the part drawn, is read from the field
//! where it is drawn, so the two are one picture whatever reads it.
//!
//! The pass is drawn for every draw that reads it, so no pan, zoom,
//! or grain is ever read stale: it is small. The texture is kept for
//! the next draw, larger in steps of [`STEP`] texels as a draw needs
//! more, and let go of when the view is at 1:1 or below, or without
//! grain ([`wanted`]).

use super::*;

/// The field's three channels, signed, in half floats: within a
/// hundredth of a level of the field read where it is drawn, once
/// `grain_apply` has weighed it. 8 bytes a texel.
pub(super) const FORMAT: gpu::TextureFormat = gpu::TextureFormat::Rgba16Float;

/// The steps the texture grows by, so a view panned or zoomed by a
/// little does not make another.
const STEP: u32 = 64;

/// A box of no picture pixels: the draw reads the field where it is
/// drawn.
pub(super) const NOWHERE: [f32; 4] = [1.0, 1.0, 0.0, 0.0];

pub(super) struct GrainField {
    pipeline: gpu::RenderPipeline,
    /// The texture, kept between draws.
    held: std::sync::Mutex<Option<gpu::Texture>>,
    /// The card refused a texture of this size: the draws read the
    /// field where they are drawn until it is let go of.
    refused: std::sync::atomic::AtomicBool,
    /// A texel of nothing, bound while no draw reads the texture.
    pub none: gpu::Texture,
    /// How many times the pass was drawn, for the tests.
    #[cfg(test)]
    pub draws: std::sync::atomic::AtomicUsize,
}

impl GrainField {
    pub(super) fn new(device: &gpu::Device, shader: &gpu::ShaderModule) -> Self {
        // Its own layout, of the one binding `fs_grain` reads.
        let pipeline = device.create_render_pipeline(&gpu::RenderPipelineDescriptor {
            label: Some("grain field"),
            layout: None,
            vertex: gpu::VertexState {
                module: shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(gpu::FragmentState {
                module: shader,
                entry_point: Some("fs_grain"),
                compilation_options: Default::default(),
                targets: &[Some(FORMAT.into())],
            }),
            primitive: gpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: gpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        Self {
            pipeline,
            held: Default::default(),
            refused: Default::default(),
            none: Self::texture(device, 1, 1),
            #[cfg(test)]
            draws: Default::default(),
        }
    }

    fn texture(device: &gpu::Device, width: u32, height: u32) -> gpu::Texture {
        device.create_texture(&gpu::TextureDescriptor {
            label: Some("grain field"),
            size: gpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: gpu::TextureDimension::D2,
            format: FORMAT,
            usage: gpu::TextureUsages::RENDER_ATTACHMENT | gpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
    }

    /// The texture kept, at least `width` by `height`: the one held
    /// where it is that large, else one larger in steps of [`STEP`],
    /// held to the device's side, made under scopes that take what the
    /// card refuses rather than the device's handler, which ends the
    /// program. None where the card refused it.
    fn at_least(&self, device: &gpu::Device, width: u32, height: u32) -> Option<gpu::Texture> {
        use std::sync::atomic::Ordering;
        if self.refused.load(Ordering::Relaxed) {
            return None;
        }
        let mut held = self.held.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(t) = held
            .as_ref()
            .filter(|t| t.width() >= width && t.height() >= height)
        {
            return Some(t.clone());
        }
        let most = device.limits().max_texture_dimension_2d;
        let up = |n: u32, had: u32| n.max(had).next_multiple_of(STEP).min(most);
        let (had_w, had_h) = held.as_ref().map_or((0, 0), |t| (t.width(), t.height()));
        let (w, h) = (up(width, had_w), up(height, had_h));
        if w < width || h < height {
            return None;
        }
        // The last one let go first, so the two are never up at once.
        *held = None;
        let validation = device.push_error_scope(gpu::ErrorFilter::Validation);
        let memory = device.push_error_scope(gpu::ErrorFilter::OutOfMemory);
        let made = Self::texture(device, w, h);
        let refused = [
            pollster::block_on(memory.pop()),
            pollster::block_on(validation.pop()),
        ]
        .into_iter()
        .flatten()
        .next();
        if let Some(error) = refused {
            tracing::warn!(
                "viewport: the grain past 1:1 could not be drawn ahead into {w}x{h} ({error}); \
                 read where it is drawn instead"
            );
            self.refused.store(true, Ordering::Relaxed);
            return None;
        }
        *held = Some(made.clone());
        Some(made)
    }

    /// The bytes it holds on the card: 8 a texel.
    pub(super) fn bytes(&self) -> u64 {
        self.held
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map_or(0, |t| u64::from(t.width()) * u64::from(t.height()) * 8)
    }

    /// The size of the texture kept, for the tests.
    #[cfg(test)]
    pub(super) fn held_size(&self) -> Option<(u32, u32)> {
        self.held
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|t| (t.width(), t.height()))
    }

    /// Draw nothing ahead from now on, as when the card refused it:
    /// every draw reads the field where it is drawn, for the tests.
    #[cfg(test)]
    pub(super) fn refuse(&self) {
        self.release();
        self.refused
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }

    /// Let it go, and try the card again the next time: whether there
    /// was one.
    pub(super) fn release(&self) -> bool {
        self.refused
            .store(false, std::sync::atomic::Ordering::Relaxed);
        self.held
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
            .is_some()
    }

    /// Draw the field for `params` into the texture kept, over the
    /// picture pixels `area` names (lowest column and row, highest
    /// column and row), recording the pass in `encoder` ahead of the
    /// draw that reads it. The texture to bind, and the box to read it
    /// at; the texel of nothing and [`NOWHERE`] where there is no
    /// texture.
    pub(super) fn draw<P: bytemuck::Pod>(
        &self,
        device: &gpu::Device,
        queue: &gpu::Queue,
        encoder: &mut gpu::CommandEncoder,
        params: &P,
        area: [i64; 4],
    ) -> (gpu::Texture, [f32; 4]) {
        let (w, h) = (
            (area[2] - area[0] + 1).max(1) as u32,
            (area[3] - area[1] + 1).max(1) as u32,
        );
        let Some(target) = self.at_least(device, w, h) else {
            return (self.none.clone(), NOWHERE);
        };
        let params_buffer = device.create_buffer(&gpu::BufferDescriptor {
            label: Some("grain field params"),
            size: std::mem::size_of::<P>() as u64,
            usage: gpu::BufferUsages::UNIFORM | gpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&params_buffer, 0, bytemuck::bytes_of(params));
        let bind_group = device.create_bind_group(&gpu::BindGroupDescriptor {
            label: Some("grain field"),
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &[gpu::BindGroupEntry {
                binding: 0,
                resource: params_buffer.as_entire_binding(),
            }],
        });
        {
            let view = target.create_view(&Default::default());
            let mut pass = encoder.begin_render_pass(&gpu::RenderPassDescriptor {
                label: Some("grain field"),
                color_attachments: &[Some(gpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: gpu::Operations {
                        load: gpu::LoadOp::Load,
                        store: gpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                ..Default::default()
            });
            pass.set_scissor_rect(0, 0, w, h);
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        #[cfg(test)]
        self.draws
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let area = area.map(|v| v as f32);
        (target, area)
    }
}

/// Whether a draw of `v` with `grain` its acting grain Amount reads the
/// field drawn ahead: grain on, past 1:1 of a picture pixel.
pub(super) fn wanted(v: &View, grain: f32) -> bool {
    grain > 0.0 && magnify::magnified(v.zoom, v.pixel)
}

/// The picture pixels (lowest column and row, highest column and row)
/// a draw `view` target pixels wide and high, `margin` more each side,
/// reads the grain at about `center` at `zoom`, its picture pixels
/// `side` frame pixels a side in a frame of `frame`: those under it, a
/// pixel more each side for the bilinear's taps and the rounding, held
/// to the frame's. None where it shows none of the frame.
pub(super) fn area(
    view: (f32, f32),
    margin: f32,
    center: (f32, f32),
    zoom: f32,
    side: f32,
    frame: (f32, f32),
) -> Option<[i64; 4]> {
    let axis = |t: f32, c: f32, f: f32| {
        let last = ((f / side).ceil() - 1.0).max(0.0) as i64;
        let reach = (t * 0.5 + margin) / zoom;
        let lo = (((c - reach) / side - 0.5).floor() as i64 - 1).max(0);
        let hi = (((c + reach) / side - 0.5).floor() as i64 + 2).min(last);
        (lo <= hi).then_some((lo, hi))
    };
    let (x, y) = (
        axis(view.0, center.0, frame.0)?,
        axis(view.1, center.1, frame.1)?,
    );
    Some([x.0, y.0, x.1, y.1])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The area covers every picture pixel a target pixel's bilinear
    /// reads, clamped to the frame, and is no wider than the target
    /// over the zoom and a few pixels.
    #[test]
    fn the_area_holds_every_tap_and_no_more() {
        let frame = (1200.0f32, 800.0f32);
        for (zoom, side, center) in [
            (4.0f32, 1.0f32, (600.3f32, 400.2f32)),
            (1.25, 1.0, (17.0, 9.5)),
            (2.5, 0.5, (1190.0, 795.0)),
        ] {
            let (tw, th) = (640.0f32, 360.0f32);
            let [x0, y0, x1, y1] = area((tw, th), 0.0, center, zoom, side, frame).unwrap();
            let last = |f: f32| ((f / side).ceil() - 1.0) as i64;
            for (t, c, f, lo, hi) in [
                (tw, center.0, frame.0, x0, x1),
                (th, center.1, frame.1, y0, y1),
            ] {
                for k in 0..t as i64 {
                    let q = (k as f32 + 0.5 - t * 0.5) / zoom + c;
                    let g = q / side - 0.5;
                    for i in [g.floor() as i64, g.floor() as i64 + 1] {
                        let i = i.clamp(0, last(f));
                        assert!(lo <= i && i <= hi, "{zoom} {side} {c}: {i} of {lo}..{hi}");
                    }
                }
                assert!(
                    ((hi - lo + 1) as f32) <= t / (zoom * side) + 4.0,
                    "{zoom} {side}: {lo}..{hi}"
                );
            }
        }
        assert!(area((100.0, 100.0), 0.0, (-500.0, 0.0), 4.0, 1.0, frame).is_none());
    }
}
