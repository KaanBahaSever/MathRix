//! Descriptive statistics and Ordinary Least Squares (OLS) linear regression.

use crate::StatsError;

/// Result of OLS simple linear regression `y = slope * x + intercept`.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct LinRegResult {
    pub slope: f64,
    pub intercept: f64,
    pub r_squared: f64,
}

fn validate_nonempty(data: &[f64], fn_name: &str) -> Result<(), StatsError> {
    if data.is_empty() {
        return Err(StatsError::Domain(format!(
            "{fn_name} requires a non-empty dataset"
        )));
    }
    if data.iter().any(|x| !x.is_finite()) {
        return Err(StatsError::Domain(format!(
            "{fn_name} dataset contains non-finite values"
        )));
    }
    Ok(())
}

/// Returns `true` iff every element in a non-empty finite slice equals the first element exactly.
#[allow(clippy::float_cmp)]
fn all_identical(xs: &[f64]) -> bool {
    let first = xs[0];
    xs.iter().all(|&x| x == first)
}

/// Arithmetic mean `x̄ = (1/n) ∑ x_i`.
pub fn mean(data: &[f64]) -> Result<f64, StatsError> {
    validate_nonempty(data, "mean")?;
    Ok(data.iter().sum::<f64>() / (data.len() as f64))
}

/// Sample variance `s² = (1/(n - 1)) ∑ (x_i - x̄)²` (unbiased, requires `n >= 2`).
pub fn variance(data: &[f64]) -> Result<f64, StatsError> {
    validate_nonempty(data, "variance")?;
    if data.len() < 2 {
        return Err(StatsError::Domain(
            "sample variance requires at least 2 observations".to_owned(),
        ));
    }
    if all_identical(data) {
        return Ok(0.0);
    }
    let m = mean(data)?;
    let ss: f64 = data.iter().map(|&x| (x - m) * (x - m)).sum();
    Ok(ss / ((data.len() - 1) as f64))
}

/// Sample standard deviation `s = sqrt(s²)`.
pub fn stddev(data: &[f64]) -> Result<f64, StatsError> {
    Ok(variance(data)?.sqrt())
}

/// Median (exact middle value or midpoint of two middle values).
pub fn median(data: &[f64]) -> Result<f64, StatsError> {
    quantile(data, 0.5)
}

/// Linear-interpolated quantile for `q ∈ [0, 1]` (R type-7 / standard convention).
pub fn quantile(data: &[f64], q: f64) -> Result<f64, StatsError> {
    validate_nonempty(data, "quantile")?;
    if !q.is_finite() || !(0.0..=1.0).contains(&q) {
        return Err(StatsError::Domain(format!(
            "quantile probability q must lie in [0, 1], got {q}"
        )));
    }
    let mut sorted = data.to_vec();
    sorted.sort_by(f64::total_cmp);
    if sorted.len() == 1 {
        return Ok(sorted[0]);
    }
    let pos = q * ((sorted.len() - 1) as f64);
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    let frac = pos - (lo as f64);
    Ok(sorted[lo] * (1.0 - frac) + sorted[hi] * frac)
}

/// Sample covariance `cov(X, Y) = (1/(n - 1)) ∑ (x_i - x̄)(y_i - ȳ)`.
pub fn cov(xs: &[f64], ys: &[f64]) -> Result<f64, StatsError> {
    validate_nonempty(xs, "cov")?;
    validate_nonempty(ys, "cov")?;
    if xs.len() != ys.len() || xs.len() < 2 {
        return Err(StatsError::Domain(
            "cov requires two equal-length vectors of length >= 2".to_owned(),
        ));
    }
    if all_identical(xs) || all_identical(ys) {
        return Ok(0.0);
    }
    let mx = mean(xs)?;
    let my = mean(ys)?;
    let sum: f64 = xs
        .iter()
        .zip(ys.iter())
        .map(|(&x, &y)| (x - mx) * (y - my))
        .sum();
    Ok(sum / ((xs.len() - 1) as f64))
}

/// Pearson sample correlation coefficient `r = cov(X, Y) / (s_X s_Y)`.
pub fn corr(xs: &[f64], ys: &[f64]) -> Result<f64, StatsError> {
    let sx = stddev(xs)?;
    let sy = stddev(ys)?;
    if sx == 0.0 || sy == 0.0 {
        return Err(StatsError::Domain(
            "correlation is undefined when a variable has zero variance".to_owned(),
        ));
    }
    Ok((cov(xs, ys)? / (sx * sy)).clamp(-1.0, 1.0))
}

/// Ordinary Least Squares simple linear regression `y = slope * x + intercept` with `R²`.
pub fn linreg(xs: &[f64], ys: &[f64]) -> Result<LinRegResult, StatsError> {
    validate_nonempty(xs, "linreg")?;
    validate_nonempty(ys, "linreg")?;
    if xs.len() != ys.len() || xs.len() < 2 {
        return Err(StatsError::Domain(
            "linreg requires equal-length x and y vectors with n >= 2".to_owned(),
        ));
    }
    if all_identical(xs) {
        return Err(StatsError::Domain(
            "linreg requires non-constant x values".to_owned(),
        ));
    }
    if all_identical(ys) {
        return Ok(LinRegResult {
            slope: 0.0,
            intercept: ys[0],
            r_squared: 1.0,
        });
    }
    let mx = mean(xs)?;
    let my = mean(ys)?;
    let mut sxx = 0.0;
    let mut syy = 0.0;
    let mut sxy = 0.0;
    for (&x, &y) in xs.iter().zip(ys.iter()) {
        let dx = x - mx;
        let dy = y - my;
        sxx += dx * dx;
        syy += dy * dy;
        sxy += dx * dy;
    }
    if sxx <= 0.0 {
        return Err(StatsError::Domain(
            "linreg requires non-constant x values".to_owned(),
        ));
    }
    let slope = sxy / sxx;
    let intercept = my - slope * mx;
    let r_squared = if syy <= 0.0 {
        1.0
    } else {
        ((sxy * sxy) / (sxx * syy)).clamp(0.0, 1.0)
    };
    Ok(LinRegResult {
        slope,
        intercept,
        r_squared,
    })
}
