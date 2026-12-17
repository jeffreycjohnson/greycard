//! A developed picture box-averaged by a whole factor each way, in
//! linear light: from the working image, and from rows of a viewport
//! texture as the GPU gives them back, which agree.

use greycard_core::image::WorkingImage;
use rayon::prelude::*;

/// `image` box-averaged by `factor` each way, in linear light; the
/// pixels past the last whole block are left out. A block the
/// picture's edge cuts short is averaged over the pixels it has,
/// not over `factor` squared, so a thin panorama is not darkened.
pub fn reduce(image: &WorkingImage, factor: usize) -> WorkingImage {
    let factor = factor.max(1);
    let (w, h) = (
        (image.width / factor).max(1),
        (image.height / factor).max(1),
    );
    let mut data = vec![0.0f32; w * h * 3];
    data.par_chunks_mut(w * 3).enumerate().for_each(|(y, out)| {
        // The rows this output row's blocks reach: fewer than
        // `factor` at the picture's last row, where a block is short.
        let rows = ((y + 1) * factor).min(image.height) - y * factor;
        for (x, px) in out.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let cols = ((x + 1) * factor).min(image.width) - x * factor;
            let mut sum = [0.0f32; 3];
            for sy in y * factor..y * factor + rows {
                let row = &image.data[sy * image.width * 3..][..image.width * 3];
                for sx in x * factor..x * factor + cols {
                    for (s, v) in sum.iter_mut().zip(&row[sx * 3..sx * 3 + 3]) {
                        *s += v;
                    }
                }
            }
            let n = (rows * cols) as f32;
            *px = sum.map(|s| s / n);
        }
    });
    WorkingImage {
        width: w,
        height: h,
        data,
    }
}

/// `image` box-averaged by `factor` each way as the viewport takes a
/// reduced picture (`greycard-viewport`'s `reduce::plane`, the
/// reference its factor is read by): the sides rounded up, and a block
/// the picture's far edge cuts filled out with the edge pixel, so every
/// pixel stands for a whole block and a place in the picture over
/// `factor` is the place in this one. [`reduce`] leaves the pixels past
/// the last whole block out, and would shift and stretch the picture
/// by them.
pub fn reduce_to_cover(image: &WorkingImage, factor: usize) -> WorkingImage {
    let factor = factor.max(1);
    let (w, h) = (image.width.div_ceil(factor), image.height.div_ceil(factor));
    let mut data = vec![0.0f32; w * h * 3];
    let n = (factor * factor) as f32;
    data.par_chunks_mut((w * 3).max(1))
        .enumerate()
        .for_each(|(y, out)| {
            for sy in (y * factor..(y + 1) * factor).map(|sy| sy.min(image.height - 1)) {
                let row = &image.data[sy * image.width * 3..][..image.width * 3];
                let (pixels, _) = row.as_chunks::<3>();
                for (x, px) in out.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                    for sx in (x * factor..(x + 1) * factor).map(|sx| sx.min(image.width - 1)) {
                        for (s, v) in px.iter_mut().zip(&pixels[sx]) {
                            *s += v;
                        }
                    }
                }
            }
            out.iter_mut().for_each(|s| *s /= n);
        });
    WorkingImage {
        width: w,
        height: h,
        data,
    }
}

