#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RingError {
    InvalidGeometry,
    Full,
    ChannelMismatch { expected: usize, actual: usize },
}

pub struct BoundedAudioRing {
    buf: Vec<f32>,
    capacity_frames: usize,
    channels: usize,
    head: usize,
    len_frames: usize,
}

impl BoundedAudioRing {
    pub fn new(capacity_frames: usize, channels: u8) -> Result<Self, RingError> {
        if capacity_frames == 0 || channels == 0 {
            return Err(RingError::InvalidGeometry);
        }
        let channels = channels as usize;
        Ok(Self {
            buf: vec![0.0; capacity_frames * channels],
            capacity_frames,
            channels,
            head: 0,
            len_frames: 0,
        })
    }

    pub fn push_frame(&mut self, frame: &[f32]) -> Result<(), RingError> {
        if frame.len() != self.channels {
            return Err(RingError::ChannelMismatch {
                expected: self.channels,
                actual: frame.len(),
            });
        }
        if self.len_frames == self.capacity_frames {
            return Err(RingError::Full);
        }
        let tail = (self.head + self.len_frames) % self.capacity_frames;
        let start = tail * self.channels;
        self.buf[start..start + self.channels].copy_from_slice(frame);
        self.len_frames += 1;
        Ok(())
    }

    pub fn pop_frame(&mut self, out: &mut [f32]) -> Result<bool, RingError> {
        if out.len() != self.channels {
            return Err(RingError::ChannelMismatch {
                expected: self.channels,
                actual: out.len(),
            });
        }
        if self.len_frames == 0 {
            return Ok(false);
        }
        let start = self.head * self.channels;
        out.copy_from_slice(&self.buf[start..start + self.channels]);
        self.head = (self.head + 1) % self.capacity_frames;
        self.len_frames -= 1;
        Ok(true)
    }

    pub fn clear(&mut self) {
        self.head = 0;
        self.len_frames = 0;
    }

    pub fn len_frames(&self) -> usize {
        self.len_frames
    }

    pub fn capacity_frames(&self) -> usize {
        self.capacity_frames
    }

    pub fn is_empty(&self) -> bool {
        self.len_frames == 0
    }
}

