/// Default normalized cross-correlation threshold above which a capture-to-output
/// routing cycle is declared.
pub const DEFAULT_CORRELATION_THRESHOLD: f32 = 0.65;

/// Result of inspecting captured audio against the emitted probe signal.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LoopCheckResult {
    /// No routing cycle detected; capture may continue unmuted.
    Clear { peak_correlation: f32 },
    /// Routing cycle detected; capture guard has failed closed (muted).
    CycleDetected {
        lag_samples: usize,
        peak_correlation: f32,
    },
    /// Guard was already latched muted from a prior cycle detection.
    AlreadyMuted,
}

/// Fail-closed capture-loop detector that cross-correlates a deterministic probe
/// against captured input and mutes capture immediately on routing cycles.
#[derive(Debug, Clone)]
pub struct LoopGuard {
    probe: Vec<f32>,
    correlation_threshold: f32,
    muted: bool,
}

impl LoopGuard {
    /// Creates a new [`LoopGuard`] with a deterministic pseudo-random probe of `probe_len`
    /// samples and the given normalized cross-correlation threshold in `(0.0, 1.0]`.
    pub fn new(probe_len: usize, correlation_threshold: f32) -> Self {
        let probe = Self::generate_probe(probe_len.max(16));
        Self {
            probe,
            correlation_threshold: correlation_threshold.clamp(0.05, 1.0),
            muted: false,
        }
    }

    /// Generates a deterministic zero-mean, unit-amplitude-bounded probe sequence using
    /// a 32-bit Galois LFSR.
    pub fn generate_probe(len: usize) -> Vec<f32> {
        let mut lfsr: u32 = 0xACE1_2026;
        let mut out = Vec::with_capacity(len);
        for _ in 0..len {
            let lsb = lfsr & 1;
            lfsr >>= 1;
            if lsb != 0 {
                lfsr ^= 0xB400_0001;
            }
            let sample = if (lfsr & 1) == 0 { 0.25 } else { -0.25 };
            out.push(sample);
        }
        out
    }

    /// Returns the probe signal to inject during routing verification.
    pub fn probe_samples(&self) -> &[f32] {
        &self.probe
    }

    /// Returns `true` if the guard has failed closed (muted) due to a routing cycle.
    pub fn is_muted(&self) -> bool {
        self.muted
    }

    /// Resets the latched mute state after the user or host changes audio routing.
    pub fn reset(&mut self) {
        self.muted = false;
    }

    /// Cross-correlates `self.probe` against `captured_mono` across all valid lags.
    ///
    /// If normalized correlation reaches or exceeds `correlation_threshold`, latches
    /// `self.muted = true` (fail-closed) and returns [`LoopCheckResult::CycleDetected`].
    pub fn check_captured(&mut self, captured_mono: &[f32]) -> LoopCheckResult {
        if self.muted {
            return LoopCheckResult::AlreadyMuted;
        }
        let n = self.probe.len();
        if captured_mono.len() < n {
            return LoopCheckResult::Clear {
                peak_correlation: 0.0,
            };
        }

        let probe_energy: f64 = self.probe.iter().map(|&s| (s as f64) * (s as f64)).sum();
        if probe_energy <= f64::EPSILON {
            return LoopCheckResult::Clear {
                peak_correlation: 0.0,
            };
        }

        let mut best_corr: f32 = 0.0;
        let mut best_lag: usize = 0;

        for lag in 0..=(captured_mono.len() - n) {
            let window = &captured_mono[lag..lag + n];
            let mut dot: f64 = 0.0;
            let mut win_energy: f64 = 0.0;
            for (&p, &c) in self.probe.iter().zip(window.iter()) {
                let pf = p as f64;
                let cf = c as f64;
                dot += pf * cf;
                win_energy += cf * cf;
            }
            let denom = (probe_energy * win_energy).sqrt();
            if denom > 1e-9 {
                let corr = (dot / denom) as f32;
                if corr > best_corr {
                    best_corr = corr;
                    best_lag = lag;
                }
            }
        }

        if best_corr >= self.correlation_threshold {
            self.muted = true;
            LoopCheckResult::CycleDetected {
                lag_samples: best_lag,
                peak_correlation: best_corr,
            }
        } else {
            LoopCheckResult::Clear {
                peak_correlation: best_corr,
            }
        }
    }
}

impl Default for LoopGuard {
    fn default() -> Self {
        Self::new(480, DEFAULT_CORRELATION_THRESHOLD)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_delayed_attenuated_routing_cycle_and_fails_closed() {
        let mut guard = LoopGuard::new(256, DEFAULT_CORRELATION_THRESHOLD);
        let mut captured = vec![0.0_f32; 128];
        for &s in guard.probe_samples() {
            captured.push(s * 0.4);
        }
        captured.extend(std::iter::repeat_n(0.0_f32, 64));

        let res = guard.check_captured(&captured);
        assert!(matches!(
            res,
            LoopCheckResult::CycleDetected {
                lag_samples: 128,
                ..
            }
        ));
        assert!(guard.is_muted());

        // Subsequent checks stay fail-closed muted until explicitly reset.
        assert_eq!(
            guard.check_captured(&vec![0.0; 512]),
            LoopCheckResult::AlreadyMuted
        );
        guard.reset();
        assert!(!guard.is_muted());
    }

    #[test]
    fn silence_and_uncorrelated_audio_stay_clear() {
        let mut guard = LoopGuard::new(256, DEFAULT_CORRELATION_THRESHOLD);
        assert_eq!(
            guard.check_captured(&vec![0.0; 512]),
            LoopCheckResult::Clear {
                peak_correlation: 0.0
            }
        );
        assert!(!guard.is_muted());

        let sine: Vec<f32> = (0..512).map(|i| ((i as f32) * 0.1).sin() * 0.5).collect();
        let res = guard.check_captured(&sine);
        assert!(matches!(res, LoopCheckResult::Clear { .. }));
        assert!(!guard.is_muted());
    }
}
