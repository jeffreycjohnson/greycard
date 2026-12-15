use super::*;
use crate::decode::Decoder;
use crate::decode::rawler_backend::RawlerDecoder;
use crate::testing::panorama::{Panorama, packet, panorama_dng};
use std::io::Cursor;

/// A packet's crop of the frame Lightroom shows, not applied.
const CROP: &str = r#"crs:HasCrop="True" crs:AlreadyApplied="False" crs:CropTop="0.0629" crs:CropLeft="0.037224" crs:CropBottom="0.959231" crs:CropRight="0.881388" crs:CropAngle="0" crs:CropConstrainToWarp="0""#;

fn rect(x0: usize, y0: usize, x1: usize, y1: usize) -> Rect {
    Rect {
        x: x0,
        y: y0,
        width: x1 - x0,
        height: y1 - y0,
    }
}

/// The frame read from `bytes` with `budget` pixels of a mask.
fn frame_within(bytes: &[u8], budget: u64) -> Option<CameraFrame> {
    let mut tiff = Tiff::new(Cursor::new(bytes)).unwrap();
    let (ifd0, endian) = super::super::style::tiff_ifd0(&mut tiff).unwrap();
    dng_frame_within(&mut tiff, &ifd0, endian, budget)
}

/// The frame read from `bytes` as every reader reads it, and the
/// decode's, which must agree.
fn frame(bytes: &[u8]) -> Option<CameraFrame> {
    let read = crate::decode::camera_frame_bytes(bytes);
    let decoded = RawlerDecoder
        .decode_bytes(bytes)
        .expect("the frame decodes");
    assert_eq!(
        decoded.shot.camera_frame, read,
        "the decode frames as the head read"
    );
    read
}

#[test]
fn the_largest_rectangle_under_a_row_of_heights() {
    assert_eq!(largest_under(&[]), None);
    assert_eq!(largest_under(&[0, 0, 0]), None);
    assert_eq!(largest_under(&[2, 1, 2]), Some((3, 0, 3, 1)));
    assert_eq!(largest_under(&[1, 3, 3, 1, 0, 5]), Some((6, 1, 3, 3)));
    assert_eq!(largest_under(&[4]), Some((4, 0, 1, 4)));
}

/// The packet's crop, `HasCrop` true and not applied, is the frame,
/// its shares taken of the whole picture, each edge on the nearest
/// pixel; the mask is not read for it.
#[test]
fn a_packets_crop_not_applied_frames_a_masked_dng() {
    for in_sub_ifd in [true, false] {
        let p = Panorama {
            packet: Some(packet(CROP)),
            in_sub_ifd,
            ..Default::default()
        };
        let got = frame(&panorama_dng(&p)).expect("a frame");
        // 0.037224 * 64 = 2.38, 0.881388 * 64 = 56.4; 0.0629 * 40 =
        // 2.5, 0.959231 * 40 = 38.4: each taken inward.
        assert_eq!(got.area, rect(0, 0, 64, 40), "{in_sub_ifd}");
        assert_eq!(got.frame, rect(3, 3, 56, 38), "{in_sub_ifd}");
        assert_eq!(got.orientation, Orientation::Normal);
    }
}

/// With no packet, the frame is the largest rectangle wholly inside the
/// mask: exactly the opaque area from the full mask, and a rectangle
/// inside it from the reduced copy, one copy pixel in from each side,
/// the picture's edge too, so no blended pixel is in it.
#[test]
fn a_mask_with_no_crop_frames_inside_the_mask() {
    let bytes = panorama_dng(&Panorama::default());
    assert_eq!(frame(&bytes).unwrap().frame, rect(4, 0, 60, 34));
    // The reduced copy is 16 by 10; its opaque pixels are 1..15 by
    // 0..8 (row 8 blends 32..36 of the full rows, two of them
    // transparent), taken in to 2..14 by 1..7 of it.
    let reduced = frame_within(&bytes, 16 * 10).unwrap();
    assert_eq!(reduced.frame, rect(8, 4, 56, 28));
    let inside = |r: Rect| r.x >= 4 && r.x + r.width <= 60 && r.y + r.height <= 34;
    assert!(inside(reduced.frame));
    // A copy whose edges reach the picture's is taken in from them too:
    // its reduction may have kept a pixel over filler opaque.
    let corner = panorama_dng(&Panorama {
        opaque: Some([0, 0, 48, 32]),
        ..Default::default()
    });
    assert_eq!(
        frame_within(&corner, 160).unwrap().frame,
        rect(4, 4, 44, 28)
    );
    assert_eq!(frame(&corner).unwrap().frame, rect(0, 0, 48, 32));
}

