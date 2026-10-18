use hft_risk_settler::settlement::{AtomicClearingEngine, CrossVenueLedger, DvpInstruction};
use hft_risk_settler::types::{AccountId, Asset, Fixed, VenueId};
use std::sync::Arc;
use std::thread;

#[test]
fn test_concurrent_atomic_settlement() {
    let ledger = Arc::new(CrossVenueLedger::new());
    let clearing_house = AccountId::new("CCP-CENTRAL");
    let engine = Arc::new(AtomicClearingEngine::new(ledger.clone(), clearing_house));

    let venue = VenueId::new("BINANCE");
    let usd = Asset::new("USD");
    let btc = Asset::new("BTC");

    let num_threads = 8;
    let ops_per_thread = 50;

    // Seed 8 buyer and 8 seller accounts with known initial balances
    let initial_usd_per_buyer = Fixed::from_int(500_000);
    let initial_btc_per_seller = Fixed::from_int(100);

    for i in 0..num_threads {
        let buyer = AccountId::new(format!("BUYER-{}", i));
        let seller = AccountId::new(format!("SELLER-{}", i));

        ledger.deposit(&buyer, &venue, &usd, initial_usd_per_buyer);
        ledger.deposit(&seller, &venue, &btc, initial_btc_per_seller);
    }

    let total_initial_usd = initial_usd_per_buyer.to_f64() * (num_threads as f64);
    let total_initial_btc = initial_btc_per_seller.to_f64() * (num_threads as f64);

    let mut handles = Vec::new();

    for thread_idx in 0..num_threads {
        let engine_clone = engine.clone();
        let venue_clone = venue.clone();
        let usd_clone = usd.clone();
        let btc_clone = btc.clone();

        let handle = thread::spawn(move || {
            let buyer = AccountId::new(format!("BUYER-{}", thread_idx));
            let seller = AccountId::new(format!("SELLER-{}", (thread_idx + 1) % num_threads));

            for op in 0..ops_per_thread {
                let inst = DvpInstruction {
                    settlement_id: format!("TX-{}-{}", thread_idx, op),
                    buyer: buyer.clone(),
                    seller: seller.clone(),
                    venue: venue_clone.clone(),
                    base_asset: btc_clone.clone(),
                    quote_asset: usd_clone.clone(),
                    quantity: Fixed::from_f64(0.1),
                    total_quote_amount: Fixed::from_int(6_500),
                    buyer_fee: Fixed::from_int(5),
                    seller_fee: Fixed::from_int(5),
                    clearing_house: AccountId::new("CCP-CENTRAL"),
                };

                let res = engine_clone.settle_dvp(&inst);
                assert!(res.error_msg.is_none(), "Atomic DvP must succeed: {:?}", res.error_msg);
            }
        });

        handles.push(handle);
    }

    for h in handles {
        h.join().unwrap();
    }

    // Invariant Verification: Total USD and Total BTC conservation
    let mut sum_usd = 0.0;
    let mut sum_btc = 0.0;

    for i in 0..num_threads {
        let buyer = AccountId::new(format!("BUYER-{}", i));
        let seller = AccountId::new(format!("SELLER-{}", i));

        sum_usd += ledger.get_balance(&buyer, &venue, &usd).total().to_f64();
        sum_usd += ledger.get_balance(&seller, &venue, &usd).total().to_f64();

        sum_btc += ledger.get_balance(&buyer, &venue, &btc).total().to_f64();
        sum_btc += ledger.get_balance(&seller, &venue, &btc).total().to_f64();
    }

    // Include CCP fees collected
    let ccp = AccountId::new("CCP-CENTRAL");
    sum_usd += ledger.get_balance(&ccp, &venue, &usd).total().to_f64();

    println!("Total Initial USD: {}, Sum Post-Settlement USD: {}", total_initial_usd, sum_usd);
    println!("Total Initial BTC: {}, Sum Post-Settlement BTC: {}", total_initial_btc, sum_btc);

    assert!((sum_usd - total_initial_usd).abs() < 1e-4, "Double-entry USD conservation violated!");
    assert!((sum_btc - total_initial_btc).abs() < 1e-4, "Double-entry BTC conservation violated!");

    let (settled, aborted) = engine.stats();
    assert_eq!(settled, (num_threads * ops_per_thread) as u64);
    assert_eq!(aborted, 0);
}
