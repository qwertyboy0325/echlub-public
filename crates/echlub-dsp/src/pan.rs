//! Pan laws: how a track's pan (-1 left .. 1 right) becomes a pair of
//! gains. One law per project ([`PanLaw`]); the shape and the level at the
//! centre are what differ between DAWs.
//!
//! Every law takes `pan` clamped to -1..=1 and returns `(left, right)`
//! linear gains. Pure and allocation-free (it is called per block, and per
//! sample for an automated pan on the audio thread).

use crate::pan_gains;

/// The law that turns a track's pan into left and right gains.
///
/// With `p` the pan (-1..=1) and `a = (p + 1) * pi / 4`:
///
/// | law | left | right | centre | hard left / right |
/// |---|---|---|---|---|
/// | [`ConstantPower3`](PanLaw::ConstantPower3) (default) | `cos a` | `sin a` | -3.01 dB per side | near 1 (0 dB), far 0 |
/// | [`ConstantPower0`](PanLaw::ConstantPower0) | `sqrt(2) cos a` | `sqrt(2) sin a` | 0 dB | near `sqrt(2)` (+3.01 dB), far 0 |
/// | [`Linear6`](PanLaw::Linear6) | `(1 - p) / 2` | `(1 + p) / 2` | -6.02 dB per side | near 1, far 0 |
/// | [`Balance0`](PanLaw::Balance0) | `1 - max(p, 0)` | `1 + min(p, 0)` | 0 dB | near 1, far 0 |
///
/// The first three keep `left + right` power (the first two) or amplitude
/// (the third) while the pan moves; `Balance0` only turns the far side
/// down, as a balance control does (and as the engine's group tracks do
/// whatever the law).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PanLaw {
    /// Constant power, each side -3.01 dB at the centre. The law every
    /// project was mixed with before the setting existed.
    #[default]
    ConstantPower3,
    /// The constant-power shape scaled so the centre is 0 dB (the near side
    /// is +3.01 dB at a hard pan). What FL Studio does, as far as one
    /// project measured it (`docs/guides/pan-laws.md`).
    ConstantPower0,
    /// Linear in amplitude, -6.02 dB per side at the centre.
    Linear6,
    /// 0 dB at the centre, the far side turned down linearly, the near side
    /// at unity.
    Balance0,
}

impl PanLaw {
    /// Every law, in the order a menu lists them (the default first).
    pub const ALL: [PanLaw; 4] = [PanLaw::ConstantPower3, PanLaw::ConstantPower0, PanLaw::Linear6, PanLaw::Balance0];

    /// The `(left, right)` gains for `pan` (clamped to -1..=1).
    #[inline]
    pub fn gains(self, pan: f32) -> (f32, f32) {
        match self {
            // The function every project used before laws existed: the
            // default stays bit for bit what it was.
            PanLaw::ConstantPower3 => pan_gains(pan),
            PanLaw::ConstantPower0 => {
                let (l, r) = pan_gains(pan);
                (l * std::f32::consts::SQRT_2, r * std::f32::consts::SQRT_2)
            }
            PanLaw::Linear6 => {
                let p = pan.clamp(-1.0, 1.0);
                ((1.0 - p) * 0.5, (1.0 + p) * 0.5)
            }
            PanLaw::Balance0 => balance(pan),
        }
    }

    /// The gain of one side at the centre, linear (what a centred mono
    /// source is multiplied by on each side).
    #[inline]
    pub fn centre_gain(self) -> f32 {
        self.gains(0.0).0
    }

    /// The name a file or a recipe uses.
    pub fn name(self) -> &'static str {
        match self {
            PanLaw::ConstantPower3 => "constant_power_3",
            PanLaw::ConstantPower0 => "constant_power_0",
            PanLaw::Linear6 => "linear_6",
            PanLaw::Balance0 => "balance_0",
        }
    }

    /// The law of `name` (see [`PanLaw::name`]); `None` for any other text.
    pub fn from_name(name: &str) -> Option<PanLaw> {
        PanLaw::ALL.into_iter().find(|l| l.name() == name)
    }

    /// Whether this is the default law (the one that is not written to a file).
    pub fn is_default(&self) -> bool {
        *self == PanLaw::default()
    }
}

