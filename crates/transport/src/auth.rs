//! Authentication, ephemeral TLS 1.3 certificate pinning, PAKE, and admission state machine.
//!
//! The existing wire protocol uses a custom X25519 + HKDF-SHA256 + HMAC-SHA256
//! code-confirmation exchange inside fingerprint-pinned TLS 1.3.
//! This is not OPAQUE or an independently audited password-authenticated protocol.
//! The code protects admission only within the trusted, pinned-TLS design.

use crate::invite::{
    parse_8digit_code, validate_host_name, InviteError, RoomAdmissionLimiter, INVITE_TTL_SECS,
};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use multiconnect_core::protocol::PROTOCOL_VERSION;
use rand::RngCore;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, Error as TlsError, PeerIncompatible, SignatureScheme};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::net::IpAddr;
use subtle::ConstantTimeEq;
use thiserror::Error;
use x25519_dalek::{PublicKey, StaticSecret};

pub const RECONNECT_GRANT_TTL_SECS: u64 = 30;
pub const MAX_ROOM_GUESTS: usize = 16;
const PAKE_DOMAIN: &[u8] = b"multiconnect-pake-v1";

type HmacSha256 = Hmac<Sha256>;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum AuthError {
    #[error("certificate generation failed: {0}")]
    CertGen(String),
    #[error("invite validation error: {0}")]
    Invite(#[from] InviteError),
    #[error("PAKE authentication failed")]
    PakeFailed,
    #[error("host rejected guest: {0}")]
    HostRejected(String),
    #[error("guest {0} is not in a valid state for this transition")]
    InvalidState(u32),
    #[error("invalid or expired reconnect grant")]
    InvalidReconnectGrant,
    #[error("guest {0} was kicked")]
    Kicked(u32),
}

pub struct EphemeralCert {
    pub cert_der: CertificateDer<'static>,
    pub key_der: PrivateKeyDer<'static>,
    pub fingerprint_sha256: [u8; 32],
}

/// Generates an ephemeral TLS 1.3 self-signed certificate and its SHA-256 DER fingerprint.
pub fn generate_ephemeral_cert() -> Result<EphemeralCert, AuthError> {
    let cert = rcgen::generate_simple_self_signed(vec!["multiconnect.local".to_string()])
        .map_err(|e| AuthError::CertGen(e.to_string()))?;
    let cert_der = cert.cert.der().clone();
    let key_der = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(cert.key_pair.serialize_der()));
    let fingerprint_sha256: [u8; 32] = Sha256::digest(cert_der.as_ref()).into();
    Ok(EphemeralCert {
        cert_der,
        key_der,
        fingerprint_sha256,
    })
}

/// TLS 1.3 `ServerCertVerifier` that pins the server's leaf certificate to an offline SHA-256 digest.
#[derive(Debug)]
pub struct PinnedCertVerifier {
    expected_fingerprint: [u8; 32],
}

impl PinnedCertVerifier {
    pub fn new(expected_fingerprint: [u8; 32]) -> Self {
        Self {
            expected_fingerprint,
        }
    }
}

#[allow(deprecated)]
fn ring_verification_algorithms() -> &'static rustls::crypto::WebPkiSupportedAlgorithms {
    static ALGOS: std::sync::OnceLock<rustls::crypto::WebPkiSupportedAlgorithms> =
        std::sync::OnceLock::new();
    ALGOS.get_or_init(|| rustls::crypto::ring::default_provider().signature_verification_algorithms)
}
impl ServerCertVerifier for PinnedCertVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, TlsError> {
        let actual: [u8; 32] = Sha256::digest(end_entity.as_ref()).into();
        if actual.ct_eq(&self.expected_fingerprint).into() {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(TlsError::InvalidCertificate(
                rustls::CertificateError::ApplicationVerificationFailure,
            ))
        }
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        Err(TlsError::PeerIncompatible(
            PeerIncompatible::Tls12NotOffered,
        ))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, ring_verification_algorithms())
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        ring_verification_algorithms().supported_schemes()
    }
}

