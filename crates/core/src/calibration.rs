use std::f32::consts::TAU;

use crate::mix::RoomSector;

pub const MIN_CONFIDENCE: f32 = 0.70;
pub const MIN_SNR_DB: f32 = 12.0;
pub const MAX_DELAY_NS: i64 = 100_000_000;
pub const MAX_CALIBRATION_PEAK: f32 = 0.5; // -6 dBFS level limit
pub const SPEED_OF_SOUND_MPS: f64 = 343.0;
pub const MAX_SCATTER_MS: f64 = 1.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalibrationMark {
    Centre,
    Left,
    Right,
    Forward,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RejectionReason {
    LowConfidence,
    LowSnr,
    Clipped,
    HighScatter,
    ImpossibleTravel,
    AmbiguousSector,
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

pub fn evaluate_chirp_measurement(delay_ns: i64, confidence: f32, snr_db: f32) -> ConfidenceResult {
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
        let phase =
            TAU * f_start_hz * total_sec * (((f_end_hz / f_start_hz).powf(t / total_sec)) - 1.0)
                / k;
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
    let burst = ((sample_rate as usize) / 1000).max(1);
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

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CorrelationPeak {
    pub lag_samples: usize,
    pub peak_norm: f32,
    pub second_peak_norm: f32,
    pub snr_db: f32,
    pub clipped: bool,
}

/// Matched normalized cross-correlation peak detector with secondary-reflection & SNR check.
pub fn correlate_chirp(
    reference: &[f32],
    recorded: &[f32],
    sample_rate: u32,
) -> Option<CorrelationPeak> {
    if reference.is_empty() || recorded.len() < reference.len() || sample_rate == 0 {
        return None;
    }
    let clipped = recorded.iter().any(|&s| !s.is_finite() || s.abs() >= 0.99);
    let ref_energy: f64 = reference.iter().map(|&x| (x as f64) * (x as f64)).sum();
    if ref_energy <= 1e-12 {
        return None;
    }

    let lags = recorded.len() - reference.len() + 1;
    let mut scores = Vec::with_capacity(lags);
    let mut best_lag = 0usize;
    let mut best_val = -1.0_f64;

    for lag in 0..lags {
        let win = &recorded[lag..lag + reference.len()];
        let mut dot = 0.0_f64;
        let mut win_e = 0.0_f64;
        for (&r, &w) in reference.iter().zip(win.iter()) {
            let rf = r as f64;
            let wf = w as f64;
            dot += rf * wf;
            win_e += wf * wf;
        }
        let norm = if win_e > 1e-12 {
            (dot / (ref_energy * win_e).sqrt()).clamp(-1.0, 1.0)
        } else {
            0.0
        };
        scores.push(norm);
        if norm > best_val {
            best_val = norm;
            best_lag = lag;
        }
    }

    // Secondary peak outside +/- 2 ms main lobe
    let lobe = ((sample_rate as usize * 2) / 1000).max(1);
    let mut second_val = 0.0_f64;
    for (lag, &sc) in scores.iter().enumerate() {
        if lag.abs_diff(best_lag) > lobe {
            second_val = second_val.max(sc);
        }
    }

    // Estimate SNR from signal energy inside peak window vs median/quietest half energy
    let sig_win = &recorded[best_lag..best_lag + reference.len()];
    let sig_rms = (sig_win
        .iter()
        .map(|&x| (x as f64) * (x as f64))
        .sum::<f64>()
        / reference.len() as f64)
        .sqrt();
    let mut noise_sq = 0.0_f64;
    let mut noise_n = 0usize;
    for (idx, &s) in recorded.iter().enumerate() {
        if idx < best_lag || idx >= best_lag + reference.len() {
            noise_sq += (s as f64) * (s as f64);
            noise_n += 1;
        }
    }
    let noise_rms = if noise_n > 0 {
        (noise_sq / noise_n as f64).sqrt().max(1e-6)
    } else {
        1e-6
    };
    let snr_db = (20.0 * (sig_rms / noise_rms).max(1e-6).log10()) as f32;

    Some(CorrelationPeak {
        lag_samples: best_lag,
        peak_norm: best_val as f32,
        second_peak_norm: second_val as f32,
        snr_db,
        clipped,
    })
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FourMarkTimes {
    pub centre_s: f64,
    pub left_s: f64,
    pub right_s: f64,
    pub forward_s: f64,
    pub snr_db: f32,
    pub clipped: bool,
    pub reflection_ratio: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PlacementOutcome {
    Assigned { sector: RoomSector, confidence: f32 },
    Uncertain(RejectionReason),
}

fn distance_2d(a: (f64, f64), b: (f64, f64)) -> f64 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

/// 4-mark arrival-time solver (`b_i + distance(pos_i, mark_j) / 343.0`) with centre bias subtraction.
pub fn solve_four_mark_placement(times: FourMarkTimes, mark_offset_m: f64) -> PlacementOutcome {
    if times.clipped {
        return PlacementOutcome::Uncertain(RejectionReason::Clipped);
    }
    if !times.snr_db.is_finite() || times.snr_db < MIN_SNR_DB {
        return PlacementOutcome::Uncertain(RejectionReason::LowSnr);
    }
    if times.reflection_ratio > 0.78 {
        return PlacementOutcome::Uncertain(RejectionReason::AmbiguousSector);
    }

    let dt_l = times.left_s - times.centre_s;
    let dt_r = times.right_s - times.centre_s;
    let dt_f = times.forward_s - times.centre_s;

    // Triangle inequality bound: |t(mark) - t(centre)| <= mark_offset_m / 343.0 + 0.5 ms tolerance
    let max_dt = mark_offset_m / SPEED_OF_SOUND_MPS + 0.0005;
    if dt_l.abs() > max_dt || dt_r.abs() > max_dt || dt_f.abs() > max_dt {
        return PlacementOutcome::Uncertain(RejectionReason::ImpossibleTravel);
    }

    let m_c = (0.0, 0.0);
    let m_l = (-mark_offset_m, 0.0);
    let m_r = (mark_offset_m, 0.0);
    let m_f = (0.0, mark_offset_m);

    let prototypes = [
        (RoomSector::FrontCenter, (0.0, 2.2)),
        (RoomSector::FrontLeft, (-1.8, 2.0)),
        (RoomSector::FrontRight, (1.8, 2.0)),
        (RoomSector::SurroundLeft, (-1.8, -1.6)),
        (RoomSector::SurroundRight, (1.8, -1.6)),
    ];

    let mut ranked: Vec<(RoomSector, f64)> = prototypes
        .iter()
        .map(|&(sector, pos)| {
            let dc = distance_2d(pos, m_c);
            let pl = (distance_2d(pos, m_l) - dc) / SPEED_OF_SOUND_MPS;
            let pr = (distance_2d(pos, m_r) - dc) / SPEED_OF_SOUND_MPS;
            let pf = (distance_2d(pos, m_f) - dc) / SPEED_OF_SOUND_MPS;
            let rms_err =
                (((dt_l - pl).powi(2) + (dt_r - pr).powi(2) + (dt_f - pf).powi(2)) / 3.0).sqrt();
            (sector, rms_err)
        })
        .collect();
    ranked.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap());

    let (best_sector, best_err_s) = ranked[0];
    let second_err_s = ranked[1].1;
    let best_err_ms = best_err_s * 1000.0;

    if best_err_ms > MAX_SCATTER_MS {
        return PlacementOutcome::Uncertain(RejectionReason::HighScatter);
    }
    if (second_err_s - best_err_s) * 1000.0 < 0.25 {
        return PlacementOutcome::Uncertain(RejectionReason::AmbiguousSector);
    }

    let conf = (1.0 - (best_err_ms / MAX_SCATTER_MS) * 0.3).clamp(0.0, 1.0) as f32;
    PlacementOutcome::Assigned {
        sector: best_sector,
        confidence: conf,
    }
}

/// Aligns relative seat delays (ns) for single-seat playback from centre-mark arrival times.
pub fn align_single_seat_delays_ns(centre_times_s: &[f64]) -> Vec<i64> {
    let min_t = centre_times_s.iter().copied().fold(f64::INFINITY, f64::min);
    if !min_t.is_finite() {
        return vec![0; centre_times_s.len()];
    }
    centre_times_s
        .iter()
        .map(|&t| (((t - min_t).max(0.0)) * 1e9).round() as i64)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestRng(u64);
    impl TestRng {
        fn next_f64(&mut self) -> f64 {
            let mut x = self.0;
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            self.0 = x;
            (x >> 11) as f64 / ((1u64 << 53) as f64)
        }
        fn signed(&mut self) -> f64 {
            self.next_f64() * 2.0 - 1.0
        }
    }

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

    #[test]
    fn matched_correlation_detects_exact_lag_and_clipping() {
        let chirp = generate_swept_chirp(48_000, 50, 700.0, 6500.0, 0.4).unwrap();
        let mut rec = vec![0.0_f32; 4800];
        let true_lag = 600;
        rec[true_lag..true_lag + chirp.len()].copy_from_slice(&chirp);

        let peak = correlate_chirp(&chirp, &rec, 48_000).unwrap();
        assert_eq!(peak.lag_samples, true_lag);
        assert!(peak.peak_norm > 0.99);
        assert!(peak.snr_db > 20.0);
        assert!(!peak.clipped);

        rec[10] = 1.0;
        assert!(correlate_chirp(&chirp, &rec, 48_000).unwrap().clipped);
    }

    #[test]
    fn randomized_30_placements_across_3_synthetic_rooms() {
        let mut rng = TestRng(1234567);
        let mark_offset_m = 0.6;
        let sectors = [
            (RoomSector::FrontCenter, (0.0, 2.2)),
            (RoomSector::FrontLeft, (-1.8, 2.0)),
            (RoomSector::FrontRight, (1.8, 2.0)),
            (RoomSector::SurroundLeft, (-1.8, -1.6)),
            (RoomSector::SurroundRight, (1.8, -1.6)),
        ];

        // Room 1: Quiet room (30 randomized placements) -> >= 90% accuracy on accepted
        let mut accepted = 0usize;
        let mut correct = 0usize;
        for i in 0..30 {
            let (expected_sec, base_pos) = sectors[i % sectors.len()];
            let pos = (
                base_pos.0 + rng.signed() * 0.25,
                base_pos.1 + rng.signed() * 0.25,
            );
            let bias = 0.12 + rng.next_f64() * 0.05;
            let mut jitter = || rng.signed() * 0.00015; // 0.15 ms jitter
            let times = FourMarkTimes {
                centre_s: bias + distance_2d(pos, (0.0, 0.0)) / SPEED_OF_SOUND_MPS + jitter(),
                left_s: bias
                    + distance_2d(pos, (-mark_offset_m, 0.0)) / SPEED_OF_SOUND_MPS
                    + jitter(),
                right_s: bias
                    + distance_2d(pos, (mark_offset_m, 0.0)) / SPEED_OF_SOUND_MPS
                    + jitter(),
                forward_s: bias
                    + distance_2d(pos, (0.0, mark_offset_m)) / SPEED_OF_SOUND_MPS
                    + jitter(),
                snr_db: 24.0,
                clipped: false,
                reflection_ratio: 0.2,
            };
            if let PlacementOutcome::Assigned { sector, confidence } =
                solve_four_mark_placement(times, mark_offset_m)
            {
                assert!(confidence >= MIN_CONFIDENCE);
                accepted += 1;
                if sector == expected_sec {
                    correct += 1;
                }
            }
        }
        assert!(accepted >= 27);
        assert!((correct as f64 / accepted as f64) >= 0.90);

        // Room 2: Fan noise (SNR < 12 dB) -> safe rejection
        let noisy = FourMarkTimes {
            centre_s: 0.1,
            left_s: 0.101,
            right_s: 0.099,
            forward_s: 0.0985,
            snr_db: 8.5,
            clipped: false,
            reflection_ratio: 0.2,
        };
        assert_eq!(
            solve_four_mark_placement(noisy, mark_offset_m),
            PlacementOutcome::Uncertain(RejectionReason::LowSnr)
        );

        // Room 3: Mirror reflection (high secondary peak) -> safe rejection
        let mirror = FourMarkTimes {
            centre_s: 0.1,
            left_s: 0.101,
            right_s: 0.099,
            forward_s: 0.0985,
            snr_db: 20.0,
            clipped: false,
            reflection_ratio: 0.85,
        };
        assert_eq!(
            solve_four_mark_placement(mirror, mark_offset_m),
            PlacementOutcome::Uncertain(RejectionReason::AmbiguousSector)
        );

        // Single-seat delay alignment check
        let delays = align_single_seat_delays_ns(&[0.015, 0.010, 0.022]);
        assert_eq!(delays, vec![5_000_000, 0, 12_000_000]);
    }
}
