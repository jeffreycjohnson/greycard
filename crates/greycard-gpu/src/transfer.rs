//! Pictures and planes to and from the device a band of rows at a time,
//! through two staging buffers taken in turn (the note
//! `docs/notes/the-copies-to-and-from-the-gpu-in-bands.md`).
//!
//! A band's layers lie one after another in staging, each row padded
//! to the 256 bytes a copy between a buffer and a texture asks, so one
//! copy moves every layer of the band. On the way up the CPU fills the
//! next band straight into mapped staging, in parallel, while the
//! device copies the last one; on the way back the device copies the
//! next band while the CPU unpacks the last one, in parallel, straight
//! from mapped staging. Nothing is held but the two buffers, about
//! [`BAND_BYTES`] each, made for the run and let go after it.

use rayon::prelude::*;

use crate::{Context, Error, Result};

/// About what one staging buffer holds: enough that a copy's fixed
/// cost is small beside it, little enough that two cost nothing much
/// to hold. Measured on an RX 9070 XT at 4 to 96 MB, 16 is as fast as
/// 32 for half the memory (the note
/// `docs/notes/the-copies-to-and-from-the-gpu-in-bands.md`).
const BAND_BYTES: u64 = 16 << 20;

/// Rows a parallel task of the CPU's side takes at once: each maps its
/// own part of every layer, so few enough maps that their lock is
/// nothing beside the copying.
const ROWS_A_TASK: usize = 16;

/// A rectangle of a texture's first `layers` layers, `texel` bytes a
/// texel, as it is staged.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Region {
    pub(crate) x: u32,
    pub(crate) y: u32,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) layers: u32,
    pub(crate) texel: u32,
}

impl Region {
    /// Rows `at..at + height` of a texture `width` wide, from its left
    /// edge.
    pub(crate) fn rows(width: u32, at: u32, height: u32, layers: u32, texel: u32) -> Self {
        Self {
            x: 0,
            y: at,
            width,
            height,
            layers,
            texel,
        }
    }

    /// The bytes of a row of one layer, unpadded.
    fn row_bytes(&self) -> usize {
        self.width as usize * self.texel as usize
    }
}

/// How a region is cut into bands and laid out in staging.
#[derive(Clone, Copy, Debug)]
struct Bands {
    region: Region,
    /// Bytes a row of a layer takes in staging.
    pitch: u64,
    /// Rows a band, the last band perhaps fewer.
    rows: u32,
}

impl Bands {
    fn new(region: Region) -> Self {
        let pitch = (region.row_bytes() as u64).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as u64)
            * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as u64;
        let rows = (BAND_BYTES / (pitch * u64::from(region.layers)))
            .clamp(1, region.height.max(1) as u64) as u32;
        Self {
            region,
            pitch,
            rows,
        }
    }

    /// The staging bytes of one layer of a band of `rows` rows.
    fn layer_bytes(&self, rows: u32) -> u64 {
        self.pitch * u64::from(rows)
    }

    /// The staging bytes of a band of `rows` rows.
    fn bytes(&self, rows: u32) -> u64 {
        self.layer_bytes(rows) * u64::from(self.region.layers)
    }

    fn count(&self) -> usize {
        self.region.height.div_ceil(self.rows) as usize
    }

    /// Band `k`'s first row, from the region's top, and its rows.
    fn band(&self, k: usize) -> (u32, u32) {
        let y0 = k as u32 * self.rows;
        (y0, self.rows.min(self.region.height - y0))
    }

    /// Staging as big as the largest band, as many as the run takes
    /// in turn (two, or one for a single band).
    fn staging(
        &self,
        device: &wgpu::Device,
        label: &str,
        usage: wgpu::BufferUsages,
    ) -> Vec<wgpu::Buffer> {
        let mapped = usage.contains(wgpu::BufferUsages::MAP_WRITE);
        (0..self.count().min(2))
            .map(|_| {
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some(label),
                    size: self.bytes(self.rows),
                    usage,
                    mapped_at_creation: mapped,
                })
            })
            .collect()
    }

    /// The copy between band `k`'s staging and the texture.
    fn copy<'a>(
        &self,
        texture: &'a wgpu::Texture,
        buffer: &'a wgpu::Buffer,
        k: usize,
    ) -> (
        wgpu::TexelCopyTextureInfo<'a>,
        wgpu::TexelCopyBufferInfo<'a>,
        wgpu::Extent3d,
    ) {
        let (y0, rows) = self.band(k);
        let r = self.region;
        (
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: r.x,
                    y: r.y + y0,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(self.pitch as u32),
                    rows_per_image: Some(rows),
                },
            },
            wgpu::Extent3d {
                width: r.width,
                height: rows,
                depth_or_array_layers: r.layers,
            },
        )
    }
}

