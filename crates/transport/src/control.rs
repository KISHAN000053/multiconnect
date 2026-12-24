use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub const CONTROL_PROTOCOL_VERSION: u16 = 1;
pub const MAX_CONTROL_MSG_LEN: usize = 16 * 1024; // 16 KiB

#[derive(Debug, Error)]
pub enum ControlError {
    #[error("control message length {0} exceeds maximum {MAX_CONTROL_MSG_LEN} bytes or is zero")]
    InvalidLength(usize),
    #[error("unsupported control protocol version {0}")]
    UnsupportedVersion(u16),
    #[error("serialization error: {0}")]
    Codec(#[from] serde_json::Error),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ControlEnvelope {
    pub version: u16,
    pub message: ControlMessage,
}

impl ControlEnvelope {
    pub fn new(message: ControlMessage) -> Self {
        Self {
            version: CONTROL_PROTOCOL_VERSION,
            message,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum ControlMessage {
    /// Guest -> Host: initial join request with PAKE ephemeral key, nonce, and optional 30s reconnect token.
    Join {
        guest_name: String,
        client_pubkey: [u8; 32],
        client_nonce: [u8; 16],
        reconnect_token: Option<[u8; 32]>,
    },
    /// Host -> Guest: PAKE challenge with host ephemeral key and nonce.
    AuthChallenge {
        host_pubkey: [u8; 32],
        host_nonce: [u8; 16],
    },
    /// Guest -> Host: PAKE key-confirmation proof bound to version, room, cert pin, and 8-digit code.
    AuthProof { client_proof: [u8; 32] },
    /// Host -> Guest: admission approved, with host PAKE proof, assigned guest_id, epoch, and 30s reconnect grant.
    Approve {
        guest_id: u32,
        host_proof: [u8; 32],
        epoch: u32,
        reconnect_token: [u8; 32],
        reconnect_ttl_secs: u64,
    },
    /// Host -> Guest: admission rejected.
    Reject { reason: String },
    /// Guest -> Host: 4-timestamp clock probe (`c1_ns`).
    ClockProbe { seq: u32, c1_ns: i64 },
    /// Host -> Guest: 4-timestamp clock reply (`c1_ns`, `h2_ns`, `h3_ns`).
    ClockReply {
        seq: u32,
        c1_ns: i64,
        h2_ns: i64,
        h3_ns: i64,
    },
    /// Host -> Guest: room speaker layout / role assignment.
    Layout {
        epoch: u32,
        assignments: Vec<GuestRoleAssignment>,
    },
    /// Host -> Guest: prepare/prime for playback at `target_sample` in new `epoch`/`generation`.
    Prepare {
        epoch: u32,
        generation: u32,
        target_sample: u64,
    },
    /// Guest -> Host: guest primed and ready.
    Ready {
        guest_id: u32,
        epoch: u32,
        generation: u32,
    },
    /// Host -> Guest: start playback at `effective_time_ns`.
    Start {
        epoch: u32,
        generation: u32,
        revision: u32,
        effective_time_ns: i64,
        start_sample: u64,
    },
    /// Host -> Guest: pause playback and advance epoch/revision.
    Pause {
        epoch: u32,
        generation: u32,
        revision: u32,
        effective_time_ns: i64,
    },
    /// Host -> Guest: seek playback to `target_sample` and advance epoch/revision.
    Seek {
        epoch: u32,
        generation: u32,
        revision: u32,
        effective_time_ns: i64,
        target_sample: u64,
    },
    /// Guest -> Host: periodic health/jitter telemetry.
    Status {
        guest_id: u32,
        underruns: u64,
        late_drops: u64,
        resyncs: u64,
        drift_ppm: f32,
    },
    /// Host <-> Guest: mute state update.
    Mute { guest_id: u32, muted: bool },
    /// Guest -> Host: graceful departure.
    Leave { guest_id: u32 },
    /// Host -> Guest: forced removal (invalidates reconnect grant).
    Kick { guest_id: u32, reason: String },
    /// Host -> All: room ended (invalidates all reconnect grants).
    End { reason: String },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GuestRoleAssignment {
    pub guest_id: u32,
    pub role: String,
    pub gain_millidb: i32,
}

/// Encodes `envelope` as `u32` big-endian length prefix + JSON payload (<= 16 KiB).
pub fn encode_control_frame(envelope: &ControlEnvelope) -> Result<Vec<u8>, ControlError> {
    if envelope.version != CONTROL_PROTOCOL_VERSION {
        return Err(ControlError::UnsupportedVersion(envelope.version));
    }
    let payload = serde_json::to_vec(envelope)?;
    if payload.is_empty() || payload.len() > MAX_CONTROL_MSG_LEN {
        return Err(ControlError::InvalidLength(payload.len()));
    }
    let mut frame = Vec::with_capacity(4 + payload.len());
    frame.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    frame.extend_from_slice(&payload);
    Ok(frame)
}

pub async fn write_control_msg<W: AsyncWrite + Unpin>(
    writer: &mut W,
    envelope: &ControlEnvelope,
) -> Result<(), ControlError> {
    let frame = encode_control_frame(envelope)?;
    writer.write_all(&frame).await?;
    writer.flush().await?;
    Ok(())
}

pub async fn read_control_msg<R: AsyncRead + Unpin>(
    reader: &mut R,
) -> Result<ControlEnvelope, ControlError> {
    let mut len_buf = [0u8; 4];
    reader.read_exact(&mut len_buf).await?;
    let len = u32::from_be_bytes(len_buf) as usize;
    if len == 0 || len > MAX_CONTROL_MSG_LEN {
        return Err(ControlError::InvalidLength(len));
    }
    let mut payload = vec![0u8; len];
    reader.read_exact(&mut payload).await?;
    let envelope: ControlEnvelope = serde_json::from_slice(&payload)?;
    if envelope.version != CONTROL_PROTOCOL_VERSION {
        return Err(ControlError::UnsupportedVersion(envelope.version));
    }
    Ok(envelope)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::duplex;

    #[tokio::test]
    async fn control_frame_roundtrip_and_bounds() {
        let (mut client, mut server) = duplex(1024);
        let msg = ControlEnvelope::new(ControlMessage::ClockProbe {
            seq: 7,
            c1_ns: 123_456_789,
        });
        write_control_msg(&mut client, &msg).await.unwrap();
        let read_back = read_control_msg(&mut server).await.unwrap();
        assert_eq!(read_back, msg);

        // Oversized frame rejected before reading body.
        let bad_len = ((MAX_CONTROL_MSG_LEN + 1) as u32).to_be_bytes();
        client.write_all(&bad_len).await.unwrap();
        let err = read_control_msg(&mut server).await.unwrap_err();
        assert!(matches!(err, ControlError::InvalidLength(_)));
    }
}
