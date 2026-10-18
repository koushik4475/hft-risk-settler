use criterion::{black_box, criterion_group, criterion_main, Criterion};
use hft_risk_settler::risk::{DrawdownConfig, ExposureLimits, RiskEngine, VaRConfig};
use hft_risk_settler::types::{AccountId, Fixed, OrderRequest, OrderType, Side, Symbol, VenueId};

fn bench_risk_check(c: &mut Criterion) {
    let var_cfg = VaRConfig::default();
    let exposure_limits = ExposureLimits::default();
    let drawdown_cfg = DrawdownConfig::default();
    let risk_engine = RiskEngine::new(var_cfg, exposure_limits, drawdown_cfg);

    let symbol = Symbol::new("BTC", "USD");
    let venue = VenueId::new("BINANCE");
    let account = AccountId::new("BENCH-TRADER");

    risk_engine.var_engine.register_symbol(symbol.clone(), Fixed::from_int(65_000));
    risk_engine.var_engine.update_market_data(&symbol, Fixed::from_int(65_000), 0.001);

    let order = OrderRequest {
        order_id: "BENCH-001".into(),
        account_id: account,
        symbol,
        side: Side::Buy,
        order_type: OrderType::Limit,
        price: Fixed::from_int(65_000),
        quantity: Fixed::from_f64(0.05),
        venue_hint: Some(venue),
        timestamp_ns: 123456789,
    };

    c.bench_function("pre_trade_risk_check_sub_microsecond", |b| {
        b.iter(|| {
            let res = risk_engine.evaluate_order(black_box(&order), black_box(false));
            black_box(res).unwrap();
        })
    });
}

criterion_group!(benches, bench_risk_check);
criterion_main!(benches);