/// 15 ms at 48 kHz; larger continuous playout errors trigger fade-down / flush / fade-up recovery.
pub const MAX_CONTINUOUS_ERROR_FRAMES: u64 = 720;
/// Up to 300 ms packet-loss gap is filled with bounded silence without flushing the ring.
pub const MAX_CONCEAL_GAP_FRAMES: u64 = 14_400;
const RECOVERY_FADE_FRAMES: u32 = 240; // 5 ms at 48 kHz

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushOutcome {
    Accepted,
    DroppedLate,
    DroppedOverflow,
    RecoveredResync,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameStatus {
    Audio,
    UnderrunSilence,
    RecoveringFade,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct JitterStats {
    pub underruns: u64,
    pub overruns: u64,
    pub late_drops: u64,
    pub resyncs: u64,
}

pub struct JitterBuffer {
    ring: BoundedAudioRing,
    channels: usize,
    next_expected_sample: Option<u64>,
    fade_in_remaining: u32,
    pub stats: JitterStats,
}

impl JitterBuffer {
    pub fn new(capacity_frames: usize, channels: u8) -> Result<Self, RingError> {
        Ok(Self {
            ring: BoundedAudioRing::new(capacity_frames, channels)?,
            channels: channels as usize,
            next_expected_sample: None,
            fade_in_remaining: 0,
            stats: JitterStats::default(),
        })
    }

    pub fn push_packet(
        &mut self,
        first_sample: u64,
        interleaved_pcm: &[f32],
    ) -> Result<PushOutcome, RingError> {
        if !interleaved_pcm.len().is_multiple_of(self.channels) {
            return Err(RingError::ChannelMismatch {
                expected: self.channels,
                actual: interleaved_pcm.len() % self.channels,
            });
        }
        let frames = interleaved_pcm.len() / self.channels;
        if frames == 0 {
            return Ok(PushOutcome::Accepted);
        }

        let mut outcome = PushOutcome::Accepted;
        if let Some(expected) = self.next_expected_sample {
            if first_sample + frames as u64 <= expected {
                self.stats.late_drops += 1;
                return Ok(PushOutcome::DroppedLate);
            }
            if first_sample < expected {
                let skip_frames = (expected - first_sample) as usize;
                let trimmed = &interleaved_pcm[skip_frames * self.channels..];
                return self.push_frames_bounded(expected, trimmed, outcome);
            }
            let gap = first_sample - expected;
            if gap > MAX_CONCEAL_GAP_FRAMES {
                self.ring.clear();
                self.fade_in_remaining = RECOVERY_FADE_FRAMES;
                self.stats.resyncs += 1;
                outcome = PushOutcome::RecoveredResync;
            } else if gap > 0 {
                // Fill packet-loss gap with bounded silence frames.
                let silence = [0.0_f32; 8];
                let frame_slice = &silence[..self.channels.min(8)];
                for _ in 0..gap {
                    if self.ring.push_frame(frame_slice).is_err() {
                        self.stats.overruns += 1;
                        return Ok(PushOutcome::DroppedOverflow);
                    }
                }
            }
        }

        self.push_frames_bounded(first_sample, interleaved_pcm, outcome)
    }

    fn push_frames_bounded(
        &mut self,
        first_sample: u64,
        interleaved_pcm: &[f32],
        outcome: PushOutcome,
    ) -> Result<PushOutcome, RingError> {
        let frames = interleaved_pcm.len() / self.channels;
        for (pushed, f) in (0..frames).enumerate() {
            let start = f * self.channels;
            if self
                .ring
                .push_frame(&interleaved_pcm[start..start + self.channels])
                .is_err()
            {
                self.stats.overruns += 1;
                self.next_expected_sample = Some(first_sample + pushed as u64);
                return Ok(PushOutcome::DroppedOverflow);
            }
        }
        self.next_expected_sample = Some(first_sample + frames as u64);
        Ok(outcome)
    }

    pub fn trigger_resync_flush(&mut self, new_expected_sample: Option<u64>) {
        self.ring.clear();
        self.next_expected_sample = new_expected_sample;
        self.fade_in_remaining = RECOVERY_FADE_FRAMES;
        self.stats.resyncs += 1;
    }

    pub fn pop_frame(&mut self, out: &mut [f32]) -> Result<FrameStatus, RingError> {
        if !self.ring.pop_frame(out)? {
            out.fill(0.0);
            self.stats.underruns += 1;
            return Ok(FrameStatus::UnderrunSilence);
        }
        if self.fade_in_remaining > 0 {
            let done = RECOVERY_FADE_FRAMES - self.fade_in_remaining + 1;
            let gain = done as f32 / RECOVERY_FADE_FRAMES as f32;
            for s in out.iter_mut() {
                *s *= gain;
            }
            self.fade_in_remaining -= 1;
            return Ok(FrameStatus::RecoveringFade);
        }
        Ok(FrameStatus::Audio)
    }

    pub fn len_frames(&self) -> usize {
        self.ring.len_frames()
    }

    pub fn capacity_frames(&self) -> usize {
        self.ring.capacity_frames()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_enforces_bounds_wraparound_and_channels() {
        assert!(matches!(
            BoundedAudioRing::new(0, 2),
            Err(RingError::InvalidGeometry)
        ));

        let mut ring = BoundedAudioRing::new(2, 2).unwrap();
        assert!(ring.is_empty());
        ring.push_frame(&[1.0, -1.0]).unwrap();
        ring.push_frame(&[2.0, -2.0]).unwrap();
        assert_eq!(ring.push_frame(&[3.0, -3.0]), Err(RingError::Full));
        assert_eq!(
            ring.push_frame(&[1.0]),
            Err(RingError::ChannelMismatch {
                expected: 2,
                actual: 1
            })
        );

        let mut out = [0.0; 2];
        assert!(ring.pop_frame(&mut out).unwrap());
        assert_eq!(out, [1.0, -1.0]);

        ring.push_frame(&[3.0, -3.0]).unwrap();
        assert!(ring.pop_frame(&mut out).unwrap());
        assert_eq!(out, [2.0, -2.0]);
        assert!(ring.pop_frame(&mut out).unwrap());
        assert_eq!(out, [3.0, -3.0]);
        assert!(!ring.pop_frame(&mut out).unwrap());
    }

    #[test]
    fn jitter_buffer_rejects_late_and_recovers_large_gap() {
        let mut jb = JitterBuffer::new(16, 2).unwrap();
        assert_eq!(
            jb.push_packet(100, &[0.5, 0.5, 0.5, 0.5]).unwrap(),
            PushOutcome::Accepted
        );
        // Late packet completely before expected (102)
        assert_eq!(
            jb.push_packet(98, &[0.1, 0.1, 0.1, 0.1]).unwrap(),
            PushOutcome::DroppedLate
        );
        assert_eq!(jb.stats.late_drops, 1);

        // Gap > MAX_CONCEAL_GAP_FRAMES (300 ms) triggers flush + fade-in recovery
        assert_eq!(
            jb.push_packet(102 + 15_000, &[1.0, 1.0]).unwrap(),
            PushOutcome::RecoveredResync
        );
        assert_eq!(jb.stats.resyncs, 1);
        assert_eq!(jb.len_frames(), 1);

        let mut out = [0.0; 2];
        assert_eq!(jb.pop_frame(&mut out).unwrap(), FrameStatus::RecoveringFade);
        assert!(out[0] > 0.0 && out[0] < 0.05);
        assert_eq!(
            jb.pop_frame(&mut out).unwrap(),
            FrameStatus::UnderrunSilence
        );
        assert_eq!(jb.stats.underruns, 1);
    }
}
