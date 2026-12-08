//! The transfer a HEIF's primary image declares, read from the file's
//! head alone, with no decoder: the `colr` property of `nclx` type
//! (ITU-T H.273) that the primary item's `ipma` entry points at, in
//! `meta`, `iprp`, `ipco`.
//!
//! The Mac's decoder and libheif both read the file whole; this reads
//! only boxes, so a probe, a stance, a listing and a decode can all ask
//! the same question first and get the same answer. Nothing here
//! allocates from a size the file declares, every box is a slice of the
//! head, the walk is three levels deep and never recursive, and a box
//! that is cut, short, or not where it should be answers `None`: the
//! transfer is not known, which is not a refusal.

/// PQ (SMPTE ST 2084), an nclx transfer code point.
pub(super) const PQ: u16 = 16;
/// HLG (ARIB STD-B67), an nclx transfer code point.
pub(super) const HLG: u16 = 18;

/// One box: its four-character type and its body, which for a box the
/// head cuts short is what the head holds.
pub(super) struct Item<'a> {
    pub(super) kind: [u8; 4],
    pub(super) body: &'a [u8],
    /// Whether the head holds all of the box.
    pub(super) whole: bool,
}

/// The boxes of `buf`, one after the other, to the first one that does
/// not parse.
pub(super) fn boxes(mut buf: &[u8]) -> impl Iterator<Item = Item<'_>> {
    std::iter::from_fn(move || {
        let head = buf.get(..8)?;
        let size = u32::from_be_bytes(head[..4].try_into().ok()?);
        let kind: [u8; 4] = head[4..8].try_into().ok()?;
        let (size, start) = match size {
            0 => (buf.len() as u64, 8),
            1 => (u64::from_be_bytes(buf.get(8..16)?.try_into().ok()?), 16),
            n => (u64::from(n), 8),
        };
        if size < start as u64 {
            return None;
        }
        let whole = size <= buf.len() as u64;
        let end = if whole { size as usize } else { buf.len() };
        let body = &buf[start..end];
        buf = &buf[end..];
        Some(Item { kind, body, whole })
    })
}

/// Whether `file`, a HEIF read whole, ends before its own boxes do:
/// one of them declares more than the file holds. A system decoder may
/// draw such a file and call it done. A cut between two boxes, or
/// inside a box's first bytes, is not told here; the image data is the
/// last box and by far the largest, so a cut file ends inside it.
#[cfg(any(target_os = "macos", test))]
pub(super) fn cut_short(file: &[u8]) -> bool {
    boxes(file).any(|b| !b.whole)
}

/// The body of the first box of `kind` in `buf`.
fn find<'a>(buf: &'a [u8], kind: &[u8; 4]) -> Option<&'a [u8]> {
    boxes(buf).find(|b| &b.kind == kind).map(|b| b.body)
}

fn be16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// The transfer code point of the primary image's `nclx` color
/// property in a HEIF's head; `None` where it has none, or the head
/// does not show it whole.
///
/// A grid (a camera's tiled picture, an iPhone's) keeps its `colr` on
/// the tiles, not on the grid item `pitm` names, and libheif takes the
/// grid's profile from the first tile; so where the primary has none,
/// its first `dimg` reference is asked.
pub(super) fn transfer(head: &[u8]) -> Option<u16> {
    // `meta` is a full box: four bytes of version and flags first.
    let meta = find(head, b"meta")?.get(4..)?;
    let mut primary = None;
    let (mut ipco, mut ipma, mut iref) = (None, None, None);
    for b in boxes(meta) {
        match &b.kind {
            b"pitm" if b.whole => {
                primary = match *b.body.first()? {
                    0 => be16(b.body, 4).map(u32::from),
                    _ => be32(b.body, 4),
                };
            }
            b"iprp" => {
                ipco = find(b.body, b"ipco");
                ipma = find(b.body, b"ipma");
            }
            b"iref" if b.whole => iref = Some(b.body),
            _ => {}
        }
    }
    let primary = primary?;
    let (ipco, ipma) = (ipco?, ipma?);
    item_transfer(ipco, ipma, primary).or_else(|| {
        let tile = first_tile(iref?, primary)?;
        item_transfer(ipco, ipma, tile)
    })
}

