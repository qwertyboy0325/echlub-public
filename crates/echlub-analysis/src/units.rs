//! Pitch and level unit conversions.

/// MIDI note number (fractional) of a frequency; A4 = 440 Hz = 69.
pub fn hz_to_midi(hz: f64) -> f64 {
    69.0 + 12.0 * (hz / 440.0).log2()
}

/// Frequency of a (fractional) MIDI note number.
pub fn midi_to_hz(midi: f64) -> f64 {
    440.0 * 2f64.powf((midi - 69.0) / 12.0)
}

/// Signed distance in cents from `reference_hz` to `hz`.
pub fn cents(hz: f64, reference_hz: f64) -> f64 {
    1200.0 * (hz / reference_hz).log2()
}

/// Floor used for silence so levels stay finite.
pub const SILENCE_DB: f64 = -120.0;

/// RMS level in dBFS (full-scale sine peak = 1.0).
pub fn rms_db(samples: &[f32]) -> f64 {
    if samples.is_empty() {
        return SILENCE_DB;
    }
    let energy: f64 = samples.iter().map(|&s| (s as f64) * (s as f64)).sum();
    let rms = (energy / samples.len() as f64).sqrt();
    if rms <= 1e-6 {
        SILENCE_DB
    } else {
        20.0 * rms.log10()
    }
}

/// Linear amplitude of a dBFS level.
pub fn db_to_amp(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn midi_round_trip() {
        assert!((hz_to_midi(440.0) - 69.0).abs() < 1e-9);
        assert!((midi_to_hz(57.0) - 220.0).abs() < 1e-9);
        assert!((cents(440.0, 220.0) - 1200.0).abs() < 1e-9);
    }

    #[test]
    fn levels() {
        assert_eq!(rms_db(&[]), SILENCE_DB);
        assert_eq!(rms_db(&[0.0; 64]), SILENCE_DB);
        assert!((rms_db(&[1.0; 64])).abs() < 1e-9);
        assert!((rms_db(&[0.1; 64]) + 20.0).abs() < 1e-6);
    }
}
