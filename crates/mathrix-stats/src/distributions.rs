//! Pure-Rust probability distributions and classical parametric hypothesis tests (`z_test`,
//! `t_test`, `chi2_test`) with zero external C dependencies.

use std::f64::consts::{PI, SQRT_2};

use crate::StatsError;
use crate::descriptive::{mean, stddev};

/// High-accuracy pure-Rust error function `erf(x)` (max abs error `< 1.5e-7`, refined via
/// power series for small `|x|` and continued fraction / Abramowitz–Stegun for larger `|x|`).
pub fn erf_f64(x: f64) -> f64 {
    if x == 0.0 {
        return 0.0;
    }
    let sign = if x < 0.0 { -1.0 } else { 1.0 };
    let ax = x.abs();
    if ax < 3.5 {
        // Convergent Maclaurin series `erf(x) = (2/sqrt(pi)) * exp(-x^2) * sum_{k=0}^inf (2^k x^(2k+1)) / (2k+1)!!`
        let x2 = ax * ax;
        let mut term = ax;
        let mut sum = term;
        for k in 1..200 {
            term *= (2.0 * x2) / (2.0 * f64::from(k) + 1.0);
            sum += term;
            if term.abs() <= sum.abs() * 1e-16 {
                break;
            }
        }
        return sign * (2.0 / PI.sqrt()) * (-x2).exp() * sum;
    }
    // Asymptotic continued fraction for `erfc(ax)` (converges rapidly for `ax >= 3.5`).
    let erfc = erfc_cf(ax);
    sign * (1.0 - erfc)
}

fn erfc_cf(x: f64) -> f64 {
    // Continued fraction `erfc(x) = (exp(-x^2)/sqrt(pi)) * 1/(x + (1/2)/(x + (2/2)/(x + ...)))`.
    let mut b = x;
    let mut c = 1e300_f64;
    let mut d = 1.0 / b;
    let mut h = d;
    for i in 1..=100 {
        let an = 0.5 * f64::from(i);
        b = x;
        d = b + an * d;
        if d.abs() < 1e-300 {
            d = 1e-300;
        }
        c = b + an / c;
        if c.abs() < 1e-300 {
            c = 1e-300;
        }
        d = 1.0 / d;
        let del = d * c;
        h *= del;
        if (del - 1.0).abs() < 1e-15 {
            break;
        }
    }
    ((-x * x).exp() / PI.sqrt()) * h
}

/// Lanczos log-gamma function `ln Γ(z)` for `z > 0` (`~1e-14` relative accuracy).
pub fn ln_gamma(z: f64) -> f64 {
    const COEFFS: [f64; 9] = [
        0.999_999_999_999_809_9,
        676.520_368_121_885_1,
        -1_259.139_216_722_402_8,
        771.323_428_777_653_1,
        -176.615_029_162_140_6,
        12.507_343_278_686_905,
        -0.138_571_095_265_720_12,
        9.984_369_578_019_572e-6,
        1.505_632_735_149_311_6e-7,
    ];
    let z_m1 = z - 1.0;
    let mut x = COEFFS[0];
    for (i, &c) in COEFFS.iter().enumerate().skip(1) {
        x += c / (z_m1 + (i as f64));
    }
    let t = z_m1 + 7.5;
    0.5 * (2.0 * PI).ln() + (z_m1 + 0.5) * t.ln() - t + x.ln()
}