/// The first item a derived image (`dimg`) item `from` is made of, in
/// `iref`: a full box of reference boxes, each with the item it is
/// from, a count, and the items it points at.
fn first_tile(iref: &[u8], from: u32) -> Option<u32> {
    let version = *iref.first()?;
    for b in boxes(iref.get(4..)?) {
        if &b.kind != b"dimg" || !b.whole {
            continue;
        }
        let (id, at) = if version == 0 {
            (be16(b.body, 0).map(u32::from)?, 2)
        } else {
            (be32(b.body, 0)?, 4)
        };
        if id != from || be16(b.body, at)? == 0 {
            continue;
        }
        return if version == 0 {
            be16(b.body, at + 2).map(u32::from)
        } else {
            be32(b.body, at + 2)
        };
    }
    None
}

/// The transfer of the first `nclx` property item `primary` (any item)
/// is associated with, by `ipma`, indices into `ipco`'s boxes.
fn item_transfer(ipco: &[u8], ipma: &[u8], primary: u32) -> Option<u16> {
    // `ipma`: version and flags, an entry count, then per item its id,
    // a count, and that many associations: a byte (a flag and a seven
    // bit index), or with flag bit 0 a 16-bit word (a flag and a 15 bit
    // index). The index counts `ipco`'s boxes from one.
    let (version, flags) = (*ipma.first()?, *ipma.get(3)?);
    let mut at = 8;
    for _ in 0..be32(ipma, 4)? {
        let id = if version == 0 {
            let id = u32::from(be16(ipma, at)?);
            at += 2;
            id
        } else {
            let id = be32(ipma, at)?;
            at += 4;
            id
        };
        let count = usize::from(*ipma.get(at)?);
        at += 1;
        let wide = flags & 1 != 0;
        let width = if wide { 2 } else { 1 };
        if id != primary {
            at += count * width;
            continue;
        }
        for _ in 0..count {
            let index = if wide {
                usize::from(be16(ipma, at)? & 0x7fff)
            } else {
                usize::from(*ipma.get(at)? & 0x7f)
            };
            at += width;
            // Index zero is no association.
            let Some(n) = index.checked_sub(1) else {
                continue;
            };
            // `colr` is a plain box: `nclx`, then primaries, transfer,
            // matrix, and the range bit.
            if let Some(b) = boxes(ipco).nth(n)
                && &b.kind == b"colr"
                && b.whole
                && b.body.get(..4) == Some(b"nclx".as_slice())
                && let Some(t) = be16(b.body, 6)
            {
                return Some(t);
            }
        }
        return None;
    }
    None
}

