use crate::auth::PinnedCertVerifier;
use bytes::Bytes;
use multiconnect_core::protocol::{MediaHeader, MediaPacket, ProtocolError, HEADER_LEN};
use quinn::crypto::rustls::{QuicClientConfig, QuicServerConfig};
use quinn::{ClientConfig, Connection, Endpoint, ServerConfig, TransportConfig};
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use std::net::SocketAddr;
use std::sync::Arc;
use thiserror::Error;

/// Maximum Opus payload per QUIC datagram (~1100 B) so `HEADER_LEN (24) + payload <= 1124 B`
/// fits comfortably inside a standard 1200 B QUIC initial/path MTU without fragmentation.
pub const MAX_DATAGRAM_MEDIA_PAYLOAD: usize = 1100;

#[derive(Debug, Error)]
pub enum QuicError {
    #[error("TLS configuration error: {0}")]
    Tls(#[from] rustls::Error),
    #[error("QUIC configuration error: {0}")]
    QuicConfig(String),
    #[error("QUIC connection error: {0}")]
    Connect(#[from] quinn::ConnectError),
    #[error("QUIC connection lost: {0}")]
    Connection(#[from] quinn::ConnectionError),
    #[error("QUIC datagram send error: {0}")]
    SendDatagram(#[from] quinn::SendDatagramError),
    #[error("media protocol error: {0:?}")]
    Protocol(ProtocolError),
    #[error("datagram payload {len} exceeds {MAX_DATAGRAM_MEDIA_PAYLOAD} bytes")]
    DatagramPayloadTooLarge { len: usize },
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

#[allow(deprecated)]
fn ring_provider() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}

fn ensure_crypto_provider() {
    let _ = ring_provider().install_default();
}

fn build_transport_config() -> TransportConfig {
    let mut cfg = TransportConfig::default();
    // The current protocol needs one bidirectional control stream and datagrams.
    // Keep a small allowance for control streams, but bound per-peer receive memory.
    cfg.max_concurrent_bidi_streams(4u32.into());
    cfg.max_concurrent_uni_streams(0u32.into());
    cfg.stream_receive_window((64 * 1024u32).into());
    cfg.receive_window((256 * 1024u32).into());
    cfg.datagram_receive_buffer_size(Some(256 * 1024));
    cfg.datagram_send_buffer_size(256 * 1024);
    cfg
}

pub fn build_host_server_config(
    cert_der: CertificateDer<'static>,
    key_der: PrivateKeyDer<'static>,
) -> Result<ServerConfig, QuicError> {
    ensure_crypto_provider();
    let mut tls_cfg = rustls::ServerConfig::builder_with_provider(Arc::new(ring_provider()))
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_no_client_auth()
        .with_single_cert(vec![cert_der], key_der)?;
    // Disable 0-RTT early data so state-changing admission/control messages cannot be replayed.
    tls_cfg.max_early_data_size = 0;

    let quic_tls =
        QuicServerConfig::try_from(tls_cfg).map_err(|e| QuicError::QuicConfig(e.to_string()))?;
    let mut server_cfg = ServerConfig::with_crypto(Arc::new(quic_tls));
    server_cfg.transport_config(Arc::new(build_transport_config()));
    Ok(server_cfg)
}

pub fn build_guest_client_config(
    expected_fingerprint: [u8; 32],
) -> Result<ClientConfig, QuicError> {
    ensure_crypto_provider();
    let verifier = Arc::new(PinnedCertVerifier::new(expected_fingerprint));
    let mut tls_cfg = rustls::ClientConfig::builder_with_provider(Arc::new(ring_provider()))
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();
    tls_cfg.enable_early_data = false;

    let quic_tls =
        QuicClientConfig::try_from(tls_cfg).map_err(|e| QuicError::QuicConfig(e.to_string()))?;
    let mut client_cfg = ClientConfig::new(Arc::new(quic_tls));
    client_cfg.transport_config(Arc::new(build_transport_config()));
    Ok(client_cfg)
}

pub struct QuicHostEndpoint {
    endpoint: Endpoint,
}

impl QuicHostEndpoint {
    pub fn bind(
        bind_addr: SocketAddr,
        cert_der: CertificateDer<'static>,
        key_der: PrivateKeyDer<'static>,
    ) -> Result<Self, QuicError> {
        let server_cfg = build_host_server_config(cert_der, key_der)?;
        let endpoint = Endpoint::server(server_cfg, bind_addr)?;
        Ok(Self { endpoint })
    }

    pub fn local_addr(&self) -> Result<SocketAddr, QuicError> {
        Ok(self.endpoint.local_addr()?)
    }

    pub async fn accept(&self) -> Option<quinn::Incoming> {
        self.endpoint.accept().await
    }

    pub fn close(&self) {
        self.endpoint.close(0u32.into(), b"host_closed");
    }
}

pub struct QuicGuestEndpoint {
    endpoint: Endpoint,
}

impl QuicGuestEndpoint {
    pub fn bind_and_configure(
        bind_addr: SocketAddr,
        expected_fingerprint: [u8; 32],
    ) -> Result<Self, QuicError> {
        let mut endpoint = Endpoint::client(bind_addr)?;
        endpoint.set_default_client_config(build_guest_client_config(expected_fingerprint)?);
        Ok(Self { endpoint })
    }

    pub async fn connect(&self, server_addr: SocketAddr) -> Result<Connection, QuicError> {
        let connecting = self.endpoint.connect(server_addr, "multiconnect.local")?;
        Ok(connecting.await?)
    }

    pub fn close(&self) {
        self.endpoint.close(0u32.into(), b"guest_closed");
    }
}

/// Encodes and sends a `MediaPacket` over an unreliable QUIC datagram (max 1100 B payload).
pub fn send_media_datagram(conn: &Connection, packet: &MediaPacket<'_>) -> Result<(), QuicError> {
    if packet.payload.len() > MAX_DATAGRAM_MEDIA_PAYLOAD {
        return Err(QuicError::DatagramPayloadTooLarge {
            len: packet.payload.len(),
        });
    }
    let mut buf = [0u8; HEADER_LEN + MAX_DATAGRAM_MEDIA_PAYLOAD];
    let written = packet.encode_into(&mut buf).map_err(QuicError::Protocol)?;
    conn.send_datagram(Bytes::copy_from_slice(&buf[..written]))?;
    Ok(())
}

/// Owned decoded datagram returned from `recv_media_datagram`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnedMediaPacket {
    pub header: MediaHeader,
    pub payload: Vec<u8>,
}

/// Receives and validates a `MediaPacket` datagram against `expected_epoch`.
pub async fn recv_media_datagram(
    conn: &Connection,
    expected_epoch: u32,
) -> Result<OwnedMediaPacket, QuicError> {
    let bytes = conn.read_datagram().await?;
    let pkt = MediaPacket::decode(&bytes, expected_epoch).map_err(QuicError::Protocol)?;
    Ok(OwnedMediaPacket {
        header: pkt.header,
        payload: pkt.payload.to_vec(),
    })
}
