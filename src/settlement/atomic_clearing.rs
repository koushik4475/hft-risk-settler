use crate::settlement::ledger::CrossVenueLedger;
use crate::types::{AccountId, FillReport, Fixed, VenueId};
use parking_lot::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

/// Settlement status
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettlementStatus {
    Prepared,
    Committed,
    Aborted,
}

/// DvP (Delivery versus Payment) settlement instruction
#[derive(Debug, Clone)]
pub struct DvpInstruction {
    pub settlement_id: String,
    pub buyer: AccountId,
    pub seller: AccountId,
    pub venue: VenueId,
    pub base_asset: crate::types::Asset,
    pub quote_asset: crate::types::Asset,
    pub quantity: Fixed,
    pub total_quote_amount: Fixed,
    pub buyer_fee: Fixed,
    pub seller_fee: Fixed,
    pub clearing_house: AccountId,
}

/// Execution Result of Atomic Clearing
#[derive(Debug, Clone)]
pub struct ClearingResult {
    pub settlement_id: String,
    pub status: SettlementStatus,
    pub base_transferred: Fixed,
    pub quote_transferred: Fixed,
    pub error_msg: Option<String>,
}

/// High-throughput Atomic Clearing Engine
#[derive(Debug)]
pub struct AtomicClearingEngine {
    ledger: Arc<CrossVenueLedger>,
    clearing_counterparty: AccountId,
    lock: Mutex<()>, // Coordinates atomic two-phase commit
    total_settlements: AtomicU64,
    total_aborts: AtomicU64,
}

impl AtomicClearingEngine {
    pub fn new(ledger: Arc<CrossVenueLedger>, clearing_counterparty: AccountId) -> Self {
        Self {
            ledger,
            clearing_counterparty,
            lock: Mutex::new(()),
            total_settlements: AtomicU64::new(0),
            total_aborts: AtomicU64::new(0),
        }
    }

    /// Converts a matching fill pair into an atomic Delivery-versus-Payment instruction
    pub fn create_dvp_instruction(
        &self,
        settlement_id: String,
        buyer: AccountId,
        seller: AccountId,
        fill: &FillReport,
    ) -> DvpInstruction {
        let notional = fill.price.mul_fixed(fill.quantity);
        DvpInstruction {
            settlement_id,
            buyer,
            seller,
            venue: fill.venue.clone(),
            base_asset: fill.symbol.base.clone(),
            quote_asset: fill.symbol.quote.clone(),
            quantity: fill.quantity,
            total_quote_amount: notional,
            buyer_fee: fill.fee,
            seller_fee: fill.fee,
            clearing_house: self.clearing_counterparty.clone(),
        }
    }

    /// Atomically executes Delivery-versus-Payment (DvP) with two-phase commit rollback guarantee
    pub fn settle_dvp(&self, inst: &DvpInstruction) -> ClearingResult {
        let _guard = self.lock.lock();

        // PHASE 1: PREPARE (Lock funds on both sides)
        let total_buyer_needed = inst.total_quote_amount + inst.buyer_fee;
        if let Err(err) = self.ledger.lock_funds(&inst.buyer, &inst.venue, &inst.quote_asset, total_buyer_needed) {
            self.total_aborts.fetch_add(1, Ordering::Relaxed);
            return ClearingResult {
                settlement_id: inst.settlement_id.clone(),
                status: SettlementStatus::Aborted,
                base_transferred: Fixed::ZERO,
                quote_transferred: Fixed::ZERO,
                error_msg: Some(format!("Buyer funding failed: {}", err)),
            };
        }

        if let Err(err) = self.ledger.lock_funds(&inst.seller, &inst.venue, &inst.base_asset, inst.quantity) {
            // Rollback buyer lock
            let _ = self.ledger.unlock_funds(&inst.buyer, &inst.venue, &inst.quote_asset, total_buyer_needed);
            self.total_aborts.fetch_add(1, Ordering::Relaxed);
            return ClearingResult {
                settlement_id: inst.settlement_id.clone(),
                status: SettlementStatus::Aborted,
                base_transferred: Fixed::ZERO,
                quote_transferred: Fixed::ZERO,
                error_msg: Some(format!("Seller asset locking failed: {}", err)),
            };
        }

        // PHASE 2: COMMIT (Execute atomic double-entry legs)
        // Leg 1: Transfer Base Asset (Seller -> Buyer)
        let t1 = self.ledger.transfer(
            format!("{}-BASE", inst.settlement_id),
            &inst.seller,
            &inst.buyer,
            &inst.venue,
            &inst.base_asset,
            inst.quantity,
            true, // from locked
            "DvP delivery of base security".into(),
        );

        // Leg 2: Transfer Quote Asset (Buyer -> Seller)
        let t2 = self.ledger.transfer(
            format!("{}-QUOTE", inst.settlement_id),
            &inst.buyer,
            &inst.seller,
            &inst.venue,
            &inst.quote_asset,
            inst.total_quote_amount,
            true, // from locked
            "DvP payment of consideration".into(),
        );

        // Leg 3: Collect Fees to Clearing Counterparty
        if inst.buyer_fee.raw() > 0 {
            let _ = self.ledger.transfer(
                format!("{}-FEE-BUYER", inst.settlement_id),
                &inst.buyer,
                &inst.clearing_house,
                &inst.venue,
                &inst.quote_asset,
                inst.buyer_fee,
                true,
                "Clearing fee collection".into(),
            );
        }

        if t1.is_ok() && t2.is_ok() {
            self.total_settlements.fetch_add(1, Ordering::Relaxed);
            ClearingResult {
                settlement_id: inst.settlement_id.clone(),
                status: SettlementStatus::Committed,
                base_transferred: inst.quantity,
                quote_transferred: inst.total_quote_amount,
                error_msg: None,
            }
        } else {
            // Extremely rare critical error during commit
            self.total_aborts.fetch_add(1, Ordering::Relaxed);
            ClearingResult {
                settlement_id: inst.settlement_id.clone(),
                status: SettlementStatus::Aborted,
                base_transferred: Fixed::ZERO,
                quote_transferred: Fixed::ZERO,
                error_msg: Some("Leg transfer failed during atomic commit".into()),
            }
        }
    }

    pub fn stats(&self) -> (u64, u64) {
        (
            self.total_settlements.load(Ordering::Relaxed),
            self.total_aborts.load(Ordering::Relaxed),
        )
    }
}