/// Whether the head declares a transfer the picture path has no tone
/// map for: PQ or HLG.
pub(super) fn is_hdr(head: &[u8]) -> bool {
    matches!(transfer(head), Some(PQ | HLG))
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub(crate) use crate::testing::heif::{boxed, head};

    #[test]
    fn the_primary_items_transfer_is_read_from_its_own_property() {
        assert_eq!(transfer(&head(Some((1, 13, 5)))), Some(13));
        assert_eq!(transfer(&head(Some((9, PQ, 9)))), Some(PQ));
        assert_eq!(transfer(&head(Some((9, HLG, 9)))), Some(HLG));
        // The other item's PQ is not the primary's.
        assert!(!is_hdr(&head(Some((1, 13, 5)))));
        assert!(is_hdr(&head(Some((9, PQ, 9)))));
        assert!(is_hdr(&head(Some((9, HLG, 9)))));
        // No nclx at all: not known.
        assert_eq!(transfer(&head(None)), None);
    }

    #[test]
    fn a_file_that_ends_before_its_boxes_is_cut_short() {
        let mut whole = head(Some((9, PQ, 9)));
        whole.extend(boxed(b"mdat", &[7; 40]));
        assert!(!cut_short(&whole));
        // But for a cut between two boxes or inside a box's header.
        let (meta, mdat) = (24, whole.len() - 48);
        let untold = |n: &usize| (meta..meta + 8).contains(n) || (mdat..mdat + 8).contains(n);
        for n in (8..whole.len()).filter(|n| !untold(n)) {
            assert!(cut_short(&whole[..n]), "{n} of {}", whole.len());
        }
        // Bytes after the last box are no cut.
        whole.extend([0; 5]);
        assert!(!cut_short(&whole));
    }

    #[test]
    fn a_cut_or_hostile_head_is_not_known() {
        let whole = head(Some((9, PQ, 9)));
        assert!(is_hdr(&whole));
        // Every cut of the head answers, and none panics; the cuts
        // before the `colr` is whole do not say PQ.
        let mut known = 0;
        for n in 0..whole.len() {
            known += usize::from(is_hdr(&whole[..n]));
        }
        assert_eq!(known, 0, "a cut head is never a refusal");
        // Boxes that declare more than they hold, or less than a header.
        for size in [0u32, 1, 7, 9, u32::MAX] {
            let mut bad = whole.clone();
            for at in [0, 24] {
                bad[at..at + 4].copy_from_slice(&size.to_be_bytes());
                let _ = transfer(&bad);
            }
        }
        assert_eq!(transfer(&[0xff; 64]), None);
        assert_eq!(transfer(&[]), None);
    }

    /// A head whose `ipco` holds `props` (whole boxes) and whose primary
    /// (id 7) is associated with `assoc` (one-based indices, the byte
    /// form, with the essential bit as given), in `ipma` of the version
    /// and flags given.
    fn made(props: &[Vec<u8>], assoc: &[u8], version: u8, wide: bool) -> Vec<u8> {
        let ipco: Vec<u8> = props.concat();
        let mut ipma = vec![version, 0, 0, u8::from(wide), 0, 0, 0, 1];
        if version == 0 {
            ipma.extend([0, 7]);
        } else {
            ipma.extend([0, 0, 0, 7]);
        }
        ipma.push(assoc.len() as u8);
        for &a in assoc {
            if wide {
                ipma.extend([0, a]);
            } else {
                ipma.push(a);
            }
        }
        let mut iprp = boxed(b"ipco", &ipco);
        iprp.extend(boxed(b"ipma", &ipma));
        let mut meta = vec![0; 4];
        if version == 0 {
            meta.extend(boxed(b"pitm", &[0, 0, 0, 0, 0, 7]));
        } else {
            meta.extend(boxed(b"pitm", &[1, 0, 0, 0, 0, 0, 0, 7]));
        }
        meta.extend(boxed(b"iprp", &iprp));
        let mut file = boxed(b"ftyp", b"heic\0\0\0\0mif1heic");
        file.extend(boxed(b"meta", &meta));
        file
    }

    fn nclx(t: u16) -> Vec<u8> {
        let mut body = b"nclx".to_vec();
        for v in [9u16, t, 9] {
            body.extend(v.to_be_bytes());
        }
        body.push(0x80);
        boxed(b"colr", &body)
    }

    fn icc() -> Vec<u8> {
        boxed(b"colr", b"prof\0\0\0\0\0\0\0\0")
    }

    #[test]
    fn every_shape_of_property_list_is_read() {
        // ICC first then nclx PQ, both on the primary: PQ is seen.
        let h = made(&[icc(), nclx(PQ)], &[1, 2], 0, false);
        assert_eq!(transfer(&h), Some(PQ));
        // nclx first then ICC.
        let h = made(&[nclx(HLG), icc()], &[1, 2], 0, false);
        assert_eq!(transfer(&h), Some(HLG));
        // Two nclx: the first associated wins.
        let h = made(&[nclx(13), nclx(PQ)], &[1, 2], 0, false);
        assert_eq!(transfer(&h), Some(13));
        // The essential bit is masked.
        let h = made(&[nclx(PQ)], &[0x81], 0, false);
        assert_eq!(transfer(&h), Some(PQ));
        // Wide ipma, version 1 (32-bit ids, 32-bit pitm).
        let h = made(&[nclx(PQ)], &[1], 1, true);
        assert_eq!(transfer(&h), Some(PQ));
        // Association 0 (none) before the colr.
        let h = made(&[nclx(PQ)], &[0, 1], 0, false);
        assert_eq!(transfer(&h), Some(PQ));
        // An index past the end of ipco.
        let h = made(&[nclx(PQ)], &[5, 1], 0, false);
        assert_eq!(transfer(&h), Some(PQ));
    }

    /// A grid keeps its `colr` on its tiles: the primary (1) has an
    /// `ispe` only, and its first tile (2) the nclx. Item 3, a second
    /// tile, says sRGB and is not asked.
    fn grid(version: u8, transfer_code: u16) -> Vec<u8> {
        let ipco = [boxed(b"ispe", &[0; 12]), nclx(transfer_code), nclx(13)].concat();
        let ipma = [0, 0, 0, 0, 0, 0, 0, 3, 0, 1, 1, 1, 0, 2, 1, 2, 0, 3, 1, 3];
        let dimg = if version == 0 {
            vec![0, 1, 0, 2, 0, 2, 0, 3]
        } else {
            vec![0, 0, 0, 1, 0, 2, 0, 0, 0, 2, 0, 0, 0, 3]
        };
        let mut iref = vec![version, 0, 0, 0];
        iref.extend(boxed(b"dimg", &dimg));
        let mut iprp = boxed(b"ipco", &ipco);
        iprp.extend(boxed(b"ipma", &ipma));
        let mut meta = vec![0; 4];
        meta.extend(boxed(b"pitm", &[0, 0, 0, 0, 0, 1]));
        meta.extend(boxed(b"iref", &iref));
        meta.extend(boxed(b"iprp", &iprp));
        let mut file = boxed(b"ftyp", b"heic\0\0\0\0mif1heic");
        file.extend(boxed(b"meta", &meta));
        file
    }

    #[test]
    fn a_grids_transfer_is_its_first_tiles() {
        for version in [0, 1] {
            assert_eq!(transfer(&grid(version, PQ)), Some(PQ), "{version}");
            assert!(is_hdr(&grid(version, HLG)), "{version}");
            assert!(!is_hdr(&grid(version, 13)), "{version}");
        }
    }

    #[test]
    fn hostile_sizes_and_counts_never_panic() {
        let base = made(&[icc(), nclx(PQ)], &[1, 2], 0, false);
        // Every byte set to a few values: never a panic.
        for at in 0..base.len() {
            for v in [0u8, 1, 7, 8, 0x7f, 0x80, 0xff] {
                let mut h = base.clone();
                h[at] = v;
                let _ = transfer(&h);
                let _ = is_hdr(&h);
            }
        }
        // 64-bit size on meta, huge and small.
        for large in [0u64, 15, 16, 17, u64::MAX, 1 << 40] {
            let mut h = base.clone();
            let at = h.windows(4).position(|w| w == b"meta").unwrap() - 4;
            h[at..at + 4].copy_from_slice(&1u32.to_be_bytes());
            let mut bigger = h[..at + 8].to_vec();
            bigger.extend(large.to_be_bytes());
            bigger.extend(&h[at + 8..]);
            let _ = transfer(&bigger);
        }
        // An ipma that claims 4 billion entries with a short body.
        let mut h = base.clone();
        let at = h.windows(4).position(|w| w == b"ipma").unwrap() + 8;
        h[at..at + 4].copy_from_slice(&u32::MAX.to_be_bytes());
        let t = std::time::Instant::now();
        let _ = transfer(&h);
        assert!(t.elapsed().as_millis() < 500);
        // Many entries, none the primary's.
        let mut ipma = vec![0, 0, 0, 0, 0, 0, 0xff, 0xff];
        for id in 0..60000u32 {
            ipma.extend((id as u16).to_be_bytes());
            ipma.push(0);
        }
        let ipco = nclx(PQ);
        let mut iprp = boxed(b"ipco", &ipco);
        iprp.extend(boxed(b"ipma", &ipma));
        let mut meta = vec![0; 4];
        meta.extend(boxed(b"pitm", &[0, 0, 0, 0, 0xff, 0xff]));
        meta.extend(boxed(b"iprp", &iprp));
        let file = boxed(b"meta", &meta);
        let t = std::time::Instant::now();
        let _ = transfer(&file);
        println!("long ipma: {:?}", t.elapsed());
        // meta of size 0 runs to the end of the file.
        let mut h = base.clone();
        let at = h.windows(4).position(|w| w == b"meta").unwrap() - 4;
        h[at..at + 4].copy_from_slice(&0u32.to_be_bytes());
        assert_eq!(transfer(&h), Some(PQ));
    }
}