/// A staging buffer's map asked for after the submission that uses it,
/// waited on when the buffer is next wanted.
struct Mapping {
    mapped: std::sync::mpsc::Receiver<std::result::Result<(), wgpu::BufferAsyncError>>,
    after: wgpu::SubmissionIndex,
}

impl Mapping {
    fn new(buffer: &wgpu::Buffer, mode: wgpu::MapMode, after: wgpu::SubmissionIndex) -> Self {
        let (tx, mapped) = std::sync::mpsc::channel();
        buffer.slice(..).map_async(mode, move |r| {
            let _ = tx.send(r);
        });
        Self { mapped, after }
    }

    /// Wait for the submission the buffer was in, not for any after it,
    /// and then for its map.
    fn wait(self, ctx: &Context) -> Result<()> {
        ctx.wait_for(self.after)?;
        let mapped = match self.mapped.try_recv() {
            Ok(mapped) => mapped,
            Err(_) => {
                ctx.wait()?;
                self.mapped
                    .recv()
                    .map_err(|_| Error::ReadBack("the map callback never came".into()))?
            }
        };
        mapped.map_err(|e| Error::Gpu {
            what: "mapping a staging buffer",
            error: e.to_string(),
        })
    }
}

fn map_error(e: impl std::fmt::Display) -> Error {
    Error::Gpu {
        what: "mapping a staging buffer",
        error: e.to_string(),
    }
}

impl Context {
    /// `region` of `texture` written from `src`, `per_row` elements of
    /// it a row: `fill` turns a row of `src` into the row's layers one
    /// after another, `region.row_bytes()` bytes each, in a scratch row
    /// of its own. The copies are submitted and not waited for, but the
    /// next band's filling waits for the copy of the band before last.
    pub(crate) fn write_region<T: Sync>(
        &self,
        texture: &wgpu::Texture,
        region: Region,
        src: &[T],
        per_row: usize,
        fill: impl Fn(&[T], &mut [u8]) + Sync,
    ) -> Result<()> {
        assert_eq!(src.len(), per_row * region.height as usize);
        if region.height == 0 {
            return Ok(());
        }
        let bands = Bands::new(region);
        let staging = bands.staging(
            &self.device,
            "upload",
            wgpu::BufferUsages::MAP_WRITE | wgpu::BufferUsages::COPY_SRC,
        );
        let row_bytes = region.row_bytes();
        let layers = region.layers as usize;
        let mut pending: [Option<Mapping>; 2] = [None, None];
        for k in 0..bands.count() {
            let buffer = &staging[k % 2];
            if let Some(mapping) = pending[k % 2].take() {
                mapping.wait(self)?;
            }
            let (y0, rows) = bands.band(k);
            let layer_bytes = bands.layer_bytes(rows);
            let band = &src[y0 as usize * per_row..][..rows as usize * per_row];
            band.par_chunks(per_row * ROWS_A_TASK)
                .enumerate()
                .try_for_each_init(
                    // Whole u32s, so a filler may see its scratch as floats.
                    || vec![0u32; (layers * row_bytes).div_ceil(4)],
                    |scratch, (task, part)| -> Result<()> {
                        let scratch = &mut bytemuck::cast_slice_mut(scratch)[..layers * row_bytes];
                        let r0 = (task * ROWS_A_TASK) as u64;
                        let n = (part.len() / per_row) as u64;
                        let mut views = (0..layers as u64)
                            .map(|l| {
                                let at = l * layer_bytes + r0 * bands.pitch;
                                buffer
                                    .get_mapped_range_mut(at..at + n * bands.pitch)
                                    .map_err(map_error)
                            })
                            .collect::<Result<Vec<_>>>()?;
                        for (i, row) in part.chunks(per_row).enumerate() {
                            fill(row, scratch);
                            let at = i * bands.pitch as usize;
                            for (view, layer) in views.iter_mut().zip(scratch.chunks(row_bytes)) {
                                view.slice(at..at + row_bytes).copy_from_slice(layer);
                            }
                        }
                        Ok(())
                    },
                )?;
            buffer.unmap();
            let (to, from, extent) = bands.copy(texture, buffer, k);
            let mut encoder = self.encoder("upload");
            encoder.copy_buffer_to_texture(from, to, extent);
            let index = self.queue.submit(Some(encoder.finish()));
            if k + 2 < bands.count() {
                pending[k % 2] = Some(Mapping::new(buffer, wgpu::MapMode::Write, index));
            }
        }
        Ok(())
    }

