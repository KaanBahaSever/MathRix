//! Deterministic seeded **Xoshiro256++** Monte Carlo numerical integrator (`MIT OR Apache-2.0`).

use crate::{ComputeBackend, GpuError};

/// Portable, deterministic `Xoshiro256++` pseudo-random number generator (`SplitMix64` seeded).
#[derive(Clone, Debug)]
pub struct Xoshiro256PlusPlus {
    state: [u64; 4],
}

impl Xoshiro256PlusPlus {
    /// Seeds a deterministic generator from any 64-bit integer using `SplitMix64` expansion.
    pub const fn seed_from_u64(mut seed: u64) -> Self {
        let mut s = [0u64; 4];
        let mut i = 0;
        while i < 4 {
            seed = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = seed;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            s[i] = z ^ (z >> 31);
            i += 1;
        }
        Self { state: s }
    }

    /// Generates the next uniform 64-bit unsigned integer.
    #[inline]
    pub fn next_u64(&mut self) -> u64 {
        let result = self.state[0]
            .wrapping_add(self.state[3])
            .rotate_left(23)
            .wrapping_add(self.state[0]);

        let t = self.state[1] << 17;
        self.state[2] ^= self.state[0];
        self.state[3] ^= self.state[1];
        self.state[1] ^= self.state[2];
        self.state[0] ^= self.state[3];
        self.state[2] ^= t;
        self.state[3] = self.state[3].rotate_left(45);
        result
    }

    /// Generates a uniform double in `[0.0, 1.0)` with full 53-bit mantissa resolution.
    #[inline]
    pub fn next_f64(&mut self) -> f64 {
        ((self.next_u64() >> 11) as f64) * (1.0 / ((1u64 << 53) as f64))
    }
}

/// Output of [`monte_carlo_integrate`].
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct MonteCarloResult {
    /// Estimated definite integral over the box `∏ [a_i, b_i]`.
    pub estimate: f64,
    /// Unbiased Monte Carlo standard error (`volume * s / sqrt(N)`).
    pub std_error: f64,
    /// 95% confidence interval half-width (`1.96 * std_error`).
    pub ci95_half_width: f64,
    /// Number of finite samples evaluated.
    pub samples: usize,
    /// Deterministic PRNG seed used.
    pub seed: u64,
    /// Execution backend.
    pub backend: ComputeBackend,
}

/// Integrates an arbitrary N-dimensional integrand `f(&[f64]) -> f64` over the axis-aligned box
/// `bounds = &[(a_0, b_0), ..., (a_{d-1}, b_{d-1})]` using deterministic seeded `Xoshiro256++`
/// sampling with Welford's numerically stable online variance estimator.
pub fn monte_carlo_integrate<F>(
    bounds: &[(f64, f64)],
    samples: usize,
    seed: u64,
    mut f: F,
) -> Result<MonteCarloResult, GpuError>
where
    F: FnMut(&[f64]) -> f64,
{
    if bounds.is_empty() {
        return Err(GpuError::InvalidBounds(
            "bounds must be non-empty".to_owned(),
        ));
    }
    let n = samples.clamp(16, 2_000_000);
    let mut volume = 1.0_f64;
    for &(a, b) in bounds {
        if !a.is_finite() || !b.is_finite() {
            return Err(GpuError::InvalidBounds(
                "integration bounds must be finite".to_owned(),
            ));
        }
        volume *= b - a;
    }

    let mut rng = Xoshiro256PlusPlus::seed_from_u64(seed);
    let mut point = vec![0.0_f64; bounds.len()];
    let mut mean = 0.0_f64;
    let mut m2 = 0.0_f64;
    let mut count = 0usize;

    for _ in 0..n {
        for (dst, &(a, b)) in point.iter_mut().zip(bounds.iter()) {
            *dst = a + (b - a) * rng.next_f64();
        }
        let val = f(&point);
        if !val.is_finite() {
            continue;
        }
        count += 1;
        let delta = val - mean;
        mean += delta / (count as f64);
        let delta2 = val - mean;
        m2 += delta * delta2;
    }

    if count < 2 {
        return Err(GpuError::InvalidExpression(
            "integrand produced fewer than 2 finite samples".to_owned(),
        ));
    }

    let variance = (m2 / ((count - 1) as f64)).max(0.0);
    let std_error = volume.abs() * (variance / (count as f64)).sqrt();
    let estimate = volume * mean;

    Ok(MonteCarloResult {
        estimate,
        std_error,
        ci95_half_width: 1.96 * std_error,
        samples: count,
        seed,
        backend: ComputeBackend::CpuDeterministic,
    })
}
