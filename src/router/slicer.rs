use crate::types::{Fixed, OrderRequest};

/// Slicing strategy
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlicingStrategy {
    Twap,
    Vwap,
    Iceberg,
}

/// A discrete child order slice scheduled for execution
#[derive(Debug, Clone)]
pub struct OrderSlice {
    pub slice_index: usize,
    pub quantity: Fixed,
    pub price: Fixed,
    pub delay_ms: u64,
}

/// Slicer for breaking large institutional block orders into micro-slices
pub struct ExecutionSlicer;

impl ExecutionSlicer {
    /// Generates TWAP (Time-Weighted Average Price) slices across uniform time intervals
    pub fn generate_twap_slices(order: &OrderRequest, num_slices: usize, duration_ms: u64) -> Vec<OrderSlice> {
        if num_slices <= 1 {
            return vec![OrderSlice {
                slice_index: 0,
                quantity: order.quantity,
                price: order.price,
                delay_ms: 0,
            }];
        }

        let slice_qty_raw = order.quantity.raw() / (num_slices as i64);
        let remainder = order.quantity.raw() % (num_slices as i64);
        let interval_ms = duration_ms / (num_slices as u64);

        let mut slices = Vec::with_capacity(num_slices);
        for i in 0..num_slices {
            let mut qty = slice_qty_raw;
            if i == 0 {
                qty += remainder;
            }
            slices.push(OrderSlice {
                slice_index: i,
                quantity: Fixed::from_raw(qty),
                price: order.price,
                delay_ms: interval_ms * (i as u64),
            });
        }
        slices
    }

    /// Generates VWAP (Volume-Weighted Average Price) slices based on expected intraday volume curve
    pub fn generate_vwap_slices(order: &OrderRequest, volume_curve: &[f64], duration_ms: u64) -> Vec<OrderSlice> {
        let total_vol: f64 = volume_curve.iter().sum();
        if total_vol <= 0.0 || volume_curve.is_empty() {
            return Self::generate_twap_slices(order, 5, duration_ms);
        }

        let n = volume_curve.len();
        let interval_ms = duration_ms / (n as u64);
        let mut slices = Vec::with_capacity(n);
        let mut allocated_raw: i64 = 0;

        for (i, &vol_weight) in volume_curve.iter().enumerate() {
            let pct = vol_weight / total_vol;
            let qty_raw = if i == n - 1 {
                order.quantity.raw() - allocated_raw
            } else {
                let q = ((order.quantity.raw() as f64) * pct).round() as i64;
                allocated_raw += q;
                q
            };

            slices.push(OrderSlice {
                slice_index: i,
                quantity: Fixed::from_raw(qty_raw),
                price: order.price,
                delay_ms: interval_ms * (i as u64),
            });
        }

        slices
    }

    /// Prepares Iceberg slice parameters (display size and hidden reserve)
    pub fn prepare_iceberg(order: &OrderRequest, display_size: Fixed) -> (Fixed, Fixed) {
        let display = if display_size > order.quantity {
            order.quantity
        } else {
            display_size
        };
        let hidden = order.quantity - display;
        (display, hidden)
    }
}