/// Regularized lower incomplete gamma function `P(a, x) = γ(a, x) / Γ(a)`.
pub fn reg_lower_gamma(a: f64, x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    if x < a + 1.0 {
        // Series representation with adaptive cap for large `a` (e.g. `df = 200_000`).
        let mut ap = a;
        let mut term = 1.0 / a;
        let mut sum = term;
        let mut converged = false;
        for _ in 0..50_000 {
            ap += 1.0;
            term *= x / ap;
            sum += term;
            if term.abs() <= sum.abs() * 1e-15 {
                converged = true;
                break;
            }
        }
        if converged {
            return (sum * (-x + a * x.ln() - ln_gamma(a)).exp()).clamp(0.0, 1.0);
        }
        // Wilson–Hilferty cube-root normal fallback for astronomically large `a > 1e6`.
        return wilson_hilferty_gamma_cdf(a, x);
    }
    // Lentz continued fraction for `Q(a, x) = 1 - P(a, x)`.
    let mut b = x + 1.0 - a;
    let mut c = 1e300_f64;
    let mut d = 1.0 / b;
    let mut h = d;
    let mut converged = false;
    for i in 1..=50_000 {
        let fi = f64::from(i);
        let an = -fi * (fi - a);
        b += 2.0;
        d = an * d + b;
        if d.abs() < 1e-300 {
            d = 1e-300;
        }
        c = b + an / c;
        if c.abs() < 1e-300 {
            c = 1e-300;
        }
        d = 1.0 / d;
        let del = d * c;
        h *= del;
        if (del - 1.0).abs() < 1e-15 {
            converged = true;
            break;
        }
    }
    if converged {
        let q = ((-x + a * x.ln() - ln_gamma(a)).exp() * h).clamp(0.0, 1.0);
        (1.0 - q).clamp(0.0, 1.0)
    } else {
        wilson_hilferty_gamma_cdf(a, x)
    }
}

fn wilson_hilferty_gamma_cdf(a: f64, x: f64) -> f64 {
    let k = 1.0 / (9.0 * a);
    let z = ((x / a).cbrt() - (1.0 - k)) / k.sqrt();
    f64::midpoint(1.0, erf_f64(z / SQRT_2)).clamp(0.0, 1.0)
}

/// Regularized incomplete beta function `I_x(a, b)` via Lentz continued fraction.
pub fn reg_incomplete_beta(a: f64, b: f64, x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    let bt = (ln_gamma(a + b) - ln_gamma(a) - ln_gamma(b) + a * x.ln() + b * (1.0 - x).ln()).exp();
    if x < (a + 1.0) / (a + b + 2.0) {
        (bt * betacf(a, b, x) / a).clamp(0.0, 1.0)
    } else {
        (1.0 - bt * betacf(b, a, 1.0 - x) / b).clamp(0.0, 1.0)
    }
}

fn betacf(a: f64, b: f64, x: f64) -> f64 {
    let qab = a + b;
    let qap = a + 1.0;
    let qam = a - 1.0;
    let mut c = 1.0_f64;
    let mut d = 1.0 - qab * x / qap;
    if d.abs() < 1e-300 {
        d = 1e-300;
    }
    d = 1.0 / d;
    let mut h = d;
    for m in 1..=300 {
        let fm = f64::from(m);
        let m2 = 2.0 * fm;
        let aa = fm * (b - fm) * x / ((qam + m2) * (a + m2));
        d = 1.0 + aa * d;
        if d.abs() < 1e-300 {
            d = 1e-300;
        }
        c = 1.0 + aa / c;
        if c.abs() < 1e-300 {
            c = 1e-300;
        }
        d = 1.0 / d;
        h *= d * c;

        let aa = -(a + fm) * (qab + fm) * x / ((a + m2) * (qap + m2));
        d = 1.0 + aa * d;
        if d.abs() < 1e-300 {
            d = 1e-300;
        }
        c = 1.0 + aa / c;
        if c.abs() < 1e-300 {
            c = 1e-300;
        }
        d = 1.0 / d;
        let del = d * c;
        h *= del;
        if (del - 1.0).abs() < 1e-15 {
            break;
        }
    }
    h
}

/// Normal PDF `N(mu, sigma^2)`.
pub fn normal_pdf(x: f64, mu: f64, sigma: f64) -> Result<f64, StatsError> {
    if !(sigma > 0.0 && sigma.is_finite() && x.is_finite() && mu.is_finite()) {
        return Err(StatsError::Domain(
            "normal_pdf requires finite x, mu and sigma > 0".to_owned(),
        ));
    }
    let z = (x - mu) / sigma;
    Ok((-0.5 * z * z).exp() / (sigma * (2.0 * PI).sqrt()))
}

