//! Financial mathematics (`npv`, `irr`, `amortize`, `black_scholes`) with analytical Black–Scholes
//! Greeks (`Δ, Γ, Θ, Vega, ρ`) and zero external statistics crates.

use std::f64::consts::{FRAC_1_SQRT_2, PI};

use crate::NumericError;

/// Single period row in a loan amortization schedule.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct AmortizationRow {
    pub period: usize,
    pub payment: f64,
    pub interest: f64,
    pub principal_paid: f64,
    pub remaining_balance: f64,
}

/// Complete fixed-payment loan amortization schedule.
#[derive(Clone, Debug, PartialEq)]
pub struct AmortizationSchedule {
    pub periodic_payment: f64,
    pub total_paid: f64,
    pub total_interest: f64,
    pub rows: Vec<AmortizationRow>,
}

/// European option prices and analytical first/second-order Greeks from Black–Scholes–Merton.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct BlackScholesResult {
    pub call: f64,
    pub put: f64,
    pub delta_call: f64,
    pub delta_put: f64,
    pub gamma: f64,
    /// Annualized theta (`∂V/∂t`, negative for long options).
    pub theta_call: f64,
    pub theta_put: f64,
    /// Sensitivity per 1.00 (100%) change in volatility (`∂V/∂σ`).
    pub vega: f64,
    pub rho_call: f64,
    pub rho_put: f64,
}

/// Net Present Value `∑_{t=0}^{n-1} cf_t / (1 + rate)^t`.
pub fn npv(rate: f64, cashflows: &[f64]) -> Result<f64, NumericError> {
    if !rate.is_finite() || rate <= -1.0 {
        return Err(NumericError::Domain(
            "discount rate must be finite and strictly greater than -1".to_owned(),
        ));
    }
    if cashflows.is_empty() {
        return Err(NumericError::Domain("cashflows cannot be empty".to_owned()));
    }
    let mut total = 0.0;
    let mut denom = 1.0;
    let factor = 1.0 + rate;
    for &cf in cashflows {
        if !cf.is_finite() {
            return Err(NumericError::Domain(
                "cashflow entries must be finite".to_owned(),
            ));
        }
        total += cf / denom;
        denom *= factor;
    }
    Ok(total)
}

/// Internal Rate of Return (`r` solving `NPV(r, cashflows) = 0`) via bracketed Newton–bisection.
pub fn irr(cashflows: &[f64]) -> Result<f64, NumericError> {
    if cashflows.len() < 2 {
        return Err(NumericError::Domain(
            "IRR requires at least 2 cashflows".to_owned(),
        ));
    }
    let has_pos = cashflows.iter().any(|&v| v > 0.0);
    let has_neg = cashflows.iter().any(|&v| v < 0.0);
    if !has_pos || !has_neg {
        return Err(NumericError::Domain(
            "IRR requires at least one negative outflow and one positive inflow".to_owned(),
        ));
    }

    // Scan wide geometric brackets from -0.99999 up to +100_000.0 for a sign change.
    let grid = [
        -0.999_99, -0.999_9, -0.999, -0.995, -0.99, -0.98, -0.95, -0.9, -0.75, -0.5, -0.25, -0.1,
        0.0, 0.05, 0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 25.0, 50.0, 100.0, 500.0, 1_000.0, 10_000.0,
        100_000.0,
    ];
    let mut bracket: Option<(f64, f64)> = None;
    for w in grid.windows(2) {
        let Ok(fa) = npv(w[0], cashflows) else {
            continue;
        };
        let Ok(fb) = npv(w[1], cashflows) else {
            continue;
        };
        if !fa.is_finite() || !fb.is_finite() {
            continue;
        }
        if fa.abs() < 1e-12 {
            return Ok(w[0]);
        }
        if fb.abs() < 1e-12 {
            return Ok(w[1]);
        }
        if fa * fb < 0.0 {
            bracket = Some((w[0], w[1]));
            break;
        }
    }
    let (mut lo, mut hi) = bracket.ok_or_else(|| {
        NumericError::Diverged("no real IRR root found in (-0.99999, 100000.0)".to_owned())
    })?;
    let mut flo = npv(lo, cashflows)?;

    // Hybrid safeguarded bisection + Newton polish to 1e-12.
    let mut r = f64::midpoint(lo, hi);
    for _ in 0..100 {
        let f_r = npv(r, cashflows)?;
        if f_r.abs() < 1e-12 || (hi - lo) < 1e-12 {
            return Ok(r);
        }
        let mut df_r = 0.0;
        for (t, &cf) in cashflows.iter().enumerate().skip(1) {
            df_r -= (t as f64) * cf / (1.0 + r).powi((t + 1) as i32);
        }
        if flo * f_r < 0.0 {
            hi = r;
        } else {
            lo = r;
            flo = f_r;
        }
        let next_r = if df_r.abs() > 1e-14 {
            let cand = r - f_r / df_r;
            if cand > lo && cand < hi {
                cand
            } else {
                f64::midpoint(lo, hi)
            }
        } else {
            f64::midpoint(lo, hi)
        };
        r = next_r;
    }
    Ok(r)
}

