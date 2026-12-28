pub mod engine;

use crate::engine::{
    decode_hex_16, decode_hex_32, parse_qr_invite_json, push_outcome_to_i32, session_state_from_i32,
    session_state_to_i32, GuestTransportHandle, ReceiverPipeline,
};
use jni::objects::{JByteArray, JClass, JFloatArray, JLongArray, JString};
use jni::sys::{jboolean, jdouble, jint, jlong, jstring, JNI_FALSE, JNI_TRUE};
use jni::JNIEnv;
use std::net::SocketAddr;
use std::panic::{catch_unwind, AssertUnwindSafe};

fn with_pipeline<R, F>(handle: jlong, default: R, f: F) -> R
where
    F: FnOnce(&mut ReceiverPipeline) -> R,
{
    if handle == 0 {
        return default;
    }
    let ptr = handle as *mut ReceiverPipeline;
    // SAFETY: `handle` is created via `Box::into_raw(Box::new(...))` in `nativeCreatePipeline`
    // and only freed in `nativeDestroyPipeline`.
    let pipeline = unsafe { &mut *ptr };
    f(pipeline)
}

#[no_mangle]
#[allow(non_snake_case)]
pub extern "system" fn Java_com_multiconnect_receiver_NativeBridge_nativeParseQrInvite(
    mut env: JNIEnv,
    _class: JClass,
    raw: JString,
    now_unix_secs: jlong,
) -> jstring {
    let result = catch_unwind(AssertUnwindSafe(|| {
        let raw_str: String = match env.get_string(&raw) {
            Ok(s) => s.into(),
            Err(e) => {
                let err_json = format!("{{\"ok\":false,\"error\":\"invalid JNI string: {e}\"}}");
                return env
                    .new_string(err_json)
                    .map(|s| s.into_raw())
                    .unwrap_or(std::ptr::null_mut());
            }
        };
        let json = parse_qr_invite_json(&raw_str, now_unix_secs.max(0) as u64);
        env.new_string(json)
            .map(|s| s.into_raw())
            .unwrap_or(std::ptr::null_mut())
    }));
    result.unwrap_or(std::ptr::null_mut())
}

#[no_mangle]
#[allow(non_snake_case)]
pub extern "system" fn Java_com_multiconnect_receiver_NativeBridge_nativeCreatePipeline(
    _env: JNIEnv,
    _class: JClass,
    capacity_frames: jint,
    channels: jint,
    sample_rate: jint,
    expected_epoch: jlong,
) -> jlong {
    let result = catch_unwind(|| {
        if capacity_frames <= 0 || channels <= 0 || channels > 2 || sample_rate <= 0 {
            return 0;
        }
        match ReceiverPipeline::new(
            capacity_frames as usize,
            channels as u8,
            sample_rate as u32,
            expected_epoch as u32,
        ) {
            Ok(pipeline) => Box::into_raw(Box::new(pipeline)) as jlong,
            Err(_) => 0,
        }
    });
    result.unwrap_or(0)
}

#[no_mangle]
#[allow(non_snake_case)]
pub extern "system" fn Java_com_multiconnect_receiver_NativeBridge_nativeDestroyPipeline(
    _env: JNIEnv,
    _class: JClass,
    handle: jlong,
) {
    let _ = catch_unwind(|| {
        if handle != 0 {
            // SAFETY: `handle` was allocated by `Box::into_raw` in `nativeCreatePipeline`.
            unsafe {
                drop(Box::from_raw(handle as *mut ReceiverPipeline));
            }
        }
    });
}

#[no_mangle]
#[allow(non_snake_case)]
pub extern "system" fn Java_com_multiconnect_receiver_NativeBridge_nativeDecodeAndPushPacket(
    env: JNIEnv,
    _class: JClass,
    handle: jlong,
    packet_bytes: JByteArray,
) -> jint {
    let result = catch_unwind(AssertUnwindSafe(|| {
        let bytes = match env.convert_byte_array(&packet_bytes) {
            Ok(b) => b,
            Err(_) => return -1,
        };
        with_pipeline(handle, -1, |pipeline| {
            match pipeline.decode_and_push_packet(&bytes) {
                Ok(outcome) => push_outcome_to_i32(outcome),
                Err(_) => -2,
            }
        })
    }));
    result.unwrap_or(-3)
}

#[no_mangle]
#[allow(non_snake_case)]
pub extern "system" fn Java_com_multiconnect_receiver_NativeBridge_nativePopAudioFrames(
    env: JNIEnv,
    _class: JClass,
    handle: jlong,
    out_buffer: JFloatArray,
    frame_count: jint,
    error_samples: jdouble,
    slope_ppm: jdouble,
) -> jint {
    if frame_count <= 0 {
        return 0;
    }
    let result = catch_unwind(AssertUnwindSafe(|| {
        with_pipeline(handle, -1, |pipeline| {
            let needed = (frame_count as usize) * pipeline.channels;
            let mut tmp = vec![0.0_f32; needed];
            match pipeline.pop_resampled_frames(
                frame_count as usize,
                error_samples,
                slope_ppm,
                &mut tmp,
            ) {
                Ok(written_frames) => {
                    let written_samples = written_frames * pipeline.channels;
                    if env
                        .set_float_array_region(&out_buffer, 0, &tmp[..written_samples])
                        .is_err()
                    {
                        return -2;
                    }
                    written_frames as jint
                }
                Err(_) => -3,
            }
        })
    }));
    result.unwrap_or(-4)
}

