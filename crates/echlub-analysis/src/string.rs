//! A string's tension from how it rings.
//!
//! An ideal flexible string of length `L` and mass per length `mu` under
//! tension `T` has the fundamental `f0 = sqrt(T / mu) / (2 L)`, so
//! `T = 4 L^2 f0^2 mu`. A real wire is stiff: its partials run sharp
//! (inharmonicity `B`, see [`crate::partials`]) and, when its ends are
//! clamped rather than pinned, every partial is raised by a further factor
//! (Fletcher 1964)
//!
//! ```text
//! f_n = n f0 sqrt(1 + B n^2) (1 + 2 sqrt(B) / pi + 4 B / pi^2)
//! ```
//!
//! Since a relative error in `f0` doubles in `T`, these corrections matter:
//! for a 2 mm steel spoke at about 1000 N, `B` is near 0.018 and the
//! clamped factor alone is about 9 % in frequency, 18 % in tension. Real
//! ends (a nipple in a rim, a head in a hub flange, spokes touching where
//! they cross) are neither ideally pinned nor ideally clamped, and the
//! length that vibrates is a measurement choice: calibrate against a
//! tension meter before trusting absolute numbers.

use std::f64::consts::PI;

/// Standard gravity, for kilograms-force.
pub const G: f64 = 9.806_65;
/// Density of carbon steel, kg/m^3.
pub const STEEL_DENSITY: f64 = 7850.0;
/// Density of austenitic stainless steel (most spokes), kg/m^3.
pub const STAINLESS_DENSITY: f64 = 7930.0;
/// Young's modulus of steel, Pa (stainless is a little lower, ~193 GPa).
pub const STEEL_YOUNGS_MODULUS: f64 = 200e9;

/// How the string's ends are held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ends {
    /// Free to turn at the ends (the textbook string).
    Pinned,
    /// Held straight at the ends.
    Clamped,
}

/// Mass per length of a solid round wire, kg/m.
pub fn mass_per_length(diameter_m: f64, density_kg_m3: f64) -> f64 {
    density_kg_m3 * PI * diameter_m * diameter_m / 4.0
}

/// Tension (N) of an ideal flexible string with fundamental `f0_hz`.
pub fn tension(length_m: f64, mass_per_length_kg_m: f64, f0_hz: f64) -> f64 {
    4.0 * length_m * length_m * f0_hz * f0_hz * mass_per_length_kg_m
}

/// The flexible-string fundamental from a fitted stiff series
/// ([`crate::partials::Report::f0_hz`] and its `B`): unchanged for pinned
/// ends; for clamped ends the factor above is taken out.
pub fn flexible_f0(fitted_f0_hz: f64, inharmonicity: f64, ends: Ends) -> f64 {
    match ends {
        Ends::Pinned => fitted_f0_hz,
        Ends::Clamped => {
            let b = inharmonicity.max(0.0);
            fitted_f0_hz / (1.0 + 2.0 * b.sqrt() / PI + 4.0 * b / (PI * PI))
        }
    }
}

/// The inharmonicity a solid round wire should show:
/// `B = pi^3 E d^4 / (64 T L^2)`.
pub fn expected_inharmonicity(
    youngs_modulus_pa: f64,
    diameter_m: f64,
    tension_n: f64,
    length_m: f64,
) -> f64 {
    PI.powi(3) * youngs_modulus_pa * diameter_m.powi(4) / (64.0 * tension_n * length_m * length_m)
}

/// Young's modulus implied by a measured `B` (the inverse of
/// [`expected_inharmonicity`]): a cross-check of the length, diameter and
/// end model. Far from the material's value means one of them is off.
pub fn implied_youngs_modulus(
    inharmonicity: f64,
    diameter_m: f64,
    tension_n: f64,
    length_m: f64,
) -> f64 {
    64.0 * inharmonicity * tension_n * length_m * length_m / (PI.powi(3) * diameter_m.powi(4))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spoke_round_trip() {
        let (l, d, t) = (0.29, 0.002, 1000.0);
        let mu = mass_per_length(d, STAINLESS_DENSITY);
        let f0 = (t / mu).sqrt() / (2.0 * l);
        assert!((tension(l, mu, f0) - t).abs() < 1e-9);
        let b = expected_inharmonicity(STEEL_YOUNGS_MODULUS, d, t, l);
        assert!((0.015..0.022).contains(&b), "B {b}");
        assert!((implied_youngs_modulus(b, d, t, l) - STEEL_YOUNGS_MODULUS).abs() < 1.0);
        let raised = f0 * (1.0 + 2.0 * b.sqrt() / PI + 4.0 * b / (PI * PI));
        assert!((flexible_f0(raised, b, Ends::Clamped) - f0).abs() < 1e-9);
        assert_eq!(flexible_f0(raised, b, Ends::Pinned), raised);
    }
}
