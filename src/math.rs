//! High-performance mathematical routines and statistical distributions for financial engineering.

/// Acklam's algorithm for inverse standard normal cumulative distribution function (quantile function).
/// Precision: absolute error < 1.15e-9.
pub fn norm_inv_cdf(p: f64) -> f64 {
    if p <= 0.0 {
        return f64::NEG_INFINITY;
    }
    if p >= 1.0 {
        return f64::INFINITY;
    }

    // Coefficients in rational approximations
    const A1: f64 = -3.969683028665376e+01;
    const A2: f64 =  2.209460984245205e+02;
    const A3: f64 = -2.759285104469687e+02;
    const A4: f64 =  1.383577518672690e+02;
    const A5: f64 = -3.066479806614716e+01;
    const A6: f64 =  2.506628277459239e+00;

    const B1: f64 = -5.447609879822406e+01;
    const B2: f64 =  1.615858368580409e+02;
    const B3: f64 = -1.556989798598866e+02;
    const B4: f64 =  6.680131188771972e+01;
    const B5: f64 = -1.328068155288572e+01;

    const C1: f64 = -7.784894002430293e-03;
    const C2: f64 = -3.223964580411365e-01;
    const C3: f64 = -2.400758277161838e+00;
    const C4: f64 = -2.549732539343734e+00;
    const C5: f64 =  4.374664141464968e+00;
    const C6: f64 =  2.938163982698783e+00;

    const D1: f64 =  7.784695709041462e-03;
    const D2: f64 =  3.224671290700398e-01;
    const D3: f64 =  2.445134137142996e+00;
    const D4: f64 =  3.754408661907416e+00;

    const P_LOW: f64 = 0.02425;
    const P_HIGH: f64 = 1.0 - P_LOW;

    if p < P_LOW {
        // Rational approximation for lower region
        let q = (-2.0 * p.ln()).sqrt();
        (((((C1 * q + C2) * q + C3) * q + C4) * q + C5) * q + C6)
            / ((((D1 * q + D2) * q + D3) * q + D4) * q + 1.0)
    } else if p <= P_HIGH {
        // Rational approximation for central region
        let q = p - 0.5;
        let r = q * q;
        (((((A1 * r + A2) * r + A3) * r + A4) * r + A5) * r + A6) * q
            / (((((B1 * r + B2) * r + B3) * r + B4) * r + B5) * r + 1.0)
    } else {
        // Rational approximation for upper region
        let q = (-2.0 * (1.0 - p).ln()).sqrt();
        -(((((C1 * q + C2) * q + C3) * q + C4) * q + C5) * q + C6)
            / ((((D1 * q + D2) * q + D3) * q + D4) * q + 1.0)
    }
}

/// Computes Cornish-Fisher expansion critical value adjusting normal quantile for skewness and excess kurtosis.
///
/// Formula:
/// z_CF = z + (1/6)*(z^2 - 1)*S + (1/24)*(z^3 - 3*z)*K - (1/36)*(2*z^3 - 5*z)*S^2
#[inline]
pub fn cornish_fisher_quantile(confidence_level: f64, skewness: f64, excess_kurtosis: f64) -> f64 {
    let z = norm_inv_cdf(confidence_level);
    let z2 = z * z;
    let z3 = z2 * z;

    let term1 = z;
    let term2 = (1.0 / 6.0) * (z2 - 1.0) * skewness;
    let term3 = (1.0 / 24.0) * (z3 - 3.0 * z) * excess_kurtosis;
    let term4 = -(1.0 / 36.0) * (2.0 * z3 - 5.0 * z) * (skewness * skewness);

    term1 + term2 + term3 + term4
}

/// Online statistical moments accumulator using Welford's algorithm extended to 4th moment.
#[derive(Debug, Clone, Default)]
pub struct OnlineMoments {
    pub count: usize,
    pub mean: f64,
    pub m2: f64,
    pub m3: f64,
    pub m4: f64,
}

impl OnlineMoments {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn update(&mut self, x: f64) {
        let n1 = self.count;
        self.count += 1;
        let n = self.count as f64;
        let delta = x - self.mean;
        let delta_n = delta / n;
        let delta_n2 = delta_n * delta_n;
        let term1 = delta * delta_n * (n1 as f64);

        self.mean += delta_n;
        self.m4 += term1 * delta_n2 * (n * n - 3.0 * n + 3.0)
            + 6.0 * delta_n2 * self.m2
            - 4.0 * delta_n * self.m3;
        self.m3 += term1 * delta_n * (n - 2.0) - 3.0 * delta_n * self.m2;
        self.m2 += term1;
    }

    pub fn variance(&self) -> f64 {
        if self.count < 2 {
            0.0
        } else {
            self.m2 / (self.count - 1) as f64
        }
    }

    pub fn std_dev(&self) -> f64 {
        self.variance().sqrt()
    }

    pub fn skewness(&self) -> f64 {
        if self.count < 3 || self.m2 == 0.0 {
            0.0
        } else {
            let n = self.count as f64;
            (n.sqrt() * self.m3) / (self.m2.powf(1.5))
        }
    }

    pub fn excess_kurtosis(&self) -> f64 {
        if self.count < 4 || self.m2 == 0.0 {
            0.0
        } else {
            let n = self.count as f64;
            (n * self.m4) / (self.m2 * self.m2) - 3.0
        }
    }
}
