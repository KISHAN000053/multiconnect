use multiconnect_core::clock::{estimate_offset_rtt, ClockSample};
use multiconnect_core::playout::{JitterBuffer, PushOutcome};
use multiconnect_core::protocol::{MediaHeader, MediaPacket, ProtocolError, PROTOCOL_VERSION};
use multiconnect_transport::auth::{
    generate_ephemeral_cert, verify_proof_ct, AuthError, GuestPakeSubmission, HostAdmissionManager,
    PakeContext, PakeKeypair, PakeTranscript,
};
use multiconnect_transport::control::{
    read_control_msg, write_control_msg, ControlEnvelope, ControlMessage,
};
use multiconnect_transport::invite::{generate_8digit_code, InviteError, OfflineInvite};
use multiconnect_transport::opus_codec::{OpusDecoder, OpusEncoder};
use multiconnect_transport::quic::{
    recv_media_datagram, send_media_datagram, QuicError, QuicGuestEndpoint, QuicHostEndpoint,
};
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use tokio::sync::Mutex;

#[tokio::test]
async fn loopback_e2e_qr_pin_admission_clock_opus_epoch_and_rejections() {
    let now = 1_700_000_000u64;
    let room_id = [0x5A; 16];
    let code = generate_8digit_code();
    let cert = generate_ephemeral_cert().unwrap();
    let expected_pin = cert.fingerprint_sha256;

    // 1. Offline QR invite & pin verification (LAN IP for invite payload; loopback rejected in guest invites).
    let lan_invite = OfflineInvite::new(
        room_id,
        "192.168.1.50:5555".parse().unwrap(),
        expected_pin,
        code.clone(),
        now,
        "Studio Host",
    )
    .unwrap();
    let qr_str = lan_invite.to_qr_string().unwrap();
    let parsed_invite = OfflineInvite::parse_qr_string(&qr_str, now + 10).unwrap();
    assert_eq!(parsed_invite.cert_fingerprint, expected_pin);

    // Expired invite rejection.
    assert!(matches!(
        OfflineInvite::parse_qr_string(&qr_str, now + 121),
        Err(InviteError::Expired { .. })
    ));

    // Bind QUIC host on loopback for local e2e test.
    let host = QuicHostEndpoint::bind(
        "127.0.0.1:0".parse().unwrap(),
        cert.cert_der,
        cert.key_der,
    )
    .unwrap();
    let host_addr: SocketAddr = host.local_addr().unwrap();

    // Wrong-pin TLS rejection test.
    let bad_pin = [0xFF; 32];
    let bad_guest =
        QuicGuestEndpoint::bind_and_configure("127.0.0.1:0".parse().unwrap(), bad_pin).unwrap();

    let admission = Arc::new(Mutex::new(
        HostAdmissionManager::new(room_id, expected_pin, code.clone(), now).unwrap(),
    ));

    // Spawn host task that handles: (a) failed TLS handshake, (b) valid guest session.
    let admission_host = Arc::clone(&admission);
    let host_task = tokio::spawn(async move {
        // First incoming: wrong-pin client will fail TLS during handshake.
        if let Some(inc) = host.accept().await {
            let _ = inc.await;
        }

        // Second incoming: valid pinned guest.
        let incoming = host.accept().await.expect("expected valid guest");
        let conn = incoming.await.expect("TLS 1.3 handshake must succeed");
        let peer_ip: IpAddr = conn.remote_address().ip();

        let (mut send, mut recv) = conn.accept_bi().await.unwrap();

        // Step A: Join -> AuthChallenge -> AuthProof -> Approve.
        let env = read_control_msg(&mut recv).await.unwrap();
        let (guest_name, client_pk, client_nonce) = match env.message {
            ControlMessage::Join {
                guest_name,
                client_pubkey,
                client_nonce,
                ..
            } => (guest_name, client_pubkey, client_nonce),
            other => panic!("unexpected control message: {other:?}"),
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
        .unwrap();

        let proof_env = read_control_msg(&mut recv).await.unwrap();
        let client_proof = match proof_env.message {
            ControlMessage::AuthProof { client_proof } => client_proof,
            other => panic!("unexpected control message: {other:?}"),
        };

        let (guest_id, host_proof, grant) = {
            let mut mgr = admission_host.lock().await;
            let (gid, hproof) = mgr
                .verify_pake_and_queue(
                    GuestPakeSubmission {
                        peer_ip,
                        guest_name,
                        client_public: client_pk,
                        client_nonce,
                        client_proof,
                    },
                    &host_kp,
                    now + 12,
                )
                .unwrap();
            let grant = mgr.approve_guest(gid, now + 13).unwrap();
            (gid, hproof, grant)
        };

        let epoch1 = 1u32;
        write_control_msg(
            &mut send,
            &ControlEnvelope::new(ControlMessage::Approve {
                guest_id,
                host_proof,
                epoch: epoch1,
                reconnect_token: grant.token,
                reconnect_ttl_secs: 30,
            }),
        )
        .await
        .unwrap();

        // Step B: 4-timestamp ClockProbe -> ClockReply.
        let probe_env = read_control_msg(&mut recv).await.unwrap();
        if let ControlMessage::ClockProbe { seq, c1_ns } = probe_env.message {
            write_control_msg(
                &mut send,
                &ControlEnvelope::new(ControlMessage::ClockReply {
                    seq,
                    c1_ns,
                    h2_ns: 1_010_000_000,
                    h3_ns: 1_011_000_000,
                }),
            )
            .await
            .unwrap();
        } else {
            panic!("expected ClockProbe");
        }

        // Step C: Send 3 Opus-encoded MediaPacket datagrams in epoch 1.
        let mut enc = OpusEncoder::new(48_000, 2, 128_000).unwrap();
        let mut pcm = vec![0.0f32; 960 * 2];
        for (i, sample) in pcm.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let v = (i as f32 * 0.04).sin() * 0.35;
            sample[0] = v;
            sample[1] = v;
        }
        let mut opus_buf = [0u8; 1100];
        for seq_idx in 0..3u32 {
            let n = enc.encode_float(&pcm, &mut opus_buf).unwrap();
            let pkt = MediaPacket {
                header: MediaHeader {
                    version: PROTOCOL_VERSION,
                    flags: 0,
                    epoch: epoch1,
                    stream: 0,
                    sequence: seq_idx,
                    first_sample: seq_idx as u64 * 960,
                    frame_count: 960,
                    payload_length: n as u16,
                },
                payload: &opus_buf[..n],
            };
            send_media_datagram(&conn, &pkt).unwrap();
        }

        // Step D: Seek / epoch reset -> epoch 2.
        let epoch2 = 2u32;
        write_control_msg(
            &mut send,
            &ControlEnvelope::new(ControlMessage::Seek {
                epoch: epoch2,
                generation: 1,
                revision: 1,
                effective_time_ns: 2_000_000_000,
                target_sample: 48_000,
            }),
        )
        .await
        .unwrap();

        // Send one stale epoch 1 datagram followed by a valid epoch 2 datagram.
        let n_stale = enc.encode_float(&pcm, &mut opus_buf).unwrap();
        let stale_pkt = MediaPacket {
            header: MediaHeader {
                version: PROTOCOL_VERSION,
                flags: 0,
                epoch: epoch1,
                stream: 0,
                sequence: 99,
                first_sample: 99 * 960,
                frame_count: 960,
                payload_length: n_stale as u16,
            },
            payload: &opus_buf[..n_stale],
        };
        send_media_datagram(&conn, &stale_pkt).unwrap();

        let n_new = enc.encode_float(&pcm, &mut opus_buf).unwrap();
        let new_pkt = MediaPacket {
            header: MediaHeader {
                version: PROTOCOL_VERSION,
                flags: 0,
                epoch: epoch2,
                stream: 0,
                sequence: 0,
                first_sample: 48_000,
                frame_count: 960,
                payload_length: n_new as u16,
            },
            payload: &opus_buf[..n_new],
        };
        send_media_datagram(&conn, &new_pkt).unwrap();

        // Step E: Kick guest and verify reconnect grant is invalidated.
        admission_host.lock().await.kick_guest(guest_id).unwrap();
        write_control_msg(
            &mut send,
            &ControlEnvelope::new(ControlMessage::Kick {
                guest_id,
                reason: "host removed guest".to_string(),
            }),
        )
        .await
        .unwrap();

        let redeem_res = admission_host
            .lock()
            .await
            .redeem_reconnect_grant(grant.token, now + 15);
        assert_eq!(redeem_res.unwrap_err(), AuthError::InvalidReconnectGrant);

        // Keep endpoint alive until guest closes.
        conn.closed().await;
        host.close();
    });

    // Verify wrong-pin guest fails TLS verification.
    let bad_res = bad_guest.connect(host_addr).await;
    assert!(bad_res.is_err(), "wrong TLS fingerprint must be rejected");
    bad_guest.close();

    // Connect valid pinned guest using parsed QR fingerprint & room/code.
    let guest = QuicGuestEndpoint::bind_and_configure(
        "127.0.0.1:0".parse().unwrap(),
        parsed_invite.cert_fingerprint,
    )
    .unwrap();
    let conn = guest.connect(host_addr).await.unwrap();
    let (mut send, mut recv) = conn.open_bi().await.unwrap();

    // PAKE + Join.
    let client_kp = PakeKeypair::generate();
    write_control_msg(
        &mut send,
        &ControlEnvelope::new(ControlMessage::Join {
            guest_name: "Pixel".to_string(),
            client_pubkey: client_kp.public,
            client_nonce: client_kp.nonce,
            reconnect_token: None,
        }),
    )
    .await
    .unwrap();

    let challenge = read_control_msg(&mut recv).await.unwrap();
    let (host_pk, host_nonce) = match challenge.message {
        ControlMessage::AuthChallenge {
            host_pubkey,
            host_nonce,
        } => (host_pubkey, host_nonce),
        other => panic!("expected AuthChallenge, got {other:?}"),
    };

    let ctx = PakeContext {
        room_id: parsed_invite.room_id,
        cert_fingerprint: parsed_invite.cert_fingerprint,
    };
    let (client_proof, expected_host_proof) = client_kp
        .derive_proofs(
            host_pk,
            PakeTranscript {
                client_public: client_kp.public,
                host_public: host_pk,
                client_nonce: client_kp.nonce,
                host_nonce,
            },
            ctx,
            &parsed_invite.code,
        )
        .unwrap();

    write_control_msg(
        &mut send,
        &ControlEnvelope::new(ControlMessage::AuthProof { client_proof }),
    )
    .await
    .unwrap();

    let approve = read_control_msg(&mut recv).await.unwrap();
    let epoch1 = match approve.message {
        ControlMessage::Approve {
            host_proof,
            epoch,
            reconnect_ttl_secs,
            ..
        } => {
            verify_proof_ct(&expected_host_proof, &host_proof).unwrap();
            assert_eq!(reconnect_ttl_secs, 30);
            epoch
        }
        other => panic!("expected Approve, got {other:?}"),
    };

    // 4-timestamp clock probe.
    let c1_ns = 1_500_000_000i64;
    write_control_msg(
        &mut send,
        &ControlEnvelope::new(ControlMessage::ClockProbe { seq: 1, c1_ns }),
    )
    .await
    .unwrap();
    let reply = read_control_msg(&mut recv).await.unwrap();
    if let ControlMessage::ClockReply {
        seq: 1,
        c1_ns,
        h2_ns,
        h3_ns,
    } = reply.message
    {
        let est = estimate_offset_rtt(ClockSample {
            c1_ns,
            h2_ns,
            h3_ns,
            c4_ns: 1_511_000_000,
        })
        .unwrap();
        assert_eq!(est.rtt_ns, 10_000_000);
        assert_eq!(est.offset_ns, 495_000_000);
    } else {
        panic!("expected ClockReply");
    }

    // Receive 3 Opus datagrams -> OpusDecoder -> JitterBuffer.
    let mut dec = OpusDecoder::new(48_000, 2).unwrap();
    let mut jitter = JitterBuffer::new(19_200, 2).unwrap();
    let mut pcm_out = vec![0.0f32; 960 * 2];

    for _ in 0..3 {
        let pkt = recv_media_datagram(&conn, epoch1).await.unwrap();
        let frames = dec.decode_float(&pkt.payload, &mut pcm_out, false).unwrap();
        assert_eq!(frames, 960);
        let outcome = jitter
            .push_packet(pkt.header.first_sample, &pcm_out[..frames * 2])
            .unwrap();
        assert_eq!(outcome, PushOutcome::Accepted);
    }

    // Seek -> epoch reset.
    let seek_env = read_control_msg(&mut recv).await.unwrap();
    let epoch2 = match seek_env.message {
        ControlMessage::Seek {
            epoch,
            target_sample,
            ..
        } => {
            jitter.trigger_resync_flush(Some(target_sample));
            epoch
        }
        other => panic!("expected Seek, got {other:?}"),
    };

    // Stale epoch 1 datagram must be rejected with ProtocolError::StaleEpoch.
    let stale_res = recv_media_datagram(&conn, epoch2).await;
    assert!(matches!(
        stale_res,
        Err(QuicError::Protocol(ProtocolError::StaleEpoch {
            packet_epoch: 1,
            expected_epoch: 2
        }))
    ));

    // New epoch 2 datagram succeeds and enters flushed JitterBuffer.
    let new_pkt = recv_media_datagram(&conn, epoch2).await.unwrap();
    let frames = dec.decode_float(&new_pkt.payload, &mut pcm_out, false).unwrap();
    assert_eq!(
        jitter
            .push_packet(new_pkt.header.first_sample, &pcm_out[..frames * 2])
            .unwrap(),
        PushOutcome::Accepted
    );

    // Receive Kick control message.
    let kick_env = read_control_msg(&mut recv).await.unwrap();
    assert!(matches!(kick_env.message, ControlMessage::Kick { .. }));

    conn.close(0u32.into(), b"done");
    guest.close();
    host_task.await.unwrap();
}
