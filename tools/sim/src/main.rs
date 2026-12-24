use std::collections::VecDeque;

use multiconnect_core::playout::{JitterBuffer, PushOutcome};
use multiconnect_core::protocol::{
    seq_newer, MediaHeader, MediaPacket, HEADER_LEN, PROTOCOL_VERSION,
};
use multiconnect_core::resampler::{DriftController, LinearDriftResampler, TYPICAL_MAX_DRIFT_PPM};

struct XorShift64 {
    state: u64,
}

impl XorShift64 {
    fn new(seed: u64) -> Self {
        Self {
            state: if seed == 0 {
                0x9E37_79B9_7F4A_7C15
            } else {
                seed
            },
        }
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.state;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.state = x;
        x
    }

    fn next_f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / ((1u64 << 53) as f64)
    }

    fn range_usize(&mut self, lo: usize, hi_inclusive: usize) -> usize {
        lo + (self.next_u64() as usize % (hi_inclusive - lo + 1))
    }
}

struct InFlightPacket {
    deliver_tick: u64,
    wire: [u8; HEADER_LEN + 16],
    wire_len: usize,
    pcm: Vec<f32>,
}

fn parse_seed() -> u64 {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--seed" {
            if let Some(val) = args.next() {
                if let Ok(s) = val.parse::<u64>() {
                    return s;
                }
            }
        }
    }
    42
}

