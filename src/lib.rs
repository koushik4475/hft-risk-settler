//! # HFT Risk Settler
//!
//! Ultra-Low-Latency Financial Settlement & Algorithmic Risk Router in Rust.
//!
//! Designed for tier-1 algorithmic trading firms, market makers, and high-frequency clearing venues.
//! Provides:
//! - Sub-microsecond pre-trade risk checks (Parametric & Cornish-Fisher VaR, Gross/Net exposure counters, Max Drawdown).
//! - Smart Order Routing (SOR) with Almgren-Chriss market impact modeling and dynamic slippage mitigation.
//! - Atomic multi-party DvP / PvP clearing engine and real-time cross-venue double-entry ledger.
//! - Continuous multilateral netting engine and cryptographic SHA-256 hash-chain audit journal.

pub mod math;
pub mod risk;
pub mod router;
pub mod settlement;
pub mod types;

// Convenient re-exports of core engine structures
pub use math::{cornish_fisher_quantile, norm_inv_cdf, OnlineMoments};
pub use risk::{
    CircuitBreakerState, DrawdownConfig, DrawdownMonitor, ExposureLimits, ExposureMonitor, PreTradeVaR,
    RiskDecision, RiskEngine, RiskRejection, RiskStats, VaRConfig,
};
pub use router::{
    AlmgrenChrissParams, ChildOrderRoute, ExecutionSlicer, OrderBook, OrderBookManager, PriceLevel,
    RoutingPlan, SlippageEstimator, SmartOrderRouter, VenueProfile, VenueStatus,
};
pub use settlement::{
    AtomicClearingEngine, AuditJournal, AuditRecord, Balance, ClearingResult, ContinuousNettingEngine,
    CrossVenueLedger, DvpInstruction, NetObligation, RawObligation, SettlementStatus,
};
pub use types::{
    AccountId, Asset, FillReport, Fixed, OrderRequest, OrderType, Side, Symbol, VenueId, FIXED_SCALE,
};
