//! What the camera says of a frame's place in a sequence it shot: the
//! kind of bracket and the shot's number in it, read from the maker
//! note with no decode.
//!
//! A reader is picked by the maker, as [`super::focus`] picks one. The
//! one maker read is Olympus and OM System ([`olympus`]), and the one
//! kind of bracket a focus bracket. Every other file says nothing. What
//! a sequence means for the frames that share it is the caller's: core
//! says only what the camera wrote.

use std::io::{Read, Seek, SeekFrom};

use super::style::{Maker, TAG_DNG_VERSION, TAG_MAKE, Tiff, find, read_up_to, tiff_ifd0};
use crate::error::Result;

mod olympus;

/// What the camera says of a frame's place in a sequence it shot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sequence {
    pub bracket: Bracket,
    /// The shot's number in the sequence, as the camera counts.
    pub shot: u16,
}

/// The kind of sequence: a case for each kind a reader learns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Bracket {
    /// A focus bracket: the focus stepped from shot to shot.
    Focus,
}

/// The sequence of the raw read from `file`: `None` for a file that is
/// not a TIFF raw, a DNG (whose maker note, where it came along, is not
/// where this looks), a maker not read, and a note that names none. An
/// error is a TIFF or a note that is damaged, or the file's I/O.
pub(crate) fn sequence_stream(mut file: impl Read + Seek) -> Result<Option<Sequence>> {
    // From the start, wherever a reader before this one left it.
    file.seek(SeekFrom::Start(0))?;
    let mut head = [0u8; 14];
    if read_up_to(&mut file, &mut head)? < 8
        || !(head.starts_with(b"II") || head.starts_with(b"MM"))
        // A Canon CRW: a CIFF heap behind an `II` head, no TIFF.
        || &head[6..14] == b"HEAPCCDR"
    {
        return Ok(None);
    }
    file.seek(SeekFrom::Start(0))?;
    let mut tiff = Tiff::new(file)?;
    let (ifd0, endian) = tiff_ifd0(&mut tiff)?;
    if find(&ifd0, TAG_DNG_VERSION).is_some() {
        return Ok(None);
    }
    let make = find(&ifd0, TAG_MAKE)
        .and_then(|f| tiff.ascii(&f))
        .unwrap_or_default();
    match Maker::from_make(&make) {
        Maker::Olympus | Maker::OmDigital => olympus::read(&mut tiff, &ifd0, endian),
        _ => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{olympus_head_with, panasonic_lens_head};

    const AREA: [u32; 4] = [8, 8, 5184, 3888];
    const WHOLE: [u16; 4] = [0, 0, 5183, 3887];

    fn bracket_head(shot: u16) -> Vec<u8> {
        olympus_head_with(1, AREA, WHOLE, Some(&[5, shot, 64, 0, 4, 39]))
    }

    fn read(bytes: &[u8]) -> Result<Option<Sequence>> {
        sequence_stream(std::io::Cursor::new(bytes))
    }

    #[test]
    fn an_olympus_head_says_its_shot() {
        let dir = std::env::temp_dir().join(format!("greycard-sequence-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("P1.ORF");
        std::fs::write(&path, bracket_head(4)).unwrap();
        let got = crate::decode::sequence_path(&path);
        // The same head named as another maker's raw is not opened.
        let other = dir.join("P1.CR3");
        std::fs::write(&other, bracket_head(4)).unwrap();
        let other = crate::decode::sequence_path(&other);
        crate::testing::remove_dir_retry(&dir);
        assert_eq!(other.unwrap(), None);
        assert_eq!(
            got.unwrap(),
            Some(Sequence {
                bracket: Bracket::Focus,
                shot: 4
            })
        );
        // The older bodies' three elements read as six do.
        assert_eq!(
            read(&olympus_head_with(1, AREA, WHOLE, Some(&[5, 7, 64]))).unwrap(),
            Some(Sequence {
                bracket: Bracket::Focus,
                shot: 7
            })
        );
    }

    /// A Canon CRW begins `II` but is a CIFF heap: no sequence, and no
    /// error.
    #[test]
    fn a_crw_has_no_sequence_and_no_error() {
        let mut crw = b"II\x1a\0\0\0HEAPCCDR\x01\0\x02\0".to_vec();
        crw.resize(64, 0);
        assert_eq!(read(&crw).unwrap(), None);
    }

    #[test]
    fn no_sequence_where_the_file_has_none() {
        // Camera Settings with no DriveMode, and no Camera Settings.
        assert_eq!(
            read(&olympus_head_with(1, AREA, WHOLE, Some(&[]))).unwrap(),
            None
        );
        assert_eq!(
            read(&crate::testing::olympus_head(1, AREA, WHOLE)).unwrap(),
            None
        );
        // Another maker's.
        assert_eq!(read(&panasonic_lens_head("LUMIX G 20/F1.7")).unwrap(), None);
        // A DNG: the bracket's head with IFD0's orientation entry made
        // a DNGVersion.
        let mut dng = bracket_head(2);
        assert!(read(&dng).unwrap().is_some());
        let entry = 8 + 2 + 12;
        assert_eq!(&dng[entry..entry + 2], &0x0112u16.to_le_bytes());
        dng[entry..entry + 2].copy_from_slice(&TAG_DNG_VERSION.to_le_bytes());
        dng[entry + 2..entry + 4].copy_from_slice(&1u16.to_le_bytes());
        dng[entry + 4..entry + 8].copy_from_slice(&4u32.to_le_bytes());
        dng[entry + 8..entry + 12].copy_from_slice(&[1, 4, 0, 0]);
        assert_eq!(read(&dng).unwrap(), None);
        // A JPEG, and a file too short to be a TIFF.
        assert_eq!(read(b"\xff\xd8\xff\xe0\0\x10JFIF\0").unwrap(), None);
        assert_eq!(read(b"II*\0").unwrap(), None);
        assert_eq!(read(b"").unwrap(), None);
        // A note cut short inside its main IFD: an error, not a panic.
        let head = bracket_head(2);
        let note = (0..head.len())
            .find(|&i| head[i..].starts_with(b"OM SYSTEM"))
            .unwrap();
        assert!(read(&head[..note + 20]).is_err());
        // Cut inside DriveMode's values: none, as a value that runs
        // past the end is.
        assert_eq!(read(&head[..head.len() - 4]).unwrap(), None);
    }
}
