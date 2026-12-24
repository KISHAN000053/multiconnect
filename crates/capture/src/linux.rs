use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};

use multiconnect_core::source::{
    AudioBlock, CaptureScope, SourceAdapter, SourceCapabilities, SourceError, SourceEvent,
    TimestampQuality,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Opaque PipeWire stream-routing record for a single moved audio stream.
///
/// Privacy invariant: contains ONLY numeric PipeWire node/link IDs—never window titles,
/// URLs, media names, or application display names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MovedStreamRoute {
    pub stream_node_id: u32,
    pub previous_target_node_id: u32,
    pub ephemeral_link_id: u32,
}

/// Crash-safe PipeWire routing recovery record.
///
/// Persisted before moving streams to an ephemeral private sink so that on normal stop
/// or crash recovery, original routes can be restored and the ephemeral sink destroyed
/// without storing any user titles, URLs, or media metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteRecoveryRecord {
    pub schema_version: u32,
    pub session_id: String,
    pub ephemeral_sink_name: String,
    pub ephemeral_sink_node_id: u32,
    pub original_default_sink_name: String,
    pub moved_streams: Vec<MovedStreamRoute>,
}

impl RouteRecoveryRecord {
    pub const SCHEMA_VERSION: u32 = 1;

    /// Creates a new recovery record for an ephemeral private sink.
    pub fn new(
        session_id: impl Into<String>,
        ephemeral_sink_node_id: u32,
        original_default_sink_name: impl Into<String>,
    ) -> Self {
        let session_id = session_id.into();
        let ephemeral_sink_name = format!("multiconnect-private-sink-{session_id}");
        Self {
            schema_version: Self::SCHEMA_VERSION,
            session_id,
            ephemeral_sink_name,
            ephemeral_sink_node_id,
            original_default_sink_name: original_default_sink_name.into(),
            moved_streams: Vec::new(),
        }
    }

    /// Writes the recovery record atomically via a temporary file + rename.
    pub fn save_to_path(&self, path: &Path) -> Result<(), RecoveryError> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let json = serde_json::to_vec_pretty(self)?;
        let tmp_path = path.with_extension("json.tmp");
        fs::write(&tmp_path, json)?;
        fs::rename(&tmp_path, path)?;
        Ok(())
    }

    /// Loads an existing recovery record from disk.
    pub fn load_from_path(path: &Path) -> Result<Self, RecoveryError> {
        let bytes = fs::read(path)?;
        let record: Self = serde_json::from_slice(&bytes)?;
        Ok(record)
    }
}

/// Errors returned when persisting, loading, or applying a [`RouteRecoveryRecord`].
#[derive(Debug, Error)]
pub enum RecoveryError {
    #[error("I/O error accessing route recovery record: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON serialization error in route recovery record: {0}")]
    Json(#[from] serde_json::Error),
}

/// Abstraction over PipeWire graph operations so recovery and routing are testable offline.
pub trait PipeWireGraph {
    fn create_ephemeral_sink(&mut self, sink_name: &str) -> Result<u32, SourceError>;
    fn destroy_ephemeral_sink(&mut self, node_id: u32) -> Result<(), SourceError>;
    fn move_stream_to_sink(
        &mut self,
        stream_node_id: u32,
        target_sink_node_id: u32,
    ) -> Result<u32, SourceError>;
    fn restore_stream_link(
        &mut self,
        route: &MovedStreamRoute,
        original_default_sink: &str,
    ) -> Result<(), SourceError>;
}

/// Default in-memory PipeWire graph tracker used when no live daemon handle is attached.
#[derive(Debug, Default)]
pub struct InMemoryPipeWireGraph {
    next_id: u32,
    pub active_sinks: Vec<(u32, String)>,
    pub restored_routes: Vec<MovedStreamRoute>,
}

impl PipeWireGraph for InMemoryPipeWireGraph {
    fn create_ephemeral_sink(&mut self, sink_name: &str) -> Result<u32, SourceError> {
        self.next_id = self.next_id.saturating_add(1).max(100);
        let id = self.next_id;
        self.active_sinks.push((id, sink_name.to_string()));
        Ok(id)
    }

    fn destroy_ephemeral_sink(&mut self, node_id: u32) -> Result<(), SourceError> {
        self.active_sinks.retain(|(id, _)| *id != node_id);
        Ok(())
    }

