/// -1.0 dBFS true-peak headroom ceiling.
pub const HEADROOM_CEILING: f32 = 0.891_250_9;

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

/// Sanitizes non-finite samples and scales the block down if peak exceeds `ceiling`.
pub fn apply_headroom(samples: &mut [f32], ceiling: f32) {
    let mut peak = 0.0_f32;
    for s in samples.iter_mut() {
        if !s.is_finite() {
            *s = 0.0;
        } else {
            peak = peak.max(s.abs());
        }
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
    fn role_gains_map_mono_and_stereo() {
        assert_eq!(
            MixGains::for_role(ChannelRole::StereoLeft),
            MixGains {
                left: 1.0,
                right: 0.0
            }
        );
        assert_eq!(
            MixGains::for_role(ChannelRole::Mono),
            MixGains {
                left: 0.5,
                right: 0.5
            }
        );
    }

    #[test]
    fn headroom_limits_peak_and_zeroes_non_finite() {
        let mut buf = [0.5, 1.5, f32::NAN, -0.75];
        apply_headroom(&mut buf, HEADROOM_CEILING);
        assert_eq!(buf[2], 0.0);
        let max_abs = buf.iter().map(|s| s.abs()).fold(0.0_f32, f32::max);
        assert!((max_abs - HEADROOM_CEILING).abs() < 1e-6);
    }
}
