use std::collections::VecDeque;

use multiconnect_core::source::{
    AudioBlock, CaptureScope, SourceAdapter, SourceCapabilities, SourceError, SourceEvent,
    TimestampQuality,
};

/// Minimum macOS version supporting Core Audio Process Taps (`CATapDescription`).
pub const MIN_PROCESS_TAP_OS: (u32, u32) = (14, 2);

/// Minimum macOS version supporting `ScreenCaptureKit` audio capture fallback.
pub const MIN_SCREENCAPTUREKIT_OS: (u32, u32) = (13, 0);

/// TCC audio capture permission state on macOS.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TccAudioCaptureStatus {
    Authorized,
    Denied,
    NotDetermined,
    Restricted,
}

/// Selected macOS capture mechanism based on OS version and TCC capabilities.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MacOsCaptureBackend {
    /// Core Audio Process Tap (`AudioHardwareCreateProcessTap` / `CATapMuteBehavior`).
    CoreAudioProcessTap,
    /// `ScreenCaptureKit` fallback for macOS 13.0–14.1 or when explicitly preferred.
    ScreenCaptureKit,
}

/// Configuration for [`MacOsSourceAdapter`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MacOsAdapterConfig {
    pub os_version: (u32, u32),
    pub tcc_status: TccAudioCaptureStatus,
    pub prefer_screen_capture_kit: bool,
    pub target_pid: Option<u32>,
    pub sample_rate: u32,
    pub channels: u8,
}

impl Default for MacOsAdapterConfig {
    fn default() -> Self {
        Self {
            os_version: (14, 2),
            tcc_status: TccAudioCaptureStatus::Authorized,
            prefer_screen_capture_kit: false,
            target_pid: None,
            sample_rate: 48_000,
            channels: 2,
        }
    }
}

/// Capability-driven macOS `SourceAdapter` supporting Core Audio process taps (14.2+),
/// TCC permission gating, and `ScreenCaptureKit` fallback (13.0+).
#[derive(Debug)]
pub struct MacOsSourceAdapter {
    config: MacOsAdapterConfig,
    backend: Option<MacOsCaptureBackend>,
    running: bool,
    muted: bool,
    expected_next_sample: Option<u64>,
    blocks: VecDeque<AudioBlock>,
    events: VecDeque<SourceEvent>,
}

impl MacOsSourceAdapter {
    /// Creates a new macOS adapter, selecting the best supported backend for `config`.
    pub fn new(config: MacOsAdapterConfig) -> Self {
        let backend = Self::select_backend(&config);
        Self {
            config,
            backend,
            running: false,
            muted: false,
            expected_next_sample: None,
            blocks: VecDeque::new(),
            events: VecDeque::new(),
        }
    }

    /// Selects Core Audio Process Tap on macOS 14.2+ unless `ScreenCaptureKit` is preferred,
    /// falling back to `ScreenCaptureKit` on macOS 13.0+.
    pub fn select_backend(config: &MacOsAdapterConfig) -> Option<MacOsCaptureBackend> {
        if config.os_version >= MIN_PROCESS_TAP_OS && !config.prefer_screen_capture_kit {
            Some(MacOsCaptureBackend::CoreAudioProcessTap)
        } else if config.os_version >= MIN_SCREENCAPTUREKIT_OS {
            Some(MacOsCaptureBackend::ScreenCaptureKit)
        } else {
            None
        }
    }

    /// Returns the selected backend, if the OS version supports either capture path.
    pub fn backend(&self) -> Option<MacOsCaptureBackend> {
        self.backend
    }

    /// Returns whether the capture stream is currently running.
    pub fn is_running(&self) -> bool {
        self.running
    }

    /// Returns whether source audio is currently muted locally while retaining capture.
    pub fn is_muted(&self) -> bool {
        self.muted
    }

    /// Updates TCC authorization state; revoking mid-stream stops capture and queues `PermissionRevoked`.
    pub fn update_tcc_status(&mut self, status: TccAudioCaptureStatus) {
        self.config.tcc_status = status;
        if status != TccAudioCaptureStatus::Authorized && self.running {
            self.running = false;
            self.events.push_back(SourceEvent::PermissionRevoked);
        }
    }

    /// Enqueues a captured PCM block, emitting `Discontinuity` or `FormatChange` events when detected.
    pub fn push_captured_block(&mut self, block: AudioBlock) -> Result<(), SourceError> {
        if !self.running {
            return Err(SourceError::Disconnected);
        }
        if self.config.tcc_status != TccAudioCaptureStatus::Authorized {
            self.running = false;
            self.events.push_back(SourceEvent::PermissionRevoked);
            return Err(SourceError::PermissionDenied);
        }
        if block.sample_rate != self.config.sample_rate || block.channels != self.config.channels {
            self.config.sample_rate = block.sample_rate;
            self.config.channels = block.channels;
            self.events.push_back(SourceEvent::FormatChange {
                sample_rate: block.sample_rate,
                channels: block.channels,
            });
        }
        if let Some(expected) = self.expected_next_sample {
            if block.first_sample != expected {
                self.events.push_back(SourceEvent::Discontinuity {
                    expected_sample: expected,
                    actual_sample: block.first_sample,
                });
            }
        }
        let frames = block.frame_count() as u64;
        self.expected_next_sample = Some(block.first_sample.saturating_add(frames));
        self.blocks.push_back(block);
        Ok(())
    }
}