    fn move_stream_to_sink(
        &mut self,
        _stream_node_id: u32,
        _target_sink_node_id: u32,
    ) -> Result<u32, SourceError> {
        self.next_id = self.next_id.saturating_add(1).max(1000);
        Ok(self.next_id)
    }

    fn restore_stream_link(
        &mut self,
        route: &MovedStreamRoute,
        _original_default_sink: &str,
    ) -> Result<(), SourceError> {
        self.restored_routes.push(route.clone());
        Ok(())
    }
}

/// Configuration for [`LinuxSourceAdapter`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinuxAdapterConfig {
    pub pipewire_available: bool,
    pub session_id: String,
    pub original_default_sink: String,
    pub target_stream_node_id: Option<u32>,
    pub previous_target_node_id: Option<u32>,
    pub recovery_path: Option<PathBuf>,
    pub sample_rate: u32,
    pub channels: u8,
}

impl Default for LinuxAdapterConfig {
    fn default() -> Self {
        Self {
            pipewire_available: true,
            session_id: "session-0".to_string(),
            original_default_sink: "alsa_output.pci-0000_00_1f.3.analog-stereo".to_string(),
            target_stream_node_id: None,
            previous_target_node_id: None,
            recovery_path: None,
            sample_rate: 48_000,
            channels: 2,
        }
    }
}

/// Capability-driven Linux PipeWire `SourceAdapter` with ephemeral private sink isolation
/// and crash-safe [`RouteRecoveryRecord`] restore.
#[derive(Debug)]
pub struct LinuxSourceAdapter<G: PipeWireGraph = InMemoryPipeWireGraph> {
    config: LinuxAdapterConfig,
    graph: G,
    recovery_record: Option<RouteRecoveryRecord>,
    running: bool,
    muted: bool,
    expected_next_sample: Option<u64>,
    blocks: VecDeque<AudioBlock>,
    events: VecDeque<SourceEvent>,
}

impl LinuxSourceAdapter<InMemoryPipeWireGraph> {
    /// Creates a Linux adapter backed by the default in-memory graph tracker.
    pub fn new(config: LinuxAdapterConfig) -> Self {
        Self::with_graph(config, InMemoryPipeWireGraph::default())
    }
}

impl<G: PipeWireGraph> LinuxSourceAdapter<G> {
    /// Creates a Linux adapter with a custom [`PipeWireGraph`] implementation.
    pub fn with_graph(config: LinuxAdapterConfig, graph: G) -> Self {
        Self {
            config,
            graph,
            recovery_record: None,
            running: false,
            muted: false,
            expected_next_sample: None,
            blocks: VecDeque::new(),
            events: VecDeque::new(),
        }
    }

    /// Returns a reference to the underlying graph.
    pub fn graph(&self) -> &G {
        &self.graph
    }

    /// Returns the active [`RouteRecoveryRecord`], if a session has started.
    pub fn recovery_record(&self) -> Option<&RouteRecoveryRecord> {
        self.recovery_record.as_ref()
    }

    /// Restores routes from a persisted crash-recovery file and removes the file once restored.
    pub fn recover_from_file(graph: &mut G, path: &Path) -> Result<bool, RecoveryError> {
        if !path.exists() {
            return Ok(false);
        }
        let record = RouteRecoveryRecord::load_from_path(path)?;
        for route in &record.moved_streams {
            let _ = graph.restore_stream_link(route, &record.original_default_sink_name);
        }
        let _ = graph.destroy_ephemeral_sink(record.ephemeral_sink_node_id);
        fs::remove_file(path)?;
        Ok(true)
    }

    /// Enqueues a captured PipeWire PCM block, emitting `Discontinuity` / `FormatChange` as needed.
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

impl<G: PipeWireGraph> SourceAdapter for LinuxSourceAdapter<G> {
    fn capabilities(&self) -> SourceCapabilities {
        SourceCapabilities {
            sample_rate: self.config.sample_rate,
            channels: self.config.channels,
            timestamp_quality: if self.config.pipewire_available {
                TimestampQuality::Exact
            } else {
                TimestampQuality::Unavailable
            },
            can_mute_without_losing_capture: self.config.pipewire_available,
            scope: if self.config.target_stream_node_id.is_some() {
                CaptureScope::App
            } else {
                CaptureScope::System
            },
            video_available: false,
            controllable_pts: false,
            min_os: "Linux PipeWire 0.3+",
        }
    }

