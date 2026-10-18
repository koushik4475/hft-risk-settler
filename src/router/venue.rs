use crate::types::{Fixed, VenueId};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

/// Status of an execution venue
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VenueStatus {
    Active,
    Degraded,
    Disconnected,
}

/// Venue execution and fee parameters
#[derive(Debug, Clone)]
pub struct VenueProfile {
    pub venue_id: VenueId,
    pub maker_fee_bps: Fixed, // Basis points (e.g. -1 for 1bp rebate, or +2 for 2bps fee)
    pub taker_fee_bps: Fixed, // Basis points (e.g. 5 bps = 0.0005)
    pub expected_latency_us: AtomicU64,
    pub fill_probability_bps: AtomicU32, // 10000 = 100% fill rate
    pub status: VenueStatus,
}

impl VenueProfile {
    pub fn new(venue_id: VenueId, maker_bps: f64, taker_bps: f64, latency_us: u64) -> Self {
        Self {
            venue_id,
            maker_fee_bps: Fixed::from_f64(maker_bps),
            taker_fee_bps: Fixed::from_f64(taker_bps),
            expected_latency_us: AtomicU64::new(latency_us),
            fill_probability_bps: AtomicU32::new(9900), // 99% default
            status: VenueStatus::Active,
        }
    }

    #[inline]
    pub fn calculate_taker_fee(&self, notional: Fixed) -> Fixed {
        // fee = notional * (taker_fee_bps / 10000)
        let bps = self.taker_fee_bps.to_f64();
        Fixed::from_f64(notional.to_f64() * (bps / 10_000.0))
    }

    pub fn update_latency(&self, new_latency_us: u64) {
        // Exponential moving average: alpha = 0.1
        let current = self.expected_latency_us.load(Ordering::Relaxed);
        let updated = (current * 9 + new_latency_us) / 10;
        self.expected_latency_us.store(updated, Ordering::Relaxed);
    }

    pub fn get_latency_us(&self) -> u64 {
        self.expected_latency_us.load(Ordering::Relaxed)
    }
}
