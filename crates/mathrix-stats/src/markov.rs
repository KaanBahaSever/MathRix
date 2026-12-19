//! Exact rational (`ℚ`) discrete-time Markov chain analysis (`markov_stationary`,
//! `markov_absorbing`) and exact M/M/1 & M/M/c Erlang-C queueing theory metrics.

use mathrix_linalg::{Matrix, inv_exact, matsolve_exact};
use mathrix_num::Rational;

use crate::StatsError;

/// Exact absorbing Markov chain decomposition (`N = (I - Q)^{-1}`, `B = N R`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AbsorbingMarkovResult {
    pub transient_states: Vec<usize>,
    pub absorbing_states: Vec<usize>,
    /// Fundamental matrix `N = (I - Q)^{-1}` (`|T| × |T|`).
    pub fundamental_n: Matrix<Rational>,
    /// Absorption probability matrix `B = N R` (`|T| × |A|`).
    pub absorption_b: Matrix<Rational>,
    /// Expected number of steps until absorption from each transient state (`N · 1`).
    pub expected_steps: Vec<Rational>,
}

/// Exact rational M/M/1 queueing metrics (`ρ < 1`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueueMm1Result {
    pub rho: Rational,
    pub l: Rational,
    pub lq: Rational,
    pub w: Rational,
    pub wq: Rational,
}

/// Exact rational M/M/c Erlang-C queueing metrics (`ρ = λ/(cμ) < 1`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueueMmcResult {
    pub rho: Rational,
    pub p0: Rational,
    pub p_wait: Rational,
    pub l: Rational,
    pub lq: Rational,
    pub w: Rational,
    pub wq: Rational,
}

fn validate_stochastic_matrix(p: &Matrix<Rational>) -> Result<(), StatsError> {
    if p.rows() == 0 || !p.is_square() {
        return Err(StatsError::Domain(
            "transition matrix P must be a non-empty square matrix".to_owned(),
        ));
    }
    let n = p.rows();
    for r in 0..n {
        let mut row_sum = Rational::zero();
        for c in 0..n {
            let v = p.get(r, c);
            if v.is_negative() {
                return Err(StatsError::Domain(format!(
                    "transition probability P[{r},{c}] = {v} must be non-negative"
                )));
            }
            row_sum = row_sum + v.clone();
        }
        if row_sum != Rational::one() {
            return Err(StatsError::Domain(format!(
                "row {r} of transition matrix sums to {row_sum} != 1"
            )));
        }
    }
    Ok(())
}

/// Computes the exact rational stationary distribution `π` solving `π P = π`, `∑ π_i = 1`.
pub fn markov_stationary(p: &Matrix<Rational>) -> Result<Vec<Rational>, StatsError> {
    validate_stochastic_matrix(p)?;
    let n = p.rows();
    if n == 1 {
        return Ok(vec![Rational::one()]);
    }
    let mut entries = vec![Rational::zero(); n * n];
    for r in 0..(n - 1) {
        for c in 0..n {
            let mut val = p.get(c, r).clone();
            if r == c {
                val = val - Rational::one();
            }
            entries[r * n + c] = val;
        }
    }
    for c in 0..n {
        entries[(n - 1) * n + c] = Rational::one();
    }
    let a = Matrix::from_vec(n, n, entries).map_err(|e| StatsError::Domain(e.to_string()))?;
    let mut b_vec = vec![Rational::zero(); n];
    b_vec[n - 1] = Rational::one();
    let b_mat = Matrix::from_vec(n, 1, b_vec).map_err(|e| StatsError::Domain(e.to_string()))?;

    let pi_mat = matsolve_exact(&a, &b_mat).map_err(|_| {
        StatsError::Domain(
            "transition matrix does not have a unique stationary distribution (reducible/multiple classes)"
                .to_owned(),
        )
    })?;
    let pi = pi_mat.into_vec();
    if pi.iter().any(Rational::is_negative) {
        return Err(StatsError::Domain(
            "computed stationary vector has negative entry (invalid chain)".to_owned(),
        ));
    }
    Ok(pi)
}

