//! Olympus and OM System's place of a frame in a bracket, in the maker
//! note's Camera Settings (0x2020): DriveMode (0x0600), a list of
//! 16-bit numbers whose length varies with the body. Element 0 is the
//! mode, 5 a bracket; element 1 the shot's number, from 1; element 2
//! the bracket's kind as bits (0 AE, 1 WB, 2 FL, 3 MF, 4 ISO, 5 AE
//! Auto, 6 Focus), `0x40` a focus bracket. Elements 4 and 5, where
//! they are, say the shutter and the drive. The layouts are ExifTool's
//! (`lib/Image/ExifTool/Olympus.pm`, copyright Phil Harvey, under the
//! same terms as Perl); the reading code is ours. Checked on the bytes
//! of OM-1 files: every frame of a focus bracket reads `5 n 64 0 4 39`.
//!
//! Only a focus bracket is taken, and only one with no other bit set.
//! Sequential drive (`1 n 0 0 0 7`) and Pro Capture (`1 n 0 0 4 67`)
//! number their shots too, but their mode is not 5, so they are not
//! taken.

use std::io::{Read, Seek};

use ::rawler::bits::Endian;

use super::{Bracket, Sequence};
use crate::decode::style::{
    Field, OLYMPUS_CAMERA_SETTINGS, Tiff, find, maker_note, olympus_note, olympus_sub,
};
use crate::error::Result;

const OLYMPUS_DRIVE_MODE: u16 = 0x0600;
/// DriveMode's element 0 for a bracket.
const BRACKETING: i64 = 5;
/// DriveMode's element 2 for a focus bracket and nothing else.
const FOCUS_BRACKET: i64 = 0x40;

/// The sequence of an ORF's note; `None` where it gives none.
pub(super) fn read<R: Read + Seek>(
    tiff: &mut Tiff<R>,
    ifd0: &[Field],
    endian: Endian,
) -> Result<Option<Sequence>> {
    let Some(note) = maker_note(tiff, ifd0, endian)? else {
        return Ok(None);
    };
    let Some(main) = olympus_note(tiff, &note)? else {
        return Ok(None);
    };
    let Some(cs) = olympus_sub(tiff, &main, OLYMPUS_CAMERA_SETTINGS)? else {
        return Ok(None);
    };
    Ok(find(&cs, OLYMPUS_DRIVE_MODE)
        .and_then(|f| tiff.ints(&f))
        .and_then(|drive| from_drive_mode(&drive)))
}

/// A DriveMode's elements as a sequence: a focus bracket's shot, from
/// 1; `None` for any other mode.
pub(super) fn from_drive_mode(drive: &[i64]) -> Option<Sequence> {
    let &[mode, shot, kind, ..] = drive else {
        return None;
    };
    if mode != BRACKETING || kind != FOCUS_BRACKET {
        return None;
    }
    let shot = u16::try_from(shot).ok().filter(|&s| s >= 1)?;
    Some(Sequence {
        bracket: Bracket::Focus,
        shot,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn focus(shot: u16) -> Option<Sequence> {
        Some(Sequence {
            bracket: Bracket::Focus,
            shot,
        })
    }

    #[test]
    fn a_focus_bracket_says_its_shot() {
        assert_eq!(from_drive_mode(&[5, 2, 64, 0, 4, 39]), focus(2));
        assert_eq!(from_drive_mode(&[5, 1, 64, 0, 4, 39]), focus(1));
        // The older bodies' three elements.
        assert_eq!(from_drive_mode(&[5, 7, 64]), focus(7));
    }

    #[test]
    fn other_drive_modes_say_no_bracket() {
        for drive in [
            // Sequential, a single shot, Pro Capture.
            &[1, 1, 0, 0, 0, 7][..],
            &[0, 0, 0, 0, 0, 1],
            &[1, 3, 0, 0, 4, 67],
            // An exposure bracket, and focus with exposure.
            &[5, 2, 1, 0, 0, 7],
            &[5, 2, 65, 0, 4, 39],
            // Shot 0, a shot past what the column holds, too few
            // elements, and none.
            &[5, 0, 64, 0, 4, 39],
            &[5, 70_000, 64, 0, 4, 39],
            &[5, 2],
            &[],
        ] {
            assert_eq!(from_drive_mode(drive), None, "{drive:?}");
        }
    }
}