#[derive(Debug, Clone, Copy)]
pub struct PakeContext {
    pub room_id: [u8; 16],
    pub cert_fingerprint: [u8; 32],
}

#[derive(Debug, Clone, Copy)]
pub struct PakeTranscript {
    pub client_public: [u8; 32],
    pub host_public: [u8; 32],
    pub client_nonce: [u8; 16],
    pub host_nonce: [u8; 16],
}

#[derive(Debug, Clone)]
pub struct GuestPakeSubmission {
    pub peer_ip: IpAddr,
    pub guest_name: String,
    pub client_public: [u8; 32],
    pub client_nonce: [u8; 16],
    pub client_proof: [u8; 32],
}

pub struct PakeKeypair {
    secret: StaticSecret,
    pub public: [u8; 32],
    pub nonce: [u8; 16],
}

impl PakeKeypair {
    pub fn generate() -> Self {
        let mut rng = rand::thread_rng();
        let secret = StaticSecret::random_from_rng(&mut rng);
        let public = PublicKey::from(&secret).to_bytes();
        let mut nonce = [0u8; 16];
        rng.fill_bytes(&mut nonce);
        Self {
            secret,
            public,
            nonce,
        }
    }

    pub fn derive_proofs(
        &self,
        peer_public: [u8; 32],
        transcript: PakeTranscript,
        ctx: PakeContext,
        code: &str,
    ) -> Result<([u8; 32], [u8; 32]), AuthError> {
        let clean_code = parse_8digit_code(code)?;
        let peer_pk = PublicKey::from(peer_public);
        let shared = self.secret.diffie_hellman(&peer_pk);
        if !shared.was_contributory() {
            return Err(AuthError::PakeFailed);
        }

        let mut salt_hasher = Sha256::new();
        salt_hasher.update(PAKE_DOMAIN);
        salt_hasher.update([PROTOCOL_VERSION]);
        salt_hasher.update(ctx.room_id);
        salt_hasher.update(ctx.cert_fingerprint);
        salt_hasher.update(clean_code.as_bytes());
        salt_hasher.update(transcript.client_nonce);
        salt_hasher.update(transcript.host_nonce);
        let salt = salt_hasher.finalize();

        let mut ikm = Vec::with_capacity(96);
        ikm.extend_from_slice(shared.as_bytes());
        ikm.extend_from_slice(&transcript.client_public);
        ikm.extend_from_slice(&transcript.host_public);

        let hk = Hkdf::<Sha256>::new(Some(&salt), &ikm);
        let mut prk = [0u8; 32];
        hk.expand(b"session-key", &mut prk)
            .map_err(|_| AuthError::PakeFailed)?;

        let mut c_mac =
            <HmacSha256 as Mac>::new_from_slice(&prk).map_err(|_| AuthError::PakeFailed)?;
        c_mac.update(b"client-proof");
        c_mac.update(&transcript.client_public);
        c_mac.update(&transcript.host_public);
        let client_proof: [u8; 32] = c_mac.finalize().into_bytes().into();

        let mut h_mac =
            <HmacSha256 as Mac>::new_from_slice(&prk).map_err(|_| AuthError::PakeFailed)?;
        h_mac.update(b"host-proof");
        h_mac.update(&transcript.host_public);
        h_mac.update(&transcript.client_public);
        let host_proof: [u8; 32] = h_mac.finalize().into_bytes().into();

        Ok((client_proof, host_proof))
    }
}

