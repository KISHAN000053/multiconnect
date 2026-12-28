use rand::Rng;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use thiserror::Error;

pub const INVITE_VERSION: u8 = 1;
pub const INVITE_TTL_SECS: u64 = 120;
pub const MAX_HOST_NAME_LEN: usize = 64;
pub const MAX_QR_PAYLOAD_LEN: usize = 512;
pub const CODE_LEN: usize = 8;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum InviteError {
    #[error("invite payload is empty or exceeds {MAX_QR_PAYLOAD_LEN} bytes")]
    PayloadLength,
    #[error("invite contains control characters or disallowed delimiter")]
    InvalidCharacters,
    #[error("arbitrary URLs are rejected; expected MC1 invite format")]
    ArbitraryUrlRejected,
    #[error("unsupported invite version: {0}")]
    UnsupportedVersion(u8),
    #[error("invalid or missing field: {0}")]
    InvalidField(&'static str),
    #[error("host name must be 1..={MAX_HOST_NAME_LEN} printable characters")]
    InvalidHostName,
    #[error("address is not an allowed local/LAN IPv4 or scoped IPv6 address")]
    DisallowedAddress,
    #[error("port must be non-zero")]
    InvalidPort,
    #[error("8-digit invite code must contain exactly 8 ASCII digits")]
    InvalidCode,
    #[error("invite expired at {expires_at} (now={now})")]
    Expired { expires_at: u64, now: u64 },
    #[error("invite expiry exceeds maximum 2-minute TTL")]
    ExpiryTooFarInFuture,
    #[error("room is locked")]
    RoomLocked,
    #[error("rate limit exceeded; retry after {retry_after_secs}s")]
    RateLimited { retry_after_secs: u64 },
}

/// Validates that `addr` is a local/LAN IPv4 or scoped/ULA IPv6 address with a non-zero port.
///
/// Explicitly rejects:
/// - Loopback (`127.0.0.0/8`, `::1`) in guest invites
/// - Unspecified (`0.0.0.0`, `::`)
/// - Multicast (`224.0.0.0/4`, `ff00::/8`)
/// - Broadcast (`255.255.255.255`)
/// - Public/global IPv4 and global IPv6 addresses
/// - Unscoped link-local IPv6 (`fe80::/10` with `scope_id == 0`)
pub fn validate_lan_socket_addr(addr: SocketAddr) -> Result<(), InviteError> {
    if addr.port() == 0 {
        return Err(InviteError::InvalidPort);
    }
    match addr {
        SocketAddr::V4(v4) => validate_lan_ipv4(*v4.ip()),
        SocketAddr::V6(v6) => validate_lan_ipv6(*v6.ip(), v6.scope_id()),
    }
}

fn validate_lan_ipv4(ip: Ipv4Addr) -> Result<(), InviteError> {
    if ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || ip.is_broadcast()
        || ip.is_documentation()
    {
        return Err(InviteError::DisallowedAddress);
    }
    if ip.is_private() || ip.is_link_local() {
        Ok(())
    } else {
        Err(InviteError::DisallowedAddress)
    }
}

fn validate_lan_ipv6(ip: Ipv6Addr, scope_id: u32) -> Result<(), InviteError> {
    if ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() {
        return Err(InviteError::DisallowedAddress);
    }
    let segments = ip.segments();
    let is_ula = (segments[0] & 0xfe00) == 0xfc00;
    let is_link_local = (segments[0] & 0xffc0) == 0xfe80;
    if is_ula || (is_link_local && scope_id != 0) {
        Ok(())
    } else {
        Err(InviteError::DisallowedAddress)
    }
}

pub fn validate_host_name(name: &str) -> Result<(), InviteError> {
    if name.is_empty() || name.len() > MAX_HOST_NAME_LEN {
        return Err(InviteError::InvalidHostName);
    }
    if name.chars().any(|c| c.is_control() || c == '|') {
        return Err(InviteError::InvalidCharacters);
    }
    Ok(())
}

/// Generates a random 8-digit ASCII numeric code (e.g. `"04829173"`).
pub fn generate_8digit_code() -> String {
    let mut rng = rand::thread_rng();
    let val: u32 = rng.gen_range(0..100_000_000);
    format!("{val:08}")
}

/// Formats an 8-digit code as `XXXX-XXXX` for human display.
pub fn format_code_grouped(code: &str) -> Result<String, InviteError> {
    let clean = parse_8digit_code(code)?;
    Ok(format!("{}-{}", &clean[..4], &clean[4..]))
}

/// Parses an 8-digit code (`"12345678"` or `"1234-5678"`), rejecting control chars or non-digits.
pub fn parse_8digit_code(input: &str) -> Result<String, InviteError> {
    if input.chars().any(|c| c.is_control()) {
        return Err(InviteError::InvalidCharacters);
    }
    let stripped: String = input.chars().filter(|&c| c != '-').collect();
    if stripped.len() != CODE_LEN || !stripped.bytes().all(|b| b.is_ascii_digit()) {
        return Err(InviteError::InvalidCode);
    }
    Ok(stripped)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfflineInvite {
    pub version: u8,
    pub room_id: [u8; 16],
    pub addr: SocketAddr,
    pub cert_fingerprint: [u8; 32],
    pub code: String,
    pub expires_at_unix_secs: u64,
    pub host_name: String,
}

impl OfflineInvite {
    pub fn new(
        room_id: [u8; 16],
        addr: SocketAddr,
        cert_fingerprint: [u8; 32],
        code: String,
        now_unix_secs: u64,
        host_name: impl Into<String>,
    ) -> Result<Self, InviteError> {
        validate_lan_socket_addr(addr)?;
        let code = parse_8digit_code(&code)?;
        let host_name = host_name.into();
        validate_host_name(&host_name)?;
        Ok(Self {
            version: INVITE_VERSION,
            room_id,
            addr,
            cert_fingerprint,
            code,
            expires_at_unix_secs: now_unix_secs.saturating_add(INVITE_TTL_SECS),
            host_name,
        })
    }

    pub fn is_expired(&self, now_unix_secs: u64) -> bool {
        now_unix_secs >= self.expires_at_unix_secs
    }

    pub fn check_not_expired(&self, now_unix_secs: u64) -> Result<(), InviteError> {
        if self.is_expired(now_unix_secs) {
            return Err(InviteError::Expired {
                expires_at: self.expires_at_unix_secs,
                now: now_unix_secs,
            });
        }
        if self.expires_at_unix_secs > now_unix_secs.saturating_add(INVITE_TTL_SECS + 5) {
            return Err(InviteError::ExpiryTooFarInFuture);
        }
        Ok(())
    }

    /// Serializes to offline QR string (`MC1|v=1|room=...|addr=...|pin=...|code=...|exp=...|host=...`).
    pub fn to_qr_string(&self) -> Result<String, InviteError> {
        validate_lan_socket_addr(self.addr)?;
        validate_host_name(&self.host_name)?;
        let code = parse_8digit_code(&self.code)?;
        let s = format!(
            "MC1|v={}|room={}|addr={}|pin={}|code={}|exp={}|host={}",
            self.version,
            encode_hex(&self.room_id),
            self.addr,
            encode_hex(&self.cert_fingerprint),
            code,
            self.expires_at_unix_secs,
            self.host_name
        );
        if s.len() > MAX_QR_PAYLOAD_LEN {
            return Err(InviteError::PayloadLength);
        }
        Ok(s)
    }

    /// Parses and validates an offline QR string against strict bounds and expiry.
    pub fn parse_qr_string(raw: &str, now_unix_secs: u64) -> Result<Self, InviteError> {
        if raw.is_empty() || raw.len() > MAX_QR_PAYLOAD_LEN {
            return Err(InviteError::PayloadLength);
        }
        if raw.chars().any(|c| c.is_control()) {
            return Err(InviteError::InvalidCharacters);
        }
        let lower = raw.to_ascii_lowercase();
        if lower.starts_with("http://")
            || lower.starts_with("https://")
            || lower.starts_with("ws://")
            || lower.starts_with("wss://")
            || lower.starts_with("file://")
            || !raw.starts_with("MC1|")
        {
            return Err(InviteError::ArbitraryUrlRejected);
        }

        let mut version = None;
        let mut room_id = None;
        let mut addr = None;
        let mut pin = None;
        let mut code = None;
        let mut expires_at = None;
        let mut host_name = None;

        for part in raw.split('|').skip(1) {
            let (k, v) = part
                .split_once('=')
                .ok_or(InviteError::InvalidField("kv"))?;
            let already_seen = match k {
                "v" => version.is_some(),
                "room" => room_id.is_some(),
                "addr" => addr.is_some(),
                "pin" => pin.is_some(),
                "code" => code.is_some(),
                "exp" => expires_at.is_some(),
                "host" => host_name.is_some(),
                _ => return Err(InviteError::InvalidField("unknown")),
            };
            if already_seen {
                return Err(InviteError::InvalidField("duplicate"));
            }
            match k {
                "v" => {
                    let parsed: u8 = v.parse().map_err(|_| InviteError::InvalidField("v"))?;
                    if parsed != INVITE_VERSION {
                        return Err(InviteError::UnsupportedVersion(parsed));
                    }
                    version = Some(parsed);
                }
                "room" => {
                    let bytes = decode_hex::<16>(v).ok_or(InviteError::InvalidField("room"))?;
                    room_id = Some(bytes);
                }
                "addr" => {
                    let parsed: SocketAddr =
                        v.parse().map_err(|_| InviteError::InvalidField("addr"))?;
                    validate_lan_socket_addr(parsed)?;
                    addr = Some(parsed);
                }
                "pin" => {
                    let bytes = decode_hex::<32>(v).ok_or(InviteError::InvalidField("pin"))?;
                    pin = Some(bytes);
                }
                "code" => {
                    code = Some(parse_8digit_code(v)?);
                }
                "exp" => {
                    let parsed: u64 = v.parse().map_err(|_| InviteError::InvalidField("exp"))?;
                    expires_at = Some(parsed);
                }
                "host" => {
                    validate_host_name(v)?;
                    host_name = Some(v.to_string());
                }
                _ => return Err(InviteError::InvalidField("unknown")),
            }
        }

        let invite = Self {
            version: version.ok_or(InviteError::InvalidField("v"))?,
            room_id: room_id.ok_or(InviteError::InvalidField("room"))?,
            addr: addr.ok_or(InviteError::InvalidField("addr"))?,
            cert_fingerprint: pin.ok_or(InviteError::InvalidField("pin"))?,
            code: code.ok_or(InviteError::InvalidField("code"))?,
            expires_at_unix_secs: expires_at.ok_or(InviteError::InvalidField("exp"))?,
            host_name: host_name.ok_or(InviteError::InvalidField("host"))?,
        };
        invite.check_not_expired(now_unix_secs)?;
        Ok(invite)
    }
}

/// Enforces room lock and per-peer / global failed-attempt rate limiting.
#[derive(Debug)]
pub struct RoomAdmissionLimiter {
    pub locked: bool,
    max_attempts: u32,
    window_secs: u64,
    attempts: HashMap<IpAddr, (u32, u64)>,
    room_attempts: (u32, u64),
}

impl RoomAdmissionLimiter {
    pub fn new(max_attempts: u32, window_secs: u64) -> Self {
        Self {
            locked: false,
            max_attempts: max_attempts.max(1),
            window_secs: window_secs.max(1),
            attempts: HashMap::new(),
            room_attempts: (0, 0),
        }
    }

    pub fn set_locked(&mut self, locked: bool) {
        self.locked = locked;
    }

    pub fn check_allowed(
        &mut self,
        peer_ip: IpAddr,
        now_unix_secs: u64,
    ) -> Result<(), InviteError> {
        if self.locked {
            return Err(InviteError::RoomLocked);
        }
        self.expire_windows(now_unix_secs);
        let room_limit = self.max_attempts.saturating_mul(4);
        if self.room_attempts.0 >= room_limit {
            return Err(InviteError::RateLimited {
                retry_after_secs: self.window_secs
                    - now_unix_secs.saturating_sub(self.room_attempts.1),
            });
        }
        if let Some(&(count, window_start)) = self.attempts.get(&peer_ip) {
            if count >= self.max_attempts {
                return Err(InviteError::RateLimited {
                    retry_after_secs: self.window_secs - now_unix_secs.saturating_sub(window_start),
                });
            }
        }
        Ok(())
    }

    fn expire_windows(&mut self, now: u64) {
        self.attempts
            .retain(|_, (_, start)| now.saturating_sub(*start) < self.window_secs);
        if now.saturating_sub(self.room_attempts.1) >= self.window_secs {
            self.room_attempts = (0, now);
        }
    }

    pub fn record_failure(&mut self, peer_ip: IpAddr, now_unix_secs: u64) {
        self.expire_windows(now_unix_secs);
        if self.room_attempts.0 >= self.max_attempts.saturating_mul(4) {
            return;
        }
        if self.room_attempts.0 == 0 {
            self.room_attempts.1 = now_unix_secs;
        }
        self.room_attempts.0 += 1;
        let entry = self.attempts.entry(peer_ip).or_insert((0, now_unix_secs));
        entry.0 = entry.0.saturating_add(1);
    }

    pub fn clear_peer(&mut self, peer_ip: IpAddr) {
        self.attempts.remove(&peer_ip);
    }
}

pub fn encode_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

pub fn decode_hex<const N: usize>(s: &str) -> Option<[u8; N]> {
    if s.len() != N * 2 {
        return None;
    }
    let mut out = [0u8; N];
    let bytes = s.as_bytes();
    for i in 0..N {
        let hi = hex_nibble(bytes[2 * i])?;
        let lo = hex_nibble(bytes[2 * i + 1])?;
        out[i] = (hi << 4) | lo;
    }
    Some(out)
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qr_roundtrip_and_strict_bounds() {
        let now = 1_700_000_000;
        let invite = OfflineInvite::new(
            [0xAB; 16],
            "192.168.1.42:54321".parse().unwrap(),
            [0xCD; 32],
            "1234-5678".to_string(),
            now,
            "Living Room",
        )
        .unwrap();
        let qr = invite.to_qr_string().unwrap();
        let parsed = OfflineInvite::parse_qr_string(&qr, now + 30).unwrap();
        assert_eq!(parsed, invite);
        assert_eq!(format_code_grouped(&parsed.code).unwrap(), "1234-5678");
    }

    #[test]
    fn rejects_loopback_public_multicast_urls_control_chars_and_expiry() {
        let now = 1_700_000_000;
        assert_eq!(
            validate_lan_socket_addr("127.0.0.1:5000".parse().unwrap()),
            Err(InviteError::DisallowedAddress)
        );
        assert_eq!(
            validate_lan_socket_addr("[::1]:5000".parse().unwrap()),
            Err(InviteError::DisallowedAddress)
        );
        assert_eq!(
            validate_lan_socket_addr("8.8.8.8:5000".parse().unwrap()),
            Err(InviteError::DisallowedAddress)
        );
        assert_eq!(
            validate_lan_socket_addr("224.0.0.1:5000".parse().unwrap()),
            Err(InviteError::DisallowedAddress)
        );
        assert_eq!(
            validate_lan_socket_addr("[fe80::1]:5000".parse().unwrap()),
            Err(InviteError::DisallowedAddress)
        );
        assert!(validate_lan_socket_addr("[fe80::1%3]:5000".parse().unwrap()).is_ok());
        assert!(validate_lan_socket_addr("[fd12:3456:789a::1]:5000".parse().unwrap()).is_ok());

        assert_eq!(
            OfflineInvite::parse_qr_string("https://evil.example/join", now),
            Err(InviteError::ArbitraryUrlRejected)
        );
        assert_eq!(
            validate_host_name("bad\nname"),
            Err(InviteError::InvalidCharacters)
        );
        assert_eq!(
            validate_host_name(&"a".repeat(MAX_HOST_NAME_LEN + 1)),
            Err(InviteError::InvalidHostName)
        );

        let invite = OfflineInvite::new(
            [1; 16],
            "10.0.0.5:9000".parse().unwrap(),
            [2; 32],
            "00001111".to_string(),
            now,
            "Host",
        )
        .unwrap();
        let qr = invite.to_qr_string().unwrap();
        assert!(matches!(
            OfflineInvite::parse_qr_string(&qr, now + INVITE_TTL_SECS),
            Err(InviteError::Expired { .. })
        ));
    }

    #[test]
    fn duplicate_invite_fields_are_rejected() {
        let now = 1_700_000_000;
        let invite = OfflineInvite::new(
            [1; 16],
            "192.168.1.42:5000".parse().unwrap(),
            [2; 32],
            "12345678".into(),
            now,
            "Host",
        )
        .unwrap();
        let qr = invite.to_qr_string().unwrap();
        for field in qr.split('|').skip(1) {
            assert_eq!(
                OfflineInvite::parse_qr_string(&format!("{qr}|{field}"), now),
                Err(InviteError::InvalidField("duplicate"))
            );
        }
    }

    #[test]
    fn room_limit_is_shared_and_expiry_prunes_peer_windows() {
        let mut limiter = RoomAdmissionLimiter::new(2, 60);
        for i in 1..=8 {
            let peer = IpAddr::V4(Ipv4Addr::new(192, 168, 1, i));
            assert!(limiter.check_allowed(peer, 100).is_ok());
            limiter.record_failure(peer, 100);
            limiter.clear_peer(peer);
        }
        let next = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 99));
        assert!(matches!(
            limiter.check_allowed(next, 101),
            Err(InviteError::RateLimited { .. })
        ));
        limiter.record_failure(next, 101);
        assert!(limiter.attempts.is_empty());
        assert!(limiter.check_allowed(next, 160).is_ok());
        limiter.record_failure(next, 160);
        assert_eq!(limiter.attempts.len(), 1);
        assert!(limiter.check_allowed(next, 220).is_ok());
        assert!(limiter.attempts.is_empty());
    }

    #[test]
    fn room_lock_and_rate_limiting() {
        let mut limiter = RoomAdmissionLimiter::new(2, 60);
        let peer: IpAddr = "192.168.1.99".parse().unwrap();
        assert!(limiter.check_allowed(peer, 100).is_ok());
        limiter.record_failure(peer, 100);
        limiter.record_failure(peer, 101);
        assert!(matches!(
            limiter.check_allowed(peer, 102),
            Err(InviteError::RateLimited { .. })
        ));
        assert!(limiter.check_allowed(peer, 161).is_ok());

        limiter.set_locked(true);
        assert_eq!(
            limiter.check_allowed(peer, 162),
            Err(InviteError::RoomLocked)
        );
    }
}
