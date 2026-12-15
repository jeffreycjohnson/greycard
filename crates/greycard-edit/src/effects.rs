//! The effects: Bloom, Halation, and Diffusion, three sections of the
//! Effects tab, each light spread in the scene before the tone curve,
//! each with a switch of its own. Stored
//! in the op's own units, so a panel's range retuned later never
//! changes a saved edit: each Amount the share it is, each Radius a
//! fraction of the frame's long edge, each Threshold in stops over a
//! diffuse white, and the Hue in Oklab degrees. Core's
//! `develop::effects` is the op ([`Effects::options`]). An effect
//! switched off is its Amount at zero, every Amount at zero is no op,
//! and the whole is left out of a sidecar at its default, so every
//! sidecar and develop key written before it is unchanged.

use serde::{Deserialize, Serialize};

use greycard_core::develop::effects as op;

/// The Bloom's and the Halation's Radius ends, fractions of the long
/// edge; the Diffusion's; each Threshold's ends, stops over a diffuse
/// white; the Diffusion's Amount's end. The panel's; the op takes any
/// value a file holds, held to these.
pub const NARROW: (f32, f32) = (0.001, 0.02);
pub const WIDE: (f32, f32) = (0.005, 0.08);
pub const THRESHOLD: (f32, f32) = (-4.0, 2.0);
pub const DIFFUSION_MAX: f32 = 0.5;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Bloom {
    /// Its section's switch: off is the Amount at zero.
    pub enabled: bool,
    /// 0 to 1: the share of the light over the threshold spread.
    pub amount: f32,
    /// The core's standard deviation, a fraction of the long edge.
    pub radius: f32,
    /// The light that blooms, stops over a diffuse white (exposed
    /// scene-linear 1).
    pub threshold: f32,
}