/// A packet that says the crop is applied, or that there is none, or
/// whose crop is turned or does not read, falls to the mask.
#[test]
fn a_crop_applied_absent_or_turned_falls_to_the_mask() {
    for crs in [
        CROP.replace(r#"AlreadyApplied="False""#, r#"AlreadyApplied="True""#),
        CROP.replace(r#"HasCrop="True""#, r#"HasCrop="False""#),
        CROP.replace(r#"crs:HasCrop="True""#, ""),
        CROP.replace(r#"CropAngle="0""#, r#"CropAngle="1.5""#),
        CROP.replace(r#"CropTop="0.0629""#, r#"CropTop="nan""#),
        String::new(),
    ] {
        let p = Panorama {
            packet: Some(packet(&crs)),
            ..Default::default()
        };
        assert_eq!(
            frame(&panorama_dng(&p)).unwrap().frame,
            rect(4, 0, 60, 34),
            "{crs}"
        );
    }
    // Nor does a damaged packet fail anything.
    let cut = packet(CROP);
    let p = Panorama {
        packet: Some(cut[..cut.len() / 2].to_string()),
        ..Default::default()
    };
    assert_eq!(frame(&panorama_dng(&p)).unwrap().frame, rect(4, 0, 60, 34));
}

/// A DNG with no mask has no frame, whatever its packet says; one whose
/// mask is opaque everywhere has none either.
#[test]
fn a_dng_without_a_mask_or_with_an_opaque_one_is_as_it_was() {
    for packet in [None, Some(packet(CROP))] {
        let p = Panorama {
            opaque: None,
            reduced: None,
            packet,
            ..Default::default()
        };
        assert_eq!(frame(&panorama_dng(&p)), None);
    }
    let whole = Panorama {
        opaque: Some([0, 0, 64, 40]),
        ..Default::default()
    };
    assert_eq!(frame(&panorama_dng(&whole)), None);
    assert_eq!(frame_within(&panorama_dng(&whole), 160), None);
}

/// The frame is in the file's way up, its orientation beside it, as
/// every reader turns a camera frame.
#[test]
fn the_frame_carries_the_files_orientation() {
    let p = Panorama {
        orientation: Some(6),
        ..Default::default()
    };
    let got = frame(&panorama_dng(&p)).unwrap();
    assert_eq!(got.orientation, Orientation::Rotate90);
    assert_eq!(got.frame, rect(4, 0, 60, 34));
}

/// A mask whose samples will not inflate is no frame, and the file
/// decodes all the same.
#[test]
fn a_damaged_mask_is_no_frame() {
    let mut bytes = panorama_dng(&Panorama::default());
    let mut tiff = Tiff::new(Cursor::new(bytes.clone())).unwrap();
    let (ifd0, endian) = super::super::style::tiff_ifd0(&mut tiff).unwrap();
    for mask in images(&mut tiff, &ifd0, endian)
        .iter()
        .filter(|i| i.is_mask())
    {
        let layout = layout(&mut tiff, mask).unwrap();
        for (&at, &n) in layout.offsets.iter().zip(&layout.counts) {
            for b in &mut bytes[at as usize..(at + n) as usize] {
                *b ^= 0x5a;
            }
        }
    }
    assert_eq!(frame(&bytes), None);
}

/// Bytes of the file changed one at a time, every way a byte can be,
/// in its IFDs and its packet: never a panic, and a frame found lies
/// inside its area.
#[test]
fn a_hostile_file_never_panics() {
    let p = Panorama {
        packet: Some(packet(CROP)),
        ..Default::default()
    };
    let bytes = panorama_dng(&p);
    // A small generator, so the run is the same each time.
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for _ in 0..4000 {
        let mut b = bytes.clone();
        for _ in 0..1 + next() % 3 {
            let at = (next() % b.len() as u64) as usize;
            b[at] = next() as u8;
        }
        if let Some(f) = crate::decode::camera_frame_bytes(&b) {
            let (a, r) = (f.area, f.frame);
            assert!(r.x >= a.x && r.y >= a.y);
            assert!(r.x + r.width <= a.x + a.width && r.y + r.height <= a.y + a.height);
            assert!(r.width > 0 && r.height > 0);
        }
    }
}

/// Every codec a mask is stored with decodes alike: uncompressed and
/// Deflate, eight and sixteen bits, with and without TIFF's predictor,
/// and a JPEG XL tile (a 16 by 8 lossless codestream from `cjxl -d 0`,
/// opaque over 2..14 by 0..6), what Lightroom writes today.
#[test]
fn every_codec_of_a_mask_reads() {
    use std::io::Write;
    let (w, rows) = (16usize, 8usize);
    let want: Vec<bool> = (0..rows)
        .flat_map(|y| (0..w).map(move |x| (2..14).contains(&x) && y < 6))
        .collect();
    let eight: Vec<u8> = want.iter().map(|&o| if o { 255 } else { 0 }).collect();
    let deflate = |b: &[u8]| {
        let mut e = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        e.write_all(b).unwrap();
        e.finish().unwrap()
    };
    let l = Endian::Little;
    assert_eq!(
        chunk(&eight, w, rows, 8, Codec::None, l),
        Some(want.clone())
    );
    assert_eq!(chunk(&eight[..10], w, rows, 8, Codec::None, l), None);
    assert_eq!(
        chunk(&deflate(&eight), w, rows, 8, Codec::Deflate(0), l),
        Some(want.clone())
    );
    // Horizontal differences, a row at a time.
    let diffs: Vec<u8> = eight
        .chunks(w)
        .flat_map(|r| (0..w).map(move |i| r[i].wrapping_sub(if i == 0 { 0 } else { r[i - 1] })))
        .collect();
    assert_eq!(
        chunk(&deflate(&diffs), w, rows, 8, Codec::Deflate(1), l),
        Some(want.clone())
    );
    for endian in [Endian::Little, Endian::Big] {
        let sixteen: Vec<u8> = want
            .iter()
            .flat_map(|&o| {
                let v: u16 = if o { 65535 } else { 0 };
                match endian {
                    Endian::Little => v.to_le_bytes(),
                    Endian::Big => v.to_be_bytes(),
                }
            })
            .collect();
        assert_eq!(
            chunk(&sixteen, w, rows, 16, Codec::None, endian),
            Some(want.clone())
        );
        assert_eq!(
            chunk(&deflate(&sixteen), w, rows, 16, Codec::Deflate(0), endian),
            Some(want.clone())
        );
    }
    // A stream that inflates to more than the chunk holds is refused,
    // never read to its end.
    let bomb = deflate(&vec![0u8; 1 << 20]);
    assert_eq!(chunk(&bomb, w, rows, 8, Codec::Deflate(0), l), None);
    const JXL: [u8; 36] = [
        0xff, 0x0a, 0xc1, 0x41, 0x50, 0x5c, 0x08, 0x08, 0x00, 0x01, 0x00, 0x5c, 0x00, 0x4b, 0x18,
        0x8b, 0x15, 0x00, 0xd4, 0x10, 0x63, 0x30, 0x78, 0x01, 0x10, 0x00, 0x10, 0x6d, 0x20, 0x00,
        0x24, 0x98, 0xfc, 0x01, 0xbf, 0x00,
    ];
    assert_eq!(chunk(&JXL, w, rows, 8, Codec::JpegXl, l), Some(want));
    // A codestream of another size than its chunk is refused.
    assert_eq!(chunk(&JXL, 32, rows, 8, Codec::JpegXl, l), None);
    assert_eq!(chunk(&JXL[..20], w, rows, 8, Codec::JpegXl, l), None);
}

/// The head read at a path (the index's and the thumbnails' keys')
/// agrees with the decode, the decoder's size checked.
#[test]
fn the_head_read_at_a_path_agrees() {
    let dir = std::env::temp_dir().join(format!("greycard-pano-frame-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("PANO.dng");
    let bytes = panorama_dng(&Panorama {
        packet: Some(packet(CROP)),
        ..Default::default()
    });
    std::fs::write(&path, &bytes).unwrap();
    assert!(crate::decode::may_have_camera_frame(&path));
    let read = crate::decode::camera_frame_path(&path).unwrap();
    assert_eq!(read, frame(&bytes));
    assert_eq!(read.unwrap().frame, rect(3, 3, 56, 38));
    crate::testing::remove_dir_retry(&dir);
}

/// A DNG is marked merged by its mask, even one opaque everywhere that
/// frames nothing, or by its packet's `aux:IsMergedPanorama`; one with
/// neither, or whose packet says false, is not.
#[test]
fn a_mask_or_the_packets_marker_marks_a_merge() {
    let merged = |p: Panorama| {
        RawlerDecoder
            .decode_bytes(&panorama_dng(&p))
            .unwrap()
            .shot
            .merged
    };
    let bare = Panorama {
        opaque: None,
        reduced: None,
        ..Default::default()
    };
    assert!(merged(Panorama::default()));
    assert!(merged(Panorama {
        opaque: Some([0, 0, 64, 40]),
        ..Default::default()
    }));
    assert!(merged(Panorama {
        packet: Some(packet("")),
        ..bare.clone()
    }));
    assert!(!merged(bare.clone()));
    assert!(!merged(Panorama {
        packet: Some(
            packet("").replace(r#"IsMergedPanorama="True""#, r#"IsMergedPanorama="False""#)
        ),
        ..bare
    }));
}

thread_local! {
    /// The mask samples this thread's reads have decoded.
    pub(super) static DECODED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// One IFD entry of a hand-built TIFF: its tag, its type (1 BYTE, 3
/// SHORT, or 4 LONG), and its values.
type Entry = (u16, u16, Vec<u32>);

/// A little-endian TIFF of `ifds` (the first is IFD 0; the others are
/// its SubIFDs, which IFD 0 is given), with `data` at offset 8, which
/// a chunk's offset counts from: layouts rawler's writer will not make.
fn tiff_of(ifds: &[Vec<Entry>], data: &[u8]) -> Vec<u8> {
    fn write_ifd(out: &mut Vec<u8>, entries: &[Entry]) -> u32 {
        let mut entries = entries.to_vec();
        entries.sort_by_key(|e| e.0);
        let at = out.len() as u32;
        let table = (2 + 12 * entries.len() + 4) as u32;
        let mut extra = Vec::new();
        out.extend((entries.len() as u16).to_le_bytes());
        for (tag, typ, values) in &entries {
            let mut bytes = Vec::new();
            for v in values {
                match typ {
                    1 => bytes.push(*v as u8),
                    3 => bytes.extend((*v as u16).to_le_bytes()),
                    _ => bytes.extend(v.to_le_bytes()),
                }
            }
            out.extend(tag.to_le_bytes());
            out.extend(typ.to_le_bytes());
            out.extend((values.len() as u32).to_le_bytes());
            if bytes.len() <= 4 {
                bytes.resize(4, 0);
                out.extend(&bytes);
            } else {
                out.extend((at + table + extra.len() as u32).to_le_bytes());
                extra.extend(&bytes);
                if extra.len() % 2 == 1 {
                    extra.push(0);
                }
            }
        }
        out.extend(0u32.to_le_bytes());
        out.extend(extra);
        at
    }
    let mut out = b"II*\0\0\0\0\0".to_vec();
    out.extend_from_slice(data);
    if out.len() % 2 == 1 {
        out.push(0);
    }
    let subs: Vec<u32> = ifds[1..].iter().map(|i| write_ifd(&mut out, i)).collect();
    let mut root = ifds[0].clone();
    root.push((SUB_IFDS, 4, subs));
    let first = write_ifd(&mut out, &root);
    out[4..8].copy_from_slice(&first.to_le_bytes());
    out
}

/// A DNG of a `w` by `h` main image and its 8-bit mask, tiled `tw` by
/// `th` (strips of `th` rows when `tw` is none), its chunks at
/// `offsets` with `counts` bytes, in `compression`, `data` at 8.
fn masked(
    (w, h): (u32, u32),
    tile: (Option<u32>, u32),
    (offsets, counts): (Vec<u32>, Vec<u32>),
    compression: u32,
    data: &[u8],
) -> Vec<u8> {
    let root = vec![
        (0xc612, 1, vec![1, 4, 0, 0]),
        (NEW_SUBFILE_TYPE, 4, vec![1]),
    ];
    let main = vec![
        (NEW_SUBFILE_TYPE, 4, vec![0]),
        (IMAGE_WIDTH, 4, vec![w]),
        (IMAGE_LENGTH, 4, vec![h]),
        (PHOTOMETRIC, 3, vec![34892]),
    ];
    let mut mask = vec![
        (NEW_SUBFILE_TYPE, 4, vec![4]),
        (IMAGE_WIDTH, 4, vec![w]),
        (IMAGE_LENGTH, 4, vec![h]),
        (BITS_PER_SAMPLE, 3, vec![8]),
        (COMPRESSION, 3, vec![compression]),
        (PHOTOMETRIC, 3, vec![4]),
        (SAMPLES_PER_PIXEL, 3, vec![1]),
    ];
    match tile {
        (Some(tw), th) => mask.extend([
            (TILE_WIDTH, 4, vec![tw]),
            (TILE_LENGTH, 4, vec![th]),
            (TILE_OFFSETS, 4, offsets),
            (TILE_BYTE_COUNTS, 4, counts),
        ]),
        (None, rows) => mask.extend([
            (ROWS_PER_STRIP, 4, vec![rows]),
            (STRIP_OFFSETS, 4, offsets),
            (STRIP_BYTE_COUNTS, 4, counts),
        ]),
    }
    tiff_of(&[root, main, mask], data)
}

fn deflated(b: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let mut e = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    e.write_all(b).unwrap();
    e.finish().unwrap()
}

/// A 64 by 40 mask in 16 by 16 Deflate tiles, the bottom ones reaching
/// past it, opaque over 4..60 by 0..34.
fn tiled_dng() -> Vec<u8> {
    let (w, h, t) = (64u32, 40u32, 16u32);
    let mut data = Vec::new();
    let (mut offsets, mut counts) = (Vec::new(), Vec::new());
    for ty in 0..h.div_ceil(t) {
        for tx in 0..w / t {
            let tile: Vec<u8> = (0..t * t)
                .map(|i| {
                    let (x, y) = (tx * t + i % t, ty * t + i / t);
                    if (4..60).contains(&x) && y < 34 {
                        255
                    } else {
                        0
                    }
                })
                .collect();
            let z = deflated(&tile);
            offsets.push(8 + data.len() as u32);
            counts.push(z.len() as u32);
            data.extend(z);
        }
    }
    masked((w, h), (Some(t), t), (offsets, counts), 8, &data)
}

/// A hand-built tiled mask reads as rawler's strips do.
#[test]
fn a_tiled_mask_reads() {
    let got = crate::decode::camera_frame_bytes(&tiled_dng()).expect("a frame");
    assert_eq!(got.frame, rect(4, 0, 60, 34));
}

/// The fuzz target's seeds, a tiled mask among them, written to the
/// folder `GREYCARD_FRAME_SEEDS` names (fuzz/README.md).
#[test]
#[ignore]
fn write_camera_frame_seeds() {
    let dir = std::path::PathBuf::from(
        std::env::var_os("GREYCARD_FRAME_SEEDS").expect("GREYCARD_FRAME_SEEDS names a folder"),
    );
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("seed-tiled"), tiled_dng()).unwrap();
    let packed = Panorama {
        packet: Some(packet(CROP)),
        ..Default::default()
    };
    std::fs::write(dir.join("seed-strips"), panorama_dng(&packed)).unwrap();
}

/// A tile far taller than its mask (tiles of 2^20 rows over 1024) is
/// refused before anything is sized by it: its band once took the
/// file's tile height, and such a file aborted the process.
#[test]
fn a_tile_past_its_mask_is_refused() {
    let (w, h) = (4096u32, 1024u32);
    let across = w / 16;
    let bytes = masked(
        (w, h),
        (Some(16), 1 << 20),
        (
            (0..across).map(|i| 8 + i).collect(),
            vec![1; across as usize],
        ),
        1,
        &vec![0u8; across as usize],
    );
    DECODED.with(|d| d.set(0));
    let started = std::time::Instant::now();
    assert_eq!(crate::decode::camera_frame_bytes(&bytes), None);
    assert!(started.elapsed() < std::time::Duration::from_secs(1));
    assert_eq!(DECODED.with(|d| d.get()), 0);
}

/// Tiles whose offsets all name one small Deflate stream are refused:
/// each chunk's bytes are its own, so a decode's work is bounded by the
/// file's bytes as well as by the mask.
#[test]
fn chunks_sharing_their_bytes_are_refused() {
    let (w, h, t) = (256u32, 256u32, 16u32);
    let mut tile = vec![255u8; 16 * 16];
    tile[0] = 0;
    let z = deflated(&tile);
    let n = (w / t) * (h / t);
    let bytes = masked(
        (w, h),
        (Some(t), t),
        (vec![8; n as usize], vec![z.len() as u32; n as usize]),
        8,
        &z,
    );
    DECODED.with(|d| d.set(0));
    assert_eq!(crate::decode::camera_frame_bytes(&bytes), None);
    assert_eq!(DECODED.with(|d| d.get()), 0);
}

/// Tiles reaching past their mask by less than a step of 16 decode,
/// their overhang charged; tiles that decode to more than twice the
/// mask's pixels and a small mask's allowance (16 rows over 2) are refused unread.
#[test]
fn chunks_decoding_past_the_mask_are_refused() {
    let mut tile = vec![255u8; 304 * 304];
    tile[0] = 0;
    let z = deflated(&tile);
    let bytes = masked(
        (300, 300),
        (Some(304), 304),
        (vec![8], vec![z.len() as u32]),
        8,
        &z,
    );
    DECODED.with(|d| d.set(0));
    assert!(crate::decode::camera_frame_bytes(&bytes).is_some());
    assert_eq!(DECODED.with(|d| d.get()), 304 * 304);
    // 6000 by 16 over 6000 by 2: 96000 samples for 12000 pixels.
    let z = deflated(&vec![255u8; 6000 * 16]);
    let bytes = masked(
        (6000, 2),
        (Some(6000), 16),
        (vec![8], vec![z.len() as u32]),
        8,
        &z,
    );
    DECODED.with(|d| d.set(0));
    assert_eq!(crate::decode::camera_frame_bytes(&bytes), None);
    assert_eq!(DECODED.with(|d| d.get()), 0);
}