/// Rows of a viewport texture as the GPU gives them back (RGBA half
/// floats, eight bytes a texel), `width` texels each and a whole number
/// of `factor`s of them, box-averaged by `factor` into `out`, its alpha
/// dropped.
pub fn reduce_halves(rows: &[u8], width: usize, factor: usize, out: &mut Vec<f32>) {
    let factor = factor.max(1);
    let line = width * 8;
    let lines = rows.len() / line;
    let bands = lines / factor;
    let w = (width / factor).max(1);
    let start = out.len();
    out.resize(start + bands * w * 3, 0.0);
    out[start..]
        .par_chunks_mut(w * 3)
        .enumerate()
        .for_each(|(band, o)| {
            // The rows this band reaches: fewer than `factor` in the
            // last band, where the rows run out.
            let band_rows = ((band + 1) * factor).min(lines) - band * factor;
            for (x, px) in o.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                let cols = ((x + 1) * factor).min(width) - x * factor;
                let mut sum = [0.0f32; 3];
                for r in 0..band_rows {
                    let row = &rows[(band * factor + r) * line..][..line];
                    for sx in x * factor..x * factor + cols {
                        let texel = &row[sx * 8..sx * 8 + 6];
                        for (c, s) in sum.iter_mut().enumerate() {
                            let bits = u16::from_le_bytes([texel[c * 2], texel[c * 2 + 1]]);
                            *s += half::f16::from_bits(bits).to_f32();
                        }
                    }
                }
                let n = (band_rows * cols) as f32;
                *px = sum.map(|s| s / n);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A side the factor does not divide is rounded up, its last pixel
    /// the mean of a whole block filled out with the edge's.
    #[test]
    fn a_reduce_to_cover_rounds_the_sides_up() {
        let image = WorkingImage {
            width: 3,
            height: 1,
            data: [1.0, 3.0, 8.0].iter().flat_map(|v| [*v; 3]).collect(),
        };
        let r = reduce_to_cover(&image, 2);
        assert_eq!((r.width, r.height), (2, 1));
        assert_eq!(r.data, [2.0, 2.0, 2.0, 8.0, 8.0, 8.0]);
        assert_eq!(reduce_to_cover(&image, 1).data, image.data);
    }

    #[test]
    fn the_reduction_averages_whole_blocks_and_the_halves_agree() {
        let (w, h) = (7, 5);
        let data: Vec<f32> = (0..w * h * 3).map(|i| (i % 11) as f32 * 0.125).collect();
        let image = WorkingImage {
            width: w,
            height: h,
            data,
        };
        let r = reduce(&image, 2);
        assert_eq!((r.width, r.height), (3, 2));
        let at = |x: usize, y: usize, c: usize| image.data[(y * w + x) * 3 + c];
        let want = (at(2, 2, 1) + at(3, 2, 1) + at(2, 3, 1) + at(3, 3, 1)) / 4.0;
        assert!((r.data[(3 + 1) * 3 + 1] - want).abs() < 1e-6);
        // The same picture as the viewport's texture holds it.
        let mut halves = Vec::new();
        for y in 0..4 {
            for x in 0..w {
                for c in 0..4 {
                    let v = if c == 3 { 1.0 } else { at(x, y, c) };
                    halves.extend_from_slice(&half::f16::from_f32(v).to_bits().to_le_bytes());
                }
            }
        }
        let mut out = Vec::new();
        reduce_halves(&halves, w, 2, &mut out);
        assert_eq!(out.len(), r.data.len());
        for (a, b) in out.iter().zip(&r.data) {
            assert!((a - b).abs() < 1e-3, "{a} against {b}");
        }
        assert_eq!(reduce(&image, 1).data, image.data);
    }

    #[test]
    fn a_thin_picture_is_averaged_over_the_pixels_it_has() {
        // We reduce a 3x2 picture of one grey by 4: no whole block fits,
        // so the one output pixel is that grey, not a darker one.
        let image = WorkingImage {
            width: 3,
            height: 2,
            data: vec![0.5; 3 * 2 * 3],
        };
        let r = reduce(&image, 4);
        assert_eq!((r.width, r.height), (1, 1));
        assert!(
            r.data.iter().all(|v| (v - 0.5).abs() < 1e-6),
            "{:?}",
            r.data
        );
        // The same picture as halves: a factor of zero does not divide
        // by zero, and a width under the factor still gives one column.
        let mut halves = Vec::new();
        for _ in 0..3 * 2 {
            for c in 0..4 {
                let v = if c == 3 { 1.0 } else { 0.5 };
                halves.extend_from_slice(&half::f16::from_f32(v).to_bits().to_le_bytes());
            }
        }
        let mut out = Vec::new();
        reduce_halves(&halves, 3, 0, &mut out);
        assert_eq!(out.len(), 3 * 2 * 3);
        let mut out = Vec::new();
        reduce_halves(&halves, 3, 4, &mut out);
        assert!(out.is_empty());
        let mut out = Vec::new();
        reduce_halves(&halves, 3, 2, &mut out);
        assert_eq!(out.len(), 3);
        assert!(out.iter().all(|v| (v - 0.5).abs() < 1e-3), "{out:?}");
    }
}