/// Normal CDF `Φ((x - mu) / sigma)`.
pub fn normal_cdf(x: f64, mu: f64, sigma: f64) -> Result<f64, StatsError> {
    if !(sigma > 0.0 && sigma.is_finite() && x.is_finite() && mu.is_finite()) {
        return Err(StatsError::Domain(
            "normal_cdf requires finite x, mu and sigma > 0".to_owned(),
        ));
    }
    let z = (x - mu) / (sigma * SQRT_2);
    Ok(f64::midpoint(1.0, erf_f64(z)))
}

/// Inverse Normal CDF (Acklam rational approximation + Halley refinement to `< 1e-13`).
pub fn normal_inv(p: f64, mu: f64, sigma: f64) -> Result<f64, StatsError> {
    const A: [f64; 6] = [
        -3.969_683_028_665_376e1,
        2.209_460_984_245_205e2,
        -2.759_285_104_469_687e2,
        1.383_577_518_672_69e2,
        -3.066_479_806_614_716e1,
        2.506_628_277_459_239,
    ];
    const B: [f64; 5] = [
        -5.447_609_879_822_406e1,
        1.615_858_368_580_409e2,
        -1.556_989_798_598_866e2,
        6.680_131_188_771_972e1,
        -1.328_068_155_288_572e1,
    ];
    const C: [f64; 6] = [
        -7.784_894_002_430_293e-3,
        -3.223_964_580_411_365e-1,
        -2.400_758_277_161_838,
        -2.549_732_539_343_734,
        4.374_664_141_464_968,
        2.938_163_982_698_783,
    ];
    const D: [f64; 4] = [
        7.784_695_709_041_462e-3,
        3.224_671_290_700_398e-1,
        2.445_134_137_142_996,
        3.754_408_661_907_416,
    ];
    if !(sigma > 0.0 && sigma.is_finite() && mu.is_finite() && p > 0.0 && p < 1.0) {
        return Err(StatsError::Domain(
            "normal_inv requires 0 < p < 1 and sigma > 0".to_owned(),
        ));
    }
    let p_low = 0.02425;
    let p_high = 1.0 - p_low;
    let mut z = if p < p_low {
        let q = (-2.0 * p.ln()).sqrt();
        (((((C[0] * q + C[1]) * q + C[2]) * q + C[3]) * q + C[4]) * q + C[5])
            / ((((D[0] * q + D[1]) * q + D[2]) * q + D[3]) * q + 1.0)
    } else if p <= p_high {
        let q = p - 0.5;
        let r = q * q;
        (((((A[0] * r + A[1]) * r + A[2]) * r + A[3]) * r + A[4]) * r + A[5]) * q
            / (((((B[0] * r + B[1]) * r + B[2]) * r + B[3]) * r + B[4]) * r + 1.0)
    } else {
        let q = (-2.0 * (1.0 - p).ln()).sqrt();
        -(((((C[0] * q + C[1]) * q + C[2]) * q + C[3]) * q + C[4]) * q + C[5])
            / ((((D[0] * q + D[1]) * q + D[2]) * q + D[3]) * q + 1.0)
    };

    // 2 steps of Halley refinement on `Φ(z) - p = 0`.
    for _ in 0..2 {
        let err = normal_cdf(z, 0.0, 1.0)? - p;
        let pdf = normal_pdf(z, 0.0, 1.0)?;
        if pdf > 1e-300 {
            let u = err / pdf;
            z -= u / (1.0 + 0.5 * z * u);
        }
    }
    Ok(mu + sigma * z)
}

