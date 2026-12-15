//! Bounded exponential backoff for the collaboration sync loop (D118): 250 ms first
//! delay, doubling, capped at 30 s, with ±20% jitter. Progress (a peer update applied, a
//! lease released, a successful write) resets it to zero. The renderer runs the timer and
//! its "Retry sync" action cancels it and syncs at once; the core decides the delays.

use std::time::Duration;

pub const BACKOFF_BASE_MS: u64 = 250;
pub const BACKOFF_FACTOR: u64 = 2;
pub const BACKOFF_CAP_MS: u64 = 30_000;
/// Jitter as a fraction of the nominal delay, either way.
pub const BACKOFF_JITTER: f64 = 0.2;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Backoff {
    attempt: u32,
}

impl Backoff {
    /// The delay before attempt `attempt` (0-based), before jitter: 250, 500, 1000, ...,
    /// never above the cap.
    pub fn nominal_ms(attempt: u32) -> u64 {
        let factor = BACKOFF_FACTOR.checked_pow(attempt).unwrap_or(u64::MAX);
        BACKOFF_BASE_MS.saturating_mul(factor).min(BACKOFF_CAP_MS)
    }

    /// Jitter applied to a nominal delay. `unit` is a uniform sample in `[0, 1]`; 0 gives
    /// -20%, 1 gives +20%. The result never exceeds the cap.
    pub fn jittered_ms(nominal: u64, unit: f64) -> u64 {
        let unit = unit.clamp(0.0, 1.0);
        let scaled = nominal as f64 * (1.0 + BACKOFF_JITTER * (2.0 * unit - 1.0));
        (scaled.round() as u64).min(BACKOFF_CAP_MS)
    }

    /// The next delay with a jitter sample, and counts the attempt.
    pub fn next_with(&mut self, unit: f64) -> Duration {
        let nominal = Self::nominal_ms(self.attempt);
        self.attempt = self.attempt.saturating_add(1);
        Duration::from_millis(Self::jittered_ms(nominal, unit))
    }

    /// The next delay with fresh jitter.
    pub fn next_delay(&mut self) -> Duration {
        self.next_with(random_unit())
    }

    /// Progress: the next failure starts from the first delay again.
    pub fn reset(&mut self) {
        self.attempt = 0;
    }

    pub fn attempt(&self) -> u32 {
        self.attempt
    }
}

/// A uniform sample in `[0, 1]` from the random UUID source the crate already uses.
fn random_unit() -> f64 {
    let bytes = uuid::Uuid::new_v4().into_bytes();
    let value = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    f64::from(value) / f64::from(u32::MAX)
}
