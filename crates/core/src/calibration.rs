pub const MIN_CONFIDENCE: f32 = 0.70;
pub const MIN_SNR_DB: f32 = 6.0;
pub const MAX_DELAY_NS: i64 = 100_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalibrationMark {
    Mark1,
    Mark2,
    Mark3,
    Mark4,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RejectionReason {
    LowConfidence,
    LowSnr,
    OutOfRange,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ConfidenceResult {
    Accepted { delay_ns: i64, confidence: f32 },
    Rejected(RejectionReason),
}

pub fn evaluate_chirp_measurement(
    delay_ns: i64,
    confidence: f32,
    snr_db: f32,
) -> ConfidenceResult {
    if !(0..=MAX_DELAY_NS).contains(&delay_ns) {
        return ConfidenceResult::Rejected(RejectionReason::OutOfRange);
    }
    if !snr_db.is_finite() || snr_db < MIN_SNR_DB {
        return ConfidenceResult::Rejected(RejectionReason::LowSnr);
    }
    if !confidence.is_finite() || confidence < MIN_CONFIDENCE {
        return ConfidenceResult::Rejected(RejectionReason::LowConfidence);
    }
    ConfidenceResult::Accepted {
        delay_ns,
        confidence,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chirp_evaluation_accepts_valid_and_rejects_low_quality() {
        assert_eq!(
            evaluate_chirp_measurement(12_000_000, 0.92, 18.0),
            ConfidenceResult::Accepted {
                delay_ns: 12_000_000,
                confidence: 0.92,
            }
        );
        assert_eq!(
            evaluate_chirp_measurement(12_000_000, 0.50, 18.0),
            ConfidenceResult::Rejected(RejectionReason::LowConfidence)
        );
        assert_eq!(
            evaluate_chirp_measurement(12_000_000, 0.92, 3.0),
            ConfidenceResult::Rejected(RejectionReason::LowSnr)
        );
        assert_eq!(
            evaluate_chirp_measurement(-1, 0.92, 18.0),
            ConfidenceResult::Rejected(RejectionReason::OutOfRange)
        );
    }
}