pub fn verify_proof_ct(expected: &[u8; 32], actual: &[u8; 32]) -> Result<(), AuthError> {
    if expected.ct_eq(actual).into() {
        Ok(())
    } else {
        Err(AuthError::PakeFailed)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuestAdmissionState {
    PendingPake,
    PendingHostApproval,
    Admitted,
    Rejected,
    Kicked,
}

#[derive(Debug, Clone)]
pub struct ReconnectGrant {
    pub token: [u8; 32],
    pub guest_id: u32,
    pub expires_at_unix_secs: u64,
}

#[derive(Debug, Clone)]
pub struct GuestRecord {
    pub guest_id: u32,
    pub name: String,
    pub peer_ip: IpAddr,
    pub state: GuestAdmissionState,
}

/// Host-side admission, PAKE verification, host-approval state machine, and 30s reconnect grants.
pub struct HostAdmissionManager {
    pub room_id: [u8; 16],
    pub cert_fingerprint: [u8; 32],
    active_code: String,
    invite_expires_at: u64,
    limiter: RoomAdmissionLimiter,
    next_guest_id: u32,
    guests: HashMap<u32, GuestRecord>,
    reconnect_grants: HashMap<[u8; 32], ReconnectGrant>,
    room_ended: bool,
}

impl HostAdmissionManager {
    pub fn new(
        room_id: [u8; 16],
        cert_fingerprint: [u8; 32],
        code: String,
        now_unix_secs: u64,
    ) -> Result<Self, AuthError> {
        let clean_code = parse_8digit_code(&code)?;
        Ok(Self {
            room_id,
            cert_fingerprint,
            active_code: clean_code,
            invite_expires_at: now_unix_secs.saturating_add(INVITE_TTL_SECS),
            limiter: RoomAdmissionLimiter::new(5, 60),
            next_guest_id: 1,
            guests: HashMap::new(),
            reconnect_grants: HashMap::new(),
            room_ended: false,
        })
    }

    pub fn set_room_locked(&mut self, locked: bool) {
        self.limiter.set_locked(locked);
    }

    pub fn check_can_attempt(
        &mut self,
        peer_ip: IpAddr,
        now_unix_secs: u64,
    ) -> Result<(), AuthError> {
        if self.room_ended {
            return Err(AuthError::HostRejected("room ended".to_string()));
        }
        self.limiter.check_allowed(peer_ip, now_unix_secs)?;
        if now_unix_secs >= self.invite_expires_at {
            return Err(AuthError::Invite(InviteError::Expired {
                expires_at: self.invite_expires_at,
                now: now_unix_secs,
            }));
        }
        Ok(())
    }

    pub fn verify_pake_and_queue(
        &mut self,
        submission: GuestPakeSubmission,
        host_kp: &PakeKeypair,
        now_unix_secs: u64,
    ) -> Result<(u32, [u8; 32]), AuthError> {
        self.check_can_attempt(submission.peer_ip, now_unix_secs)?;
        validate_host_name(&submission.guest_name)?;
        let ctx = PakeContext {
            room_id: self.room_id,
            cert_fingerprint: self.cert_fingerprint,
        };
        let transcript = PakeTranscript {
            client_public: submission.client_public,
            host_public: host_kp.public,
            client_nonce: submission.client_nonce,
            host_nonce: host_kp.nonce,
        };
        let proof = host_kp
            .derive_proofs(submission.client_public, transcript, ctx, &self.active_code)
            .and_then(|(expected, host)| {
                verify_proof_ct(&expected, &submission.client_proof)?;
                Ok(host)
            });
        let host_proof = match proof {
            Ok(host) => host,
            Err(err) => {
                self.limiter
                    .record_failure(submission.peer_ip, now_unix_secs);
                return Err(err);
            }
        };
        self.limiter.clear_peer(submission.peer_ip);
        self.guests.retain(|_, rec| {
            !matches!(
                rec.state,
                GuestAdmissionState::Rejected | GuestAdmissionState::Kicked
            )
        });
        if self.guests.len() >= MAX_ROOM_GUESTS {
            return Err(AuthError::HostRejected("room capacity reached".to_string()));
        }
        let guest_id = self.next_guest_id;
        self.next_guest_id = self
            .next_guest_id
            .checked_add(1)
            .ok_or_else(|| AuthError::HostRejected("guest identifiers exhausted".to_string()))?;
        self.guests.insert(
            guest_id,
            GuestRecord {
                guest_id,
                name: submission.guest_name,
                peer_ip: submission.peer_ip,
                state: GuestAdmissionState::PendingHostApproval,
            },
        );
        Ok((guest_id, host_proof))
    }

    pub fn approve_guest(
        &mut self,
        guest_id: u32,
        now_unix_secs: u64,
    ) -> Result<ReconnectGrant, AuthError> {
        let rec = self
            .guests
            .get_mut(&guest_id)
            .ok_or(AuthError::InvalidState(guest_id))?;
        if rec.state != GuestAdmissionState::PendingHostApproval {
            return Err(AuthError::InvalidState(guest_id));
        }
        rec.state = GuestAdmissionState::Admitted;
        Ok(self.issue_reconnect_grant(guest_id, now_unix_secs))
    }

    pub fn reject_guest(&mut self, guest_id: u32) -> Result<(), AuthError> {
        let rec = self
            .guests
            .get_mut(&guest_id)
            .ok_or(AuthError::InvalidState(guest_id))?;
        rec.state = GuestAdmissionState::Rejected;
        Ok(())
    }

    /// Kicks a guest and immediately invalidates any 30s reconnect grants for that guest.
    pub fn kick_guest(&mut self, guest_id: u32) -> Result<(), AuthError> {
        let rec = self
            .guests
            .get_mut(&guest_id)
            .ok_or(AuthError::InvalidState(guest_id))?;
        rec.state = GuestAdmissionState::Kicked;
        self.reconnect_grants.retain(|_, g| g.guest_id != guest_id);
        Ok(())
    }

    /// Ends the room and invalidates all reconnect grants.
    pub fn end_room(&mut self) {
        self.room_ended = true;
        self.reconnect_grants.clear();
    }

    pub fn issue_reconnect_grant(&mut self, guest_id: u32, now_unix_secs: u64) -> ReconnectGrant {
        self.reconnect_grants.retain(|_, grant| {
            grant.guest_id != guest_id && grant.expires_at_unix_secs > now_unix_secs
        });
        let mut token = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut token);
        let grant = ReconnectGrant {
            token,
            guest_id,
            expires_at_unix_secs: now_unix_secs.saturating_add(RECONNECT_GRANT_TTL_SECS),
        };
        self.reconnect_grants.insert(token, grant.clone());
        grant
    }

    /// Consumes and rotates a valid 30s reconnect grant, rejecting kicked/ended/expired grants.
    pub fn redeem_reconnect_grant(
        &mut self,
        token: [u8; 32],
        now_unix_secs: u64,
    ) -> Result<ReconnectGrant, AuthError> {
        if self.room_ended {
            return Err(AuthError::InvalidReconnectGrant);
        }
        let grant = self
            .reconnect_grants
            .remove(&token)
            .ok_or(AuthError::InvalidReconnectGrant)?;
        if now_unix_secs >= grant.expires_at_unix_secs {
            return Err(AuthError::InvalidReconnectGrant);
        }
        let rec = self
            .guests
            .get(&grant.guest_id)
            .ok_or(AuthError::InvalidReconnectGrant)?;
        if rec.state != GuestAdmissionState::Admitted {
            return Err(AuthError::Kicked(grant.guest_id));
        }
        Ok(self.issue_reconnect_grant(grant.guest_id, now_unix_secs))
    }

    /// Removes a disconnected guest when the caller does not support reconnect.
    pub fn forget_guest(&mut self, guest_id: u32) {
        self.guests.remove(&guest_id);
        self.reconnect_grants
            .retain(|_, grant| grant.guest_id != guest_id);
    }

    pub fn guest_state(&self, guest_id: u32) -> Option<GuestAdmissionState> {
        self.guests.get(&guest_id).map(|g| g.state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_invalid_peer_key_and_counts_failed_attempt() {
        let now = 1_700_000_000;
        let mut mgr = HostAdmissionManager::new([1; 16], [2; 32], "12345678".into(), now).unwrap();
        let host = PakeKeypair::generate();
        let peer = "192.168.1.50".parse().unwrap();
        for _ in 0..5 {
            assert_eq!(
                mgr.verify_pake_and_queue(
                    GuestPakeSubmission {
                        peer_ip: peer,
                        guest_name: "Test".into(),
                        client_public: [0; 32],
                        client_nonce: [0; 16],
                        client_proof: [0; 32],
                    },
                    &host,
                    now
                )
                .unwrap_err(),
                AuthError::PakeFailed
            );
        }
        assert!(matches!(
            mgr.check_can_attempt(peer, now),
            Err(AuthError::Invite(InviteError::RateLimited { .. }))
        ));
        assert!(mgr.guests.is_empty());
    }

    #[test]
    fn guest_records_are_bounded_and_disconnection_releases_capacity() {
        let now = 1_700_000_000;
        let ctx = PakeContext {
            room_id: [1; 16],
            cert_fingerprint: [2; 32],
        };
        let mut mgr =
            HostAdmissionManager::new(ctx.room_id, ctx.cert_fingerprint, "12345678".into(), now)
                .unwrap();
        let host = PakeKeypair::generate();
        let client = PakeKeypair::generate();
        let transcript = PakeTranscript {
            client_public: client.public,
            host_public: host.public,
            client_nonce: client.nonce,
            host_nonce: host.nonce,
        };
        let (client_proof, _) = client
            .derive_proofs(host.public, transcript, ctx, "12345678")
            .unwrap();
        let submission = GuestPakeSubmission {
            peer_ip: "192.168.1.50".parse().unwrap(),
            guest_name: "Test".into(),
            client_public: client.public,
            client_nonce: client.nonce,
            client_proof,
        };
        for _ in 0..MAX_ROOM_GUESTS {
            mgr.verify_pake_and_queue(submission.clone(), &host, now)
                .unwrap();
        }
        assert!(matches!(
            mgr.verify_pake_and_queue(submission.clone(), &host, now),
            Err(AuthError::HostRejected(_))
        ));
        let grant = mgr.approve_guest(1, now).unwrap();
        mgr.forget_guest(1);
        assert_eq!(
            mgr.redeem_reconnect_grant(grant.token, now).unwrap_err(),
            AuthError::InvalidReconnectGrant
        );
        assert!(mgr.verify_pake_and_queue(submission, &host, now).is_ok());
        assert_eq!(mgr.guests.len(), MAX_ROOM_GUESTS);
    }

    #[test]
    fn pake_and_reconnect_grant_lifecycle() {
        let cert = generate_ephemeral_cert().unwrap();
        let now = 1_700_000_000;
        let room_id = [0x42; 16];
        let code = "12345678".to_string();
        let mut mgr =
            HostAdmissionManager::new(room_id, cert.fingerprint_sha256, code.clone(), now).unwrap();

        let client_kp = PakeKeypair::generate();
        let host_kp = PakeKeypair::generate();
        let ctx = PakeContext {
            room_id,
            cert_fingerprint: cert.fingerprint_sha256,
        };
        let (client_proof, expected_host_proof) = client_kp
            .derive_proofs(
                host_kp.public,
                PakeTranscript {
                    client_public: client_kp.public,
                    host_public: host_kp.public,
                    client_nonce: client_kp.nonce,
                    host_nonce: host_kp.nonce,
                },
                ctx,
                &code,
            )
            .unwrap();

        let peer: IpAddr = "192.168.1.50".parse().unwrap();
        let (guest_id, host_proof) = mgr
            .verify_pake_and_queue(
                GuestPakeSubmission {
                    peer_ip: peer,
                    guest_name: "Pixel".to_string(),
                    client_public: client_kp.public,
                    client_nonce: client_kp.nonce,
                    client_proof,
                },
                &host_kp,
                now + 5,
            )
            .unwrap();
        assert!(verify_proof_ct(&expected_host_proof, &host_proof).is_ok());
        assert_eq!(
            mgr.guest_state(guest_id),
            Some(GuestAdmissionState::PendingHostApproval)
        );

        let grant = mgr.approve_guest(guest_id, now + 6).unwrap();
        let rotated = mgr.redeem_reconnect_grant(grant.token, now + 20).unwrap();
        assert_eq!(rotated.guest_id, guest_id);

        // Kick invalidates reconnect grant immediately.
        mgr.kick_guest(guest_id).unwrap();
        assert_eq!(
            mgr.redeem_reconnect_grant(rotated.token, now + 21)
                .unwrap_err(),
            AuthError::InvalidReconnectGrant
        );
    }
}