fn main() {
    let seed = parse_seed();
    let mut rng = XorShift64::new(seed);

    const SAMPLE_RATE: u64 = 48_000;
    const BLOCK_FRAMES: usize = 480; // 10 ms
    const CHANNELS: usize = 2;
    const TOTAL_SECONDS: u64 = 7_200; // 2 hours
    const TOTAL_TICKS: u64 = (TOTAL_SECONDS * SAMPLE_RATE) / BLOCK_FRAMES as u64; // 720,000
    const TARGET_FILL_FRAMES: usize = 4_800; // 100 ms target buffer for 5-80 ms jitter
    const JB_CAPACITY_FRAMES: usize = 19_200; // 400 ms bounded ring

    let mut jb = JitterBuffer::new(JB_CAPACITY_FRAMES, CHANNELS as u8).unwrap();
    let mut ctrl = DriftController::new(TYPICAL_MAX_DRIFT_PPM);
    let mut resampler = LinearDriftResampler::new(CHANNELS as u8);

    // Pre-prime jitter buffer to target fill
    let prime_pcm = vec![0.1_f32; BLOCK_FRAMES * CHANNELS];
    for i in 0..(TARGET_FILL_FRAMES / BLOCK_FRAMES) {
        jb.push_packet((i * BLOCK_FRAMES) as u64, &prime_pcm)
            .unwrap();
    }

    let mut inflight: VecDeque<InFlightPacket> = VecDeque::with_capacity(64);
    let mut seq: u32 = u32::MAX - 500;
    let mut seq_wraps: u64 = 0;
    let mut highest_seq: u32 = seq;

    let epoch = 1u32;
    let mut host_sample: u64 = TARGET_FILL_FRAMES as u64;
    let mut client_phase_frames: f64 = 0.0;

    let mut outage_remaining: u64 = 0;
    let mut base_jitter_ticks: f64 = 2.0;
    let mut repriming = false;
    let mut in_resync_watch = false;
    let mut resync_ticks: u64 = 0;
    let mut max_resync_ticks: u64 = 0;

    let mut max_queue_len: usize = 0;
    let mut steady_err_sq_sum: f64 = 0.0;
    let mut steady_samples: u64 = 0;
    let mut steady_errors_ms: Vec<f64> = Vec::with_capacity(TOTAL_TICKS as usize);

    let mut pop_frame = [0.0_f32; CHANNELS];
    let mut in_block = Vec::with_capacity(BLOCK_FRAMES * 2 * CHANNELS);
    let mut out_block = Vec::with_capacity(BLOCK_FRAMES * 2 * CHANNELS);

    for tick in 0..TOTAL_TICKS {
        // 1. Determine impairments for this tick
        let loss_prob = if tick < TOTAL_TICKS / 3 {
            0.01
        } else if tick < (2 * TOTAL_TICKS) / 3 {
            0.03
        } else {
            0.05
        };
        let clock_drift_ppm = if tick < TOTAL_TICKS / 2 {
            200.0
        } else {
            -200.0
        };

        if tick > 1_000 && tick % 60_000 == 0 {
            outage_remaining = rng.range_usize(10, 30) as u64; // 100-300 ms
        }

        // 2. Host transmits packet (unless in outage or random loss)
        if outage_remaining > 0 {
            outage_remaining -= 1;
            if outage_remaining == 0 {
                in_resync_watch = true;
                resync_ticks = 0;
                jb.trigger_resync_flush(None);
                ctrl.reset();
                resampler.reset();
                repriming = true;
            }
        } else if rng.next_f64() >= loss_prob {
            let next_seq = seq.wrapping_add(1);
            if next_seq < seq {
                seq_wraps += 1;
            }
            seq = next_seq;

            let fake_opus = [0xAAu8; 8];
            let pkt = MediaPacket {
                header: MediaHeader {
                    version: PROTOCOL_VERSION,
                    flags: 0,
                    epoch,
                    stream: 0,
                    sequence: seq,
                    first_sample: host_sample,
                    frame_count: BLOCK_FRAMES as u16,
                    payload_length: fake_opus.len() as u16,
                },
                payload: &fake_opus,
            };
            let mut wire = [0u8; HEADER_LEN + 16];
            let wire_len = pkt.encode_into(&mut wire).unwrap();

            // Correlated 5-80 ms network jitter (0.5..8.0 ticks) + 5% explicit reorder
            base_jitter_ticks =
                (base_jitter_ticks * 0.9 + rng.next_f64() * 8.0 * 0.1).clamp(0.5, 8.0);
            let mut jitter_ticks = base_jitter_ticks.round() as u64;
            if rng.next_f64() < 0.05 {
                jitter_ticks += rng.range_usize(1, 3) as u64;
            }

            if inflight.len() < 64 {
                inflight.push_back(InFlightPacket {
                    deliver_tick: tick + jitter_ticks,
                    wire,
                    wire_len,
                    pcm: prime_pcm.clone(),
                });
            }
        }
        host_sample += BLOCK_FRAMES as u64;

        // 3. Deliver due packets in arbitrary order
        let mut i = 0;
        while i < inflight.len() {
            if inflight[i].deliver_tick <= tick {
                let pkt_data = inflight.remove(i).unwrap();
                let decoded =
                    MediaPacket::decode(&pkt_data.wire[..pkt_data.wire_len], epoch).unwrap();
                if seq_newer(decoded.header.sequence, highest_seq) {
                    highest_seq = decoded.header.sequence;
                }
                let outcome = jb
                    .push_packet(decoded.header.first_sample, &pkt_data.pcm)
                    .unwrap();
                if outcome == PushOutcome::RecoveredResync {
                    ctrl.reset();
                    resampler.reset();
                }
            } else {
                i += 1;
            }
        }
        max_queue_len = max_queue_len.max(jb.len_frames());
        assert!(jb.len_frames() <= JB_CAPACITY_FRAMES);

        // 4. Client clock + drift-correcting resampler (with fade-down/re-prime if underrun)
        if jb.len_frames() == 0 && !repriming {
            repriming = true;
            ctrl.reset();
            resampler.reset();
        }
        if repriming {
            if jb.len_frames() >= TARGET_FILL_FRAMES {
                repriming = false;
                in_block.clear();
                out_block.clear();
            }
        } else {
            let error_frames = jb.len_frames() as f64 - TARGET_FILL_FRAMES as f64;
            let ratio = ctrl.update(error_frames, clock_drift_ppm);
            let consume_exact = BLOCK_FRAMES as f64 * (1.0 - clock_drift_ppm * 1e-6) * ratio;
            client_phase_frames += consume_exact.max(0.0);
            let to_pop = client_phase_frames.floor() as usize;
            client_phase_frames -= to_pop as f64;

            in_block.clear();
            for _ in 0..to_pop {
                let _ = jb.pop_frame(&mut pop_frame).unwrap();
                in_block.extend_from_slice(&pop_frame);
            }
            out_block.clear();
            resampler.process_block(&in_block, ratio, &mut out_block);
            assert!(out_block.iter().all(|s| s.is_finite()));
        }

        // 5. Track resync & steady-state error
        let err_ms = (jb.len_frames() as f64 - TARGET_FILL_FRAMES as f64).abs() / 48.0;
        if in_resync_watch {
            resync_ticks += 1;
            if !repriming && err_ms <= 25.0 {
                max_resync_ticks = max_resync_ticks.max(resync_ticks);
                in_resync_watch = false;
            }
        } else if outage_remaining == 0 && !repriming && tick > 200 {
            steady_err_sq_sum += err_ms * err_ms;
            steady_samples += 1;
            steady_errors_ms.push(err_ms);
        }
    }

    steady_errors_ms.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let p99_idx = ((steady_errors_ms.len() as f64) * 0.99) as usize;
    let p99_err_ms = steady_errors_ms[p99_idx.min(steady_errors_ms.len() - 1)];
    let rms_err_ms = (steady_err_sq_sum / steady_samples.max(1) as f64).sqrt();
    let max_resync_ms = max_resync_ticks * 10;

    println!(
        "sim.complete: seed={seed}, hours=2.0, samples={}, ticks={TOTAL_TICKS}, seq_wraps={seq_wraps}",
        TOTAL_TICKS * BLOCK_FRAMES as u64
    );
    println!(
        "sim.queue: max_frames={max_queue_len}/{JB_CAPACITY_FRAMES}, underruns={}, overruns={}, late_drops={}, resyncs={}",
        jb.stats.underruns, jb.stats.overruns, jb.stats.late_drops, jb.stats.resyncs
    );
    println!(
        "sim.timing: rms_error_ms={rms_err_ms:.3}, p99_error_ms={p99_err_ms:.3}, max_resync_ms={max_resync_ms}"
    );

    assert!(seq_wraps >= 1, "expected u32 sequence wrap");
    assert!(
        max_resync_ms <= 3_000,
        "resync exceeded 3s: {max_resync_ms} ms"
    );
    assert!(rms_err_ms < 25.0, "RMS error too high: {rms_err_ms} ms");
}
