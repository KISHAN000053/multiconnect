use std::collections::VecDeque;

pub const SAMPLE_RATE_HZ: u32 = 48_000;
pub const NS_PER_SEC: i64 = 1_000_000_000;

pub fn samples_to_ns(samples: u64) -> Option<i64> {
    let ns = (samples as i128 * NS_PER_SEC as i128) / SAMPLE_RATE_HZ as i128;
    i64::try_from(ns).ok()
}

pub fn ns_to_samples(ns: i64) -> Option<u64> {
    if ns < 0 {
        return None;
    }
    let samples = (ns as i128 * SAMPLE_RATE_HZ as i128) / NS_PER_SEC as i128;
    u64::try_from(samples).ok()
}

pub fn deadline_delta_ns(now_ns: i64, deadline_ns: i64) -> i64 {
    deadline_ns.saturating_sub(now_ns)
}

/// Computes local monotonic playout deadline so acoustic arrival at the seat matches the host timeline.
pub fn target_seat_playout_ns(
    playback_start_host_ns: i64,
    sample_index: u64,
    clock_offset_ns: i64,
    acoustic_delay_ns: i64,
) -> Option<i64> {
    let sample_offset_ns = samples_to_ns(sample_index)? as i128;
    let total = playback_start_host_ns as i128 + sample_offset_ns + clock_offset_ns as i128
        - acoustic_delay_ns as i128;
    i64::try_from(total).ok()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClockSample {
    pub c1_ns: i64,
    pub h2_ns: i64,
    pub h3_ns: i64,
    pub c4_ns: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClockEstimate {
    pub offset_ns: i64,
    pub rtt_ns: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClockError {
    NonMonotonicTimestamps,
    NegativeRtt,
    Overflow,
}

pub fn estimate_offset_rtt(sample: ClockSample) -> Result<ClockEstimate, ClockError> {
    if sample.c4_ns < sample.c1_ns || sample.h3_ns < sample.h2_ns {
        return Err(ClockError::NonMonotonicTimestamps);
    }
    let client_span = sample.c4_ns as i128 - sample.c1_ns as i128;
    let host_span = sample.h3_ns as i128 - sample.h2_ns as i128;
    let rtt = client_span - host_span;
    if rtt < 0 {
        return Err(ClockError::NegativeRtt);
    }
    let offset = ((sample.c1_ns as i128 - sample.h2_ns as i128)
        + (sample.c4_ns as i128 - sample.h3_ns as i128))
        / 2;
    Ok(ClockEstimate {
        offset_ns: i64::try_from(offset).map_err(|_| ClockError::Overflow)?,
        rtt_ns: i64::try_from(rtt).map_err(|_| ClockError::Overflow)?,
    })
}

pub struct BoundedClockFilter {
    max_samples: usize,
    window: VecDeque<ClockEstimate>,
}

impl BoundedClockFilter {
    pub fn new(max_samples: usize) -> Self {
        Self {
            max_samples: max_samples.max(1),
            window: VecDeque::with_capacity(max_samples.max(1)),
        }
    }

    pub fn push(&mut self, sample: ClockSample) -> Result<ClockEstimate, ClockError> {
        let est = estimate_offset_rtt(sample)?;
        if self.window.len() == self.max_samples {
            self.window.pop_front();
        }
        self.window.push_back(est);
        Ok(self.best().unwrap_or(est))
    }

    pub fn best(&self) -> Option<ClockEstimate> {
        self.window.iter().copied().min_by_key(|e| e.rtt_ns)
    }

    pub fn len(&self) -> usize {
        self.window.len()
    }

    pub fn is_empty(&self) -> bool {
        self.window.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_ns_conversions_are_exact_at_48khz() {
        assert_eq!(samples_to_ns(48_000), Some(1_000_000_000));
        assert_eq!(samples_to_ns(480), Some(10_000_000));
        assert_eq!(ns_to_samples(10_000_000), Some(480));
        assert_eq!(ns_to_samples(-1), None);
    }

    #[test]
    fn target_seat_playout_compensates_offset_and_acoustic_delay() {
        // Host starts at t=1_000_000_000; client clock is +50_000_000 ahead; speaker is 10 ms away.
        let deadline =
            target_seat_playout_ns(1_000_000_000, 48_000, 50_000_000, 10_000_000).unwrap();
        assert_eq!(deadline, 2_040_000_000);
        assert_eq!(deadline_delta_ns(2_000_000_000, deadline), 40_000_000);
    }

    #[test]
    fn four_timestamp_estimator_computes_offset_and_rtt() {
        let est = estimate_offset_rtt(ClockSample {
            c1_ns: 1_500_000_000,
            h2_ns: 1_010_000_000,
            h3_ns: 1_012_000_000,
            c4_ns: 1_522_000_000,
        })
        .unwrap();
        assert_eq!(est.offset_ns, 500_000_000);
        assert_eq!(est.rtt_ns, 20_000_000);
    }

    #[test]
    fn four_timestamp_estimator_rejects_invalid_samples() {
        assert_eq!(
            estimate_offset_rtt(ClockSample {
                c1_ns: 100,
                h2_ns: 50,
                h3_ns: 60,
                c4_ns: 90,
            }),
            Err(ClockError::NonMonotonicTimestamps)
        );
        assert_eq!(
            estimate_offset_rtt(ClockSample {
                c1_ns: 100,
                h2_ns: 50,
                h3_ns: 80,
                c4_ns: 110,
            }),
            Err(ClockError::NegativeRtt)
        );
    }

    #[test]
    fn bounded_clock_filter_caps_size_and_picks_min_rtt() {
        let mut filter = BoundedClockFilter::new(2);
        filter
            .push(ClockSample {
                c1_ns: 100,
                h2_ns: 10,
                h3_ns: 12,
                c4_ns: 122,
            })
            .unwrap();
        filter
            .push(ClockSample {
                c1_ns: 200,
                h2_ns: 110,
                h3_ns: 112,
                c4_ns: 206,
            })
            .unwrap();
        let best = filter
            .push(ClockSample {
                c1_ns: 300,
                h2_ns: 210,
                h3_ns: 212,
                c4_ns: 312,
            })
            .unwrap();
        assert_eq!(filter.len(), 2);
        assert_eq!(best.rtt_ns, 4);
    }
}
