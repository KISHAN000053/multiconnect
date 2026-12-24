pub const PROTOCOL_VERSION: u8 = 1;
pub const HEADER_LEN: usize = 24;
/// RFC 6716 maximum single Opus frame payload size.
pub const MAX_OPUS_PAYLOAD_LEN: usize = 1275;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MediaHeader {
    pub version: u8,
    pub flags: u8,
    pub epoch: u32,
    pub stream: u16,
    pub sequence: u32,
    pub first_sample: u64,
    pub frame_count: u16,
    pub payload_length: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaPacket<'a> {
    pub header: MediaHeader,
    pub payload: &'a [u8],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtocolError {
    Truncated {
        expected: usize,
        actual: usize,
    },
    UnsupportedVersion(u8),
    PayloadTooLarge {
        len: usize,
        max: usize,
    },
    LengthMismatch {
        expected: usize,
        actual: usize,
    },
    StaleEpoch {
        packet_epoch: u32,
        expected_epoch: u32,
    },
    BufferTooSmall {
        needed: usize,
        available: usize,
    },
}

impl<'a> MediaPacket<'a> {
    pub fn encode_into(&self, out: &mut [u8]) -> Result<usize, ProtocolError> {
        let payload_len = self.payload.len();
        if payload_len > MAX_OPUS_PAYLOAD_LEN {
            return Err(ProtocolError::PayloadTooLarge {
                len: payload_len,
                max: MAX_OPUS_PAYLOAD_LEN,
            });
        }
        let total = HEADER_LEN + payload_len;
        if out.len() < total {
            return Err(ProtocolError::BufferTooSmall {
                needed: total,
                available: out.len(),
            });
        }

        out[0] = self.header.version;
        out[1] = self.header.flags;
        out[2..6].copy_from_slice(&self.header.epoch.to_be_bytes());
        out[6..8].copy_from_slice(&self.header.stream.to_be_bytes());
        out[8..12].copy_from_slice(&self.header.sequence.to_be_bytes());
        out[12..20].copy_from_slice(&self.header.first_sample.to_be_bytes());
        out[20..22].copy_from_slice(&self.header.frame_count.to_be_bytes());
        out[22..24].copy_from_slice(&(payload_len as u16).to_be_bytes());
        out[HEADER_LEN..total].copy_from_slice(self.payload);
        Ok(total)
    }

    pub fn decode(buf: &'a [u8], expected_epoch: u32) -> Result<Self, ProtocolError> {
        if buf.len() < HEADER_LEN {
            return Err(ProtocolError::Truncated {
                expected: HEADER_LEN,
                actual: buf.len(),
            });
        }

        let version = buf[0];
        if version != PROTOCOL_VERSION {
            return Err(ProtocolError::UnsupportedVersion(version));
        }

        let flags = buf[1];
        let epoch = u32::from_be_bytes([buf[2], buf[3], buf[4], buf[5]]);
        if epoch != expected_epoch {
            return Err(ProtocolError::StaleEpoch {
                packet_epoch: epoch,
                expected_epoch,
            });
        }

        let stream = u16::from_be_bytes([buf[6], buf[7]]);
        let sequence = u32::from_be_bytes([buf[8], buf[9], buf[10], buf[11]]);
        let first_sample = u64::from_be_bytes([
            buf[12], buf[13], buf[14], buf[15], buf[16], buf[17], buf[18], buf[19],
        ]);
        let frame_count = u16::from_be_bytes([buf[20], buf[21]]);
        let payload_length = u16::from_be_bytes([buf[22], buf[23]]);

        if payload_length as usize > MAX_OPUS_PAYLOAD_LEN {
            return Err(ProtocolError::PayloadTooLarge {
                len: payload_length as usize,
                max: MAX_OPUS_PAYLOAD_LEN,
            });
        }

        let expected_total = HEADER_LEN + payload_length as usize;
        if buf.len() < expected_total {
            return Err(ProtocolError::Truncated {
                expected: expected_total,
                actual: buf.len(),
            });
        }
        if buf.len() != expected_total {
            return Err(ProtocolError::LengthMismatch {
                expected: expected_total,
                actual: buf.len(),
            });
        }

        Ok(Self {
            header: MediaHeader {
                version,
                flags,
                epoch,
                stream,
                sequence,
                first_sample,
                frame_count,
                payload_length,
            },
            payload: &buf[HEADER_LEN..expected_total],
        })
    }
}

