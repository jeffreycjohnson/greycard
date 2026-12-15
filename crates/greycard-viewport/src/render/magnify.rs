//! The view past 1:1. A picture pixel there covers more than one
//! target pixel, and the bilinear the view reads below it blurs one
//! pixel into the next, so the pixel-peeper cannot tell a pixel from
//! its neighbor. Past 1:1 the shader reads each target pixel at the
//! center of the picture pixel under it instead: every target pixel
//! of a picture pixel takes the same position, so the picture, its
//! masks, its planes, its grain and its output sharpen all come out
//! one color a picture pixel, a square block, as the export has them
//! a pixel. At 1:1 and below nothing changes.
//!
//! The blocks are the user's choice, off by default: off, the view
//! past 1:1 is the bilinear at each target pixel's own center, as
//! below it. On, they are drawn only at a whole zoom, where every
//! picture pixel covers the same whole number of target pixels: at
//! 125% a snap would make blocks of one, one, one and two, a beat
//! that reads as broken, so a fraction stays smooth ([`blocked`]).
//!
//! The grain is read on the picture's pixels past 1:1 at any zoom,
//! blocks or no ([`magnified`]), as the export reads it once a pixel:
//! a small Size is finer than a pixel, and read at each target pixel
//! it would show grain no export holds (issue 597). Under the blocks
//! each block takes its pixel's grain; without them the grain is the
//! bilinear of the four pixels' about it, as the picture is
//! (`grain_between` in the shader), both from a field drawn ahead
//! once a picture pixel (`grain_field`). What it matches is the full-size export, not
//! one resized smaller, whose pixels are larger than the picture's.
//!
//! The snap is of the position, not a nearest sampler, because the
//! texture is not always the picture at its own size: one reduced to
//! fit the device holds a box of pixels a texel, and the loupe's copy
//! standing in for a picture can be smaller than it. Either way the
//! blocks are the picture's pixels, read from what is on hand.
//!
//! The zoom is the window's: `zoom` is target pixels, which are
//! physical pixels, per frame pixel, so 100% is one picture pixel a
//! physical pixel at any UI scale, and a whole zoom is whole in
//! physical pixels. At every zoom the view is drawn with the source's
//! pixel grid put on the target's ([`aligned_center`]), so a pan moves
//! the picture by whole target pixels. The rest is the shader's
//! reference, for the tests.

/// What a product a hair over one still counts as one. The loupe
/// divides its zoom by its copy's scale and the view multiplies it
/// back (`tile_view`); measured over 38,686 copy and picture sizes in
/// f32 that never came out above 1.0 at 100%, but nothing in the
/// arithmetic promises it, and a zoom within this of 1:1 is none
/// anyone sets, so the guard costs nothing.
const SLACK: f32 = 1e-5;

/// Whether a view at `zoom` target pixels a frame pixel, a picture
/// pixel `pixel` frame pixels a side, is past 1:1: strictly more
/// than one target pixel a picture pixel. False for nothing that is
/// a number.
pub fn magnified(zoom: f32, pixel: f32) -> bool {
    zoom * pixel > 1.0 + SLACK
}

/// How far from a whole number of target pixels a picture pixel may
/// be and still count as one: over 8,000 target pixels at 200% the
/// blocks drift less than half a pixel, and the loupe's divide and
/// multiply back (`tile_view`) is a few parts in ten million off.
const WHOLE: f32 = 1e-4;

/// Whether a picture pixel at `zoom` and `pixel` covers a whole
/// number of target pixels, two or more, within [`WHOLE`].
pub fn whole_zoom(zoom: f32, pixel: f32) -> bool {
    let n = zoom * pixel;
    n >= 2.0 - WHOLE && (n - n.round()).abs() <= WHOLE
}

/// Whether the view draws its picture pixels as blocks: `asked` (the
/// setting, `View::blocks`), past 1:1, and at a whole zoom. Anything
/// else is the bilinear.
pub fn blocked(zoom: f32, pixel: f32, asked: bool) -> bool {
    asked && magnified(zoom, pixel) && whole_zoom(zoom, pixel)
}

