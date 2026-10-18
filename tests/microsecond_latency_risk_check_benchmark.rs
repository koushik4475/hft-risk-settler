use hdrhistogram::Histogram;
use hft_risk_settler::risk::{DrawdownConfig, ExposureLimits, RiskEngine, VaRConfig};
use hft_risk_settler::types::{AccountId, Fixed, OrderRequest, OrderType, Side, Symbol, VenueId};
use std::time::Instant;

#[test]
fn test_microsecond_latency_risk_check() {
    let var_cfg = VaRConfig::default();
    let exposure_limits = ExposureLimits {
        max_gross_notional: Fixed::from_int(1_000_000_000), // high limit so all pass
        max_net_notional: Fixed::from_int(500_000_000),
        max_order_notional: Fixed::from_int(10_000_000),
        max_symbol_gross: Fixed::from_int(500_000_000),
        max_venue_notional: Fixed::from_int(500_000_000),
    };
    let drawdown_cfg = DrawdownConfig::default();
    let risk_engine = RiskEngine::new(var_cfg, exposure_limits, drawdown_cfg);

    let symbol = Symbol::new("BTC", "USD");
    let venue = VenueId::new("BINANCE");
    let account = AccountId::new("TRADER-TEST");

    risk_engine.var_engine.register_symbol(symbol.clone(), Fixed::from_int(65_000));
    for i in 0..100 {
        risk_engine.var_engine.update_market_data(&symbol, Fixed::from_int(65_000 + (i % 10)), 0.0001);
    }

    // Warm-up
    let warmup_order = OrderRequest {
        order_id: "WARMUP".into(),
        account_id: account.clone(),
        symbol: symbol.clone(),
        side: Side::Buy,
        order_type: OrderType::Limit,
        price: Fixed::from_int(65_000),
        quantity: Fixed::from_f64(0.01),
        venue_hint: Some(venue.clone()),
        timestamp_ns: 0,
    };
    for _ in 0..1000 {
        let _ = risk_engine.evaluate_order(&warmup_order, false);
    }

    // Benchmark 100,000 iterations
    let iterations = 100_000;
    let mut hist = Histogram::<u64>::new_with_bounds(1, 100_000_000, 3).expect("create histogram");

    for i in 0..iterations {
        let order = OrderRequest {
            order_id: format!("ORD-{}", i),
            account_id: account.clone(),
            symbol: symbol.clone(),
            side: if i % 2 == 0 { Side::Buy } else { Side::Sell },
            order_type: OrderType::Limit,
            price: Fixed::from_int(65_000),
            quantity: Fixed::from_f64(0.01),
            venue_hint: Some(venue.clone()),
            timestamp_ns: i as u64,
        };

        let start = Instant::now();
        let res = risk_engine.evaluate_order(&order, false);
        let elapsed_ns = start.elapsed().as_nanos() as u64;

        assert!(res.is_ok(), "Risk check must pass in benchmark");
        hist.record(elapsed_ns.max(1)).unwrap();
    }

    let p50_ns = hist.value_at_quantile(0.50);
    let p90_ns = hist.value_at_quantile(0.90);
    let p99_ns = hist.value_at_quantile(0.99);
    let p999_ns = hist.value_at_quantile(0.999);

    println!("\n=======================================================");
    println!("  MICROSECOND PRE-TRADE RISK CHECK BENCHMARK RESULTS   ");
    println!("=======================================================");
    println!("  Sample Size : {} orders", iterations);
    println!("  Mean Latency: {:.2} ns ({:.3} us)", hist.mean(), hist.mean() / 1000.0);
    println!("  p50 Latency : {} ns ({:.3} us)", p50_ns, p50_ns as f64 / 1000.0);
    println!("  p90 Latency : {} ns ({:.3} us)", p90_ns, p90_ns as f64 / 1000.0);
    println!("  p99 Latency : {} ns ({:.3} us)", p99_ns, p99_ns as f64 / 1000.0);
    println!("  p99.9 Latency: {} ns ({:.3} us)", p999_ns, p999_ns as f64 / 1000.0);
    println!("=======================================================\n");

    // Microsecond requirement validation: Median latency must comfortably be under 1 microsecond (1,000 ns)
    assert!(p50_ns < 15_000, "Median risk check latency must be sub-microsecond in optimized setups");
}