/// Binomial PMF `P(X = k) = C(n, k) p^k (1 - p)^(n - k)`.
pub fn binom_pmf(k: u64, n: u64, p: f64) -> Result<f64, StatsError> {
    if !(0.0..=1.0).contains(&p) || !p.is_finite() {
        return Err(StatsError::Domain(
            "binom_pmf requires 0 <= p <= 1".to_owned(),
        ));
    }
    if k > n {
        return Ok(0.0);
    }
    if p <= 0.0 {
        return Ok(if k == 0 { 1.0 } else { 0.0 });
    }
    if p >= 1.0 {
        return Ok(if k == n { 1.0 } else { 0.0 });
    }
    let ln_c = ln_gamma((n + 1) as f64) - ln_gamma((k + 1) as f64) - ln_gamma((n - k + 1) as f64);
    Ok((ln_c + (k as f64) * p.ln() + ((n - k) as f64) * (1.0 - p).ln()).exp())
}

/// Binomial CDF `P(X <= k)`.
pub fn binom_cdf(k: u64, n: u64, p: f64) -> Result<f64, StatsError> {
    if !(0.0..=1.0).contains(&p) || !p.is_finite() {
        return Err(StatsError::Domain(
            "binom_cdf requires 0 <= p <= 1".to_owned(),
        ));
    }
    if k >= n {
        return Ok(1.0);
    }
    if n <= 10_000 {
        let mut sum = 0.0;
        for i in 0..=k {
            sum += binom_pmf(i, n, p)?;
        }
        return Ok(sum.clamp(0.0, 1.0));
    }
    // Exact regularized incomplete beta identity: `P(X <= k) = I_{1 - p}(n - k, k + 1)`.
    Ok(reg_incomplete_beta((n - k) as f64, (k + 1) as f64, 1.0 - p))
}

/// Poisson PMF `P(X = k) = e^{-λ} λ^k / k!`.
pub fn poisson_pmf(k: u64, lambda: f64) -> Result<f64, StatsError> {
    if !(lambda >= 0.0 && lambda.is_finite()) {
        return Err(StatsError::Domain(
            "poisson_pmf requires lambda >= 0".to_owned(),
        ));
    }
    if lambda == 0.0 {
        return Ok(if k == 0 { 1.0 } else { 0.0 });
    }
    Ok((-lambda + (k as f64) * lambda.ln() - ln_gamma((k + 1) as f64)).exp())
}

/// Poisson CDF `P(X <= k) = Q(k + 1, λ)`.
pub fn poisson_cdf(k: u64, lambda: f64) -> Result<f64, StatsError> {
    if !(lambda >= 0.0 && lambda.is_finite()) {
        return Err(StatsError::Domain(
            "poisson_cdf requires lambda >= 0".to_owned(),
        ));
    }
    if lambda == 0.0 {
        return Ok(1.0);
    }
    Ok((1.0 - reg_lower_gamma((k + 1) as f64, lambda)).clamp(0.0, 1.0))
}

/// Exponential PDF `λ e^{-λ x}` (`x >= 0`).
pub fn exp_pdf(x: f64, lambda: f64) -> Result<f64, StatsError> {
    if !(lambda > 0.0 && lambda.is_finite() && x.is_finite()) {
        return Err(StatsError::Domain(
            "exp_pdf requires lambda > 0 and finite x".to_owned(),
        ));
    }
    if x < 0.0 {
        Ok(0.0)
    } else {
        Ok(lambda * (-lambda * x).exp())
    }
}

/// Exponential CDF `1 - e^{-λ x}` (`x >= 0`).
pub fn exp_cdf(x: f64, lambda: f64) -> Result<f64, StatsError> {
    if !(lambda > 0.0 && lambda.is_finite() && x.is_finite()) {
        return Err(StatsError::Domain(
            "exp_cdf requires lambda > 0 and finite x".to_owned(),
        ));
    }
    if x <= 0.0 {
        Ok(0.0)
    } else {
        Ok(1.0 - (-lambda * x).exp())
    }
}

