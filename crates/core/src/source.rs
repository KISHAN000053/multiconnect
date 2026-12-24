#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimestampQuality {
    Exact,
    Estimated,
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureScope {
    App,
    Tab,
    System,
    File,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceCapabilities {
    pub sample_rate: u32,
    pub channels: u8,
    pub timestamp_quality: TimestampQuality,
    pub can_mute_without_losing_capture: bool,
    pub scope: CaptureScope,
    pub video_available: bool,
    pub controllable_pts: bool,
    pub min_os: &'static str,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AudioBlock {
    pub first_sample: u64,
    pub sample_rate: u32,
    pub channels: u8,
    pub pts_ns: Option<i64>,
    pub samples: Vec<f32>,
}

impl AudioBlock {
    pub fn frame_count(&self) -> usize {
        if self.channels == 0 {
            return 0;
        }
        self.samples.len() / self.channels as usize
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceEvent {
    Discontinuity {
        expected_sample: u64,
        actual_sample: u64,
    },
    FormatChange {
        sample_rate: u32,
        channels: u8,
    },
    Paused,
    Stopped,
    PermissionRevoked,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceError {
    PermissionDenied,
    UnsupportedFormat { sample_rate: u32, channels: u8 },
    MuteUnsupported,
    Disconnected,
}

pub trait SourceAdapter {
    fn capabilities(&self) -> SourceCapabilities;
    fn start(&mut self) -> Result<(), SourceError>;
    fn stop(&mut self) -> Result<(), SourceError>;
    fn poll_block(&mut self) -> Result<Option<AudioBlock>, SourceError>;
    fn poll_event(&mut self) -> Option<SourceEvent>;
    fn set_source_muted(&mut self, muted: bool) -> Result<(), SourceError>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    struct MockSource {
        caps: SourceCapabilities,
        blocks: VecDeque<AudioBlock>,
        events: VecDeque<SourceEvent>,
        muted: bool,
    }

    impl SourceAdapter for MockSource {
        fn capabilities(&self) -> SourceCapabilities {
            self.caps.clone()
        }

        fn start(&mut self) -> Result<(), SourceError> {
            Ok(())
        }

        fn stop(&mut self) -> Result<(), SourceError> {
            self.events.push_back(SourceEvent::Stopped);
            Ok(())
        }

        fn poll_block(&mut self) -> Result<Option<AudioBlock>, SourceError> {
            Ok(self.blocks.pop_front())
        }

        fn poll_event(&mut self) -> Option<SourceEvent> {
            self.events.pop_front()
        }

        fn set_source_muted(&mut self, muted: bool) -> Result<(), SourceError> {
            if !self.caps.can_mute_without_losing_capture {
                return Err(SourceError::MuteUnsupported);
            }
            self.muted = muted;
            Ok(())
        }
    }

    #[test]
    fn audio_block_frame_count_handles_zero_channels() {
        let block = AudioBlock {
            first_sample: 0,
            sample_rate: 48_000,
            channels: 0,
            pts_ns: None,
            samples: vec![0.1, 0.2],
        };
        assert_eq!(block.frame_count(), 0);
    }

    #[test]
    fn mock_source_capabilities_mute_and_events() {
        let mut src = MockSource {
            caps: SourceCapabilities {
                sample_rate: 48_000,
                channels: 2,
                timestamp_quality: TimestampQuality::Exact,
                can_mute_without_losing_capture: false,
                scope: CaptureScope::App,
                video_available: true,
                controllable_pts: false,
                min_os: "macOS 13",
            },
            blocks: VecDeque::from([AudioBlock {
                first_sample: 0,
                sample_rate: 48_000,
                channels: 2,
                pts_ns: Some(1_000),
                samples: vec![0.0, 0.0, 0.5, -0.5],
            }]),
            events: VecDeque::from([
                SourceEvent::Discontinuity {
                    expected_sample: 480,
                    actual_sample: 960,
                },
                SourceEvent::FormatChange {
                    sample_rate: 44_100,
                    channels: 2,
                },
                SourceEvent::Paused,
                SourceEvent::PermissionRevoked,
            ]),
            muted: false,
        };

        assert_eq!(
            src.set_source_muted(true),
            Err(SourceError::MuteUnsupported)
        );
        let block = src.poll_block().unwrap().unwrap();
        assert_eq!(block.frame_count(), 2);
        assert!(matches!(
            src.poll_event(),
            Some(SourceEvent::Discontinuity { .. })
        ));
        assert!(matches!(
            src.poll_event(),
            Some(SourceEvent::FormatChange {
                sample_rate: 44_100,
                channels: 2
            })
        ));
        assert_eq!(src.poll_event(), Some(SourceEvent::Paused));
        assert_eq!(src.poll_event(), Some(SourceEvent::PermissionRevoked));
        src.stop().unwrap();
        assert_eq!(src.poll_event(), Some(SourceEvent::Stopped));
    }
}
