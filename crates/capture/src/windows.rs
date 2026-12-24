use std::collections::VecDeque;

use multiconnect_core::source::{
    AudioBlock, CaptureScope, SourceAdapter, SourceCapabilities, SourceError, SourceEvent,
    TimestampQuality,
};

/// Minimum Windows 10/11 build supporting WASAPI process-tree loopback (`ActivateAudioInterfaceAsync`).
pub const MIN_PROCESS_LOOPBACK_BUILD: u32 = 20348;

/// Selected Windows WASAPI loopback mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowsLoopbackMode {
    /// Per-process-tree loopback (`AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK`, build 20348+).
    ProcessTreeLoopback,
    /// System-wide endpoint loopback fallback (pre-20348 or when no target PID is specified).
    SystemLoopback,
}

/// Configuration for [`WindowsSourceAdapter`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowsAdapterConfig {
    pub os_build: u32,
    pub target_pid: Option<u32>,
    pub include_process_tree: bool,
    /// When `true`, refuses to fall back to system loopback below build 20348.
    pub require_process_isolation: bool,
    pub sample_rate: u32,
    pub channels: u8,
}

impl Default for WindowsAdapterConfig {
    fn default() -> Self {
        Self {
            os_build: MIN_PROCESS_LOOPBACK_BUILD,
            target_pid: None,
            include_process_tree: true,
            require_process_isolation: false,
            sample_rate: 48_000,
            channels: 2,
        }
    }
}

/// Capability-driven Windows WASAPI `SourceAdapter` with build 20348+ process-tree gate.
#[derive(Debug)]
pub struct WindowsSourceAdapter {
    config: WindowsAdapterConfig,
    mode: Option<WindowsLoopbackMode>,
    running: bool,
    muted: bool,
    expected_next_sample: Option<u64>,
    blocks: VecDeque<AudioBlock>,
    events: VecDeque<SourceEvent>,
}

impl WindowsSourceAdapter {
    /// Creates a new Windows WASAPI adapter, gating process-tree loopback on build 20348+.
    pub fn new(config: WindowsAdapterConfig) -> Self {
        let mode = Self::select_mode(&config);
        Self {
            config,
            mode,
            running: false,
            muted: false,
            expected_next_sample: None,
            blocks: VecDeque::new(),
            events: VecDeque::new(),
        }
    }

    /// Selects `ProcessTreeLoopback` only when `os_build >= 20348` and a `target_pid` is set.
    pub fn select_mode(config: &WindowsAdapterConfig) -> Option<WindowsLoopbackMode> {
        if config.os_build >= MIN_PROCESS_LOOPBACK_BUILD && config.target_pid.is_some() {
            Some(WindowsLoopbackMode::ProcessTreeLoopback)
        } else if config.require_process_isolation {
            None
        } else {
            Some(WindowsLoopbackMode::SystemLoopback)
        }
    }

    /// Returns the resolved WASAPI loopback mode, or `None` if process isolation is required
    /// on an unsupported build.
    pub fn mode(&self) -> Option<WindowsLoopbackMode> {
        self.mode
    }

    /// Returns whether capture is currently active.
    pub fn is_running(&self) -> bool {
        self.running
    }

    /// Returns whether the captured process tree is locally muted without losing capture.
    pub fn is_muted(&self) -> bool {
        self.muted
    }

    /// Enqueues a captured WASAPI PCM block, emitting `Discontinuity` / `FormatChange` as needed.
    pub fn push_captured_block(&mut self, block: AudioBlock) -> Result<(), SourceError> {
        if !self.running {
            return Err(SourceError::Disconnected);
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

impl SourceAdapter for WindowsSourceAdapter {
    fn capabilities(&self) -> SourceCapabilities {
        match self.mode {
            Some(WindowsLoopbackMode::ProcessTreeLoopback) => SourceCapabilities {
                sample_rate: self.config.sample_rate,
                channels: self.config.channels,
                timestamp_quality: TimestampQuality::Exact,
                can_mute_without_losing_capture: true,
                scope: CaptureScope::App,
                video_available: false,
                controllable_pts: false,
                min_os: "Windows 10 build 20348",
            },
            Some(WindowsLoopbackMode::SystemLoopback) | None => SourceCapabilities {
                sample_rate: self.config.sample_rate,
                channels: self.config.channels,
                timestamp_quality: TimestampQuality::Estimated,
                can_mute_without_losing_capture: false,
                scope: CaptureScope::System,
                video_available: false,
                controllable_pts: false,
                min_os: "Windows 10",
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
        if self.mode.is_none() {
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
    fn process_tree_gate_enforces_build_20348() {
        let modern = WindowsSourceAdapter::new(WindowsAdapterConfig {
            os_build: 20348,
            target_pid: Some(4242),
            ..Default::default()
        });
        assert_eq!(
            modern.mode(),
            Some(WindowsLoopbackMode::ProcessTreeLoopback)
        );
        let caps = modern.capabilities();
        assert_eq!(caps.scope, CaptureScope::App);
        assert!(caps.can_mute_without_losing_capture);
        assert_eq!(caps.min_os, "Windows 10 build 20348");

        let mut legacy = WindowsSourceAdapter::new(WindowsAdapterConfig {
            os_build: 19045,
            target_pid: Some(4242),
            require_process_isolation: false,
            ..Default::default()
        });
        assert_eq!(legacy.mode(), Some(WindowsLoopbackMode::SystemLoopback));
        assert!(!legacy.capabilities().can_mute_without_losing_capture);
        assert_eq!(
            legacy.set_source_muted(true),
            Err(SourceError::MuteUnsupported)
        );
    }

    #[test]
    fn strict_process_isolation_rejects_pre_20348_build() {
        let mut strict = WindowsSourceAdapter::new(WindowsAdapterConfig {
            os_build: 19045,
            target_pid: Some(4242),
            require_process_isolation: true,
            ..Default::default()
        });
        assert_eq!(strict.mode(), None);
        assert_eq!(strict.start(), Err(SourceError::PermissionDenied));
    }
}