    /// `region` of `texture` read back into `out`, `per_row` elements
    /// of it a row, after everything submitted so far: `take` is given
    /// a row of `out` and that row's layers, `region.row_bytes()` bytes
    /// each. The device copies the next band while the CPU unpacks
    /// this one.
    pub(crate) fn read_region<T: Send>(
        &self,
        texture: &wgpu::Texture,
        region: Region,
        out: &mut [T],
        per_row: usize,
        take: impl Fn(&mut [T], &[&[u8]]) + Sync,
    ) -> Result<()> {
        assert_eq!(out.len(), per_row * region.height as usize);
        assert!(region.layers <= 4, "at most four layers a read");
        if region.height == 0 {
            return Ok(());
        }
        let bands = Bands::new(region);
        let staging = bands.staging(
            &self.device,
            "read back",
            wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        );
        let row_bytes = region.row_bytes();
        let layers = region.layers as usize;
        let submit = |k: usize| {
            let buffer = &staging[k % 2];
            let (from, to, extent) = bands.copy(texture, buffer, k);
            let mut encoder = self.encoder("read back");
            encoder.copy_texture_to_buffer(from, to, extent);
            let index = self.queue.submit(Some(encoder.finish()));
            Mapping::new(buffer, wgpu::MapMode::Read, index)
        };
        let mut pending = Some(submit(0));
        for k in 0..bands.count() {
            if let Some(mapping) = pending.take() {
                mapping.wait(self)?;
            }
            pending = (k + 1 < bands.count()).then(|| submit(k + 1));
            let buffer = &staging[k % 2];
            let (y0, rows) = bands.band(k);
            let layer_bytes = bands.layer_bytes(rows) as usize;
            let pitch = bands.pitch as usize;
            {
                let view = buffer
                    .get_mapped_range(..bands.bytes(rows))
                    .map_err(|e| Error::ReadBack(e.to_string()))?;
                let staged: &[u8] = &view;
                out[y0 as usize * per_row..][..rows as usize * per_row]
                    .par_chunks_mut(per_row)
                    .enumerate()
                    .for_each(|(i, row)| {
                        let mut planes: [&[u8]; 4] = [&[]; 4];
                        for (l, plane) in planes[..layers].iter_mut().enumerate() {
                            *plane = &staged[l * layer_bytes + i * pitch..][..row_bytes];
                        }
                        take(row, &planes[..layers]);
                    });
            }
            buffer.unmap();
        }
        Ok(())
    }

    /// A rectangle of one layer of a texture, rows packed, as `T`s of
    /// the texel's size or a part of it.
    pub(crate) fn read_texels<T: bytemuck::Pod + Send + Sync>(
        &self,
        texture: &wgpu::Texture,
        (x, y): (u32, u32),
        (width, height): (u32, u32),
        texel: u32,
    ) -> Result<Vec<T>> {
        let per_row = width as usize * texel as usize / std::mem::size_of::<T>();
        let mut out = vec![T::zeroed(); per_row * height as usize];
        let region = Region {
            x,
            y,
            width,
            height,
            layers: 1,
            texel,
        };
        self.scoped("reading back", || {
            self.read_region(texture, region, &mut out, per_row, |row, planes| {
                bytemuck::cast_slice_mut::<T, u8>(row).copy_from_slice(planes[0]);
            })
        })?;
        Ok(out)
    }

    /// A plane of full floats read back whole, rows packed.
    pub(crate) fn read_plane(
        &self,
        texture: &wgpu::Texture,
        at: (u32, u32),
        size: (u32, u32),
    ) -> Result<Vec<f32>> {
        self.read_texels(texture, at, size, 4)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bands_cover_the_region_and_pad_rows() {
        let b = Bands::new(Region::rows(1531, 0, 2900, 3, 4));
        assert_eq!(b.pitch, 6144);
        assert_eq!(b.rows as u64, BAND_BYTES / (6144 * 3));
        let mut next = 0;
        for k in 0..b.count() {
            let (y0, rows) = b.band(k);
            assert_eq!(y0, next);
            assert!(rows > 0 && rows <= b.rows);
            next = y0 + rows;
        }
        assert_eq!(next, 2900);
        assert!(b.bytes(b.rows) <= BAND_BYTES);
    }

    #[test]
    fn a_band_is_never_more_than_the_region_nor_less_than_a_row() {
        let b = Bands::new(Region::rows(16384, 0, 3, 4, 16));
        assert_eq!((b.rows, b.count()), (3, 1));
        let b = Bands::new(Region::rows(16384, 0, 9000, 128, 16));
        assert_eq!(b.rows, 1);
    }
}