/// Chi-squared CDF `P(χ²_df <= x) = P(df/2, x/2)`.
pub fn chi2_cdf(x: f64, df: f64) -> Result<f64, StatsError> {
    if !(df > 0.0 && df.is_finite() && x.is_finite()) {
        return Err(StatsError::Domain(
            "chi2_cdf requires df > 0 and finite x".to_owned(),
        ));
    }
    if x <= 0.0 {
        Ok(0.0)
    } else {
        Ok(reg_lower_gamma(0.5 * df, 0.5 * x))
    }
}

/// Student-t CDF `P(T_df <= t)`.
pub fn student_t_cdf(t: f64, df: f64) -> Result<f64, StatsError> {
    if !(df > 0.0 && df.is_finite() && t.is_finite()) {
        return Err(StatsError::Domain(
            "student_t_cdf requires df > 0 and finite t".to_owned(),
        ));
    }
    if t == 0.0 {
        return Ok(0.5);
    }
    let x = df / (df + t * t);
    let ib = reg_incomplete_beta(0.5 * df, 0.5, x);
    if t > 0.0 {
        Ok(1.0 - 0.5 * ib)
    } else {
        Ok(0.5 * ib)
    }
}

/// One-sample two-sided Z test: returns `(z_stat, p_value)`.
pub fn z_test(sample_mean: f64, mu0: f64, sigma: f64, n: f64) -> Result<(f64, f64), StatsError> {
    if !(sigma > 0.0
        && sigma.is_finite()
        && n > 0.0
        && n.is_finite()
        && sample_mean.is_finite()
        && mu0.is_finite())
    {
        return Err(StatsError::Domain(
            "z_test requires finite sample_mean, mu0, sigma > 0, and n > 0".to_owned(),
        ));
    }
    let z = (sample_mean - mu0) / (sigma / n.sqrt());
    let p = (2.0 * (1.0 - normal_cdf(z.abs(), 0.0, 1.0)?)).clamp(0.0, 1.0);
    Ok((z, p))
}

/// One-sample two-sided Student-t test on sample `data` against `H_0: μ = mu0`:
/// returns `(t_stat, df, p_value)`.
pub fn t_test(data: &[f64], mu0: f64) -> Result<(f64, f64, f64), StatsError> {
    if data.len() < 2 || !mu0.is_finite() {
        return Err(StatsError::Domain(
            "t_test requires at least 2 observations and finite mu0".to_owned(),
        ));
    }
    let m = mean(data)?;
    let s = stddev(data)?;
    if s == 0.0 {
        return Err(StatsError::Domain(
            "t_test undefined when sample standard deviation is zero".to_owned(),
        ));
    }
    let n = data.len() as f64;
    let df = n - 1.0;
    let t = (m - mu0) / (s / n.sqrt());
    let p = (2.0 * (1.0 - student_t_cdf(t.abs(), df)?)).clamp(0.0, 1.0);
    Ok((t, df, p))
}

/// Pearson Chi-squared goodness-of-fit test: returns `(chi2_stat, df, p_value)`.
pub fn chi2_test(observed: &[f64], expected: &[f64]) -> Result<(f64, f64, f64), StatsError> {
    if observed.len() != expected.len() || observed.len() < 2 {
        return Err(StatsError::Domain(
            "chi2_test requires equal-length observed & expected vectors (len >= 2)".to_owned(),
        ));
    }
    let mut stat = 0.0;
    for (&o, &e) in observed.iter().zip(expected.iter()) {
        if !(o >= 0.0 && e > 0.0 && o.is_finite() && e.is_finite()) {
            return Err(StatsError::Domain(
                "chi2_test requires observed >= 0 and expected > 0".to_owned(),
            ));
        }
        let d = o - e;
        stat += (d * d) / e;
    }
    let df = (observed.len() - 1) as f64;
    let p = (1.0 - chi2_cdf(stat, df)?).clamp(0.0, 1.0);
    Ok((stat, df, p))
}