/// A balance: centred, both sides exactly 1; towards one side the other is
/// turned down linearly to 0 at the hard pan, the near side stays 1.
#[inline]
pub fn balance(pan: f32) -> (f32, f32) {
    let p = pan.clamp(-1.0, 1.0);
    (if p > 0.0 { 1.0 - p } else { 1.0 }, if p < 0.0 { 1.0 + p } else { 1.0 })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db(g: f32) -> f64 {
        20.0 * crate::math::log10(g as f64)
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-6
    }

    #[test]
    fn the_default_is_the_old_law_bit_for_bit() {
        assert_eq!(PanLaw::default(), PanLaw::ConstantPower3);
        for i in -20..=20 {
            let p = i as f32 / 20.0;
            let (a, b) = (PanLaw::ConstantPower3.gains(p), pan_gains(p));
            assert_eq!((a.0.to_bits(), a.1.to_bits()), (b.0.to_bits(), b.1.to_bits()), "pan {p}");
        }
    }

    #[test]
    fn constant_power_3_at_the_centre_both_hard_pans_and_half() {
        let l = PanLaw::ConstantPower3;
        let (a, b) = l.gains(0.0);
        assert!((db(a) + 3.0103).abs() < 1e-3 && (db(b) + 3.0103).abs() < 1e-3, "{a} {b}");
        let (a, b) = l.gains(-1.0);
        assert!(close(a, 1.0) && close(b, 0.0));
        let (a, b) = l.gains(1.0);
        assert!(close(a, 0.0) && close(b, 1.0));
        // cos(3pi/8), sin(3pi/8)
        let (a, b) = l.gains(0.5);
        assert!(close(a, 0.382_683_43) && close(b, 0.923_879_5), "{a} {b}");
        let (a, b) = l.gains(-0.5);
        assert!(close(a, 0.923_879_5) && close(b, 0.382_683_43), "{a} {b}");
    }

    #[test]
    fn constant_power_0_is_the_same_shape_with_a_unity_centre() {
        let l = PanLaw::ConstantPower0;
        let (a, b) = l.gains(0.0);
        assert!(db(a).abs() < 1e-4 && db(b).abs() < 1e-4, "centre {a} {b}");
        let (a, b) = l.gains(-1.0);
        assert!(close(a, std::f32::consts::SQRT_2) && close(b, 0.0), "{a} {b}");
        assert!((db(a) - 3.0103).abs() < 1e-3);
        let (a, b) = l.gains(1.0);
        assert!(close(a, 0.0) && close(b, std::f32::consts::SQRT_2));
        let (a, b) = l.gains(0.5);
        assert!(close(a, 0.382_683_43 * std::f32::consts::SQRT_2) && close(b, 0.923_879_5 * std::f32::consts::SQRT_2), "{a} {b}");
        // The shape is the default's: the ratio of the sides is the same.
        let (d0, d1) = PanLaw::ConstantPower3.gains(0.5);
        let (e0, e1) = l.gains(0.5);
        assert!(((d1 / d0) - (e1 / e0)).abs() < 1e-5);
        // Power: l^2 + r^2 is 2 everywhere.
        for i in -10..=10 {
            let (a, b) = l.gains(i as f32 / 10.0);
            assert!((a * a + b * b - 2.0).abs() < 1e-5);
        }
    }

    #[test]
    fn linear_6_is_linear_with_a_minus_6_centre() {
        let l = PanLaw::Linear6;
        let (a, b) = l.gains(0.0);
        assert!((db(a) + 6.0206).abs() < 1e-3 && a == b, "{a} {b}");
        assert_eq!(l.gains(-1.0), (1.0, 0.0));
        assert_eq!(l.gains(1.0), (0.0, 1.0));
        assert_eq!(l.gains(0.5), (0.25, 0.75));
        assert_eq!(l.gains(-0.5), (0.75, 0.25));
        for i in -10..=10 {
            let (a, b) = l.gains(i as f32 / 10.0);
            assert!((a + b - 1.0).abs() < 1e-6, "linear: the amplitudes add to 1");
        }
    }

    #[test]
    fn balance_0_is_unity_at_the_centre_and_turns_the_far_side_down() {
        let l = PanLaw::Balance0;
        assert_eq!(l.gains(0.0), (1.0, 1.0));
        assert_eq!(l.gains(-1.0), (1.0, 0.0));
        assert_eq!(l.gains(1.0), (0.0, 1.0));
        assert_eq!(l.gains(0.5), (0.5, 1.0));
        assert_eq!(l.gains(-0.5), (1.0, 0.5));
        assert_eq!(l.gains(0.5), balance(0.5));
    }

    #[test]
    fn pan_beyond_the_range_is_the_hard_pan() {
        for l in PanLaw::ALL {
            assert_eq!(l.gains(7.0).0.to_bits(), l.gains(1.0).0.to_bits());
            assert_eq!(l.gains(-7.0).1.to_bits(), l.gains(-1.0).1.to_bits());
        }
    }

    #[test]
    fn names_round_trip_and_unknown_ones_are_refused() {
        for l in PanLaw::ALL {
            assert_eq!(PanLaw::from_name(l.name()), Some(l));
        }
        assert_eq!(PanLaw::from_name("fl"), None);
        assert_eq!(PanLaw::from_name(""), None);
        assert!(PanLaw::ConstantPower3.is_default() && !PanLaw::Linear6.is_default());
    }

    #[test]
    fn centre_gains() {
        assert!(close(PanLaw::ConstantPower3.centre_gain(), std::f32::consts::FRAC_1_SQRT_2));
        assert!(close(PanLaw::ConstantPower0.centre_gain(), 1.0));
        assert_eq!(PanLaw::Linear6.centre_gain(), 0.5);
        assert_eq!(PanLaw::Balance0.centre_gain(), 1.0);
    }
}
