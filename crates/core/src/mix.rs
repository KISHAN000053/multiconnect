/// -1.0 dBFS / -1.0 dBTP headroom ceiling (`10^(-1/20)`).
pub const HEADROOM_CEILING: f32 = 0.891_250_9;
pub const ROLE_CROSSFADE_FRAMES_48K: usize = 7_200; // 150 ms at 48 kHz

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelRole {
    Mono,
    StereoLeft,
    StereoRight,
    Center,
    Subwoofer,
    SurroundLeft,
    SurroundRight,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MixGains {
    pub left: f32,
    pub right: f32,
}

impl MixGains {
    pub fn for_role(role: ChannelRole) -> Self {
        match role {
            ChannelRole::Mono | ChannelRole::Center | ChannelRole::Subwoofer => Self {
                left: 0.5,
                right: 0.5,
            },
            ChannelRole::StereoLeft | ChannelRole::SurroundLeft => Self {
                left: 1.0,
                right: 0.0,
            },
            ChannelRole::StereoRight | ChannelRole::SurroundRight => Self {
                left: 0.0,
                right: 1.0,
            },
        }
    }
}

/// 150 ms linear crossfade between channel roles.
pub struct RoleCrossfader {
    current: MixGains,
    target: MixGains,
    fade_total: usize,
    fade_pos: usize,
}

impl RoleCrossfader {
    pub fn new(initial: ChannelRole) -> Self {
        let g = MixGains::for_role(initial);
        Self {
            current: g,
            target: g,
            fade_total: ROLE_CROSSFADE_FRAMES_48K,
            fade_pos: ROLE_CROSSFADE_FRAMES_48K,
        }
    }

    pub fn set_role(&mut self, next: ChannelRole) {
        self.current = self.active_gains();
        self.target = MixGains::for_role(next);
        self.fade_pos = 0;
    }

    pub fn active_gains(&self) -> MixGains {
        if self.fade_pos >= self.fade_total {
            return self.target;
        }
        let t = self.fade_pos as f32 / self.fade_total as f32;
        MixGains {
            left: self.current.left + (self.target.left - self.current.left) * t,
            right: self.current.right + (self.target.right - self.current.right) * t,
        }
    }

    pub fn mix_stereo_frame(&mut self, in_l: f32, in_r: f32) -> f32 {
        let g = self.active_gains();
        if self.fade_pos < self.fade_total {
            self.fade_pos += 1;
        }
        in_l * g.left + in_r * g.right
    }
}

/// Sanitizes non-finite samples and scales down if 4x-interpolated true-peak exceeds `ceiling`.
pub fn apply_headroom(samples: &mut [f32], ceiling: f32) {
    let mut peak = 0.0_f32;
    let mut prev = 0.0_f32;
    for s in samples.iter_mut() {
        if !s.is_finite() {
            *s = 0.0;
        }
        let cur = *s;
        peak = peak.max(cur.abs());
        // 4x linear inter-sample true-peak check
        for k in 1..4 {
            let t = k as f32 * 0.25;
            peak = peak.max((prev + (cur - prev) * t).abs());
        }
        prev = cur;
    }
    if ceiling > 0.0 && peak > ceiling {
        let scale = ceiling / peak;
        for s in samples.iter_mut() {
            *s *= scale;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn role_gains_and_crossfade_complete_in_150ms() {
        let mut xf = RoleCrossfader::new(ChannelRole::StereoLeft);
        assert_eq!(xf.active_gains(), MixGains { left: 1.0, right: 0.0 });

        xf.set_role(ChannelRole::StereoRight);
        // Midpoint check
        for _ in 0..(ROLE_CROSSFADE_FRAMES_48K / 2) {
            xf.mix_stereo_frame(1.0, 1.0);
        }
        let mid = xf.active_gains();
        assert!((mid.left - 0.5).abs() < 0.01);
        assert!((mid.right - 0.5).abs() < 0.01);

        // Finish remaining frames
        for _ in 0..(ROLE_CROSSFADE_FRAMES_48K / 2) {
            xf.mix_stereo_frame(1.0, 1.0);
        }
        assert_eq!(xf.active_gains(), MixGains { left: 0.0, right: 1.0 });
    }

    #[test]
    fn headroom_limits_peak_and_zeroes_non_finite() {
        let mut buf = [0.5, 1.5, f32::NAN, -0.75];
        apply_headroom(&mut buf, HEADROOM_CEILING);
        assert_eq!(buf[2], 0.0);
        let max_abs = buf.iter().map(|s| s.abs()).fold(0.0_f32, f32::max);
        assert!(max_abs <= HEADROOM_CEILING + 1e-6);
    }
}
