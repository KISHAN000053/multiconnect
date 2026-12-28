//! Minimal real host room used by the first Mac-to-Android milestone.
//! It sends a lawful generated tone fixture until a platform capture callback is wired.

use multiconnect_core::protocol::{MediaHeader, MediaPacket, PROTOCOL_VERSION};
use multiconnect_transport::auth::{
    generate_ephemeral_cert, GuestPakeSubmission, HostAdmissionManager, PakeKeypair,
    MAX_ROOM_GUESTS,
};
use multiconnect_transport::control::{
    read_control_msg, write_control_msg, ControlEnvelope, ControlMessage,
};
use multiconnect_transport::invite::{generate_8digit_code, OfflineInvite};
use multiconnect_transport::opus_codec::OpusEncoder;
use multiconnect_transport::quic::{send_media_datagram, QuicHostEndpoint};
use rand::RngCore;
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::sync::Arc;
use std::time::Duration;
use tokio::runtime::Runtime;
use tokio::sync::{Mutex, Semaphore};

const ADMISSION_TIMEOUT: Duration = Duration::from_secs(10);

pub struct RoomInvite {
    pub code: String,
    pub payload: String,
}

pub struct RoomHost {
    runtime: Option<Runtime>,
    endpoint: Arc<QuicHostEndpoint>,
}

impl Drop for RoomHost {
    fn drop(&mut self) {
        self.endpoint.close();
        let _ = self.runtime.take();
    }
}

impl RoomHost {
    pub fn start(host_name: &str) -> Result<(Self, RoomInvite), String> {
        let mut room_id = [0u8; 16];
        rand::thread_rng().fill_bytes(&mut room_id);
        let code = generate_8digit_code();
        let ip = local_lan_ip().ok_or_else(|| "No private LAN address is available".to_string())?;
        let cert = generate_ephemeral_cert().map_err(|e| e.to_string())?;
        let runtime = Runtime::new().map_err(|e| e.to_string())?;
        let endpoint = runtime.block_on(async {
            QuicHostEndpoint::bind(SocketAddr::new(ip, 0), cert.cert_der, cert.key_der)
                .map(Arc::new)
                .map_err(|e| e.to_string())
        })?;
        let port = endpoint.local_addr().map_err(|e| e.to_string())?.port();
        let invite = OfflineInvite::new(
            room_id,
            SocketAddr::new(ip, port),
            cert.fingerprint_sha256,
            code.clone(),
            unix_now(),
            host_name,
        )
        .map_err(|e| e.to_string())?;
        let payload = invite.to_qr_string().map_err(|e| e.to_string())?;
        let admission = Arc::new(Mutex::new(
            HostAdmissionManager::new(room_id, cert.fingerprint_sha256, code, unix_now())
                .map_err(|e| e.to_string())?,
        ));
        let task_endpoint = Arc::clone(&endpoint);
        runtime.spawn(async move {
            let slots = Arc::new(Semaphore::new(MAX_ROOM_GUESTS));
            while let Some(incoming) = task_endpoint.accept().await {
                let Ok(permit) = Arc::clone(&slots).try_acquire_owned() else {
                    incoming.refuse();
                    continue;
                };
                let admission = Arc::clone(&admission);
                tokio::spawn(async move {
                    let _permit = permit;
                    let result = tokio::time::timeout(ADMISSION_TIMEOUT, async {
                        let conn = incoming.await.ok()?;
                        admission
                            .lock()
                            .await
                            .check_can_attempt(conn.remote_address().ip(), unix_now())
                            .ok()?;
                        let (mut send, mut recv) = conn.accept_bi().await.ok()?;
                        let join = read_control_msg(&mut recv).await.ok()?;
                        let ControlMessage::Join {
                            guest_name,
                            client_pubkey,
                            client_nonce,
                            ..
                        } = join.message
                        else {
                            return None;
                        };
                        let host_kp = PakeKeypair::generate();
                        write_control_msg(
                            &mut send,
                            &ControlEnvelope::new(ControlMessage::AuthChallenge {
                                host_pubkey: host_kp.public,
                                host_nonce: host_kp.nonce,
                            }),
                        )
                        .await
                        .ok()?;
                        let proof = read_control_msg(&mut recv).await.ok()?;
                        let ControlMessage::AuthProof { client_proof } = proof.message else {
                            return None;
                        };
                        let (guest_id, host_proof, grant) = {
                            let mut mgr = admission.lock().await;
                            let (guest_id, host_proof) = mgr
                                .verify_pake_and_queue(
                                    GuestPakeSubmission {
                                        peer_ip: conn.remote_address().ip(),
                                        guest_name,
                                        client_public: client_pubkey,
                                        client_nonce,
                                        client_proof,
                                    },
                                    &host_kp,
                                    unix_now(),
                                )
                                .ok()?;
                            let grant = match mgr.approve_guest(guest_id, unix_now()) {
                                Ok(grant) => grant,
                                Err(_) => {
                                    mgr.forget_guest(guest_id);
                                    return None;
                                }
                            };
                            (guest_id, host_proof, grant)
                        };
                        Some((conn, send, recv, guest_id, host_proof, grant))
                    })
                    .await;
                    let Ok(Some((conn, mut send, _recv, guest_id, host_proof, grant))) = result
                    else {
                        return;
                    };

                    async {
                        let approval = ControlEnvelope::new(ControlMessage::Approve {
                            guest_id,
                            host_proof,
                            epoch: 1,
                            reconnect_token: grant.token,
                            reconnect_ttl_secs: 30,
                        });
                        if !matches!(
                            tokio::time::timeout(
                                ADMISSION_TIMEOUT,
                                write_control_msg(&mut send, &approval)
                            )
                            .await,
                            Ok(Ok(()))
                        ) {
                            return;
                        }
                        let mut encoder = match OpusEncoder::new(48_000, 2, 96_000) {
                            Ok(e) => e,
                            Err(_) => return,
                        };
                        let mut pcm = [0.0_f32; 240 * 2];
                        let mut opus = [0u8; 1100];
                        let mut sequence = 0u32;
                        loop {
                            for (i, sample) in pcm.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                                let value =
                                    ((sequence as usize * 240 + i) as f32 * 0.0575959).sin() * 0.18;
                                sample[0] = value;
                                sample[1] = value;
                            }
                            let Ok(n) = encoder.encode_float(&pcm, &mut opus) else {
                                return;
                            };
                            let packet = MediaPacket {
                                header: MediaHeader {
                                    version: PROTOCOL_VERSION,
                                    flags: 0,
                                    epoch: 1,
                                    stream: 0,
                                    sequence,
                                    first_sample: sequence as u64 * 240,
                                    frame_count: 240,
                                    payload_length: n as u16,
                                },
                                payload: &opus[..n],
                            };
                            if send_media_datagram(&conn, &packet).is_err() {
                                return;
                            }
                            sequence = sequence.wrapping_add(1);
                            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                        }
                    }
                    .await;
                    conn.close(0u32.into(), b"session ended");
                    admission.lock().await.forget_guest(guest_id);
                });
            }
        });
        Ok((
            Self {
                runtime: Some(runtime),
                endpoint,
            },
            RoomInvite {
                code: invite.code,
                payload,
            },
        ))
    }
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn local_lan_ip() -> Option<IpAddr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("8.8.8.8:80").ok()?;
    let ip = socket.local_addr().ok()?.ip();
    if ip.is_loopback() || ip.is_unspecified() {
        None
    } else {
        Some(ip)
    }
}