/// The center `v` is drawn about in `tile` (x, y, width, height of
/// the target): its own, moved by under half a target pixel so the
/// source's pixel grid lands on the target's at the same offset
/// wherever the view is panned. A pan is then a shift of the target by
/// whole pixels and draws every picture pixel as before, so what is
/// measured on the drawn pixels (focus peaking) moves with the picture
/// and with nothing else. Without it the bilinear's phase moved with
/// each pan: at 1:1 half a pixel off reads every pixel as the mean of
/// four, which hides most of a frame's grain and some of its focus,
/// and a whole pixel shows them (issue 513).
///
/// It is the source position the shader samples, `center` plus the
/// frame's origin, that is put on the grid, not the center: a crop's
/// origin is almost never whole, and a center on the grid would leave
/// a cropped frame's pixels between the target's, each the mean of its
/// neighbors. With the phase on the grid a source pixel's edge lands on
/// a target pixel's edge, so 1:1 shows the source's pixels themselves
/// in any crop, under any quarter turn or flip (a signed permutation
/// of whole sizes keeps a whole position whole). Under a straighten or
/// a perspective no shift can land every source pixel on a target
/// pixel; the same rule still moves the picture by whole target pixels
/// as it pans, which is all it can give there.
///
/// Only for a view `on_grid` (the window's), never a draw that reads
/// between pixels on purpose (`pixel` 0, the scopes' analysis), nor a
/// zoom that is no number.
pub fn aligned_center(v: &super::View, tile: (u32, u32, u32, u32)) -> (f32, f32) {
    if !v.on_grid || v.pixel <= 0.0 {
        return v.center;
    }
    grid_center(v.center, v.frame_origin, v.zoom, tile)
}

/// [`aligned_center`] of a center, the frame's origin, and a zoom
/// (target pixels a frame pixel) alone: for the window's hit testing,
/// which must map a pointer through the center the picture is drawn
/// about, not the one a drag left. A zoom that is no number leaves the
/// center as it is.
pub fn grid_center(
    center: (f32, f32),
    origin: (f32, f32),
    zoom: f32,
    tile: (u32, u32, u32, u32),
) -> (f32, f32) {
    let z = zoom;
    if !z.is_finite() || z <= 0.0 {
        return center;
    }
    let (ox, oy, tw, th) = tile;
    // The target position of the source's origin, o + t/2 - (c + f) z
    // for a frame at f, put on a whole pixel, a tie up: `round` takes a
    // tie away from zero, so a negative position (a view panned to the
    // frame's far edge) and a positive one would round apart, and the
    // far edge leave a strip.
    let at = |o: u32, t: u32, c: f32, f: f32| {
        let mid = o as f32 + t as f32 / 2.0;
        (mid - (mid - (c + f) * z + 0.5).floor()) / z - f
    };
    (
        at(ox, tw, center.0, origin.0),
        at(oy, th, center.1, origin.1),
    )
}

/// The center of the picture pixel holding frame position `q`, the
/// picture pixel `side` frame pixels a side: as the shader snaps it.
#[cfg(test)]
pub fn snap(q: (f32, f32), side: f32) -> (f32, f32) {
    let at = |v: f32| ((v / side).floor() + 0.5) * side;
    (at(q.0), at(q.1))
}

/// The center of the source pixel holding source position `at`,
/// the picture pixel `side` source pixels a side: where nothing
/// resamples, the export takes the pixel its position falls in, the
/// floor, and past 1:1 the shader reads that pixel's center.
#[cfg(test)]
pub fn whole(at: (f32, f32), side: f32) -> (f32, f32) {
    snap(at, side)
}

