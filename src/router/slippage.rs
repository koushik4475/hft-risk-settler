use crate::types::{Fixed, Side};

/// Parameters for Almgren-Chriss Market Impact Model
#[derive(Debug, Clone)]
pub struct AlmgrenChrissParams {
    /// Permanent impact coefficient gamma (e.g. 2.5e-7 per unit)
    pub gamma: f64,
    /// Temporary impact coefficient eta (e.g. 5.0e-6 per unit)
    pub eta: f64,
    /// Exponent of temporary impact (typically 0.5 for square-root law or 1.0 for linear)
    pub alpha: f64,
    /// Trading time horizon tau (seconds)
    pub tau: f64,
}

impl Default for AlmgrenChrissParams {
    fn default() -> Self {
        Self {
            gamma: 2.5e-7,
            eta: 5.0e-6,
            alpha: 0.6,
            tau: 1.0, // 1-second execution window
        }
    }
}

/// Dynamic slippage estimator incorporating order book depth and market impact physics
#[derive(Debug, Clone)]
pub struct SlippageEstimator {
    params: AlmgrenChrissParams,
}

impl SlippageEstimator {
    pub fn new(params: AlmgrenChrissParams) -> Self {
        Self { params }
    }

    /// Computes total expected price degradation (slippage) per unit quantity.
    ///
    /// Formula:
    /// Slippage = (Spread / 2) + gamma * quantity + eta * (quantity / tau)^alpha
    pub fn estimate_slippage_per_unit(&self, half_spread: Fixed, quantity: Fixed) -> Fixed {
        let q = quantity.to_f64();
        let hs = half_spread.to_f64();

        let permanent_impact = self.params.gamma * q;
        let execution_rate = (q / self.params.tau.max(0.001)).max(0.0);
        let temporary_impact = self.params.eta * execution_rate.powf(self.params.alpha);

        let total_slippage = hs + permanent_impact + temporary_impact;
        Fixed::from_f64(total_slippage)
    }

    /// Computes estimated effective execution price after applying slippage.
    pub fn compute_effective_price(&self, mid_price: Fixed, half_spread: Fixed, quantity: Fixed, side: Side) -> Fixed {
        let slippage = self.estimate_slippage_per_unit(half_spread, quantity);
        match side {
            Side::Buy => mid_price + slippage,
            Side::Sell => mid_price - slippage,
        }
    }

    /// Computes maximum recommended child order size to constrain slippage within a maximum basis points budget.
    pub fn max_size_for_slippage_budget(&self, max_slippage_budget: Fixed, half_spread: Fixed) -> Fixed {
        let budget = max_slippage_budget.to_f64();
        let hs = half_spread.to_f64();
        let remaining_budget = (budget - hs).max(0.0);

        if remaining_budget <= 0.0 {
            return Fixed::ZERO;
        }

        // Invert linear/approximate impact: remaining = gamma * q + eta * q^alpha
        // For sub-microsecond solver, use Newton-Raphson 3 iterations
        let mut q = 100.0; // initial seed
        for _ in 0..4 {
            let f = self.params.gamma * q + self.params.eta * (q / self.params.tau).powf(self.params.alpha) - remaining_budget;
            let f_prime = self.params.gamma + self.params.eta * self.params.alpha * (1.0 / self.params.tau) * (q / self.params.tau).powf(self.params.alpha - 1.0);
            if f_prime.abs() < 1e-12 {
                break;
            }
            q = (q - f / f_prime).max(0.01);
        }

        Fixed::from_f64(q)
    }
}
