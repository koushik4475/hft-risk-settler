use crate::types::{Fixed, Side, Symbol, VenueId};
use parking_lot::RwLock;
use std::collections::BTreeMap;
use std::sync::Arc;

/// Level 2 price level containing aggregated liquidity
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PriceLevel {
    pub price: Fixed,
    pub quantity: Fixed,
    pub order_count: u32,
}

/// Order Book Depth representation for a single symbol at a specific venue
#[derive(Debug, Clone)]
pub struct OrderBook {
    pub venue: VenueId,
    pub symbol: Symbol,
    // Bids stored descending by price (represented via negative key or reverse iterator)
    pub bids: BTreeMap<Fixed, PriceLevel>,
    // Asks stored ascending by price
    pub asks: BTreeMap<Fixed, PriceLevel>,
    pub last_update_ns: u64,
}

impl OrderBook {
    pub fn new(venue: VenueId, symbol: Symbol) -> Self {
        Self {
            venue,
            symbol,
            bids: BTreeMap::new(),
            asks: BTreeMap::new(),
            last_update_ns: 0,
        }
    }

    pub fn update_bid(&mut self, price: Fixed, quantity: Fixed, order_count: u32, timestamp_ns: u64) {
        self.last_update_ns = timestamp_ns;
        if quantity.raw() <= 0 {
            self.bids.remove(&price);
        } else {
            self.bids.insert(price, PriceLevel { price, quantity, order_count });
        }
    }

    pub fn update_ask(&mut self, price: Fixed, quantity: Fixed, order_count: u32, timestamp_ns: u64) {
        self.last_update_ns = timestamp_ns;
        if quantity.raw() <= 0 {
            self.asks.remove(&price);
        } else {
            self.asks.insert(price, PriceLevel { price, quantity, order_count });
        }
    }

    #[inline]
    pub fn best_bid(&self) -> Option<PriceLevel> {
        self.bids.iter().next_back().map(|(_, &lvl)| lvl)
    }

    #[inline]
    pub fn best_ask(&self) -> Option<PriceLevel> {
        self.asks.iter().next().map(|(_, &lvl)| lvl)
    }

    #[inline]
    pub fn spread(&self) -> Option<Fixed> {
        match (self.best_bid(), self.best_ask()) {
            (Some(bid), Some(ask)) => Some(ask.price - bid.price),
            _ => None,
        }
    }

    #[inline]
    pub fn mid_price(&self) -> Option<Fixed> {
        match (self.best_bid(), self.best_ask()) {
            (Some(bid), Some(ask)) => {
                let sum = bid.price.raw() + ask.price.raw();
                Some(Fixed::from_raw(sum / 2))
            }
            _ => None,
        }
    }

    /// Calculates available liquidity on the given side up to a specified price ceiling/floor
    pub fn available_depth(&self, side: Side, max_levels: usize) -> Vec<PriceLevel> {
        match side {
            Side::Buy => {
                // To buy, we consume asks
                self.asks.values().take(max_levels).cloned().collect()
            }
            Side::Sell => {
                // To sell, we consume bids descending
                self.bids.values().rev().take(max_levels).cloned().collect()
            }
        }
    }
}

/// Shared thread-safe Order Book Manager
#[derive(Debug, Clone, Default)]
pub struct OrderBookManager {
    books: Arc<RwLock<std::collections::HashMap<(VenueId, Symbol), Arc<RwLock<OrderBook>>>>>,
}

impl OrderBookManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get_or_create(&self, venue: &VenueId, symbol: &Symbol) -> Arc<RwLock<OrderBook>> {
        let mut map = self.books.write();
        map.entry((venue.clone(), symbol.clone()))
            .or_insert_with(|| Arc::new(RwLock::new(OrderBook::new(venue.clone(), symbol.clone()))))
            .clone()
    }
}