/// RFC 1982 serial number comparison for wrapping 32-bit sequence numbers.
pub fn seq_newer(candidate: u32, current: u32) -> bool {
    candidate != current && candidate.wrapping_sub(current) < (1u32 << 31)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_packet(payload: &[u8]) -> MediaPacket<'_> {
        MediaPacket {
            header: MediaHeader {
                version: PROTOCOL_VERSION,
                flags: 0x01,
                epoch: 7,
                stream: 1,
                sequence: u32::MAX,
                first_sample: 48_000,
                frame_count: 960,
                payload_length: payload.len() as u16,
            },
            payload,
        }
    }

    #[test]
    fn encode_decode_roundtrip() {
        let payload = [0xAA, 0xBB, 0xCC, 0xDD];
        let pkt = sample_packet(&payload);
        let mut buf = [0u8; 64];
        let written = pkt.encode_into(&mut buf).unwrap();
        assert_eq!(written, HEADER_LEN + payload.len());

        let decoded = MediaPacket::decode(&buf[..written], 7).unwrap();
        assert_eq!(decoded, pkt);
    }

    #[test]
    fn rejects_truncated_header_and_payload() {
        assert_eq!(
            MediaPacket::decode(&[0u8; 10], 7),
            Err(ProtocolError::Truncated {
                expected: HEADER_LEN,
                actual: 10,
            })
        );

        let payload = [1u8; 10];
        let pkt = sample_packet(&payload);
        let mut buf = [0u8; 64];
        let written = pkt.encode_into(&mut buf).unwrap();
        assert_eq!(
            MediaPacket::decode(&buf[..written - 2], 7),
            Err(ProtocolError::Truncated {
                expected: written,
                actual: written - 2,
            })
        );
    }

    #[test]
    fn rejects_oversized_payload_on_encode_and_decode() {
        let huge = [0u8; MAX_OPUS_PAYLOAD_LEN + 1];
        let pkt = sample_packet(&huge);
        let mut buf = [0u8; HEADER_LEN + MAX_OPUS_PAYLOAD_LEN + 1];
        assert_eq!(
            pkt.encode_into(&mut buf),
            Err(ProtocolError::PayloadTooLarge {
                len: MAX_OPUS_PAYLOAD_LEN + 1,
                max: MAX_OPUS_PAYLOAD_LEN,
            })
        );

        let mut wire = [0u8; HEADER_LEN];
        wire[0] = PROTOCOL_VERSION;
        wire[2..6].copy_from_slice(&7u32.to_be_bytes());
        wire[22..24].copy_from_slice(&((MAX_OPUS_PAYLOAD_LEN as u16) + 1).to_be_bytes());
        assert_eq!(
            MediaPacket::decode(&wire, 7),
            Err(ProtocolError::PayloadTooLarge {
                len: MAX_OPUS_PAYLOAD_LEN + 1,
                max: MAX_OPUS_PAYLOAD_LEN,
            })
        );
    }

    #[test]
    fn rejects_stale_epoch_and_trailing_bytes() {
        let payload = [1u8; 4];
        let pkt = sample_packet(&payload);
        let mut buf = [0u8; 64];
        let written = pkt.encode_into(&mut buf).unwrap();

        assert_eq!(
            MediaPacket::decode(&buf[..written], 8),
            Err(ProtocolError::StaleEpoch {
                packet_epoch: 7,
                expected_epoch: 8,
            })
        );
        assert_eq!(
            MediaPacket::decode(&buf[..written + 1], 7),
            Err(ProtocolError::LengthMismatch {
                expected: written,
                actual: written + 1,
            })
        );
    }

    #[test]
    fn sequence_wrapping_handles_u32_rollover() {
        assert!(seq_newer(0, u32::MAX));
        assert!(seq_newer(5, u32::MAX - 2));
        assert!(!seq_newer(u32::MAX, 0));
        assert!(!seq_newer(42, 42));
    }
}
