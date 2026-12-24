use std::f32::consts::FRAC_1_SQRT_2;

/// -1.0 dBFS / -1.0 dBTP headroom ceiling (`10^(-1/20)`).
pub const HEADROOM_CEILING: f32 = 0.891_250_9;
pub const ROLE_CROSSFADE_FRAMES_48K: usize = 7_200; // 150 ms at 48 kHz
pub const STABILITY_HOLD_MS: u64 = 3_000;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RoomSector {
    FrontCenter,
    FrontLeft,
    FrontRight,
    SurroundLeft,
    SurroundRight,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssignedRole {
    FullStereo,
    FrontCenter,
    FrontLeft,
    FrontRight,
    SurroundLeft,
    SurroundRight,
    Standby,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpeakerCapabilities {
    pub id: u32,
    pub sector: RoomSector,
    pub is_host: bool,
    pub is_phone: bool,
    pub has_bass_extension: bool,
    pub quality_score: u16,
    pub online: bool,
    pub stable_since_ms: u64,
}

/// 6-channel canonical input frame `[FL, FR, C, LFE, SL, SR]`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SurroundFrame6 {
    pub fl: f32,
    pub fr: f32,
    pub c: f32,
    pub lfe: f32,
    pub sl: f32,
    pub sr: f32,
}

/// Per-speaker 6-channel downmix matrix.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SpeakerMixMatrix {
    pub fl: f32,
    pub fr: f32,
    pub c: f32,
    pub lfe: f32,
    pub sl: f32,
    pub sr: f32,
    /// Conservative decorrelated ambience weight `(FL - FR)` for stereo-to-surround upmix.
    pub stereo_ambience_diff: f32,
}