impl SourceAdapter for MacOsSourceAdapter {
    fn capabilities(&self) -> SourceCapabilities {
        match self.backend {
            Some(MacOsCaptureBackend::CoreAudioProcessTap) => SourceCapabilities {
                sample_rate: self.config.sample_rate,
                channels: self.config.channels,
                timestamp_quality: TimestampQuality::Exact,
                can_mute_without_losing_capture: true,
                scope: if self.config.target_pid.is_some() {
                    CaptureScope::App
                } else {
                    CaptureScope::System
                },
                video_available: false,
                controllable_pts: false,
                min_os: "macOS 14.2",
            },
            Some(MacOsCaptureBackend::ScreenCaptureKit) => SourceCapabilities {
                sample_rate: self.config.sample_rate,
                channels: self.config.channels,
                timestamp_quality: TimestampQuality::Exact,
                can_mute_without_losing_capture: true,
                scope: if self.config.target_pid.is_some() {
                    CaptureScope::App
                } else {
                    CaptureScope::System
                },
                video_available: true,
                controllable_pts: false,
                min_os: "macOS 13.0",
            },
            None => SourceCapabilities {
                sample_rate: self.config.sample_rate,
                channels: self.config.channels,
                timestamp_quality: TimestampQuality::Unavailable,
                can_mute_without_losing_capture: false,
                scope: CaptureScope::System,
                video_available: false,
                controllable_pts: false,
                min_os: "macOS 13.0",
            },
        }
    }

    fn start(&mut self) -> Result<(), SourceError> {
        if self.config.channels == 0 || self.config.sample_rate == 0 {
            return Err(SourceError::UnsupportedFormat {
                sample_rate: self.config.sample_rate,
                channels: self.config.channels,
            });
        }
        if self.backend.is_none() {
            return Err(SourceError::Disconnected);
        }
        if self.config.tcc_status != TccAudioCaptureStatus::Authorized {
            return Err(SourceError::PermissionDenied);
        }
        self.running = true;
        Ok(())
    }

    fn stop(&mut self) -> Result<(), SourceError> {
        if self.running {
            self.running = false;
            self.events.push_back(SourceEvent::Stopped);
        }
        Ok(())
    }

    fn poll_block(&mut self) -> Result<Option<AudioBlock>, SourceError> {
        if self.config.tcc_status != TccAudioCaptureStatus::Authorized {
            return Err(SourceError::PermissionDenied);
        }
        Ok(self.blocks.pop_front())
    }

    fn poll_event(&mut self) -> Option<SourceEvent> {
        self.events.pop_front()
    }

    fn set_source_muted(&mut self, muted: bool) -> Result<(), SourceError> {
        if !self.capabilities().can_mute_without_losing_capture {
            return Err(SourceError::MuteUnsupported);
        }
        self.muted = muted;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_process_tap_on_14_2_and_sck_fallback_on_13_x() {
        let tap_adapter = MacOsSourceAdapter::new(MacOsAdapterConfig {
            os_version: (14, 2),
            target_pid: Some(1234),
            ..Default::default()
        });
        assert_eq!(
            tap_adapter.backend(),
            Some(MacOsCaptureBackend::CoreAudioProcessTap)
        );
        let tap_caps = tap_adapter.capabilities();
        assert_eq!(tap_caps.min_os, "macOS 14.2");
        assert!(tap_caps.can_mute_without_losing_capture);
        assert_eq!(tap_caps.scope, CaptureScope::App);
        assert!(!tap_caps.video_available);

        let sck_adapter = MacOsSourceAdapter::new(MacOsAdapterConfig {
            os_version: (13, 5),
            target_pid: Some(1234),
            ..Default::default()
        });
        assert_eq!(
            sck_adapter.backend(),
            Some(MacOsCaptureBackend::ScreenCaptureKit)
        );
        let sck_caps = sck_adapter.capabilities();
        assert_eq!(sck_caps.min_os, "macOS 13.0");
        assert!(sck_caps.video_available);
        assert!(sck_caps.can_mute_without_losing_capture);
    }

    #[test]
    fn tcc_denied_blocks_start_and_revocation_stops_stream() {
        let mut denied = MacOsSourceAdapter::new(MacOsAdapterConfig {
            tcc_status: TccAudioCaptureStatus::Denied,
            ..Default::default()
        });
        assert_eq!(denied.start(), Err(SourceError::PermissionDenied));

        let mut active = MacOsSourceAdapter::new(MacOsAdapterConfig::default());
        active.start().unwrap();
        active.set_source_muted(true).unwrap();
        assert!(active.is_muted());

        active.update_tcc_status(TccAudioCaptureStatus::Denied);
        assert!(!active.is_running());
        assert_eq!(active.poll_event(), Some(SourceEvent::PermissionRevoked));
        assert_eq!(active.poll_block(), Err(SourceError::PermissionDenied));
    }

    #[test]
    fn detects_sample_discontinuity_and_format_change() {
        let mut adapter = MacOsSourceAdapter::new(MacOsAdapterConfig::default());
        adapter.start().unwrap();
        adapter
            .push_captured_block(AudioBlock {
                first_sample: 0,
                sample_rate: 48_000,
                channels: 2,
                pts_ns: Some(0),
                samples: vec![0.0; 960],
            })
            .unwrap();
        adapter
            .push_captured_block(AudioBlock {
                first_sample: 960,
                sample_rate: 44_100,
                channels: 2,
                pts_ns: Some(20_000_000),
                samples: vec![0.0; 960],
            })
            .unwrap();

        assert_eq!(
            adapter.poll_event(),
            Some(SourceEvent::FormatChange {
                sample_rate: 44_100,
                channels: 2,
            })
        );
        assert_eq!(
            adapter.poll_event(),
            Some(SourceEvent::Discontinuity {
                expected_sample: 480,
                actual_sample: 960,
            })
        );
    }
}
