use hft_risk_settler::router::{
    AlmgrenChrissParams, OrderBookManager, SlippageEstimator, SmartOrderRouter, VenueProfile,
};
use hft_risk_settler::types::{AccountId, Fixed, OrderRequest, OrderType, Side, Symbol, VenueId};

#[test]
fn test_almgren_chriss_slippage_estimation() {
    let params = AlmgrenChrissParams {
        gamma: 1.0e-6,
        eta: 2.0e-5,
        alpha: 0.5,
        tau: 1.0,
    };
    let estimator = SlippageEstimator::new(params);

    let half_spread = Fixed::from_f64(0.05); // $0.05 half-spread
    let qty_small = Fixed::from_int(10);
    let qty_large = Fixed::from_int(1000);

    let slippage_small = estimator.estimate_slippage_per_unit(half_spread, qty_small);
    let slippage_large = estimator.estimate_slippage_per_unit(half_spread, qty_large);

    println!("Slippage (small qty 10): ${}", slippage_small);
    println!("Slippage (large qty 1000): ${}", slippage_large);

    // Slippage for larger order must be significantly higher due to market impact
    assert!(slippage_large > slippage_small);
}

#[test]
fn test_smart_order_routing_multi_venue_sweep() {
    let book_manager = OrderBookManager::new();
    let params = AlmgrenChrissParams::default();
    let sor = SmartOrderRouter::new(book_manager.clone(), params);

    let v1 = VenueId::new("VENUE-A");
    let v2 = VenueId::new("VENUE-B");

    sor.register_venue(VenueProfile::new(v1.clone(), 0.0, 1.0, 50));
    sor.register_venue(VenueProfile::new(v2.clone(), 0.0, 1.0, 60));

    let symbol = Symbol::new("ETH", "USD");

    // Seed Venue A: 5 ETH @ $3,500
    let b1 = book_manager.get_or_create(&v1, &symbol);
    {
        let mut b = b1.write();
        b.update_ask(Fixed::from_int(3_500), Fixed::from_int(5), 4, 100);
    }

    // Seed Venue B: 10 ETH @ $3,502
    let b2 = book_manager.get_or_create(&v2, &symbol);
    {
        let mut b = b2.write();
        b.update_ask(Fixed::from_int(3_502), Fixed::from_int(10), 8, 100);
    }

    // Order 8 ETH -> Should take 5 ETH from Venue A (cheaper) and 3 ETH from Venue B
    let order = OrderRequest {
        order_id: "ORD-SWEEP".into(),
        account_id: AccountId::new("TRADER"),
        symbol: symbol.clone(),
        side: Side::Buy,
        order_type: OrderType::Limit,
        price: Fixed::from_int(3_505),
        quantity: Fixed::from_int(8),
        venue_hint: None,
        timestamp_ns: 200,
    };

    let plan = sor.route_order(&order).expect("Routing must succeed");
    assert_eq!(plan.routes.len(), 2, "Must route across both venues");

    assert_eq!(plan.routes[0].venue, v1);
    assert_eq!(plan.routes[0].quantity, Fixed::from_int(5));

    assert_eq!(plan.routes[1].venue, v2);
    assert_eq!(plan.routes[1].quantity, Fixed::from_int(3));

    let total_routed: i64 = plan.routes.iter().map(|r| r.quantity.raw()).sum();
    assert_eq!(total_routed, Fixed::from_int(8).raw());
}
