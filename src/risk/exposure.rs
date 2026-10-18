use crate::types::{Fixed, OrderRequest, VenueId, Symbol};
use dashmap::DashMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

/// Limits for gross, net, single-order notional, and venue exposures
#[derive(Debug, Clone)]
pub struct ExposureLimits {
    pub max_gross_notional: Fixed,
    pub max_net_notional: Fixed,
    pub max_order_notional: Fixed,
    pub max_symbol_gross: Fixed,
    pub max_venue_notional: Fixed,
}

impl Default for ExposureLimits {
    fn default() -> Self {
        Self {
            max_gross_notional: Fixed::from_int(10_000_000),   // $10M total gross limit
            max_net_notional: Fixed::from_int(5_000_000),      // $5M directional net limit
            max_order_notional: Fixed::from_int(1_000_000),    // $1M max single order
            max_symbol_gross: Fixed::from_int(3_000_000),      // $3M max per symbol
            max_venue_notional: Fixed::from_int(5_000_000),    // $5M max per venue
        }
    }
}

/// Nanosecond-optimized lock-free Exposure Monitor using atomic registers.
#[derive(Debug)]
pub struct ExposureMonitor {
    limits: ExposureLimits,
    // Global raw atomic fixed counters (scaled by FIXED_SCALE)
    total_gross_notional: AtomicI64,
    total_net_notional: AtomicI64,
    symbol_gross: Arc<DashMap<Symbol, AtomicI64>>,
    venue_gross: Arc<DashMap<VenueId, AtomicI64>>,
}

impl ExposureMonitor {
    pub fn new(limits: ExposureLimits) -> Self {
        Self {
            limits,
            total_gross_notional: AtomicI64::new(0),
            total_net_notional: AtomicI64::new(0),
            symbol_gross: Arc::new(DashMap::new()),
            venue_gross: Arc::new(DashMap::new()),
        }
    }

    #[inline(always)]
    pub fn get_total_gross(&self) -> Fixed {
        Fixed::from_raw(self.total_gross_notional.load(Ordering::Relaxed))
    }

    #[inline(always)]
    pub fn get_total_net(&self) -> Fixed {
        Fixed::from_raw(self.total_net_notional.load(Ordering::Relaxed))
    }

    /// Sub-microsecond pre-trade exposure check.
    /// Returns Ok(()) or ExposureViolation.
    #[inline]
    pub fn check_order_exposure(&self, order: &OrderRequest) -> Result<(), ExposureViolation> {
        let order_notional = order.price.mul_fixed(order.quantity);

        // 1. Single-order notional ceiling check (zero contention)
        if order_notional > self.limits.max_order_notional {
            return Err(ExposureViolation {
                violation_type: "MAX_ORDER_NOTIONAL_BREACHED",
                current_value: order_notional,
                limit_value: self.limits.max_order_notional,
                detail: format!(
                    "Order notional ${} exceeds single order limit ${}",
                    order_notional, self.limits.max_order_notional
                ),
            });
        }

        // 2. Global gross exposure check
        let curr_gross = self.total_gross_notional.load(Ordering::Relaxed);
        let projected_gross = curr_gross.saturating_add(order_notional.raw());
        if projected_gross > self.limits.max_gross_notional.raw() {
            return Err(ExposureViolation {
                violation_type: "MAX_GROSS_NOTIONAL_BREACHED",
                current_value: Fixed::from_raw(projected_gross),
                limit_value: self.limits.max_gross_notional,
                detail: format!(
                    "Projected portfolio gross ${} exceeds ceiling ${}",
                    Fixed::from_raw(projected_gross), self.limits.max_gross_notional
                ),
            });
        }

        // 3. Global net exposure check
        let curr_net = self.total_net_notional.load(Ordering::Relaxed);
        let signed_order_raw = order_notional.raw() * order.side.sign();
        let projected_net = curr_net.saturating_add(signed_order_raw);
        if projected_net.abs() > self.limits.max_net_notional.raw() {
            return Err(ExposureViolation {
                violation_type: "MAX_NET_NOTIONAL_BREACHED",
                current_value: Fixed::from_raw(projected_net.abs()),
                limit_value: self.limits.max_net_notional,
                detail: format!(
                    "Projected net directional exposure ${} exceeds net limit ${}",
                    Fixed::from_raw(projected_net.abs()), self.limits.max_net_notional
                ),
            });
        }

        // 4. Symbol concentration check
        if let Some(entry) = self.symbol_gross.get(&order.symbol) {
            let sym_gross = entry.load(Ordering::Relaxed);
            let proj_sym = sym_gross.saturating_add(order_notional.raw());
            if proj_sym > self.limits.max_symbol_gross.raw() {
                return Err(ExposureViolation {
                    violation_type: "MAX_SYMBOL_EXPOSURE_BREACHED",
                    current_value: Fixed::from_raw(proj_sym),
                    limit_value: self.limits.max_symbol_gross,
                    detail: format!(
                        "Symbol {} projected gross ${} breaches symbol limit ${}",
                        order.symbol, Fixed::from_raw(proj_sym), self.limits.max_symbol_gross
                    ),
                });
            }
        }

        // 5. Venue concentration check (if venue hint provided)
        if let Some(ref v) = order.venue_hint {
            if let Some(entry) = self.venue_gross.get(v) {
                let venue_g = entry.load(Ordering::Relaxed);
                let proj_venue = venue_g.saturating_add(order_notional.raw());
                if proj_venue > self.limits.max_venue_notional.raw() {
                    return Err(ExposureViolation {
                        violation_type: "MAX_VENUE_CONCENTRATION_BREACHED",
                        current_value: Fixed::from_raw(proj_venue),
                        limit_value: self.limits.max_venue_notional,
                        detail: format!(
                            "Venue {} projected exposure ${} breaches venue limit ${}",
                            v, Fixed::from_raw(proj_venue), self.limits.max_venue_notional
                        ),
                    });
                }
            }
        }

        Ok(())
    }

    /// Atomically updates positions after trade execution
    pub fn record_fill(&self, symbol: &Symbol, venue: &VenueId, notional: Fixed, side_sign: i64) {
        let raw = notional.raw();
        self.total_gross_notional.fetch_add(raw, Ordering::Relaxed);
        self.total_net_notional.fetch_add(raw * side_sign, Ordering::Relaxed);

        let sym_entry = self.symbol_gross.entry(symbol.clone()).or_insert_with(|| AtomicI64::new(0));
        sym_entry.fetch_add(raw, Ordering::Relaxed);

        let ven_entry = self.venue_gross.entry(venue.clone()).or_insert_with(|| AtomicI64::new(0));
        ven_entry.fetch_add(raw, Ordering::Relaxed);
    }

    /// Release or settle exposure (e.g. on position unwinding or settlement)
    pub fn release_exposure(&self, symbol: &Symbol, venue: &VenueId, notional: Fixed, side_sign: i64) {
        let raw = notional.raw();
        self.total_gross_notional.fetch_sub(raw, Ordering::Relaxed);
        self.total_net_notional.fetch_sub(raw * side_sign, Ordering::Relaxed);

        if let Some(entry) = self.symbol_gross.get(symbol) {
            entry.fetch_sub(raw, Ordering::Relaxed);
        }
        if let Some(entry) = self.venue_gross.get(venue) {
            entry.fetch_sub(raw, Ordering::Relaxed);
        }
    }
}

#[derive(Debug, Clone)]
pub struct ExposureViolation {
    pub violation_type: &'static str,
    pub current_value: Fixed,
    pub limit_value: Fixed,
    pub detail: String,
}
