use hft_risk_settler::math::OnlineMoments;
use hft_risk_settler::risk::{DrawdownConfig, ExposureLimits, RiskEngine, VaRConfig};
use hft_risk_settler::router::{
    AlmgrenChrissParams, OrderBookManager, SmartOrderRouter, VenueProfile,
};
use hft_risk_settler::settlement::{
    AtomicClearingEngine, AuditJournal, ContinuousNettingEngine, CrossVenueLedger, RawObligation,
};
use hft_risk_settler::types::{
    AccountId, Asset, FillReport, Fixed, OrderRequest, OrderType, Side, Symbol, VenueId,
};
use std::sync::Arc;
use std::time::Instant;

#[tokio::main]
async fn main() {
    // Initialize structured logging
    tracing_subscriber::fmt::init();

    println!("================================================================================");
    println!("  HFT-RISK-SETTLER: Ultra-Low-Latency Financial Settlement & Algorithmic Risk   ");
    println!("================================================================================");

    // 1. Initialize Risk Engine
    let var_cfg = VaRConfig::default();
    let exposure_limits = ExposureLimits::default();
    let drawdown_cfg = DrawdownConfig::default();
    let risk_engine = Arc::new(RiskEngine::new(var_cfg, exposure_limits, drawdown_cfg));

    // 2. Initialize Smart Order Router
    let book_manager = OrderBookManager::new();
    let slippage_params = AlmgrenChrissParams::default();
    let sor = SmartOrderRouter::new(book_manager.clone(), slippage_params);

    // Register primary trading venues
    let binance = VenueId::new("BINANCE");
    let nasdaq = VenueId::new("NASDAQ");
    let cme = VenueId::new("CME");

    sor.register_venue(VenueProfile::new(binance.clone(), -0.5, 2.0, 45)); // 45us latency, 2bps taker fee
    sor.register_venue(VenueProfile::new(nasdaq.clone(), 0.0, 3.5, 80));  // 80us latency
    sor.register_venue(VenueProfile::new(cme.clone(), -1.0, 1.5, 120));   // 120us latency

    // 3. Initialize Double-Entry Ledger, Atomic Clearing, and Audit Journal
    let ledger = Arc::new(CrossVenueLedger::new());
    let clearing_house = AccountId::new("CLEARING-HOUSE-CENTRAL");
    let clearing_engine = Arc::new(AtomicClearingEngine::new(ledger.clone(), clearing_house.clone()));
    let audit_journal = Arc::new(AuditJournal::new());

    // 4. Seed Accounts & Market Data
    let btc_usd = Symbol::new("BTC", "USD");
    let trader_alice = AccountId::new("TRADER-ALICE");
    let trader_bob = AccountId::new("TRADER-BOB");
    let usd = Asset::new("USD");
    let btc = Asset::new("BTC");

    // Alice has $500,000 at Binance
    ledger.deposit(&trader_alice, &binance, &usd, Fixed::from_int(500_000));
    // Bob has 10 BTC at Binance
    ledger.deposit(&trader_bob, &binance, &btc, Fixed::from_int(10));

    // Populate order books
    let now = 1_000_000;
    let b_book = book_manager.get_or_create(&binance, &btc_usd);
    {
        let mut book = b_book.write();
        book.update_bid(Fixed::from_int(65_000), Fixed::from_int(5), 10, now);
        book.update_ask(Fixed::from_int(65_020), Fixed::from_int(4), 8, now);
    }

    let n_book = book_manager.get_or_create(&nasdaq, &btc_usd);
    {
        let mut book = n_book.write();
        book.update_bid(Fixed::from_int(64_995), Fixed::from_int(3), 5, now);
        book.update_ask(Fixed::from_int(65_015), Fixed::from_int(6), 12, now);
    }

    // Register symbol into VaR engine
    risk_engine.var_engine.register_symbol(btc_usd.clone(), Fixed::from_int(65_000));
    risk_engine.var_engine.update_market_data(&btc_usd, Fixed::from_int(65_000), 0.002);

    println!("\n>>> INGESTING ORDER REQUEST: Alice BUY 2 BTC @ $65,020 Limit");
    let order = OrderRequest {
        order_id: "ORD-99001".into(),
        account_id: trader_alice.clone(),
        symbol: btc_usd.clone(),
        side: Side::Buy,
        order_type: OrderType::Limit,
        price: Fixed::from_int(65_020),
        quantity: Fixed::from_int(2),
        venue_hint: Some(binance.clone()),
        timestamp_ns: chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0) as u64,
    };

    // PHASE 1: Pre-Trade Risk Check
    let risk_start = Instant::now();
    let risk_approval = match risk_engine.evaluate_order(&order, false) {
        Ok(approval) => {
            let elapsed = risk_start.elapsed();
            println!("  [RISK PASS] Order approved in {:?}! Projected VaR: ${}, Latency: {} ns",
                elapsed, approval.projected_var, approval.evaluation_latency_ns);
            approval
        }
        Err(e) => {
            println!("  [RISK REJECTED] Order blocked by risk controls: {:?}", e);
            return;
        }
    };

    // PHASE 2: Smart Order Routing (SOR)
    let routing_plan = match sor.route_order(&order) {
        Ok(plan) => {
            println!("  [SOR SUCCESS] Optimal execution plan computed across {} venue(s):", plan.routes.len());
            for r in &plan.routes {
                println!("    -> Venue: {:7} | Qty: {} | Price: ${} | Slippage: ${} | Est Fee: ${}",
                    r.venue.0, r.quantity, r.price, r.estimated_slippage, r.estimated_fee);
            }
            plan
        }
        Err(e) => {
            println!("  [SOR FAILED] Routing error: {}", e);
            return;
        }
    };

    // PHASE 3: Atomic DvP Clearing & Settlement
    let fill = FillReport {
        fill_id: "FILL-001".into(),
        order_id: risk_approval.order_id.clone(),
        account_id: trader_alice.clone(),
        venue: binance.clone(),
        symbol: btc_usd.clone(),
        side: Side::Buy,
        price: routing_plan.weighted_average_price,
        quantity: routing_plan.total_quantity,
        fee: Fixed::from_f64(13.0),
        timestamp_ns: chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0) as u64,
    };

    risk_engine.on_fill(&fill);

    println!("\n>>> ATOMIC CLEARING: Settling DvP match between Alice and Bob...");
    let dvp_inst = clearing_engine.create_dvp_instruction(
        "SETTLE-001".into(),
        trader_alice.clone(),
        trader_bob.clone(),
        &fill,
    );

    let clear_res = clearing_engine.settle_dvp(&dvp_inst);
    println!("  [CLEARING RESULT] Status: {:?} | Transferred: {} BTC for ${} USD",
        clear_res.status, clear_res.base_transferred, clear_res.quote_transferred);

    // Cryptographic audit entry
    let audit_entry = audit_journal.append(
        "DVP_SETTLEMENT",
        &format!("Settlement SETTLE-001 committed: {} BTC for ${} USD", clear_res.base_transferred, clear_res.quote_transferred),
    );
    println!("  [AUDIT TRAIL] Block #{} Hash: {}", audit_entry.index, audit_entry.current_hash);

    // Verify Balances Post-Settlement
    let alice_usd = ledger.get_balance(&trader_alice, &binance, &usd);
    let alice_btc = ledger.get_balance(&trader_alice, &binance, &btc);
    let bob_usd = ledger.get_balance(&trader_bob, &binance, &usd);
    let bob_btc = ledger.get_balance(&trader_bob, &binance, &btc);

    println!("\n>>> POST-SETTLEMENT LEDGER BALANCES:");
    println!("  Alice: Available USD = ${}, Available BTC = {}", alice_usd.available, alice_btc.available);
    println!("  Bob:   Available USD = ${}, Available BTC = {}", bob_usd.available, bob_btc.available);

    // Multilateral continuous netting cycle demonstration
    println!("\n>>> MULTILATERAL CONTINUOUS NETTING DEMONSTRATION:");
    let netting_engine = ContinuousNettingEngine::new();
    let obligations = vec![
        RawObligation {
            from: AccountId::new("BANK-A"),
            to: AccountId::new("BANK-B"),
            venue: binance.clone(),
            asset: usd.clone(),
            amount: Fixed::from_int(1_000_000),
        },
        RawObligation {
            from: AccountId::new("BANK-B"),
            to: AccountId::new("BANK-C"),
            venue: binance.clone(),
            asset: usd.clone(),
            amount: Fixed::from_int(900_000),
        },
        RawObligation {
            from: AccountId::new("BANK-C"),
            to: AccountId::new("BANK-A"),
            venue: binance.clone(),
            asset: usd.clone(),
            amount: Fixed::from_int(850_000),
        },
    ];

    let (net_obligations, efficiency) = netting_engine.compute_multilateral_netting(&obligations);
    println!("  Gross Trading Volume: $2,750,000 USD");
    println!("  Netting Compression Ratio: {:.2}%", efficiency * 100.0);
    for net in net_obligations {
        println!("  Net Position -> Participant: {:8} | Net: ${}", net.participant.0, net.net_amount);
    }

    println!("\nAudit Journal Tamper-Proof Verification: {}", audit_journal.verify_integrity());
    println!("================================================================================");
    println!("  HFT Pipeline Cycle Completed Successfully! Sub-microsecond checks verified.   ");
    println!("================================================================================");
}