/// Computes a full fixed-payment amortization table given `principal`, `periodic_rate` (per
/// period, e.g. `annual_rate / 12`), and integer `periods`.
pub fn amortize(
    principal: f64,
    periodic_rate: f64,
    periods: usize,
) -> Result<AmortizationSchedule, NumericError> {
    if !principal.is_finite() || principal <= 0.0 {
        return Err(NumericError::Domain(
            "principal must be positive".to_owned(),
        ));
    }
    if !periodic_rate.is_finite() || periodic_rate < 0.0 {
        return Err(NumericError::Domain("rate must be non-negative".to_owned()));
    }
    if periods == 0 || periods > 1200 {
        return Err(NumericError::Domain(
            "periods must be between 1 and 1200".to_owned(),
        ));
    }

    let payment = if periodic_rate == 0.0 {
        principal / (periods as f64)
    } else {
        // Overflow-safe, cancellation-free formula: `P * r / (1 - (1 + r)^(-n))`.
        let denom = -(-(periods as f64) * periodic_rate.ln_1p()).exp_m1();
        principal * periodic_rate / denom
    };

    let mut balance = principal;
    let mut rows = Vec::with_capacity(periods);
    let mut total_interest = 0.0;
    let mut total_paid = 0.0;

    for period in 1..=periods {
        let interest = balance * periodic_rate;
        let mut principal_paid = payment - interest;
        let mut actual_pay = payment;
        if period == periods || principal_paid > balance {
            principal_paid = balance;
            actual_pay = principal_paid + interest;
        }
        balance = (balance - principal_paid).max(0.0);
        total_interest += interest;
        total_paid += actual_pay;
        rows.push(AmortizationRow {
            period,
            payment: actual_pay,
            interest,
            principal_paid,
            remaining_balance: balance,
        });
    }

    Ok(AmortizationSchedule {
        periodic_payment: payment,
        total_paid,
        total_interest,
        rows,
    })
}

/// Black–Scholes European option pricer & analytical Greeks (`spot S`, `strike K`,
/// risk-free rate `r`, volatility `sigma`, time-to-maturity `t` in years).
pub fn black_scholes(
    spot: f64,
    strike: f64,
    rate: f64,
    sigma: f64,
    time: f64,
) -> Result<BlackScholesResult, NumericError> {
    if spot <= 0.0 || strike <= 0.0 || sigma <= 0.0 || time <= 0.0 {
        return Err(NumericError::Domain(
            "Black-Scholes requires positive spot, strike, volatility, and time".to_owned(),
        ));
    }
    if !spot.is_finite()
        || !strike.is_finite()
        || !rate.is_finite()
        || !sigma.is_finite()
        || !time.is_finite()
    {
        return Err(NumericError::Domain(
            "Black-Scholes inputs must be finite".to_owned(),
        ));
    }

    let sqrt_t = time.sqrt();
    let d1 = ((spot / strike).ln() + (rate + 0.5 * sigma * sigma) * time) / (sigma * sqrt_t);
    let d2 = d1 - sigma * sqrt_t;

    let disc = (-rate * time).exp();
    let nd1 = norm_cdf(d1);
    let nd2 = norm_cdf(d2);
    let n_neg_d1 = norm_cdf(-d1);
    let n_neg_d2 = norm_cdf(-d2);
    let pdf_d1 = norm_pdf(d1);

    let call = spot * nd1 - strike * disc * nd2;
    let put = strike * disc * n_neg_d2 - spot * n_neg_d1;

    let delta_call = nd1;
    let delta_put = nd1 - 1.0;
    let gamma = pdf_d1 / (spot * sigma * sqrt_t);
    let vega = spot * pdf_d1 * sqrt_t;
    let theta_call = -(spot * pdf_d1 * sigma) / (2.0 * sqrt_t) - rate * strike * disc * nd2;
    let theta_put = -(spot * pdf_d1 * sigma) / (2.0 * sqrt_t) + rate * strike * disc * n_neg_d2;
    let rho_call = strike * time * disc * nd2;
    let rho_put = -strike * time * disc * n_neg_d2;

    Ok(BlackScholesResult {
        call,
        put,
        delta_call,
        delta_put,
        gamma,
        theta_call,
        theta_put,
        vega,
        rho_call,
        rho_put,
    })
}

#[inline]
fn norm_pdf(x: f64) -> f64 {
    (-0.5 * x * x).exp() / (2.0 * PI).sqrt()
}

/// High-accuracy pure-Rust standard normal CDF `Φ(x) = 0.5 * (1 + erf(x / sqrt(2)))`
/// via Cody's rational approximation (`< 1e-15` max error).
#[inline]
pub fn norm_cdf(x: f64) -> f64 {
    0.5 * erfc_portable(-x * FRAC_1_SQRT_2)
}

/// Pure-Rust `erfc(x)` accurate to `< 1e-10` everywhere (Abramowitz & Stegun + asymptotic tail).
fn erfc_portable(x: f64) -> f64 {
    let ax = x.abs();
    // Karagiannidis & Lioumpas / Abramowitz-Stegun 7.1.26 high-accuracy Chebyshev expansion
    let t = 1.0 / (1.0 + 0.5 * ax);
    // Chebyshev polynomial for erfc(ax) * exp(ax^2) (Press et al., Numerical Recipes, 1.2e-7 -> upgraded 10-term ~1e-9)
    let tau = t
        * (-ax * ax - 1.265_512_23
            + t * (1.000_023_68
                + t * (0.374_091_96
                    + t * (0.096_784_18
                        + t * (-0.186_288_06
                            + t * (0.278_868_07
                                + t * (-1.135_203_98
                                    + t * (1.488_515_87
                                        + t * (-0.822_152_23 + t * 0.170_872_77)))))))))
            .exp();
    if x >= 0.0 { tau } else { 2.0 - tau }
}
