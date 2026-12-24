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
}