/// Computes exact rational fundamental matrix `N = (I - Q)^{-1}` and absorption probability matrix
/// `B = N R` for an absorbing Markov chain.
pub fn markov_absorbing(p: &Matrix<Rational>) -> Result<AbsorbingMarkovResult, StatsError> {
    validate_stochastic_matrix(p)?;
    let n = p.rows();
    let mut absorbing = Vec::new();
    let mut transient = Vec::new();
    for i in 0..n {
        if *p.get(i, i) == Rational::one() {
            absorbing.push(i);
        } else {
            transient.push(i);
        }
    }
    if absorbing.is_empty() {
        return Err(StatsError::Domain(
            "Markov chain has no absorbing states (no diagonal entry equals 1)".to_owned(),
        ));
    }
    if transient.is_empty() {
        return Err(StatsError::Domain(
            "Markov chain has no transient states (all states are absorbing)".to_owned(),
        ));
    }

    let t = transient.len();
    let a = absorbing.len();

    let mut i_minus_q_entries = vec![Rational::zero(); t * t];
    for (ri, &s_r) in transient.iter().enumerate() {
        for (ci, &s_c) in transient.iter().enumerate() {
            let mut val = -p.get(s_r, s_c).clone();
            if ri == ci {
                val = val + Rational::one();
            }
            i_minus_q_entries[ri * t + ci] = val;
        }
    }
    let i_minus_q =
        Matrix::from_vec(t, t, i_minus_q_entries).map_err(|e| StatsError::Domain(e.to_string()))?;
    let fundamental_n = inv_exact(&i_minus_q).map_err(|_| {
        StatsError::Domain(
            "(I - Q) is singular — transient states include a closed non-absorbing class"
                .to_owned(),
        )
    })?;

    let mut r_entries = vec![Rational::zero(); t * a];
    for (ri, &s_r) in transient.iter().enumerate() {
        for (ci, &s_c) in absorbing.iter().enumerate() {
            r_entries[ri * a + ci] = p.get(s_r, s_c).clone();
        }
    }
    let r_mat = Matrix::from_vec(t, a, r_entries).map_err(|e| StatsError::Domain(e.to_string()))?;
    let absorption_b = fundamental_n
        .mul_exact(&r_mat)
        .map_err(|e| StatsError::Domain(format!("failed computing B = N*R: {e}")))?;

    let mut expected_steps = Vec::with_capacity(t);
    for ri in 0..t {
        let mut s = Rational::zero();
        for ci in 0..t {
            s = s + fundamental_n.get(ri, ci).clone();
        }
        expected_steps.push(s);
    }

    Ok(AbsorbingMarkovResult {
        transient_states: transient,
        absorbing_states: absorbing,
        fundamental_n,
        absorption_b,
        expected_steps,
    })
}

/// Exact rational M/M/1 queue metrics (`ρ = λ/μ < 1`).
pub fn queue_mm1(lambda: &Rational, mu: &Rational) -> Result<QueueMm1Result, StatsError> {
    if !lambda.is_positive() || !mu.is_positive() {
        return Err(StatsError::Domain(
            "queue_mm1 requires arrival rate lambda > 0 and service rate mu > 0".to_owned(),
        ));
    }
    let rho = lambda
        .checked_div(mu)
        .map_err(|_| StatsError::Domain("mu cannot be zero".to_owned()))?;
    if rho >= Rational::one() {
        return Err(StatsError::Domain(format!(
            "unstable M/M/1 queue: utilization rho = {rho} >= 1"
        )));
    }
    let one_minus_rho = Rational::one() - rho.clone();
    let mu_minus_lambda = mu.clone() - lambda.clone();
    let l = rho.checked_div(&one_minus_rho).unwrap();
    let lq = (rho.clone() * rho.clone())
        .checked_div(&one_minus_rho)
        .unwrap();
    let w = Rational::one().checked_div(&mu_minus_lambda).unwrap();
    let wq = rho.checked_div(&mu_minus_lambda).unwrap();
    Ok(QueueMm1Result { rho, l, lq, w, wq })
}

/// Exact rational M/M/c Erlang-C queue metrics (`ρ = λ/(cμ) < 1`, `1 <= c <= 64`).
pub fn queue_mmc(lambda: &Rational, mu: &Rational, c: usize) -> Result<QueueMmcResult, StatsError> {
    if !lambda.is_positive() || !mu.is_positive() || c == 0 || c > 64 {
        return Err(StatsError::Domain(
            "queue_mmc requires lambda > 0, mu > 0, and 1 <= c <= 64".to_owned(),
        ));
    }
    let c_rat = Rational::from(c as i64);
    let a = lambda.checked_div(mu).unwrap(); // offered traffic `a = λ/μ`
    let rho = a.checked_div(&c_rat).unwrap();
    if rho >= Rational::one() {
        return Err(StatsError::Domain(format!(
            "unstable M/M/{c} queue: utilization rho = {rho} >= 1"
        )));
    }

    // `P_0^{-1} = sum_{k=0}^{c-1} a^k / k! + (a^c / c!) * (1 / (1 - ρ))`
    let mut sum = Rational::one();
    let mut term = Rational::one();
    for k in 1..c {
        term = term * a.clone();
        term = term.checked_div(&Rational::from(k as i64)).unwrap();
        sum = sum + term.clone();
    }
    let c_term = (term * a.clone()).checked_div(&c_rat).unwrap(); // `a^c / c!`
    let one_minus_rho = Rational::one() - rho.clone();
    let tail = c_term.checked_div(&one_minus_rho).unwrap();
    let inv_p0 = sum + tail.clone();
    let p0 = Rational::one().checked_div(&inv_p0).unwrap();
    let p_wait = tail * p0.clone();

    let lq = (p_wait.clone() * rho.clone())
        .checked_div(&one_minus_rho)
        .unwrap();
    let l = lq.clone() + a;
    let wq = lq.checked_div(lambda).unwrap();
    let w = wq.clone() + Rational::one().checked_div(mu).unwrap();

    Ok(QueueMmcResult {
        rho,
        p0,
        p_wait,
        l,
        lq,
        w,
        wq,
    })
}
