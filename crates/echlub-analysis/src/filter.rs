//! Second-order filters.

use std::f64::consts::TAU;

/// Second-order filter (RBJ cookbook), transposed direct form II.
#[derive(Debug, Clone, Copy)]
pub struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
    z: [f64; 2],
}

impl Biquad {
    fn design(sr: f64, hz: f64, q: f64, kind: u8) -> Self {
        let w = TAU * hz.min(0.45 * sr) / sr;
        let (sin, cos) = w.sin_cos();
        let alpha = sin / (2.0 * q);
        let b = match kind {
            0 => [(1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0],
            1 => [(1.0 + cos) / 2.0, -(1.0 + cos), (1.0 + cos) / 2.0],
            _ => [alpha, 0.0, -alpha],
        };
        let a0 = 1.0 + alpha;
        Self {
            b: [b[0] / a0, b[1] / a0, b[2] / a0],
            a: [-2.0 * cos / a0, (1.0 - alpha) / a0],
            z: [0.0; 2],
        }
    }

    /// A filter from its coefficients, `y[n] = b0 x[n] + b1 x[n-1] +
    /// b2 x[n-2] - a1 y[n-1] - a2 y[n-2]` (`a0` already divided out).
    pub fn from_coefficients(b: [f64; 3], a: [f64; 2]) -> Self {
        Self { b, a, z: [0.0; 2] }
    }

    pub fn lowpass(sr: f64, hz: f64, q: f64) -> Self {
        Self::design(sr, hz, q, 0)
    }

    pub fn highpass(sr: f64, hz: f64, q: f64) -> Self {
        Self::design(sr, hz, q, 1)
    }

    pub fn bandpass(sr: f64, hz: f64, q: f64) -> Self {
        Self::design(sr, hz, q, 2)
    }

    pub fn run(&mut self, x: f64) -> f64 {
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}