impl SpeakerMixMatrix {
    pub fn render(&self, f: SurroundFrame6) -> f32 {
        f.fl * self.fl
            + f.fr * self.fr
            + f.c * self.c
            + f.lfe * self.lfe
            + f.sl * self.sl
            + f.sr * self.sr
            + (f.fl - f.fr) * self.stereo_ambience_diff
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SpeakerAssignment {
    pub id: u32,
    pub role: AssignedRole,
    pub matrix: SpeakerMixMatrix,
}

pub struct RoomRoleSolver;

impl RoomRoleSolver {
    /// Solves speaker roles and downmix matrices for discrete 5.1/7.1 or stereo sources.
    pub fn solve(
        speakers: &[SpeakerCapabilities],
        now_ms: u64,
        discrete_surround: bool,
    ) -> Vec<SpeakerAssignment> {
        let eligible: Vec<&SpeakerCapabilities> = speakers
            .iter()
            .filter(|s| {
                s.online
                    && (s.is_host || now_ms.saturating_sub(s.stable_since_ms) >= STABILITY_HOLD_MS)
            })
            .collect();

        // Pick strongest primary per sector; others in the same sector become Standby.
        let mut best_in_sector: [(RoomSector, Option<&SpeakerCapabilities>); 5] = [
            (RoomSector::FrontCenter, None),
            (RoomSector::FrontLeft, None),
            (RoomSector::FrontRight, None),
            (RoomSector::SurroundLeft, None),
            (RoomSector::SurroundRight, None),
        ];

        for &sp in &eligible {
            for (sec, slot) in &mut best_in_sector {
                if *sec == sp.sector {
                    let replace = match slot {
                        None => true,
                        Some(cur) => {
                            (sp.quality_score, sp.is_host) > (cur.quality_score, cur.is_host)
                        }
                    };
                    if replace {
                        *slot = Some(sp);
                    }
                }
            }
        }

        let has_fc = best_in_sector[0].1.is_some();
        let has_fl = best_in_sector[1].1.is_some();
        let has_fr = best_in_sector[2].1.is_some();
        let has_sl = best_in_sector[3].1.is_some();
        let has_sr = best_in_sector[4].1.is_some();

        let active_count = [has_fc, has_fl, has_fr, has_sl, has_sr]
            .into_iter()
            .filter(|&b| b)
            .count();

        let mut out = Vec::with_capacity(speakers.len());
        for sp in speakers {
            let is_sector_winner = best_in_sector
                .iter()
                .any(|(sec, slot)| *sec == sp.sector && slot.map(|w| w.id) == Some(sp.id));

            if !sp.online || !is_sector_winner {
                out.push(SpeakerAssignment {
                    id: sp.id,
                    role: AssignedRole::Standby,
                    matrix: SpeakerMixMatrix::default(),
                });
                continue;
            }

            let lfe_gain = if !sp.is_phone && sp.has_bass_extension {
                0.5
            } else {
                0.0
            };

            let (role, mut matrix) = if active_count == 1 {
                // Host-only or single active speaker: full mono/stereo fold.
                (
                    AssignedRole::FullStereo,
                    SpeakerMixMatrix {
                        fl: 0.5,
                        fr: 0.5,
                        c: FRAC_1_SQRT_2,
                        lfe: lfe_gain,
                        sl: 0.35,
                        sr: 0.35,
                        stereo_ambience_diff: 0.0,
                    },
                )
            } else {
                match sp.sector {
                    RoomSector::FrontCenter => {
                        let mut m = SpeakerMixMatrix {
                            c: 1.0,
                            lfe: lfe_gain,
                            ..Default::default()
                        };
                        // If no dedicated FL/FR, anchor stereo dialogue + L/R on front laptop/center.
                        if !has_fl {
                            m.fl = 0.5;
                        }
                        if !has_fr {
                            m.fr = 0.5;
                        }
                        // Fold missing surrounds if no FL/FR exist to carry them.
                        if !has_sl && !has_fl {
                            m.sl = 0.35;
                        }
                        if !has_sr && !has_fr {
                            m.sr = 0.35;
                        }
                        (AssignedRole::FrontCenter, m)
                    }
                    RoomSector::FrontLeft => {
                        let mut m = SpeakerMixMatrix {
                            fl: 1.0,
                            lfe: lfe_gain,
                            ..Default::default()
                        };
                        // Phantom centre (-3 dB fold) when no dedicated centre speaker is active.
                        if !has_fc {
                            m.c = FRAC_1_SQRT_2;
                        }
                        // Fold missing surround left into front left.
                        if !has_sl {
                            m.sl = 0.5;
                        }
                        (AssignedRole::FrontLeft, m)
                    }
                    RoomSector::FrontRight => {
                        let mut m = SpeakerMixMatrix {
                            fr: 1.0,
                            lfe: lfe_gain,
                            ..Default::default()
                        };
                        if !has_fc {
                            m.c = FRAC_1_SQRT_2;
                        }
                        if !has_sr {
                            m.sr = 0.5;
                        }
                        (AssignedRole::FrontRight, m)
                    }
                    RoomSector::SurroundLeft => {
                        let m = if discrete_surround {
                            SpeakerMixMatrix {
                                sl: 1.0,
                                lfe: lfe_gain,
                                ..Default::default()
                            }
                        } else {
                            SpeakerMixMatrix {
                                stereo_ambience_diff: 0.35,
                                lfe: lfe_gain,
                                ..Default::default()
                            }
                        };
                        (AssignedRole::SurroundLeft, m)
                    }
                    RoomSector::SurroundRight => {
                        let m = if discrete_surround {
                            SpeakerMixMatrix {
                                sr: 1.0,
                                lfe: lfe_gain,
                                ..Default::default()
                            }
                        } else {
                            SpeakerMixMatrix {
                                stereo_ambience_diff: -0.35,
                                lfe: lfe_gain,
                                ..Default::default()
                            }
                        };
                        (AssignedRole::SurroundRight, m)
                    }
                }
            };

            // Normalize LFE-only edge case if needed and ensure finite gains.
            if !matrix.lfe.is_finite() {
                matrix.lfe = 0.0;
            }
            out.push(SpeakerAssignment {
                id: sp.id,
                role,
                matrix,
            });
        }

        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sp(
        id: u32,
        sector: RoomSector,
        is_host: bool,
        is_phone: bool,
        score: u16,
    ) -> SpeakerCapabilities {
        SpeakerCapabilities {
            id,
            sector,
            is_host,
            is_phone,
            has_bass_extension: !is_phone,
            quality_score: score,
            online: true,
            stable_since_ms: 0,
        }
    }

    #[test]
    fn role_gains_and_crossfade_complete_in_150ms() {
        let mut xf = RoleCrossfader::new(ChannelRole::StereoLeft);
        assert_eq!(
            xf.active_gains(),
            MixGains {
                left: 1.0,
                right: 0.0
            }
        );

        xf.set_role(ChannelRole::StereoRight);
        for _ in 0..(ROLE_CROSSFADE_FRAMES_48K / 2) {
            xf.mix_stereo_frame(1.0, 1.0);
        }
        let mid = xf.active_gains();
        assert!((mid.left - 0.5).abs() < 0.01);
        assert!((mid.right - 0.5).abs() < 0.01);

        for _ in 0..(ROLE_CROSSFADE_FRAMES_48K / 2) {
            xf.mix_stereo_frame(1.0, 1.0);
        }
        assert_eq!(
            xf.active_gains(),
            MixGains {
                left: 0.0,
                right: 1.0
            }
        );
    }

    #[test]
    fn headroom_limits_peak_and_zeroes_non_finite() {
        let mut buf = [0.5, 1.5, f32::NAN, -0.75];
        apply_headroom(&mut buf, HEADROOM_CEILING);
        assert_eq!(buf[2], 0.0);
        let max_abs = buf.iter().map(|s| s.abs()).fold(0.0_f32, f32::max);
        assert!(max_abs <= HEADROOM_CEILING + 1e-6);
    }

    #[test]
    fn solver_handles_5_1_dropout_phantom_centre_and_lfe_suppression() {
        let mut speakers = vec![
            sp(1, RoomSector::FrontCenter, true, false, 90),
            sp(2, RoomSector::FrontLeft, false, true, 70),
            sp(3, RoomSector::FrontRight, false, true, 70),
            sp(4, RoomSector::SurroundLeft, false, true, 60),
            sp(5, RoomSector::SurroundRight, false, true, 60),
            sp(6, RoomSector::SurroundRight, false, true, 40), // congested sector -> Standby
        ];

        let res = RoomRoleSolver::solve(&speakers, 5_000, true);
        assert_eq!(res[5].role, AssignedRole::Standby);
        assert_eq!(res[1].matrix.lfe, 0.0); // LFE suppressed on phone
        assert!(res[0].matrix.lfe > 0.0); // LFE kept on host laptop

        // Test discrete 5.1 centre-only energy
        let centre_frame = SurroundFrame6 {
            c: 1.0,
            ..Default::default()
        };
        assert!((res[0].matrix.render(centre_frame) - 1.0).abs() < 1e-6);
        assert_eq!(res[1].matrix.render(centre_frame), 0.0);

        // Drop centre speaker -> FL & FR pick up phantom centre at -3 dB (FRAC_1_SQRT_2)
        speakers[0].online = false;
        let res_no_c = RoomRoleSolver::solve(&speakers, 5_000, true);
        assert_eq!(res_no_c[0].role, AssignedRole::Standby);
        assert!((res_no_c[1].matrix.render(centre_frame) - FRAC_1_SQRT_2).abs() < 1e-6);
        assert!((res_no_c[2].matrix.render(centre_frame) - FRAC_1_SQRT_2).abs() < 1e-6);

        // Drop rear speakers (including standby #6 in congested SurroundRight) -> FL & FR fold missing surrounds
        speakers[3].online = false;
        speakers[4].online = false;
        speakers[5].online = false;
        let res_no_rears = RoomRoleSolver::solve(&speakers, 5_000, true);
        let rear_frame = SurroundFrame6 {
            sl: 1.0,
            sr: 1.0,
            ..Default::default()
        };
        assert!((res_no_rears[1].matrix.render(rear_frame) - 0.5).abs() < 1e-6);
        assert!((res_no_rears[2].matrix.render(rear_frame) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn solver_stereo_ambience_and_3s_stability_hold() {
        let mut speakers = vec![
            sp(1, RoomSector::FrontCenter, true, false, 90),
            sp(2, RoomSector::SurroundLeft, false, true, 60),
        ];
        // New surround has only been stable for 1s (< 3s hold)
        speakers[1].stable_since_ms = 4_000;
        let res_hold = RoomRoleSolver::solve(&speakers, 5_000, false);
        assert_eq!(res_hold[1].role, AssignedRole::Standby);

        // After 3s stability hold, surround gets conservative stereo difference ambience
        let res_ready = RoomRoleSolver::solve(&speakers, 7_500, false);
        assert_eq!(res_ready[1].role, AssignedRole::SurroundLeft);
        let stereo_diff = SurroundFrame6 {
            fl: 1.0,
            fr: -1.0,
            ..Default::default()
        };
        assert!(res_ready[1].matrix.render(stereo_diff).abs() > 0.5);
    }
}
