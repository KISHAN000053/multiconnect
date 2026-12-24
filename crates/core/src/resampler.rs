pub const TYPICAL_MAX_DRIFT_PPM: f64 = 300.0;
pub const HARD_MAX_DRIFT_PPM: f64 = 1000.0;

#[derive(Debug, Clone)]
pub struct DriftController {
    lpf_error_samples: f64,
    integral_ppm: f64,
    lpf_alpha: f64,
    kp_ppm_per_sample: f64,
    ki_ppm_per_sample: f64,
    max_ppm: f64,
}

impl DriftController {
    pub fn new(max_ppm: f64) -> Self {
        let clamped_max = max_ppm.clamp(1.0, HARD_MAX_DRIFT_PPM);
        Self {
            lpf_error_samples: 0.0,
            integral_ppm: 0.0,
            lpf_alpha: 0.08,
            kp_ppm_per_sample: 0.45,
            ki_ppm_per_sample: 0.02,
            max_ppm: clamped_max,
        }
    }

    pub fn reset(&mut self) {
        self.lpf_error_samples = 0.0;
        self.integral_ppm = 0.0;
    }

    /// Updates the PI+slope controller with current playout error (samples) and clock slope (ppm).
    /// Returns a bounded resampling ratio `1.0 + ppm * 1e-6`.
    pub fn update(&mut self, error_samples: f64, measured_slope_ppm: f64) -> f64 {
        if !error_samples.is_finite() || !measured_slope_ppm.is_finite() {
            return 1.0;
        }
        self.lpf_error_samples += self.lpf_alpha * (error_samples - self.lpf_error_samples);

        let p_term = self.kp_ppm_per_sample * self.lpf_error_samples;
        let ff_term = measured_slope_ppm.clamp(-self.max_ppm, self.max_ppm);
        let candidate_i = self.integral_ppm + self.ki_ppm_per_sample * self.lpf_error_samples;
        let unclamped = ff_term + p_term + candidate_i;

        // Anti-windup: freeze or clamp integrator when saturated.
        let saturated_high = unclamped > self.max_ppm && error_samples > 0.0;
        let saturated_low = unclamped < -self.max_ppm && error_samples < 0.0;
        if !saturated_high && !saturated_low {
            let i_limit = self.max_ppm * 0.5;
            self.integral_ppm = candidate_i.clamp(-i_limit, i_limit);
        }

        let ppm = (ff_term + p_term + self.integral_ppm).clamp(-self.max_ppm, self.max_ppm);
        1.0 + ppm * 1e-6
    }

    pub fn filtered_error_samples(&self) -> f64 {
        self.lpf_error_samples
    }
}

pub struct LinearDriftResampler {
    channels: usize,
    prev_frame: Vec<f32>,
    has_prev: bool,
    phase: f64,
}

impl LinearDriftResampler {
    pub fn new(channels: u8) -> Self {
        let ch = channels.max(1) as usize;
        Self {
            channels: ch,
            prev_frame: vec![0.0; ch],
            has_prev: false,
            phase: 0.0,
        }
    }

    pub fn reset(&mut self) {
        self.prev_frame.fill(0.0);
        self.has_prev = false;
        self.phase = 0.0;
    }

    /// Resamples `input` (interleaved frames) into `out` (appending, zero-alloc if pre-reserved).
    /// `ratio` > 1.0 consumes input slightly faster (speeds up); `ratio` < 1.0 slows down.
    pub fn process_block(&mut self, input: &[f32], ratio: f64, out: &mut Vec<f32>) {
        if input.is_empty() || !input.len().is_multiple_of(self.channels) {
            return;
        }
        let ratio = ratio.clamp(
            1.0 - HARD_MAX_DRIFT_PPM * 1e-6,
            1.0 + HARD_MAX_DRIFT_PPM * 1e-6,
        );
        let in_frames = input.len() / self.channels;
        if !self.has_prev {
            self.prev_frame.copy_from_slice(&input[..self.channels]);
            self.has_prev = true;
        }

        while self.phase < in_frames as f64 {
            let idx = self.phase.floor() as isize;
            let frac = (self.phase - idx as f64) as f32;
            for c in 0..self.channels {
                let s0 = if idx <= 0 {
                    self.prev_frame[c]
                } else {
                    input[(idx as usize - 1) * self.channels + c]
                };
                let s1 = input[(idx.max(0) as usize).min(in_frames - 1) * self.channels + c];
                out.push(s0 + (s1 - s0) * frac);
            }
            self.phase += ratio;
        }

        self.phase -= in_frames as f64;
        self.prev_frame
            .copy_from_slice(&input[(in_frames - 1) * self.channels..]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controller_clamps_to_limits_and_prevents_windup() {
        let mut ctrl = DriftController::new(TYPICAL_MAX_DRIFT_PPM);
        let mut ratio = 1.0;
        for _ in 0..500 {
            ratio = ctrl.update(10_000.0, 0.0);
        }
        let ppm = (ratio - 1.0) * 1e6;
        assert!((ppm - TYPICAL_MAX_DRIFT_PPM).abs() < 1e-6);

        // Error reverses: controller should recover without huge windup lag.
        let mut r_rev = ratio;
        for _ in 0..30 {
            r_rev = ctrl.update(-5_000.0, 0.0);
        }
        assert!(r_rev < ratio);
    }

    #[test]
    fn resampler_tracks_ratio_without_nan() {
        let mut resamp = LinearDriftResampler::new(2);
        let mut input = Vec::with_capacity(960);
        for i in 0..480 {
            let v = (i as f32 * 0.05).sin();
            input.push(v);
            input.push(-v);
        }
        let mut out = Vec::with_capacity(1000);
        resamp.process_block(&input, 1.0 + 300e-6, &mut out);
        assert!(!out.is_empty());
        assert!(out.iter().all(|s| s.is_finite()));
    }
}
