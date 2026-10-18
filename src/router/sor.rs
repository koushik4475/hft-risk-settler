use crate::router::orderbook::OrderBookManager;
use crate::router::slippage::{AlmgrenChrissParams, SlippageEstimator};
use crate::router::venue::VenueProfile;
use crate::types::{Fixed, OrderRequest, Side, Symbol, VenueId};
use parking_lot::RwLock;
use std::collections::HashMap;
use std::sync::Arc;

/// Child order allocation dispatched to an individual venue
#[derive(Debug, Clone, PartialEq)]
pub struct ChildOrderRoute {
    pub venue: VenueId,
    pub price: Fixed,
    pub quantity: Fixed,
    pub estimated_slippage: Fixed,
    pub estimated_fee: Fixed,
    pub expected_latency_us: u64,
}

/// Composite routing plan produced by Smart Order Router
#[derive(Debug, Clone)]
pub struct RoutingPlan {
    pub parent_order_id: String,
    pub symbol: Symbol,
    pub side: Side,
    pub total_quantity: Fixed,
    pub routes: Vec<ChildOrderRoute>,
    pub weighted_average_price: Fixed,
    pub total_estimated_cost: Fixed,
}

/// Production Smart Order Router with dynamic slippage mitigation
#[derive(Debug)]
pub struct SmartOrderRouter {
    book_manager: OrderBookManager,
    venues: Arc<RwLock<HashMap<VenueId, VenueProfile>>>,
    slippage_estimator: SlippageEstimator,
    latency_penalty_factor_bps: f64, // Cost penalty per microsecond of venue latency
}

impl SmartOrderRouter {
    pub fn new(book_manager: OrderBookManager, slippage_params: AlmgrenChrissParams) -> Self {
        Self {
            book_manager,
            venues: Arc::new(RwLock::new(HashMap::new())),
            slippage_estimator: SlippageEstimator::new(slippage_params),
            latency_penalty_factor_bps: 0.001, // 0.001 bp per microsecond
        }
    }

    pub fn register_venue(&self, profile: VenueProfile) {
        let mut venues = self.venues.write();
        venues.insert(profile.venue_id.clone(), profile);
    }

    /// Solves the optimal multi-venue liquidity routing plan for an incoming order
    pub fn route_order(&self, order: &OrderRequest) -> Result<RoutingPlan, String> {
        let venues_guard = self.venues.read();
        if venues_guard.is_empty() {
            return Err("No active trading venues registered in SOR".into());
        }

        let mut candidate_venues: Vec<(VenueId, VenueProfile, Fixed, Fixed, Fixed)> = Vec::new();

        // 1. Collect best available prices and depth across registered venues
        for (venue_id, profile) in venues_guard.iter() {
            let book_arc = self.book_manager.get_or_create(venue_id, &order.symbol);
            let book = book_arc.read();

            let best_level = match order.side {
                Side::Buy => book.best_ask(),
                Side::Sell => book.best_bid(),
            };

            if let Some(lvl) = best_level {
                let spread = book.spread().unwrap_or(Fixed::from_f64(0.01));
                let half_spread = Fixed::from_raw(spread.raw() / 2);
                candidate_venues.push((venue_id.clone(), profile.clone(), lvl.price, lvl.quantity, half_spread));
            }
        }

        if candidate_venues.is_empty() {
            // If books are empty, route to default or venue_hint
            let target_venue = order.venue_hint.clone().unwrap_or_else(|| {
                venues_guard.keys().next().unwrap().clone()
            });
            let profile = venues_guard.get(&target_venue).unwrap();

            let notional = order.price.mul_fixed(order.quantity);
            let fee = profile.calculate_taker_fee(notional);
            let half_spread = Fixed::from_f64(0.01);
            let slippage = self.slippage_estimator.estimate_slippage_per_unit(half_spread, order.quantity);

            return Ok(RoutingPlan {
                parent_order_id: order.order_id.clone(),
                symbol: order.symbol.clone(),
                side: order.side,
                total_quantity: order.quantity,
                routes: vec![ChildOrderRoute {
                    venue: target_venue,
                    price: order.price,
                    quantity: order.quantity,
                    estimated_slippage: slippage,
                    estimated_fee: fee,
                    expected_latency_us: profile.get_latency_us(),
                }],
                weighted_average_price: order.price,
                total_estimated_cost: notional + fee,
            });
        }

        // 2. Score candidate venues: Cost score = Price +/- Slippage + Fee + LatencyPenalty
        let mut scored_venues: Vec<(VenueId, VenueProfile, Fixed, Fixed, Fixed, f64)> = candidate_venues
            .into_iter()
            .map(|(vid, prof, price, depth, hs)| {
                let latency_cost_bps = prof.get_latency_us() as f64 * self.latency_penalty_factor_bps;
                let fee_bps = prof.taker_fee_bps.to_f64();
                let effective_bps = fee_bps + latency_cost_bps;

                let score = match order.side {
                    Side::Buy => price.to_f64() * (1.0 + effective_bps / 10_000.0),
                    Side::Sell => price.to_f64() * (1.0 - effective_bps / 10_000.0),
                };
                (vid, prof, price, depth, hs, score)
            })
            .collect();

        // For Buy: sort ascending by score (lowest cost first). For Sell: sort descending by score.
        match order.side {
            Side::Buy => scored_venues.sort_by(|a, b| a.5.partial_cmp(&b.5).unwrap()),
            Side::Sell => scored_venues.sort_by(|a, b| b.5.partial_cmp(&a.5).unwrap()),
        }

        // 3. Multi-venue liquidity split with slippage mitigation
        let mut remaining_qty = order.quantity;
        let mut routes = Vec::new();
        let mut total_notional = Fixed::ZERO;
        let mut total_qty_routed = Fixed::ZERO;
        let mut total_fees = Fixed::ZERO;

        for (venue_id, profile, price, depth, half_spread, _) in scored_venues {
            if remaining_qty.raw() <= 0 {
                break;
            }

            // Mitigate slippage by limiting child order quantity to available level depth or remaining
            let child_qty = if depth.raw() > 0 && depth < remaining_qty {
                depth
            } else {
                remaining_qty
            };

            let slippage = self.slippage_estimator.estimate_slippage_per_unit(half_spread, child_qty);
            let effective_price = match order.side {
                Side::Buy => price + slippage,
                Side::Sell => price - slippage,
            };

            let notional = effective_price.mul_fixed(child_qty);
            let fee = profile.calculate_taker_fee(notional);

            routes.push(ChildOrderRoute {
                venue: venue_id,
                price: effective_price,
                quantity: child_qty,
                estimated_slippage: slippage,
                estimated_fee: fee,
                expected_latency_us: profile.get_latency_us(),
            });

            total_notional += notional;
            total_qty_routed += child_qty;
            total_fees += fee;
            remaining_qty -= child_qty;
        }

        // If there's still remainder, route to the best venue at limit price
        if remaining_qty.raw() > 0 && !routes.is_empty() {
            routes[0].quantity += remaining_qty;
            let extra_notional = routes[0].price.mul_fixed(remaining_qty);
            total_notional += extra_notional;
            total_qty_routed += remaining_qty;
        }

        let wap = total_notional.div_fixed(total_qty_routed).unwrap_or(order.price);

        Ok(RoutingPlan {
            parent_order_id: order.order_id.clone(),
            symbol: order.symbol.clone(),
            side: order.side,
            total_quantity: order.quantity,
            routes,
            weighted_average_price: wap,
            total_estimated_cost: total_notional + total_fees,
        })
    }
}
