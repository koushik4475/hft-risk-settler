use crate::risk::drawdown::{CircuitBreakerState, DrawdownConfig, DrawdownMonitor, DrawdownViolation};
use crate::risk::exposure::{ExposureLimits, ExposureMonitor, ExposureViolation};
use crate::risk::var::{PreTradeVaR, VaRConfig, VaRViolation};
use crate::types::{FillReport, Fixed, OrderRequest, Symbol, VenueId};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

/// Approval metadata passed to order router upon passing risk checks
#[derive(Debug, Clone)]
pub struct RiskDecision {
    pub order_id: String,
    pub approved_quantity: Fixed,
    pub approved_price: Fixed,
    pub projected_var: Fixed,
    pub current_gross_notional: Fixed,
    pub evaluation_latency_ns: u64,
}

/// Detailed rejection reason for failed risk checks
#[derive(Debug, Clone)]
pub enum RiskRejection {
    ExposureBreached(ExposureViolation),
    DrawdownBreached(DrawdownViolation),
    VaRBreached(VaRViolation),
}

/// Unified Production-Grade HFT Algorithmic Risk Engine
#[derive(Debug)]
pub struct RiskEngine {
    pub var_engine: Arc<PreTradeVaR>,
    pub exposure_monitor: Arc<ExposureMonitor>,
    pub drawdown_monitor: Arc<DrawdownMonitor>,

    // Performance telemetry
    total_evaluated_orders: AtomicU64,
    total_rejected_orders: AtomicU64,
    total_latency_ns: AtomicU64,
}

impl RiskEngine {
    pub fn new(var_config: VaRConfig, exposure_limits: ExposureLimits, drawdown_config: DrawdownConfig) -> Self {
        Self {
            var_engine: Arc::new(PreTradeVaR::new(var_config)),
            exposure_monitor: Arc::new(ExposureMonitor::new(exposure_limits)),
            drawdown_monitor: Arc::new(DrawdownMonitor::new(drawdown_config)),
            total_evaluated_orders: AtomicU64::new(0),
            total_rejected_orders: AtomicU64::new(0),
            total_latency_ns: AtomicU64::new(0),
        }
    }

    /// Evaluates an incoming order against all pre-trade risk filters in < 1 microsecond.
    #[inline]
    pub fn evaluate_order(&self, order: &OrderRequest, is_risk_reducing: bool) -> Result<RiskDecision, RiskRejection> {
        let start = Instant::now();

        // Check 1: Drawdown state (fastest check - single atomic load)
        if let Err(violation) = self.drawdown_monitor.check_drawdown_limit(order, is_risk_reducing) {
            self.total_rejected_orders.fetch_add(1, Ordering::Relaxed);
            return Err(RiskRejection::DrawdownBreached(violation));
        }

        // Check 2: Exposure Limits (atomic integer arithmetic)
        if let Err(violation) = self.exposure_monitor.check_order_exposure(order) {
            self.total_rejected_orders.fetch_add(1, Ordering::Relaxed);
            return Err(RiskRejection::ExposureBreached(violation));
        }

        // Check 3: Pre-trade Cornish-Fisher VaR Expansion
        let projected_var = match self.var_engine.check_incremental_var(order) {
            Ok(var) => var,
            Err(violation) => {
                self.total_rejected_orders.fetch_add(1, Ordering::Relaxed);
                return Err(RiskRejection::VaRBreached(violation));
            }
        };

        let elapsed_ns = start.elapsed().as_nanos() as u64;

        self.total_evaluated_orders.fetch_add(1, Ordering::Relaxed);
        self.total_latency_ns.fetch_add(elapsed_ns, Ordering::Relaxed);

        Ok(RiskDecision {
            order_id: order.order_id.clone(),
            approved_quantity: order.quantity,
            approved_price: order.price,
            projected_var,
            current_gross_notional: self.exposure_monitor.get_total_gross(),
            evaluation_latency_ns: elapsed_ns,
        })
    }

    /// Callback on order fill to update risk counters
    pub fn on_fill(&self, fill: &FillReport) {
        let notional = fill.price.mul_fixed(fill.quantity);
        let side_sign = fill.side.sign();

        self.exposure_monitor.record_fill(&fill.symbol, &fill.venue, notional, side_sign);
        self.var_engine.update_position(&fill.symbol, fill.quantity);
    }

    pub fn stats(&self) -> RiskStats {
        let evaluated = self.total_evaluated_orders.load(Ordering::Relaxed);
        let rejected = self.total_rejected_orders.load(Ordering::Relaxed);
        let total_ns = self.total_latency_ns.load(Ordering::Relaxed);
        let avg_latency_ns = if evaluated > 0 { total_ns / evaluated } else { 0 };

        RiskStats {
            total_evaluated_orders: evaluated,
            total_rejected_orders: rejected,
            avg_latency_ns,
            current_gross: self.exposure_monitor.get_total_gross(),
            current_net: self.exposure_monitor.get_total_net(),
            circuit_state: self.drawdown_monitor.circuit_state(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct RiskStats {
    pub total_evaluated_orders: u64,
    pub total_rejected_orders: u64,
    pub avg_latency_ns: u64,
    pub current_gross: Fixed,
    pub current_net: Fixed,
    pub circuit_state: CircuitBreakerState,
}
