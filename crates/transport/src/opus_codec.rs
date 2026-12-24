use std::ffi::{c_float, c_int, c_uchar, c_void};
use thiserror::Error;

const OPUS_OK: c_int = 0;
const OPUS_APPLICATION_RESTRICTED_LOWDELAY: c_int = 2051;
const OPUS_SET_BITRATE_REQUEST: c_int = 4002;

#[repr(C)]
struct OpusEncoderRaw {
    _private: [u8; 0],
}

#[repr(C)]
struct OpusDecoderRaw {
    _private: [u8; 0],
}

extern "C" {
    fn opus_encoder_create(
        fs: i32,
        channels: c_int,
        application: c_int,
        error: *mut c_int,
    ) -> *mut OpusEncoderRaw;
    fn opus_encoder_destroy(st: *mut OpusEncoderRaw);
    fn opus_encode_float(
        st: *mut OpusEncoderRaw,
        pcm: *const c_float,
        frame_size: c_int,
        data: *mut c_uchar,
        max_data_bytes: i32,
    ) -> i32;
    fn opus_encoder_ctl(st: *mut OpusEncoderRaw, request: c_int, ...) -> c_int;

    fn opus_decoder_create(fs: i32, channels: c_int, error: *mut c_int) -> *mut OpusDecoderRaw;
    fn opus_decoder_destroy(st: *mut OpusDecoderRaw);
    fn opus_decode_float(
        st: *mut OpusDecoderRaw,
        data: *const c_uchar,
        len: i32,
        pcm: *mut c_float,
        frame_size: c_int,
        decode_fec: c_int,
    ) -> c_int;
}

// SAFETY: OpusEncoderRaw and OpusDecoderRaw are independent per-instance state structs
// with no thread-local globals when accessed exclusively via `&mut self`.
unsafe impl Send for OpusEncoder {}
unsafe impl Send for OpusDecoder {}

#[derive(Debug, Error, Clone, Copy, PartialEq, Eq)]
pub enum OpusError {
    #[error("invalid Opus parameters")]
    InvalidParams,
    #[error("libopus error code {0}")]
    LibOpus(i32),
    #[error("buffer too small for Opus frame")]
    BufferTooSmall,
}

pub struct OpusEncoder {
    raw: *mut OpusEncoderRaw,
    channels: usize,
}

impl OpusEncoder {
    pub fn new(sample_rate: u32, channels: u8, bitrate_bps: i32) -> Result<Self, OpusError> {
        if channels == 0 || channels > 2 {
            return Err(OpusError::InvalidParams);
        }
        let mut err: c_int = 0;
        let raw = unsafe {
            opus_encoder_create(
                sample_rate as i32,
                channels as c_int,
                OPUS_APPLICATION_RESTRICTED_LOWDELAY,
                &mut err,
            )
        };
        if raw.is_null() || err != OPUS_OK {
            return Err(OpusError::LibOpus(err));
        }
        let ctl_res =
            unsafe { opus_encoder_ctl(raw, OPUS_SET_BITRATE_REQUEST, bitrate_bps as c_int) };
        if ctl_res != OPUS_OK {
            unsafe { opus_encoder_destroy(raw) };
            return Err(OpusError::LibOpus(ctl_res));
        }
        Ok(Self {
            raw,
            channels: channels as usize,
        })
    }

    pub fn encode_float(
        &mut self,
        interleaved_pcm: &[f32],
        out: &mut [u8],
    ) -> Result<usize, OpusError> {
        if !interleaved_pcm.len().is_multiple_of(self.channels) || interleaved_pcm.is_empty() {
            return Err(OpusError::InvalidParams);
        }
        let frame_size = (interleaved_pcm.len() / self.channels) as c_int;
        let max_bytes = i32::try_from(out.len()).map_err(|_| OpusError::InvalidParams)?;
        let written = unsafe {
            opus_encode_float(
                self.raw,
                interleaved_pcm.as_ptr(),
                frame_size,
                out.as_mut_ptr(),
                max_bytes,
            )
        };
        if written < 0 {
            return Err(OpusError::LibOpus(written));
        }
        Ok(written as usize)
    }
}

impl Drop for OpusEncoder {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe { opus_encoder_destroy(self.raw) };
            self.raw = std::ptr::null_mut();
        }
    }
}

pub struct OpusDecoder {
    raw: *mut OpusDecoderRaw,
    channels: usize,
}

impl OpusDecoder {
    pub fn new(sample_rate: u32, channels: u8) -> Result<Self, OpusError> {
        if channels == 0 || channels > 2 {
            return Err(OpusError::InvalidParams);
        }
        let mut err: c_int = 0;
        let raw = unsafe { opus_decoder_create(sample_rate as i32, channels as c_int, &mut err) };
        if raw.is_null() || err != OPUS_OK {
            return Err(OpusError::LibOpus(err));
        }
        Ok(Self {
            raw,
            channels: channels as usize,
        })
    }

    pub fn decode_float(
        &mut self,
        packet: &[u8],
        out_interleaved_pcm: &mut [f32],
        decode_fec: bool,
    ) -> Result<usize, OpusError> {
        if !out_interleaved_pcm.len().is_multiple_of(self.channels)
            || out_interleaved_pcm.is_empty()
        {
            return Err(OpusError::InvalidParams);
        }
        let max_frame_size = (out_interleaved_pcm.len() / self.channels) as c_int;
        let packet_len = i32::try_from(packet.len()).map_err(|_| OpusError::InvalidParams)?;
        let decoded_frames = unsafe {
            opus_decode_float(
                self.raw,
                if packet.is_empty() {
                    std::ptr::null()
                } else {
                    packet.as_ptr()
                },
                packet_len,
                out_interleaved_pcm.as_mut_ptr(),
                max_frame_size,
                c_int::from(decode_fec),
            )
        };
        if decoded_frames < 0 {
            return Err(OpusError::LibOpus(decoded_frames));
        }
        Ok(decoded_frames as usize)
    }
}

impl Drop for OpusDecoder {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe { opus_decoder_destroy(self.raw) };
            self.raw = std::ptr::null_mut();
        }
    }
}

// Keep unused import lint quiet if c_void isn't needed.
const _: *const c_void = std::ptr::null();

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opus_48khz_stereo_encode_decode_roundtrip() {
        let mut enc = OpusEncoder::new(48_000, 2, 128_000).unwrap();
        let mut dec = OpusDecoder::new(48_000, 2).unwrap();
        let mut pcm_in = vec![0.0f32; 960 * 2];
        for i in 0..960 {
            let s = (i as f32 * 0.05).sin() * 0.4;
            pcm_in[i * 2] = s;
            pcm_in[i * 2 + 1] = s;
        }
        let mut encoded = [0u8; 1100];
        let n = enc.encode_float(&pcm_in, &mut encoded).unwrap();
        assert!(n > 0 && n <= 1100);

        let mut pcm_out = vec![0.0f32; 960 * 2];
        let decoded_frames = dec
            .decode_float(&encoded[..n], &mut pcm_out, false)
            .unwrap();
        assert_eq!(decoded_frames, 960);
    }
}