impl Default for Bloom {
    fn default() -> Self {
        Self {
            enabled: true,
            amount: 0.0,
            radius: 0.008,
            threshold: 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Halation {
    /// As the bloom's.
    pub enabled: bool,
    /// 0 to 1: the second exposure's strength.
    pub amount: f32,
    /// As the bloom's.
    pub radius: f32,
    /// As the bloom's.
    pub threshold: f32,
    /// The hue it comes back in, Oklab degrees: [`HALATION_HUE`], the
    /// red-orange of a color negative's, by default.
    pub hue: f32,
}

/// The halation's hue by default, in Oklab degrees: the red-orange a
/// color negative without its anti-halation layer glows in.
pub const HALATION_HUE: f32 = 39.0;

impl Default for Halation {
    fn default() -> Self {
        Self {
            enabled: true,
            amount: 0.0,
            radius: 0.005,
            threshold: 0.0,
            hue: HALATION_HUE,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Diffusion {
    /// As the bloom's.
    pub enabled: bool,
    /// 0 to [`DIFFUSION_MAX`]: the share of all the light spread.
    pub amount: f32,
    /// The core's standard deviation, a fraction of the long edge.
    pub radius: f32,
}

impl Default for Diffusion {
    fn default() -> Self {
        Self {
            enabled: true,
            amount: 0.0,
            radius: 0.015,
        }
    }
}

/// The three, each its own section. A sidecar written before they
/// had a switch each held one for all three, `enabled`, which the
/// migration hands to each (`migrate`).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Effects {
    pub bloom: Bloom,
    pub halation: Halation,
    pub diffusion: Diffusion,
}

fn held(v: f32, (lo, hi): (f32, f32)) -> f32 {
    if v.is_finite() { v.clamp(lo, hi) } else { lo }
}

fn amount(v: f32, hi: f32) -> f32 {
    if v.is_finite() { v.clamp(0.0, hi) } else { 0.0 }
}

impl Effects {
    /// Whether this is the default, which a sidecar leaves out.
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Whether it does nothing: each effect switched off or at no
    /// Amount.
    pub fn is_off(&self) -> bool {
        self.options(0.0).is_none()
    }

    /// Whether any effect's Amount is over zero, whatever the switch.
    pub fn has_amount(&self) -> bool {
        amount(self.bloom.amount, 1.0) > 0.0
            || amount(self.halation.amount, 1.0) > 0.0
            || amount(self.diffusion.amount, DIFFUSION_MAX) > 0.0
    }

    /// The op's options, its thresholds read on the picture at `stops`
    /// of exposure (the finish's: the baseline and the Exposure), or
    /// none when it does nothing. The gain is the step's only where a
    /// threshold reads it, the Bloom's or the Halation's: an edit with
    /// the Diffusion alone does not walk again for an Exposure move.
    /// An effect switched off is its Amount at zero.
    pub fn options(&self, stops: f32) -> Option<op::EffectsOptions> {
        let (b, h, d) = (&self.bloom, &self.halation, &self.diffusion);
        let bloom = (b.enabled && amount(b.amount, 1.0) > 0.0).then(|| op::Bloom {
            amount: amount(b.amount, 1.0),
            radius: held(b.radius, NARROW),
            threshold: 2f32.powf(held(b.threshold, THRESHOLD)),
        });
        let halation = (h.enabled && amount(h.amount, 1.0) > 0.0).then(|| op::Halation {
            amount: amount(h.amount, 1.0),
            radius: held(h.radius, NARROW),
            threshold: 2f32.powf(held(h.threshold, THRESHOLD)),
            tint: op::halation_tint(if h.hue.is_finite() {
                h.hue
            } else {
                HALATION_HUE
            }),
        });
        let diffusion =
            (d.enabled && amount(d.amount, DIFFUSION_MAX) > 0.0).then(|| op::Diffusion {
                amount: amount(d.amount, DIFFUSION_MAX),
                radius: held(d.radius, WIDE),
            });
        if bloom.is_none() && halation.is_none() && diffusion.is_none() {
            return None;
        }
        let gain = if bloom.is_some() || halation.is_some() {
            2f32.powf(stops)
        } else {
            1.0
        };
        Some(op::EffectsOptions {
            bloom,
            halation,
            diffusion,
            gain,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_at_every_zero_and_switched_off() {
        let mut e = Effects::default();
        assert!(e.is_off() && e.is_default() && e.options(0.0).is_none());
        e.bloom.radius = 0.01;
        assert!(e.is_off() && e.options(0.0).is_none());
        e.halation.amount = 0.4;
        let o = e.options(1.0).unwrap();
        assert!(o.bloom.is_none() && o.diffusion.is_none());
        assert_eq!(o.gain, 2.0);
        let h = o.halation.unwrap();
        assert_eq!(h.radius, 0.005);
        assert!((h.threshold - 1.0).abs() < 1e-6);
        e.halation.enabled = false;
        assert!(e.is_off() && e.options(0.0).is_none());
    }

    /// An effect switched off is its Amount at zero: the others act as
    /// they would with its Amount at zero, and all off is no op.
    #[test]
    fn an_effect_off_is_its_amount_at_zero() {
        let mut e = Effects::default();
        e.bloom.amount = 0.4;
        e.halation.amount = 0.3;
        e.diffusion.amount = 0.2;
        let mut zero = e;
        zero.halation.amount = 0.0;
        let mut off = e;
        off.halation.enabled = false;
        assert_eq!(off.options(1.5), zero.options(1.5));
        assert!(off.has_amount());
        // The gain is the bloom's or the halation's: with both off, the
        // diffusion alone carries none, as at their zeros.
        off.bloom.enabled = false;
        zero.bloom.amount = 0.0;
        assert_eq!(off.options(1.5), zero.options(1.5));
        assert_eq!(off.options(1.5).unwrap().gain, 1.0);
        off.diffusion.enabled = false;
        assert!(off.is_off() && off.options(1.5).is_none());
    }

    /// The Diffusion reads no threshold, so its step does not carry the
    /// exposure: an Exposure move leaves it, and what is before it, as
    /// it was.
    #[test]
    fn the_diffusion_alone_does_not_carry_the_exposure() {
        let mut e = Effects::default();
        e.diffusion.amount = 0.3;
        assert_eq!(e.options(0.0), e.options(2.5));
        assert_eq!(e.options(2.5).unwrap().gain, 1.0);
        e.bloom.amount = 0.2;
        assert_ne!(e.options(0.0), e.options(2.5));
    }

    /// A file's value past the panel's ends, or not a number, is held to
    /// them: the op never sees one it cannot take.
    #[test]
    fn a_files_value_is_held_to_the_ends() {
        let e = Effects {
            bloom: Bloom {
                amount: 3.0,
                radius: 1.0,
                threshold: f32::NAN,
                ..Default::default()
            },
            diffusion: Diffusion {
                amount: f32::INFINITY,
                radius: 0.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let o = e.options(0.0).unwrap();
        let b = o.bloom.unwrap();
        assert_eq!((b.amount, b.radius), (1.0, NARROW.1));
        assert_eq!(b.threshold, 2f32.powf(THRESHOLD.0));
        assert!(o.diffusion.is_none());
    }
}
