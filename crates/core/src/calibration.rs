use std::f32::consts::TAU;

pub const MIN_CONFIDENCE: f32 = 0.70;
pub const MIN_SNR_DB: f32 = 6.0;
pub const MAX_DELAY_NS: i64 = 100_000_000;
pub const MAX_CALIBRATION_PEAK: f32 = 0.5; // -6 dBFS level limit

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalibrationMark {
    Mark1,
    Mark2,
    Mark3,
    Mark4,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RejectionReason {
    LowConfidence,
    LowSnr,
    OutOfRange,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ConfidenceResult {
    Accepted { delay_ns: i64, confidence: f32 },
    Rejected(RejectionReason),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalibrationError {
    InvalidDuration,
    InvalidFrequencyRange,
    InvalidSampleRate,
}

pub fn evaluate_chirp_measurement(
    delay_ns: i64,
    confidence: f32,
    snr_db: f32,
) -> ConfidenceResult {
    if !(0..=MAX_DELAY_NS).contains(&delay_ns) {
        return ConfidenceResult::Rejected(RejectionReason::OutOfRange);
    }
    if !snr_db.is_finite() || snr_db < MIN_SNR_DB {
        return ConfidenceResult::Rejected(RejectionReason::LowSnr);
    }
    if !confidence.is_finite() || confidence < MIN_CONFIDENCE {
        return ConfidenceResult::Rejected(RejectionReason::LowConfidence);
    }
    ConfidenceResult::Accepted {
        delay_ns,
        confidence,
    }
}

/// Generates a level-limited logarithmic swept chirp (700-6500 Hz, 40-100 ms) with 5 ms fade.
pub fn generate_swept_chirp(
    sample_rate: u32,
    duration_ms: u32,
    f_start_hz: f32,
    f_end_hz: f32,
    peak_amplitude: f32,
) -> Result<Vec<f32>, CalibrationError> {
    if sample_rate == 0 {
        return Err(CalibrationError::InvalidSampleRate);
    }
    if !(40..=100).contains(&duration_ms) {
        return Err(CalibrationError::InvalidDuration);
    }
    if !(700.0..=6500.0).contains(&f_start_hz)
        || !(700.0..=6500.0).contains(&f_end_hz)
        || f_start_hz >= f_end_hz
    {
        return Err(CalibrationError::InvalidFrequencyRange);
    }

    let n = (sample_rate as usize * duration_ms as usize) / 1000;
    let total_sec = n as f32 / sample_rate as f32;
    let k = (f_end_hz / f_start_hz).ln();
    let amp = peak_amplitude.clamp(0.0, MAX_CALIBRATION_PEAK);
    let fade_samples = ((sample_rate as usize * 5) / 1000).max(1).min(n / 2);

    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let t = i as f32 / sample_rate as f32;
        let phase = TAU * f_start_hz * total_sec * (((f_end_hz / f_start_hz).powf(t / total_sec)) - 1.0) / k;
        let env = if i < fade_samples {
            i as f32 / fade_samples as f32
        } else if i >= n - fade_samples {
            (n - 1 - i) as f32 / fade_samples as f32
        } else {
            1.0
        };
        out.push(phase.sin() * amp * env);
    }
    Ok(out)
}

/// Generates a deterministic click/tone-burst fixture for audio-flash alignment checks.
pub fn generate_click_flash_fixture(
    sample_rate: u32,
    interval_ms: u32,
    count: usize,
    peak_amplitude: f32,
) -> Vec<f32> {
    if sample_rate == 0 || interval_ms == 0 || count == 0 {
        return Vec::new();
    }
    let step = (sample_rate as usize * interval_ms as usize) / 1000;
    let burst = ((sample_rate as usize) / 1000).max(1); // 1 ms burst
    let amp = peak_amplitude.clamp(0.0, MAX_CALIBRATION_PEAK);
    let mut out = vec![0.0_f32; step * count];
    for c in 0..count {
        let base = c * step;
        for i in 0..burst.min(step) {
            let phase = TAU * 2000.0 * (i as f32 / sample_rate as f32);
            out[base + i] = phase.sin() * amp;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chirp_evaluation_accepts_valid_and_rejects_low_quality() {
        assert_eq!(
            evaluate_chirp_measurement(12_000_000, 0.92, 18.0),
            ConfidenceResult::Accepted {
                delay_ns: 12_000_000,
                confidence: 0.92,
            }
        );
        assert_eq!(
            evaluate_chirp_measurement(12_000_000, 0.50, 18.0),
            ConfidenceResult::Rejected(RejectionReason::LowConfidence)
        );
        assert_eq!(
            evaluate_chirp_measurement(12_000_000, 0.92, 3.0),
            ConfidenceResult::Rejected(RejectionReason::LowSnr)
        );
        assert_eq!(
            evaluate_chirp_measurement(-1, 0.92, 18.0),
            ConfidenceResult::Rejected(RejectionReason::OutOfRange)
        );
    }

    #[test]
    fn swept_chirp_and_click_fixture_are_level_limited() {
        let chirp = generate_swept_chirp(48_000, 60, 700.0, 6500.0, 0.95).unwrap();
        assert_eq!(chirp.len(), 2880);
        let peak = chirp.iter().map(|s| s.abs()).fold(0.0_f32, f32::max);
        assert!(peak <= MAX_CALIBRATION_PEAK + 1e-6);

        assert_eq!(
            generate_swept_chirp(48_000, 20, 700.0, 6500.0, 0.3),
            Err(CalibrationError::InvalidDuration)
        );

        let clicks = generate_click_flash_fixture(48_000, 250, 4, 0.8);
        assert_eq!(clicks.len(), 48_000);
        let click_peak = clicks.iter().map(|s| s.abs()).fold(0.0_f32, f32::max);
        assert!(click_peak <= MAX_CALIBRATION_PEAK + 1e-6);
    }
}