#[no_mangle]
#[allow(non_snake_case)]
pub extern "system" fn Java_com_multiconnect_receiver_NativeBridge_nativeGetSessionState(
    _env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jint {
    catch_unwind(|| with_pipeline(handle, -1, |p| session_state_to_i32(p.session))).unwrap_or(-1)
}

#[no_mangle]
#[allow(non_snake_case)]
pub extern "system" fn Java_com_multiconnect_receiver_NativeBridge_nativeTransitionSessionState(
    _env: JNIEnv,
    _class: JClass,
    handle: jlong,
    next_state: jint,
) -> jboolean {
    let result = catch_unwind(|| {
        let Some(next) = session_state_from_i32(next_state) else {
            return JNI_FALSE;
        };
        with_pipeline(handle, JNI_FALSE, |p| {
            if p.transition_session(next) {
                JNI_TRUE
            } else {
                JNI_FALSE
            }
        })
    });
    result.unwrap_or(JNI_FALSE)
}

#[no_mangle]
#[allow(non_snake_case)]
pub extern "system" fn Java_com_multiconnect_receiver_NativeBridge_nativeGetJitterStats(
    env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jni::sys::jlongArray {
    let result = catch_unwind(AssertUnwindSafe(|| {
        let values = with_pipeline(handle, [0_i64; 5], |p| {
            let (stats, buffered) = p.stats();
            [
                stats.underruns as i64,
                stats.overruns as i64,
                stats.late_drops as i64,
                stats.resyncs as i64,
                buffered as i64,
            ]
        });
        let Ok(arr): Result<JLongArray, _> = env.new_long_array(5) else {
            return std::ptr::null_mut();
        };
        if env.set_long_array_region(&arr, 0, &values).is_err() {
            return std::ptr::null_mut();
        }
        arr.into_raw()
    }));
    result.unwrap_or(std::ptr::null_mut())
}

#[no_mangle]
#[allow(non_snake_case)]
pub extern "system" fn Java_com_multiconnect_receiver_NativeBridge_nativeConnectGuest(
    mut env: JNIEnv,
    _class: JClass,
    addr_str: JString,
    fingerprint_hex: JString,
    room_id_hex: JString,
    code_str: JString,
) -> jlong {
    let result = catch_unwind(AssertUnwindSafe(|| {
        let addr_raw: String = match env.get_string(&addr_str) {
            Ok(s) => s.into(),
            Err(_) => return 0,
        };
        let fp_raw: String = match env.get_string(&fingerprint_hex) {
            Ok(s) => s.into(),
            Err(_) => return 0,
        };
        let room_raw: String = match env.get_string(&room_id_hex) { Ok(s) => s.into(), Err(_) => return 0 };
        let code: String = match env.get_string(&code_str) { Ok(s) => s.into(), Err(_) => return 0 };
        let Ok(addr) = addr_raw.parse::<SocketAddr>() else {
            return 0;
        };
        let Some(fp) = decode_hex_32(&fp_raw) else {
            return 0;
        };
        let Some(room_id) = decode_hex_16(&room_raw) else { return 0; };
        match GuestTransportHandle::connect(addr, fp, room_id, &code) {
            Ok(guest) => Box::into_raw(Box::new(guest)) as jlong,
            Err(_) => 0,
        }
    }));
    result.unwrap_or(0)
}

#[no_mangle]
#[allow(non_snake_case)]
pub extern "system" fn Java_com_multiconnect_receiver_NativeBridge_nativeDisconnectGuest(
    _env: JNIEnv,
    _class: JClass,
    guest_handle: jlong,
) {
    let _ = catch_unwind(|| {
        if guest_handle != 0 {
            // SAFETY: `guest_handle` was allocated by `Box::into_raw` in `nativeConnectGuest`.
            let guest = unsafe { Box::from_raw(guest_handle as *mut GuestTransportHandle) };
            guest.close();
        }
    });
}

#[no_mangle]
#[allow(non_snake_case)]
pub extern "system" fn Java_com_multiconnect_receiver_NativeBridge_nativeRecvMediaDatagram(
    env: JNIEnv,
    _class: JClass,
    guest_handle: jlong,
    expected_epoch: jlong,
    out_buf: JByteArray,
    timeout_ms: jint,
) -> jint {
    if guest_handle == 0 || timeout_ms < 0 {
        return -1;
    }
    let result = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: `guest_handle` is valid until `nativeDisconnectGuest`.
        let guest = unsafe { &*(guest_handle as *const GuestTransportHandle) };
        let mut buf = [0_u8; 1500];
        match guest.recv_datagram_into(expected_epoch as u32, &mut buf, timeout_ms as u64) {
            Ok(Some(len)) => {
                let signed: Vec<i8> = buf[..len].iter().map(|&b| b as i8).collect();
                if env.set_byte_array_region(&out_buf, 0, &signed).is_err() {
                    return -2;
                }
                len as jint
            }
            Ok(None) => 0,
            Err(_) => -3,
        }
    }));
    result.unwrap_or(-4)
}

