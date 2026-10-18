use crate::types::{Fixed, OrderRequest, Side};
use parking_lot::RwLock;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;

/// Circuit Breaker State
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum CircuitBreakerState {
    Normal = 0,
    Warning = 1,
    Throttled = 2,
    HardFreeze = 3,
}

impl From<u8> for CircuitBreakerState {
    fn from(val: u8) -> Self {
        match val {
            0 => CircuitBreakerState::Normal,
            1 => CircuitBreakerState::Warning,
            2 => CircuitBreakerState::Throttled,
            _ => CircuitBreakerState::HardFreeze,
        }
    }
}

/// Drawdown limits configuration
#[derive(Debug, Clone)]
pub struct DrawdownConfig {
    pub warning_drawdown_pct: f64,   // e.g. 0.03 for 3%
    pub throttle_drawdown_pct: f64,  // e.g. 0.05 for 5%
    pub max_drawdown_pct: f64,       // e.g. 0.08 for 8% hard stop
    pub initial_capital: Fixed,
}

impl Default for DrawdownConfig {
    fn default() -> Self {
        Self {
            warning_drawdown_pct: 0.03,
            throttle_drawdown_pct: 0.05,
            max_drawdown_pct: 0.08,
            initial_capital: Fixed::from_int(10_000_000), // $10M baseline
        }
    }
}

/// High-water mark state
#[derive(Debug, Clone)]
pub struct PnLState {
    pub current_equity: Fixed,
    pub high_water_mark: Fixed,
    pub realized_pnl: Fixed,
    pub unrealized_pnl: Fixed,
    pub current_drawdown_pct: f64,
}

/// Drawdown & Circuit Breaker Engine
#[derive(Debug)]
pub struct DrawdownMonitor {
    config: DrawdownConfig,
    state_lock: Arc<RwLock<PnLState>>,
    atomic_circuit_state: AtomicU8,
}

impl DrawdownMonitor {
    pub fn new(config: DrawdownConfig) -> Self {
        let initial_equity = config.initial_capital;
        Self {
            config,
            state_lock: Arc::new(RwLock::new(PnLState {
                current_equity: initial_equity,
                high_water_mark: initial_equity,
                realized_pnl: Fixed::ZERO,
                unrealized_pnl: Fixed::ZERO,
                current_drawdown_pct: 0.0,
            })),
            atomic_circuit_state: AtomicU8::new(CircuitBreakerState::Normal as u8),
        }
    }

    #[inline(always)]
    pub fn circuit_state(&self) -> CircuitBreakerState {
        self.atomic_circuit_state.load(Ordering::Relaxed).into()
    }

    /// Fast pre-trade drawdown check (sub-microsecond)
    #[inline]
    pub fn check_drawdown_limit(&self, order: &OrderRequest, is_risk_reducing: bool) -> Result<(), DrawdownViolation> {
        let state = self.circuit_state();

        match state {
            CircuitBreakerState::Normal | CircuitBreakerState::Warning => Ok(()),
            CircuitBreakerState::Throttled => {
                if is_risk_reducing {
                    Ok(())
                } else {
                    let snapshot = self.state_lock.read();
                    Err(DrawdownViolation {
                        state,
                        drawdown_pct: snapshot.current_drawdown_pct,
                        limit_pct: self.config.throttle_drawdown_pct,
                        reason: "Drawdown throttle active: only risk-reducing orders permitted".into(),
                    })
                }
            }
            CircuitBreakerState::HardFreeze => {
                let snapshot = self.state_lock.read();
                Err(DrawdownViolation {
                    state,
                    drawdown_pct: snapshot.current_drawdown_pct,
                    limit_pct: self.config.max_drawdown_pct,
                    reason: "Emergency Circuit Breaker Triggered: Maximum portfolio drawdown breached".into(),
                })
            }
        }
    }

    /// Updates portfolio equity from mark-to-market valuations and updates circuit breaker state
    pub fn update_equity(&self, new_equity: Fixed) -> CircuitBreakerState {
        let mut state = self.state_lock.write();
        state.current_equity = new_equity;

        if new_equity > state.high_water_mark {
            state.high_water_mark = new_equity;
            state.current_drawdown_pct = 0.0;
        } else {
            let hwm = state.high_water_mark.to_f64();
            let eq = new_equity.to_f64();
            if hwm > 0.0 {
                state.current_drawdown_pct = (hwm - eq) / hwm;
            }
        }

        let dd = state.current_drawdown_pct;
        let new_circuit_state = if dd >= self.config.max_drawdown_pct {
            CircuitBreakerState::HardFreeze
        } else if dd >= self.config.throttle_drawdown_pct {
            CircuitBreakerState::Throttled
        } else if dd >= self.config.warning_drawdown_pct {
            CircuitBreakerState::Warning
        } else {
            CircuitBreakerState::Normal
        };

        self.atomic_circuit_state.store(new_circuit_state as u8, Ordering::Relaxed);
        new_circuit_state
    }

    pub fn snapshot(&self) -> PnLState {
        self.state_lock.read().clone()
    }

    /// Manual emergency override to reset or freeze system
    pub fn set_state_override(&self, new_state: CircuitBreakerState) {
        self.atomic_circuit_state.store(new_state as u8, Ordering::SeqCst);
    }
}

#[derive(Debug, Clone)]
pub struct DrawdownViolation {
    pub state: CircuitBreakerState,
    pub drawdown_pct: f64,
    pub limit_pct: f64,
    pub reason: String,
}
