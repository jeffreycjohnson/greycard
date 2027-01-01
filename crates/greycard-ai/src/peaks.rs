//! What the largest models ask of a card at their peak, their weights in
//! its own memory: what greycard-engine's checks ask for before a run,
//! and what is asked before a model's weights are kept off the system's
//! memory (`runtime::weights`). Measured on an RTX 5070 Ti under ONNX
//! Runtime's WebGPU provider; greycard-engine's `ai::memory` says how.

/// Bytes in a tenth of a GiB, the precision the peaks were read to.
pub const TENTH_GIB: u64 = (1 << 30) / 10;

/// A removal at 1024, or at 512 with its UNet held.
pub const REMOVE: u64 = 66 * TENTH_GIB;
pub const SKY: u64 = 9 * TENTH_GIB;
pub const SUBJECT: u64 = 60 * TENTH_GIB;
pub const SAM: u64 = 25 * TENTH_GIB;
pub const PEOPLE: u64 = 45 * TENTH_GIB;
pub const DEPTH: u64 = 20 * TENTH_GIB;
pub const LAMA: u64 = 22 * TENTH_GIB;

/// The same on DirectML, where a model runs there too: measured on an RX
/// 9070 XT with `mask_peak` (greycard-ai's example) at the load that
/// races the two, the most any load asks, and rounded up a tenth.
/// Subject and People take more than on WebGPU, so a card with the room
/// for those may not have it for these ([`crate::directml::offer`]).
pub const SKY_DIRECTML: u64 = 9 * TENTH_GIB;
pub const SUBJECT_DIRECTML: u64 = 84 * TENTH_GIB;
pub const SAM_DIRECTML: u64 = 28 * TENTH_GIB;
pub const PEOPLE_DIRECTML: u64 = 89 * TENTH_GIB;