/// The picture under the target pixel centered at `at` for a view
/// whose map from a target position to a source one is `to_source`
/// through `to_frame` (the frame position first): where the view is
/// [`blocked`] the bilinear at the center of the picture pixel there, and where the
/// view does not `resample`, at the center of the source pixel that
/// center falls in ([`whole`]); below it the bilinear at the target
/// pixel's own center, as the view has always read it.
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub fn drawn(
    image: &greycard_core::image::WorkingImage,
    at: (f32, f32),
    zoom: f32,
    pixel: f32,
    asked: bool,
    resamples: bool,
    to_frame: impl Fn((f32, f32)) -> (f32, f32),
    to_source: impl Fn((f32, f32)) -> (f32, f32),
) -> [f32; 3] {
    let q = to_frame(at);
    if !blocked(zoom, pixel, asked) {
        return super::minify::bilinear(image, to_source(q));
    }
    let s = to_source(snap(q, pixel));
    let s = if resamples { s } else { whole(s, pixel) };
    super::minify::bilinear(image, s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use greycard_core::image::WorkingImage;

    #[test]
    fn past_1_to_1_is_strictly_more_than_a_target_pixel_a_picture_pixel() {
        assert!(!magnified(1.0, 1.0));
        assert!(!magnified(0.5, 1.0));
        assert!(magnified(1.01, 1.0));
        assert!(magnified(2.0, 1.0));
        assert!(magnified(4.0, 1.0));
        // A copy half the picture's size at 100% is drawn at 2 a copy
        // pixel; its picture pixels are half a copy pixel.
        assert!(!magnified(2.0, 0.5));
        assert!(magnified(4.0, 0.5));
        // The loupe's divide and multiply back, at 100%.
        for (copy, drawn) in [(1620.0f32, 6000.0f32), (2048.0, 8256.0), (1365.0, 4000.0)] {
            let scale = copy / drawn;
            assert!(!magnified(1.0 / scale, scale), "{copy} of {drawn}");
            assert!(magnified(2.0 / scale, scale), "{copy} of {drawn}");
        }
        assert!(!magnified(f32::NAN, 1.0));
        assert!(!magnified(0.0, 1.0));
    }

    /// Blocks only where asked, past 1:1, and at a whole zoom: 200%,
    /// 300%, and 400% of a picture pixel, the loupe's divide and
    /// multiply back among them; never at 125% or 150%, nor where
    /// the setting is off.
    #[test]
    fn blocks_are_drawn_only_when_asked_and_at_a_whole_zoom() {
        for zoom in [2.0f32, 3.0, 4.0, 2.00005] {
            assert!(blocked(zoom, 1.0, true), "{zoom}");
            assert!(!blocked(zoom, 1.0, false), "{zoom} off");
        }
        for zoom in [0.5f32, 1.0, 1.25, 1.5, 1.5625, 2.01, 2.5, 10.0 / 3.0] {
            assert!(!blocked(zoom, 1.0, true), "{zoom}");
        }
        assert!(blocked(4.0, 0.5, true), "a half copy at 200%");
        assert!(!blocked(2.0, 0.5, true), "a half copy at 100%");
        for (copy, drawn) in [(1620.0f32, 6000.0f32), (2048.0, 8256.0), (1365.0, 4000.0)] {
            let scale = copy / drawn;
            assert!(blocked(2.0 / scale, scale, true), "{copy} of {drawn}");
            assert!(!blocked(1.25 / scale, scale, true), "{copy} of {drawn}");
        }
        assert!(!blocked(f32::NAN, 1.0, true));
    }

    #[test]
    fn a_snap_lands_on_the_center_of_the_pixel_under_it() {
        assert_eq!(snap((0.0, 0.99), 1.0), (0.5, 0.5));
        assert_eq!(snap((3.25, 7.5), 1.0), (3.5, 7.5));
        assert_eq!(snap((1.1, 0.4), 0.5), (1.25, 0.25));
    }

    fn checker(w: usize, h: usize) -> WorkingImage {
        WorkingImage {
            width: w,
            height: h,
            data: (0..w * h)
                .flat_map(|i| {
                    let (x, y) = (i % w, i / w);
                    let v = if (x + y).is_multiple_of(2) { 0.1 } else { 0.7 };
                    [v, v * 0.5, x as f32 / w as f32]
                })
                .collect(),
        }
    }

    /// A checker at 400%, panned a quarter of a target pixel off the
    /// grid, is exact 4x4 blocks, each its pixel; at 100% panned half
    /// a pixel it is the bilinear between pixels, as it always was.
    #[test]
    fn a_checker_at_400_is_blocks_and_at_100_the_bilinear() {
        let (w, h) = (6usize, 4usize);
        let image = checker(w, h);
        let zoom = 4.0;
        let to_frame = |(x, y): (f32, f32)| (x / zoom, y / zoom);
        for ty in 0..h * 4 {
            for tx in 0..w * 4 {
                let at = (tx as f32 + 0.5, ty as f32 + 0.5);
                let got = drawn(&image, at, zoom, 1.0, true, false, to_frame, |q| q);
                assert_eq!(got, image.pixel(tx / 4, ty / 4), "{tx},{ty}");
            }
        }
        // The pixel a picture pixel is a side of when the copy is
        // half the picture: blocks of two at 400% of the picture.
        let half = |(x, y): (f32, f32)| (x / 8.0, y / 8.0);
        for tx in 0..w * 8 {
            let a = drawn(
                &image,
                (tx as f32 + 0.5, 0.5),
                8.0,
                0.5,
                true,
                false,
                half,
                |q| q,
            );
            let b = drawn(
                &image,
                ((tx / 4 * 4) as f32 + 0.5, 0.5),
                8.0,
                0.5,
                true,
                false,
                half,
                |q| q,
            );
            assert_eq!(a, b, "{tx}");
        }
        let one = |(x, y): (f32, f32)| (x + 0.5, y);
        let got = drawn(&image, (1.5, 1.5), 1.0, 1.0, true, false, one, |q| q);
        let (a, b) = (image.pixel(1, 1), image.pixel(2, 1));
        assert!((got[0] - (a[0] + b[0]) / 2.0).abs() < 1e-6, "{got:?}");
    }

    /// Where the frame's origin lands in the target for a view drawn
    /// about `center` at `zoom` in `tile`, as the shader places it.
    fn origin(center: (f32, f32), zoom: f32, tile: (u32, u32, u32, u32)) -> (f32, f32) {
        let (ox, oy, tw, th) = tile;
        (
            ox as f32 + tw as f32 / 2.0 - center.0 * zoom,
            oy as f32 + th as f32 / 2.0 - center.1 * zoom,
        )
    }

    /// The center drawn puts the source's origin on a whole target
    /// pixel, under half a pixel from where the center a drag left
    /// puts it, for tiles of an odd and an even size, at an offset or
    /// none, at whole and fractional zooms, uncropped and under crops
    /// whose origin falls between pixels.
    #[test]
    fn the_aligned_center_puts_the_source_on_the_targets_grid() {
        let view = |center, frame_origin, zoom| super::super::View {
            center,
            frame_origin,
            zoom,
            on_grid: true,
            ..super::super::View::blank()
        };
        let source = |c: (f32, f32), f: (f32, f32)| (c.0 + f.0, c.1 + f.1);
        for tile in [
            (0, 0, 800, 600),
            (0, 0, 801, 601),
            (37, 11, 400, 300),
            (600, 5, 333, 251),
        ] {
            for zoom in [0.237f32, 0.5, 1.0, 1.5, 2.0, 3.0, 4.0] {
                for (center, f) in [
                    ((1000.0f32, 700.0f32), (0.0f32, 0.0f32)),
                    ((1000.37, 700.71), (0.0, 0.0)),
                    ((999.5, 333.25), (0.0, 0.0)),
                    ((1000.0, 700.0), (37.3, 121.62)),
                    ((1000.37, 700.71), (0.5, 3.999)),
                ] {
                    let c = aligned_center(&view(center, f, zoom), tile);
                    let (gx, gy) = origin(source(c, f), zoom, tile);
                    let (wx, wy) = origin(source(center, f), zoom, tile);
                    for (got, was) in [(gx, wx), (gy, wy)] {
                        assert!(
                            (got - got.round()).abs() < 2e-3,
                            "{tile:?} at {zoom}, {center:?}: origin {got}"
                        );
                        assert!(
                            (got - was).abs() <= 0.5 + 2e-3,
                            "{tile:?} at {zoom}, {center:?}: moved {}",
                            got - was
                        );
                    }
                    // Put on the grid twice is put on it once.
                    let again = aligned_center(&view(c, f, zoom), tile);
                    assert!((again.0 - c.0).abs() < 1e-3 && (again.1 - c.1).abs() < 1e-3);
                }
            }
        }
        // Off the grid, a draw between pixels, or no zoom: as it is.
        let mut v = view((10.3, 20.7), (0.4, 0.6), 1.5);
        v.on_grid = false;
        assert_eq!(aligned_center(&v, (0, 0, 100, 100)), (10.3, 20.7));
        let mut v = view((10.3, 20.7), (0.4, 0.6), 1.5);
        v.pixel = 0.0;
        assert_eq!(aligned_center(&v, (0, 0, 100, 100)), (10.3, 20.7));
        assert_eq!(
            grid_center((10.3, 20.7), (0.0, 0.0), f32::NAN, (0, 0, 100, 100)),
            (10.3, 20.7)
        );
        assert_eq!(
            grid_center((10.3, 20.7), (0.0, 0.0), 0.0, (0, 0, 100, 100)),
            (10.3, 20.7)
        );
    }

    /// A tie goes up, whichever side of nought it falls: a frame of
    /// 1001 at 1.5x in a view of even width, panned to its right edge
    /// (its origin at the view's width less 1501.5), is put half a
    /// pixel right and covers the view to its last pixel, where a tie
    /// away from nought put it half a pixel left and left that pixel
    /// canvas; panned to its left edge (origin nought) it stays.
    #[test]
    fn a_tie_at_the_pan_limit_leaves_no_canvas_strip() {
        let (fw, zoom) = (1001.0f32, 1.5f32);
        for vw in [800u32, 1000, 1200] {
            let right = fw - vw as f32 / (2.0 * zoom);
            let c = grid_center((right, 100.0), (0.0, 0.0), zoom, (0, 0, vw, 200));
            let (ox, _) = origin(c, zoom, (0, 0, vw, 200));
            // The frame's right edge in the target.
            let edge = ox + fw * zoom;
            assert!(edge >= vw as f32, "view {vw}: the frame ends at {edge}");
            assert!((ox - ox.round()).abs() < 1e-3, "view {vw}: origin {ox}");
            let left = vw as f32 / (2.0 * zoom);
            let c = grid_center((left, 100.0), (0.0, 0.0), zoom, (0, 0, vw, 200));
            let (ox, _) = origin(c, zoom, (0, 0, vw, 200));
            assert!(ox.abs() < 1e-3, "view {vw}: the left edge at {ox}");
        }
    }
}
