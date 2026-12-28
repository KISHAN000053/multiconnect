use multiconnect_core::playout::{FrameStatus, JitterBuffer, JitterStats, PushOutcome, RingError};
use multiconnect_core::protocol::{MediaPacket, ProtocolError};
use multiconnect_core::resampler::{DriftController, LinearDriftResampler, TYPICAL_MAX_DRIFT_PPM};
use multiconnect_core::session::SessionState;
use multiconnect_transport::auth::{PakeContext, PakeKeypair, PakeTranscript, verify_proof_ct};
use multiconnect_transport::control::{read_control_msg, write_control_msg, ControlEnvelope, ControlMessage};
use multiconnect_transport::invite::{validate_lan_socket_addr, OfflineInvite};
use multiconnect_transport::opus_codec::{OpusDecoder, OpusError};
use multiconnect_transport::quic::{recv_media_datagram, QuicError, QuicGuestEndpoint};
use quinn::Connection;
use serde::Serialize;
use std::net::SocketAddr;
use std::time::Duration;
use thiserror::Error;
use tokio::runtime::Runtime;
use tokio::sync::Mutex;

#[derive(Debug, Error)]
pub enum BridgeError {
    #[error("invalid audio geometry: {0:?}")]
    Ring(RingError),
    #[error("protocol error: {0:?}")]
    Protocol(ProtocolError),
    #[error("opus error: {0}")]
    Opus(#[from] OpusError),
    #[error("quic error: {0}")]
    Quic(#[from] QuicError),
    #[error("invalid parameter: {0}")]
    InvalidParam(&'static str),
}

impl From<RingError> for BridgeError {
    fn from(value: RingError) -> Self {
        Self::Ring(value)
    }
}

impl From<ProtocolError> for BridgeError {
    fn from(value: ProtocolError) -> Self {
        Self::Protocol(value)
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedInviteDto {
    pub ok: bool,
    pub room_id_hex: String,
    pub addr: String,
    pub fingerprint_hex: String,
    pub code: String,
    pub expires_at_unix_secs: u64,
    pub host_name: String,
    pub error: Option<String>,
}

impl ParsedInviteDto {
    pub fn err(msg: impl Into<String>) -> Self {
        Self {
            ok: false,
            room_id_hex: String::new(),
            addr: String::new(),
            fingerprint_hex: String::new(),
            code: String::new(),
            expires_at_unix_secs: 0,
            host_name: String::new(),
            error: Some(msg.into()),
        }
    }
}

pub fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

pub fn decode_hex_32(hex: &str) -> Option<[u8; 32]> {
    if hex.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    let bytes = hex.as_bytes();
    for i in 0..32 {
        let hi = from_hex_nibble(bytes[i * 2])?;
        let lo = from_hex_nibble(bytes[i * 2 + 1])?;
        out[i] = (hi << 4) | lo;
    }
    Some(out)
}

pub fn decode_hex_16(hex: &str) -> Option<[u8; 16]> {
    if hex.len() != 32 { return None; }
    let mut out = [0u8; 16];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = (from_hex_nibble(hex.as_bytes()[i * 2])? << 4)
            | from_hex_nibble(hex.as_bytes()[i * 2 + 1])?;
    }
    Some(out)
}

fn from_hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub fn parse_qr_invite_json(raw: &str, now_unix_secs: u64) -> String {
    let dto = match OfflineInvite::parse_qr_string(raw, now_unix_secs) {
        Ok(invite) => ParsedInviteDto {
            ok: true,
            room_id_hex: encode_hex(&invite.room_id),
            addr: invite.addr.to_string(),
            fingerprint_hex: encode_hex(&invite.cert_fingerprint),
            code: invite.code,
            expires_at_unix_secs: invite.expires_at_unix_secs,
            host_name: invite.host_name,
            error: None,
        },
        Err(err) => ParsedInviteDto::err(err.to_string()),
    };
    serde_json::to_string(&dto)
        .unwrap_or_else(|e| format!("{{\"ok\":false,\"error\":\"serialization failed: {}\"}}", e))
}

pub fn session_state_to_i32(state: SessionState) -> i32 {
    match state {
        SessionState::Idle => 0,
        SessionState::Lobby => 1,
        SessionState::Locating => 2,
        SessionState::Priming => 3,
        SessionState::Playing => 4,
        SessionState::Paused => 5,
        SessionState::Ending => 6,
    }
}

pub fn session_state_from_i32(code: i32) -> Option<SessionState> {
    match code {
        0 => Some(SessionState::Idle),
        1 => Some(SessionState::Lobby),
        2 => Some(SessionState::Locating),
        3 => Some(SessionState::Priming),
        4 => Some(SessionState::Playing),
        5 => Some(SessionState::Paused),
        6 => Some(SessionState::Ending),
        _ => None,
    }
}

pub fn push_outcome_to_i32(outcome: PushOutcome) -> i32 {
    match outcome {
        PushOutcome::Accepted => 0,
        PushOutcome::DroppedLate => 1,
        PushOutcome::DroppedOverflow => 2,
        PushOutcome::RecoveredResync => 3,
    }
}

/// Per-receiver audio pipeline combining `MediaPacket` decode, Opus decode,
/// `JitterBuffer`, `DriftController`, `LinearDriftResampler`, and `SessionState`.
pub struct ReceiverPipeline {
    pub jitter: JitterBuffer,
    pub resampler: LinearDriftResampler,
    pub drift: DriftController,
    pub decoder: OpusDecoder,
    pub session: SessionState,
    pub expected_epoch: u32,
    pub channels: usize,
    decode_scratch: Vec<f32>,
    pop_scratch: Vec<f32>,
    frame_scratch: Vec<f32>,
    resample_out: Vec<f32>,
}

impl ReceiverPipeline {
    pub fn new(
        capacity_frames: usize,
        channels: u8,
        sample_rate: u32,
        expected_epoch: u32,
    ) -> Result<Self, BridgeError> {
        if channels == 0 || channels > 2 {
            return Err(BridgeError::InvalidParam("channels must be 1 or 2"));
        }
        let jitter = JitterBuffer::new(capacity_frames, channels)?;
        let decoder = OpusDecoder::new(sample_rate, channels)?;
        let ch = channels as usize;
        Ok(Self {
            jitter,
            resampler: LinearDriftResampler::new(channels),
            drift: DriftController::new(TYPICAL_MAX_DRIFT_PPM),
            decoder,
            session: SessionState::Idle,
            expected_epoch,
            channels: ch,
            decode_scratch: vec![0.0; 5760 * ch],
            pop_scratch: Vec::with_capacity(2048 * ch),
            frame_scratch: vec![0.0; ch],
            resample_out: Vec::with_capacity(2048 * ch),
        })
    }

    /// Decodes a raw `MediaPacket` (with Opus payload) and pushes PCM into the `JitterBuffer`.
    pub fn decode_and_push_packet(
        &mut self,
        raw_packet: &[u8],
    ) -> Result<PushOutcome, BridgeError> {
        let pkt = MediaPacket::decode(raw_packet, self.expected_epoch)?;
        let decoded_frames =
            self.decoder
                .decode_float(pkt.payload, &mut self.decode_scratch, false)?;
        let sample_count = decoded_frames * self.channels;
        let outcome = self.jitter.push_packet(
            pkt.header.first_sample,
            &self.decode_scratch[..sample_count],
        )?;
        Ok(outcome)
    }

    /// Pops `requested_frames` from `JitterBuffer` and applies drift resampling into `out`.
    /// Returns the number of output frames written into `out`.
    pub fn pop_resampled_frames(
        &mut self,
        requested_frames: usize,
        error_samples: f64,
        measured_slope_ppm: f64,
        out: &mut [f32],
    ) -> Result<usize, BridgeError> {
        let max_out_frames = out.len() / self.channels;
        let target_frames = requested_frames.min(max_out_frames);
        if target_frames == 0 {
            return Ok(0);
        }

        let ratio = self.drift.update(error_samples, measured_slope_ppm);
        self.pop_scratch.clear();

        // Pull enough input frames to satisfy `target_frames` after resampling.
        let input_frames = ((target_frames as f64) * ratio).ceil() as usize + 2;
        for _ in 0..input_frames {
            let status = self.jitter.pop_frame(&mut self.frame_scratch)?;
            let _ = matches!(status, FrameStatus::Audio | FrameStatus::RecoveringFade);
            self.pop_scratch.extend_from_slice(&self.frame_scratch);
        }

        self.resample_out.clear();
        self.resampler
            .process_block(&self.pop_scratch, ratio, &mut self.resample_out);

        let avail_frames = (self.resample_out.len() / self.channels).min(target_frames);
        let copy_samples = avail_frames * self.channels;
        out[..copy_samples].copy_from_slice(&self.resample_out[..copy_samples]);
        Ok(avail_frames)
    }

    pub fn transition_session(&mut self, next: SessionState) -> bool {
        if self.session.can_transition_to(next) {
            self.session = next;
            true
        } else {
            false
        }
    }

    pub fn stats(&self) -> (JitterStats, usize) {
        (self.jitter.stats, self.jitter.len_frames())
    }
}

/// Async QUIC guest handle backed by a dedicated Tokio runtime for Android JNI calls.
pub struct GuestTransportHandle {
    runtime: Runtime,
    endpoint: QuicGuestEndpoint,
    connection: Mutex<Option<Connection>>,
}

impl GuestTransportHandle {
    pub fn connect(
        server_addr: SocketAddr,
        fingerprint: [u8; 32],
        room_id: [u8; 16],
        code: &str,
    ) -> Result<Self, BridgeError> {
        validate_lan_socket_addr(server_addr)
            .map_err(|_| BridgeError::InvalidParam("host must be an allowed LAN address"))?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(|e| BridgeError::Quic(QuicError::Io(e)))?;

        let bind_addr: SocketAddr = if server_addr.is_ipv6() {
            "[::]:0".parse().expect("valid v6 bind addr")
        } else {
            "0.0.0.0:0".parse().expect("valid v4 bind addr")
        };

        let (endpoint, conn) = runtime.block_on(async {
            let endpoint = QuicGuestEndpoint::bind_and_configure(bind_addr, fingerprint)?;
            let conn = endpoint.connect(server_addr).await?;
            let (mut send, mut recv) = conn.open_bi().await.map_err(QuicError::Connection)?;
            let client_kp = PakeKeypair::generate();
            write_control_msg(&mut send, &ControlEnvelope::new(ControlMessage::Join {
                guest_name: "Android speaker".to_string(),
                client_pubkey: client_kp.public,
                client_nonce: client_kp.nonce,
                reconnect_token: None,
            })).await.map_err(|e| QuicError::Io(std::io::Error::other(e.to_string())))?;
            let challenge = read_control_msg(&mut recv).await
                .map_err(|e| QuicError::Io(std::io::Error::other(e.to_string())))?;
            let (host_public, host_nonce) = match challenge.message {
                ControlMessage::AuthChallenge { host_pubkey, host_nonce } => (host_pubkey, host_nonce),
                _ => return Err(BridgeError::InvalidParam("host did not send auth challenge")),
            };
            let transcript = PakeTranscript {
                client_public: client_kp.public,
                host_public,
                client_nonce: client_kp.nonce,
                host_nonce,
            };
            let ctx = PakeContext { room_id, cert_fingerprint: fingerprint };
            let (client_proof, expected_host_proof) = client_kp.derive_proofs(host_public, transcript, ctx, code)
                .map_err(|_| BridgeError::InvalidParam("invalid room code"))?;
            write_control_msg(&mut send, &ControlEnvelope::new(ControlMessage::AuthProof { client_proof }))
                .await.map_err(|e| QuicError::Io(std::io::Error::other(e.to_string())))?;
            let approval = read_control_msg(&mut recv).await
                .map_err(|e| QuicError::Io(std::io::Error::other(e.to_string())))?;
            if let ControlMessage::Approve { host_proof, .. } = approval.message {
                verify_proof_ct(&expected_host_proof, &host_proof)
                    .map_err(|_| BridgeError::InvalidParam("host proof verification failed"))?;
            } else {
                return Err(BridgeError::InvalidParam("host rejected the room join"));
            }
            Ok((endpoint, conn))
        })?;

        Ok(Self {
            runtime,
            endpoint,
            connection: Mutex::new(Some(conn)),
        })
    }

    pub fn recv_datagram_into(
        &self,
        expected_epoch: u32,
        out: &mut [u8],
        timeout_ms: u64,
    ) -> Result<Option<usize>, BridgeError> {
        self.runtime.block_on(async {
            let guard = self.connection.lock().await;
            let Some(conn) = guard.as_ref() else {
                return Ok(None);
            };
            let fut = recv_media_datagram(conn, expected_epoch);
            match tokio::time::timeout(Duration::from_millis(timeout_ms), fut).await {
                Ok(Ok(pkt)) => {
                    let encoded = multiconnect_core::protocol::MediaPacket {
                        header: pkt.header,
                        payload: &pkt.payload,
                    };
                    let n = encoded.encode_into(out)?;
                    Ok(Some(n))
                }
                Ok(Err(e)) => Err(BridgeError::Quic(e)),
                Err(_) => Ok(None),
            }
        })
    }

    pub fn close(&self) {
        self.endpoint.close();
    }
}