    fn start(&mut self) -> Result<(), SourceError> {
        if self.config.channels == 0 || self.config.sample_rate == 0 {
            return Err(SourceError::UnsupportedFormat {
                sample_rate: self.config.sample_rate,
                channels: self.config.channels,
            });
        }
        if !self.config.pipewire_available {
            return Err(SourceError::Disconnected);
        }

        // Recover any leftover crash state before creating a new ephemeral sink.
        if let Some(path) = self.config.recovery_path.as_deref() {
            let _ = Self::recover_from_file(&mut self.graph, path);
        }

        let sink_name = format!("multiconnect-private-sink-{}", self.config.session_id);
        let sink_node_id = self.graph.create_ephemeral_sink(&sink_name)?;
        let mut record = RouteRecoveryRecord::new(
            self.config.session_id.clone(),
            sink_node_id,
            self.config.original_default_sink.clone(),
        );

        if let Some(stream_id) = self.config.target_stream_node_id {
            let link_id = self.graph.move_stream_to_sink(stream_id, sink_node_id)?;
            record.moved_streams.push(MovedStreamRoute {
                stream_node_id: stream_id,
                previous_target_node_id: self.config.previous_target_node_id.unwrap_or(0),
                ephemeral_link_id: link_id,
            });
        }

        if let Some(path) = self.config.recovery_path.as_deref() {
            if record.save_to_path(path).is_err() {
                let _ = self.graph.destroy_ephemeral_sink(sink_node_id);
                return Err(SourceError::Disconnected);
            }
        }

        self.recovery_record = Some(record);
        self.running = true;
        Ok(())
    }

    fn stop(&mut self) -> Result<(), SourceError> {
        if let Some(record) = self.recovery_record.take() {
            for route in &record.moved_streams {
                self.graph
                    .restore_stream_link(route, &record.original_default_sink_name)?;
            }
            self.graph
                .destroy_ephemeral_sink(record.ephemeral_sink_node_id)?;
            if let Some(path) = self.config.recovery_path.as_deref() {
                let _ = fs::remove_file(path);
            }
        }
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
    fn route_recovery_record_contains_no_titles_urls_or_media() {
        let mut record = RouteRecoveryRecord::new("abc123", 42, "default_sink");
        record.moved_streams.push(MovedStreamRoute {
            stream_node_id: 77,
            previous_target_node_id: 12,
            ephemeral_link_id: 901,
        });
        let json = serde_json::to_string(&record).unwrap();
        assert!(!json.contains("title"));
        assert!(!json.contains("url"));
        assert!(!json.contains("media"));
        assert!(json.contains("ephemeral_sink_node_id"));
        assert!(json.contains("stream_node_id"));
    }

    #[test]
    fn crash_recovery_restores_routes_and_removes_file() {
        let dir = std::env::temp_dir().join("multiconnect_linux_recovery_test");
        let _ = fs::create_dir_all(&dir);
        let recovery_file = dir.join("route_recovery.json");
        let _ = fs::remove_file(&recovery_file);

        let mut adapter = LinuxSourceAdapter::new(LinuxAdapterConfig {
            session_id: "sess-1".to_string(),
            target_stream_node_id: Some(55),
            previous_target_node_id: Some(10),
            recovery_path: Some(recovery_file.clone()),
            ..Default::default()
        });

        adapter.start().unwrap();
        assert!(recovery_file.exists());
        assert_eq!(adapter.graph().active_sinks.len(), 1);

        // Simulate crash: drop adapter without calling stop(), then recover with a fresh graph.
        drop(adapter);
        let mut fresh_graph = InMemoryPipeWireGraph::default();
        let recovered =
            LinuxSourceAdapter::recover_from_file(&mut fresh_graph, &recovery_file).unwrap();
        assert!(recovered);
        assert!(!recovery_file.exists());
        assert_eq!(fresh_graph.restored_routes.len(), 1);
        assert_eq!(fresh_graph.restored_routes[0].stream_node_id, 55);
    }
}
