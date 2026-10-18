use crate::math::{cornish_fisher_quantile, OnlineMoments};
use crate::types::{Fixed, OrderRequest, Side, Symbol};
use parking_lot::RwLock;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

/// Method utilized for Value-at-Risk computation
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VaRMethod {
    Parametric,
    HistoricalSimulation,
    CornishFisher,
}

/// Configuration parameters for Value-at-Risk calculations
#[derive(Debug, Clone)]
pub struct VaRConfig {
    pub confidence_level: f64, // e.g. 0.99 for 99% VaR
    pub horizon_days: f64,      // e.g. 1.0 or 1.0 / 252.0 for intraday
    pub historical_window: usize,
    pub default_method: VaRMethod,
    pub max_portfolio_var_usd: Fixed,
}

impl Default for VaRConfig {
    fn default() -> Self {
        Self {
            confidence_level: 0.99,
            horizon_days: 1.0 / 252.0, // 1-day or 1 trading session
            historical_window: 500,
            default_method: VaRMethod::CornishFisher,
            max_portfolio_var_usd: Fixed::from_int(1_000_000), // $1M limit
        }
    }
}

/// Asset risk statistics tracking returns, volatility, skewness, and kurtosis
#[derive(Debug, Clone)]
pub struct AssetRiskProfile {
    pub symbol: Symbol,
    pub moments: OnlineMoments,
    pub returns_history: VecDeque<f64>,
    pub current_price: Fixed,
    pub current_position: Fixed, // Signed: + for Long, - for Short
}

impl AssetRiskProfile {
    pub fn new(symbol: Symbol, initial_price: Fixed) -> Self {
        Self {
            symbol,
            moments: OnlineMoments::new(),
            returns_history: VecDeque::with_capacity(1000),
            current_price: initial_price,
            current_position: Fixed::ZERO,
        }
    }

    pub fn record_return(&mut self, ret: f64) {
        self.moments.update(ret);
        if self.returns_history.len() >= 1000 {
            self.returns_history.pop_front();
        }
        self.returns_history.push_back(ret);
    }
}

/// Pre-trade Value-at-Risk Engine
#[derive(Debug)]
pub struct PreTradeVaR {
    config: VaRConfig,
    profiles: Arc<RwLock<HashMap<Symbol, AssetRiskProfile>>>,
}

impl PreTradeVaR {
    pub fn new(config: VaRConfig) -> Self {
        Self {
            config,
            profiles: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    pub fn register_symbol(&self, symbol: Symbol, initial_price: Fixed) {
        let mut map = self.profiles.write();
        map.entry(symbol.clone()).or_insert_with(|| AssetRiskProfile::new(symbol, initial_price));
    }

    pub fn update_market_data(&self, symbol: &Symbol, price: Fixed, return_pct: f64) {
        let mut map = self.profiles.write();
        if let Some(profile) = map.get_mut(symbol) {
            profile.current_price = price;
            profile.record_return(return_pct);
        }
    }

    pub fn update_position(&self, symbol: &Symbol, position: Fixed) {
        let mut map = self.profiles.write();
        if let Some(profile) = map.get_mut(symbol) {
            profile.current_position = position;
        }
    }

    /// Computes Cornish-Fisher adjusted VaR for an individual asset given notional exposure
    pub fn compute_asset_cf_var(&self, profile: &AssetRiskProfile, notional: f64) -> f64 {
        let std_dev = profile.moments.std_dev().max(0.0001);
        let skew = profile.moments.skewness();
        let kurt = profile.moments.excess_kurtosis();

        let z_cf = cornish_fisher_quantile(self.config.confidence_level, skew, kurt);
        let time_factor = self.config.horizon_days.sqrt();

        // VaR = Exposure * z_CF * sigma * sqrt(t)
        notional.abs() * z_cf * std_dev * time_factor
    }

    /// Evaluates incremental VaR if a proposed order is accepted.
    /// Fast-path returns in ~100-300 nanoseconds.
    pub fn check_incremental_var(&self, order: &OrderRequest) -> Result<Fixed, VaRViolation> {
        let profiles = self.profiles.read();

        let profile = match profiles.get(&order.symbol) {
            Some(p) => p,
            None => {
                // If asset not tracked, assume conservative standard volatility 2.5% daily
                let notional = order.price.mul_fixed(order.quantity).to_f64();
                let z = 2.326; // 99% normal quantile
                let assumed_var = notional * z * 0.025 * self.config.horizon_days.sqrt();
                let var_fixed = Fixed::from_f64(assumed_var);
                if var_fixed > self.config.max_portfolio_var_usd {
                    return Err(VaRViolation {
                        projected_var: var_fixed,
                        var_limit: self.config.max_portfolio_var_usd,
                        symbol: order.symbol.clone(),
                        reason: "Asset untracked; conservative VaR estimate exceeded limit".into(),
                    });
                }
                return Ok(var_fixed);
            }
        };

        let current_pos_val = profile.current_position.mul_fixed(profile.current_price).to_f64();
        let order_delta = order.price.mul_fixed(order.quantity).to_f64() * (order.side.sign() as f64);
        let projected_pos_val = current_pos_val + order_delta;

        let projected_asset_var = self.compute_asset_cf_var(profile, projected_pos_val);

        // Compute total portfolio VaR under diversification bounds
        let mut total_portfolio_var = 0.0;
        for (sym, p) in profiles.iter() {
            if sym == &order.symbol {
                total_portfolio_var += projected_asset_var;
            } else {
                let notional = p.current_position.mul_fixed(p.current_price).to_f64();
                total_portfolio_var += self.compute_asset_cf_var(p, notional);
            }
        }

        let projected_var_fixed = Fixed::from_f64(total_portfolio_var);

        if projected_var_fixed > self.config.max_portfolio_var_usd {
            Err(VaRViolation {
                projected_var: projected_var_fixed,
                var_limit: self.config.max_portfolio_var_usd,
                symbol: order.symbol.clone(),
                reason: format!(
                    "Projected Cornish-Fisher VaR (${}) breaches risk ceiling (${})",
                    projected_var_fixed, self.config.max_portfolio_var_usd
                ),
            })
        } else {
            Ok(projected_var_fixed)
        }
    }
}

#[derive(Debug, Clone)]
pub struct VaRViolation {
    pub projected_var: Fixed,
    pub var_limit: Fixed,
    pub symbol: Symbol,
    pub reason: String,
}
