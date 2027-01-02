//! The camera match: the maker's picture style fitted as a look, from
//! the JPEG every raw carries, against the engine's own develop of the
//! same frame (the idea, the trial and the design are in
//! `docs/camera-match.md`).
//!
//! The pieces, in the order a fit runs them:
//!
//! - [`register`]: the camera's JPEG laid over the develop, a scale
//!   about the center and a shift found on luminance.
//! - [`pairs`]: both pictures averaged over blocks, the blocks with
//!   texture or a clipped side dropped, so what is fitted is color and
//!   tone and not the maker's sharpening or noise reduction.
//! - [`exposure`]: the frame's own brightness against the camera's,
//!   in stops, solved per frame so the shared look need not carry it.
//! - [`fit`]: the [`Model`]: a matrix with a ridge toward identity,
//!   per-channel monotone curves kept only where they help, and a
//!   residual table on a lattice, solved as a regularized least
//!   squares.
//! - [`mono`]: a set whose camera JPEGs are grey, told from the data
//!   and fitted as a grey, every color of the table with it.
//! - [`grey`]: the fitted model's grey ramp, the check a table must
//!   pass to be written: greys kept near neutral, lightness rising.
//! - [`cube`]: the model written as a `.cube` the engine's look slot
//!   reads.
//! - [`radial`]: the lightness left after the look, regressed on the
//!   radius from the frame's center: the camera's vignetting against
//!   the lens profile's, measured and kept out of the look.
//!
//! Everything is display-referred sRGB at the export's size; the
//! reference implementation is `tools/camera-match/fit.py`, whose
//! numbers on one set are the oracle the tests hold this crate to.
//! The engine is not touched: `greycard-core` supplies the transfer
//! curve, Oklab's matrices and the table reader, and a consumer joins
//! this crate to the develop and the decoded JPEG.

pub mod color;
pub mod cube;
pub mod exposure;
pub mod fit;
pub mod grey;
pub mod mono;
pub mod pairs;
pub mod radial;
pub mod register;

pub use fit::Model;
pub use pairs::{Pair, Pairs};
pub use register::{Picture, Plane, Registration};

/// A block's side in pixels at the export's size.
pub const BLOCK: usize = 24;

/// Nodes per axis of the fitted table.
pub const LUT_SIZE: usize = 33;

/// Which fit wrote a table, declared in its header (`# fit: 2`), so a
/// table an earlier fit wrote can be told apart and refitted. A table
/// the match wrote before the key was written is fit 1. Bump it with
/// any change to the fit that changes what a table does to a picture,
/// and say in the notes section what the bump was for:
///
/// 1. Everything before §260: the table's residual in encoded sRGB.
/// 2. §260: the residual in Oklab, and lightness held off chroma.
/// 3. The frames finished through the gamut op, not the clamp per
///    channel: the pairs' saturated and bright colors are the op's.
/// 4. A lifted frame (a Fujifilm DR200, DR400, or D-Range Priority
///    frame) measured with its capture lift (`Edit::lift`), as the
///    editor opens it, not darker with the stops on the exposure.
/// 5. A Fujifilm white balance shift counted as a setting of the look,
///    on every body but those whose raw has it: frames at different
///    shifts are no longer fitted as one look. And a Fujifilm frame
///    corrected by its camera's own lens tables, as its JPEG is.
///
/// The hold on greys no pair reaches is not a bump: on sets from
/// several folders it moves no table by more than a few thousandths,
/// and a bump would ask every fit-2 table to be refitted. Nor is a
/// monochrome set fitted as a grey ([`mono`]): a color set's table is
/// the same to the bit, and a monochrome table fitted before keeps the
/// develop's color where its frames had none until it is refitted.
pub const FIT_VERSION: u32 = 5;

/// The fit a table must be from for the Look section not to ask for it
/// to be refitted: 2, since fit 3 changed only the finish the frames
/// went through (the gamut op for the clamp), and a fit-2 table read at
/// its cube (`gamut::look_kept`) moves pictures by nothing measurable
/// inside it (four tables, 2026-11-21), where fit 1's tables can turn
/// color noise into blotches. Fit 4 changed only lifted frames, and
/// fit 5 only Fujifilm frames (which are fitted together, and what
/// corrects their lens), so neither
/// asks a table to be refitted. A refit replaces any table from before
/// [`FIT_VERSION`] whatever its frames.
pub const STALE_FIT: u32 = 2;