#[cfg(test)]
mod tests {
    use super::engine::*;
    use multiconnect_core::playout::PushOutcome;
    use multiconnect_core::protocol::{MediaHeader, MediaPacket, HEADER_LEN, PROTOCOL_VERSION};
    use multiconnect_core::session::SessionState;
    use multiconnect_transport::invite::OfflineInvite;
    use multiconnect_transport::opus_codec::OpusEncoder;

    #[test]
    fn direct_guest_connect_rejects_non_lan_before_network_setup() {
        for addr in ["127.0.0.1:5000", "192.0.2.1:5000", "192.168.1.1:0", "[fe80::1]:5000"] {
            assert!(matches!(GuestTransportHandle::connect(addr.parse().unwrap(), [2; 32], [1; 16], "12345678"),
                Err(BridgeError::InvalidParam("host must be an allowed LAN address"))));
        }
    }

    #[test]
    fn qr_invite_parse_valid_and_rejects_bad_inputs() {
        let now = 1_700_000_000_u64;
        let invite = OfflineInvite::new(
            [0xAB; 16],
            "192.168.1.42:5544".parse().expect("valid ip"),
            [0xCD; 32],
            "12345678".to_string(),
            now,
            "Living Room",
        )
        .expect("valid invite");
        let qr = invite.to_qr_string().expect("qr string");

        let ok_json = parse_qr_invite_json(&qr, now + 10);
        assert!(ok_json.contains("\"ok\":true"), "got {ok_json}");
        assert!(ok_json.contains("\"code\":\"12345678\""));
        assert!(ok_json.contains("\"hostName\":\"Living Room\""));

        let expired_json = parse_qr_invite_json(&qr, now + 200);
        assert!(expired_json.contains("\"ok\":false"));

        let url_json = parse_qr_invite_json("https://evil.example.com/join", now);
        assert!(url_json.contains("\"ok\":false"));
    }

    #[test]
    fn pipeline_decodes_opus_media_packet_and_resamples() {
        let mut encoder = OpusEncoder::new(48_000, 2, 128_000).expect("opus encoder");
        let mut pipeline = ReceiverPipeline::new(4800, 2, 48_000, 7).expect("pipeline");

        // 20 ms stereo frame at 48 kHz = 960 frames = 1920 samples.
        let mut pcm = vec![0.0_f32; 960 * 2];
        for (i, s) in pcm.iter_mut().enumerate() {
            *s = ((i as f32) * 0.01).sin() * 0.25;
        }
        let mut opus_payload = vec![0_u8; 512];
        let payload_len = encoder
            .encode_float(&pcm, &mut opus_payload)
            .expect("encode");

        let pkt = MediaPacket {
            header: MediaHeader {
                version: PROTOCOL_VERSION,
                flags: 0,
                epoch: 7,
                stream: 1,
                sequence: 1,
                first_sample: 0,
                frame_count: 960,
                payload_length: payload_len as u16,
            },
            payload: &opus_payload[..payload_len],
        };
        let mut wire = vec![0_u8; HEADER_LEN + payload_len];
        let wire_len = pkt.encode_into(&mut wire).expect("encode packet");

        let outcome = pipeline
            .decode_and_push_packet(&wire[..wire_len])
            .expect("decode and push");
        assert_eq!(outcome, PushOutcome::Accepted);
        assert_eq!(pipeline.jitter.len_frames(), 960);

        let mut out = vec![0.0_f32; 480 * 2];
        let written = pipeline
            .pop_resampled_frames(480, 0.0, 0.0, &mut out)
            .expect("pop resampled");
        assert_eq!(written, 480);
        assert!(out.iter().any(|&v| v.abs() > 1e-4));
    }

    #[test]
    fn session_state_transitions_via_bridge_codes() {
        let mut pipeline = ReceiverPipeline::new(1024, 2, 48_000, 1).expect("pipeline");
        assert_eq!(pipeline.session, SessionState::Idle);
        assert!(!pipeline.transition_session(SessionState::Playing));
        assert!(pipeline.transition_session(SessionState::Lobby));
        assert!(pipeline.transition_session(SessionState::Priming));
        assert!(pipeline.transition_session(SessionState::Playing));
        assert_eq!(session_state_to_i32(pipeline.session), 4);
        assert_eq!(session_state_from_i32(4), Some(SessionState::Playing));
        assert_eq!(session_state_from_i32(99), None);
    }
}
