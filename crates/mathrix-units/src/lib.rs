#![forbid(unsafe_code)]

//! Reusable pure-Rust SI unit conversion & dimensional analysis engine (`MIT OR Apache-2.0`).
//!
//! Designed with zero GPL and zero C/FFI dependencies so scientific, aerospace, and engineering
//! applications (such as rocket trajectory simulators) can reuse `mathrix-units` standalone.
//!
//! # Dimension Vector
//! Every physical unit carries an exact 7-component SI base dimension vector:
//! `[L, M, T, I, Θ, N, J]` = `[Length, Mass, Time, Current, Temperature, Amount, Luminous]`.
//!
//! # Exact Arithmetic
//! Linear unit scale factors and affine temperature offsets (`K`, `°C`, `°F`) use exact
//! [`mathrix_num::Rational`] arithmetic from the 2019 SI definitions. Angular conversions
//! (`deg` ↔ `rad`) track exact powers of `π` (`pi_pow`) so `convert(180, "deg", "rad")` yields
//! exact `π`.

use std::fmt;

use mathrix_num::Rational;
use thiserror::Error;

/// Exact 7-component SI base dimension exponent vector:
/// `[L (length), M (mass), T (time), I (current), Θ (temperature), N (amount), J (luminous)]`.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct UnitDim(pub [i8; 7]);

impl UnitDim {
    /// Dimensionless quantity (`[0; 7]`).
    pub const DIMENSIONLESS: Self = Self([0, 0, 0, 0, 0, 0, 0]);
    /// Length `L` (`m`).
    pub const LENGTH: Self = Self([1, 0, 0, 0, 0, 0, 0]);
    /// Mass `M` (`kg`).
    pub const MASS: Self = Self([0, 1, 0, 0, 0, 0, 0]);
    /// Time `T` (`s`).
    pub const TIME: Self = Self([0, 0, 1, 0, 0, 0, 0]);
    /// Electric current `I` (`A`).
    pub const CURRENT: Self = Self([0, 0, 0, 1, 0, 0, 0]);
    /// Thermodynamic temperature `Θ` (`K`).
    pub const TEMPERATURE: Self = Self([0, 0, 0, 0, 1, 0, 0]);
    /// Amount of substance `N` (`mol`).
    pub const AMOUNT: Self = Self([0, 0, 0, 0, 0, 1, 0]);
    /// Luminous intensity `J` (`cd`).
    pub const LUMINOUS: Self = Self([0, 0, 0, 0, 0, 0, 1]);

    /// Velocity `L·T⁻¹`.
    pub const VELOCITY: Self = Self([1, 0, -1, 0, 0, 0, 0]);
    /// Acceleration `L·T⁻²`.
    pub const ACCELERATION: Self = Self([1, 0, -2, 0, 0, 0, 0]);
    /// Force `L·M·T⁻²` (`N`).
    pub const FORCE: Self = Self([1, 1, -2, 0, 0, 0, 0]);
    /// Pressure `L⁻¹·M·T⁻²` (`Pa`).
    pub const PRESSURE: Self = Self([-1, 1, -2, 0, 0, 0, 0]);
    /// Energy `L²·M·T⁻²` (`J`).
    pub const ENERGY: Self = Self([2, 1, -2, 0, 0, 0, 0]);
    /// Power `L²·M·T⁻³` (`W`).
    pub const POWER: Self = Self([2, 1, -3, 0, 0, 0, 0]);
    /// Frequency `T⁻¹` (`Hz`).
    pub const FREQUENCY: Self = Self([0, 0, -1, 0, 0, 0, 0]);
    /// Area `L²`.
    pub const AREA: Self = Self([2, 0, 0, 0, 0, 0, 0]);
    /// Volume `L³`.
    pub const VOLUME: Self = Self([3, 0, 0, 0, 0, 0, 0]);

    /// Returns `true` when all 7 dimension exponents are zero.
    #[inline]
    pub const fn is_dimensionless(self) -> bool {
        matches!(self.0, [0, 0, 0, 0, 0, 0, 0])
    }

    /// Multiplies two dimensions (adds exponents), failing on `i8` overflow.
    pub fn checked_mul(self, rhs: Self) -> Result<Self, UnitError> {
        let mut out = [0i8; 7];
        for i in 0..7 {
            out[i] = self.0[i]
                .checked_add(rhs.0[i])
                .ok_or(UnitError::ExponentOverflow)?;
        }
        Ok(Self(out))
    }

    /// Divides two dimensions (subtracts exponents), failing on `i8` overflow.
    pub fn checked_div(self, rhs: Self) -> Result<Self, UnitError> {
        let mut out = [0i8; 7];
        for i in 0..7 {
            out[i] = self.0[i]
                .checked_sub(rhs.0[i])
                .ok_or(UnitError::ExponentOverflow)?;
        }
        Ok(Self(out))
    }

    /// Raises a dimension to integer power `exp`, failing on `i8` overflow.
    pub fn pow(self, exp: i8) -> Result<Self, UnitError> {
        let mut out = [0i8; 7];
        for i in 0..7 {
            out[i] = self.0[i]
                .checked_mul(exp)
                .ok_or(UnitError::ExponentOverflow)?;
        }
        Ok(Self(out))
    }
}

impl fmt::Display for UnitDim {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        const LABELS: [&str; 7] = ["L", "M", "T", "I", "Θ", "N", "J"];
        let mut first = true;
        for (idx, &exp) in self.0.iter().enumerate() {
            if exp == 0 {
                continue;
            }
            if !first {
                f.write_str("·")?;
            }
            first = false;
            f.write_str(LABELS[idx])?;
            if exp != 1 {
                write!(f, "^{exp}")?;
            }
        }
        if first {
            f.write_str("1")?;
        }
        Ok(())
    }
}

/// Errors returned by unit parsing and dimensional conversion.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum UnitError {
    /// Unit expression could not be parsed.
    #[error("invalid unit syntax `{expr}`: {reason}")]
    Parse {
        /// Original unit expression.
        expr: String,
        /// Explanation.
        reason: &'static str,
    },
    /// Unknown unit symbol.
    #[error("unknown unit `{0}`")]
    UnknownUnit(String),
    /// Source and target units have incompatible physical dimensions.
    #[error("dimension mismatch: cannot convert `{from}` ({from_dim}) to `{to}` ({to_dim})")]
    DimensionMismatch {
        /// Source unit text.
        from: String,
        /// Source SI dimension.
        from_dim: UnitDim,
        /// Target unit text.
        to: String,
        /// Target SI dimension.
        to_dim: UnitDim,
    },
    /// Affine temperature units (`C`, `F`) cannot appear inside compound products/quotients/powers.
    #[error(
        "affine temperature unit `{0}` cannot be combined in compound unit expressions; use `K`"
    )]
    AffineInCompound(String),
    /// Dimension or power exponent overflowed supported range (`-16..=16`).
    #[error("unit exponent out of supported range")]
    ExponentOverflow,
}

/// Parsed physical unit expressed relative to coherent SI base units.
///
/// Value conversion to coherent SI is `si = (value + offset.unwrap_or(0)) * scale * π^pi_pow`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnitExpr {
    /// Physical dimension vector.
    pub dim: UnitDim,
    /// Exact positive rational scale relative to coherent SI units.
    pub scale: Rational,
    /// Exact integer power of `π` in the scale factor (non-zero for degree-based angle units).
    pub pi_pow: i8,
    /// Optional affine offset before scaling (used strictly for standalone `°C` and `°F`).
    pub affine_offset: Option<Rational>,
}

/// Exact result of a unit conversion: `coeff * π^pi_pow`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConvertedValue {
    /// Exact rational coefficient.
    pub coeff: Rational,
    /// Exact power of `π` (`0` for all non-angular conversions, `1` for `deg -> rad`, `-1` for `rad -> deg`).
    pub pi_pow: i8,
}

/// Parses a single or compound unit string (e.g. `"m"`, `"km/h"`, `"kg*m/s^2"`, `"kN"`, `"1/s"`).
pub fn parse_unit(src: &str) -> Result<UnitExpr, UnitError> {
    let trimmed = src.trim();
    if trimmed.is_empty() {
        return Err(UnitError::Parse {
            expr: src.to_owned(),
            reason: "empty unit string",
        });
    }
    let tokens = tokenize_unit(trimmed)?;
    let mut parser = UnitParser {
        src: trimmed,
        tokens: &tokens,
        pos: 0,
    };
    let res = parser.parse_mul_div()?;
    if parser.pos < parser.tokens.len() {
        return Err(UnitError::Parse {
            expr: src.to_owned(),
            reason: "unexpected trailing tokens",
        });
    }
    Ok(res)
}

/// Converts an exact rational `value` from unit `from_unit` to `to_unit`.
///
/// Returns [`UnitError::DimensionMismatch`] whenever `from_unit` and `to_unit` do not share the
/// exact same 7-component SI dimension vector (never fabricating a numeric answer).
pub fn convert_rational(
    value: &Rational,
    from_unit: &str,
    to_unit: &str,
) -> Result<ConvertedValue, UnitError> {
    let from = parse_unit(from_unit)?;
    let to = parse_unit(to_unit)?;
    if from.dim != to.dim {
        return Err(UnitError::DimensionMismatch {
            from: from_unit.trim().to_owned(),
            from_dim: from.dim,
            to: to_unit.trim().to_owned(),
            to_dim: to.dim,
        });
    }

    // Fast path for identical affine/linear scales with zero pi power.
    if from == to {
        return Ok(ConvertedValue {
            coeff: value.clone(),
            pi_pow: 0,
        });
    }

    // Step 1: convert `value` into coherent SI (`si = (value + from_offset) * from_scale * pi^p1`).
    let shifted = match &from.affine_offset {
        Some(off) => value + off,
        None => value.clone(),
    };
    let si_coeff = &shifted * &from.scale;

    // Step 2: convert coherent SI into target unit (`out = si / to_scale - to_offset`).
    let pi_pow = from
        .pi_pow
        .checked_sub(to.pi_pow)
        .ok_or(UnitError::ExponentOverflow)?;
    let inv_to = rat_inv(&to.scale)?;
    let scaled = si_coeff * inv_to;
    let coeff = match &to.affine_offset {
        Some(off) => &scaled - off,
        None => scaled,
    };

    Ok(ConvertedValue { coeff, pi_pow })
}

/// Convenience helper converting an `f64` physical value with dimensional verification.
pub fn convert_f64(value: f64, from_unit: &str, to_unit: &str) -> Result<f64, UnitError> {
    if !value.is_finite() {
        return Err(UnitError::Parse {
            expr: value.to_string(),
            reason: "non-finite input value",
        });
    }
    let from = parse_unit(from_unit)?;
    let to = parse_unit(to_unit)?;
    if from.dim != to.dim {
        return Err(UnitError::DimensionMismatch {
            from: from_unit.trim().to_owned(),
            from_dim: from.dim,
            to: to_unit.trim().to_owned(),
            to_dim: to.dim,
        });
    }
    let from_off = from.affine_offset.as_ref().map_or(0.0, rat_to_f64);
    let to_off = to.affine_offset.as_ref().map_or(0.0, rat_to_f64);
    let pi_diff = i32::from(
        from.pi_pow
            .checked_sub(to.pi_pow)
            .ok_or(UnitError::ExponentOverflow)?,
    );
    let si = (value + from_off) * rat_to_f64(&from.scale) * std::f64::consts::PI.powi(pi_diff);
    Ok(si / rat_to_f64(&to.scale) - to_off)
}

// ============================================================================
// Unit Lookup Table (2019 SI Exact Definitions)
// ============================================================================

fn rat(n: i64, d: i64) -> Rational {
    Rational::from_i64_pair(n, d).expect("valid constant rational")
}

fn rat_dec(s: &str) -> Rational {
    Rational::from_decimal_str(s).expect("valid decimal constant")
}

fn rat_inv(r: &Rational) -> Result<Rational, UnitError> {
    if r.is_zero() {
        return Err(UnitError::ExponentOverflow);
    }
    let num = r.numer();
    let den = r.denom();
    Rational::new(den, num).map_err(|_| UnitError::ExponentOverflow)
}

fn rat_pow(base: &Rational, exp: i8) -> Result<Rational, UnitError> {
    if exp == 0 {
        return Ok(Rational::one());
    }
    let abs_e = u32::from(exp.unsigned_abs());
    let mut acc = Rational::one();
    for _ in 0..abs_e {
        acc = &acc * base;
    }
    if exp < 0 { rat_inv(&acc) } else { Ok(acc) }
}

fn rat_to_f64(r: &Rational) -> f64 {
    let n: f64 = r.numer().to_string().parse().unwrap_or(0.0);
    let d: f64 = r.denom().to_string().parse().unwrap_or(1.0);
    n / d
}

fn lookup_atomic_unit(sym: &str) -> Result<UnitExpr, UnitError> {
    let linear = |dim: UnitDim, scale: Rational| UnitExpr {
        dim,
        scale,
        pi_pow: 0,
        affine_offset: None,
    };

    let res = match sym {
        // Length
        "m" => linear(UnitDim::LENGTH, Rational::one()),
        "km" => linear(UnitDim::LENGTH, Rational::from(1000i64)),
        "cm" => linear(UnitDim::LENGTH, rat(1, 100)),
        "mm" => linear(UnitDim::LENGTH, rat(1, 1000)),
        "um" | "µm" | "μm" => linear(UnitDim::LENGTH, rat(1, 1_000_000)),
        "nm" => linear(UnitDim::LENGTH, rat(1, 1_000_000_000)),
        "in" => linear(UnitDim::LENGTH, rat_dec("0.0254")),
        "ft" => linear(UnitDim::LENGTH, rat_dec("0.3048")),
        "yd" => linear(UnitDim::LENGTH, rat_dec("0.9144")),
        "mi" => linear(UnitDim::LENGTH, rat_dec("1609.344")),
        "nmi" => linear(UnitDim::LENGTH, Rational::from(1852i64)),

        // Time
        "s" | "sec" => linear(UnitDim::TIME, Rational::one()),
        "ms" => linear(UnitDim::TIME, rat(1, 1000)),
        "us" | "µs" | "μs" => linear(UnitDim::TIME, rat(1, 1_000_000)),
        "ns" => linear(UnitDim::TIME, rat(1, 1_000_000_000)),
        "min" => linear(UnitDim::TIME, Rational::from(60i64)),
        "h" | "hr" => linear(UnitDim::TIME, Rational::from(3600i64)),
        "day" | "d" => linear(UnitDim::TIME, Rational::from(86_400i64)),

        // Mass
        "kg" => linear(UnitDim::MASS, Rational::one()),
        "g" => linear(UnitDim::MASS, rat(1, 1000)),
        "mg" => linear(UnitDim::MASS, rat(1, 1_000_000)),
        "ug" | "µg" | "μg" => linear(UnitDim::MASS, rat(1, 1_000_000_000)),
        "t" | "tonne" => linear(UnitDim::MASS, Rational::from(1000i64)),
        "lb" => linear(UnitDim::MASS, rat_dec("0.45359237")),
        "oz" => linear(UnitDim::MASS, rat_dec("0.45359237") * rat(1, 16)),

        // Remaining SI base units
        "A" => linear(UnitDim::CURRENT, Rational::one()),
        "mA" => linear(UnitDim::CURRENT, rat(1, 1000)),
        "mol" => linear(UnitDim::AMOUNT, Rational::one()),
        "cd" => linear(UnitDim::LUMINOUS, Rational::one()),

        // Force (`1 lbf = 0.45359237 kg * 9.80665 m/s^2 = 4.4482216152605 N` exact)
        "N" => linear(UnitDim::FORCE, Rational::one()),
        "mN" => linear(UnitDim::FORCE, rat(1, 1000)),
        "kN" => linear(UnitDim::FORCE, Rational::from(1000i64)),
        "MN" => linear(UnitDim::FORCE, Rational::from(1_000_000i64)),
        "lbf" => linear(UnitDim::FORCE, rat_dec("0.45359237") * rat_dec("9.80665")),

        // Pressure
        "Pa" => linear(UnitDim::PRESSURE, Rational::one()),
        "kPa" => linear(UnitDim::PRESSURE, Rational::from(1000i64)),
        "MPa" => linear(UnitDim::PRESSURE, Rational::from(1_000_000i64)),
        "GPa" => linear(UnitDim::PRESSURE, Rational::from(1_000_000_000i64)),
        "bar" => linear(UnitDim::PRESSURE, Rational::from(100_000i64)),
        "mbar" => linear(UnitDim::PRESSURE, Rational::from(100i64)),
        "atm" => linear(UnitDim::PRESSURE, Rational::from(101_325i64)),
        "psi" => {
            let lbf = rat_dec("0.45359237") * rat_dec("9.80665");
            let sq_in = rat_dec("0.0254") * rat_dec("0.0254");
            linear(UnitDim::PRESSURE, lbf * rat_inv(&sq_in)?)
        }

        // Energy (2019 SI exact eV = 1.602176634e-19 J)
        "J" => linear(UnitDim::ENERGY, Rational::one()),
        "kJ" => linear(UnitDim::ENERGY, Rational::from(1000i64)),
        "MJ" => linear(UnitDim::ENERGY, Rational::from(1_000_000i64)),
        "GJ" => linear(UnitDim::ENERGY, Rational::from(1_000_000_000i64)),
        "Wh" => linear(UnitDim::ENERGY, Rational::from(3600i64)),
        "kWh" => linear(UnitDim::ENERGY, Rational::from(3_600_000i64)),
        "eV" => linear(UnitDim::ENERGY, rat_dec("1.602176634e-19")),
        "keV" => linear(UnitDim::ENERGY, rat_dec("1.602176634e-16")),
        "MeV" => linear(UnitDim::ENERGY, rat_dec("1.602176634e-13")),
        "cal" => linear(UnitDim::ENERGY, rat_dec("4.184")),
        "kcal" => linear(UnitDim::ENERGY, rat_dec("4184")),

        // Power
        "W" => linear(UnitDim::POWER, Rational::one()),
        "mW" => linear(UnitDim::POWER, rat(1, 1000)),
        "kW" => linear(UnitDim::POWER, Rational::from(1000i64)),
        "MW" => linear(UnitDim::POWER, Rational::from(1_000_000i64)),
        "GW" => linear(UnitDim::POWER, Rational::from(1_000_000_000i64)),

        // Frequency
        "Hz" => linear(UnitDim::FREQUENCY, Rational::one()),
        "kHz" => linear(UnitDim::FREQUENCY, Rational::from(1000i64)),
        "MHz" => linear(UnitDim::FREQUENCY, Rational::from(1_000_000i64)),
        "GHz" => linear(UnitDim::FREQUENCY, Rational::from(1_000_000_000i64)),

        // Angles (`1 deg = pi/180 rad`)
        "rad" => linear(UnitDim::DIMENSIONLESS, Rational::one()),
        "deg" | "°" => UnitExpr {
            dim: UnitDim::DIMENSIONLESS,
            scale: rat(1, 180),
            pi_pow: 1,
            affine_offset: None,
        },
        "arcmin" => UnitExpr {
            dim: UnitDim::DIMENSIONLESS,
            scale: rat(1, 10_800),
            pi_pow: 1,
            affine_offset: None,
        },
        "arcsec" => UnitExpr {
            dim: UnitDim::DIMENSIONLESS,
            scale: rat(1, 648_000),
            pi_pow: 1,
            affine_offset: None,
        },

        // Velocity & Acceleration shortcuts (`m/s`, `km/h`, `m/s^2` parse automatically too!)
        "mph" => linear(UnitDim::VELOCITY, rat_dec("1609.344") * rat(1, 3600)),
        "kn" | "knot" => linear(UnitDim::VELOCITY, rat(1852, 3600)),
        "g0" => linear(UnitDim::ACCELERATION, rat_dec("9.80665")),

        // Area & Volume helpers
        "ha" => linear(UnitDim::AREA, Rational::from(10_000i64)),
        "L" | "l" => linear(UnitDim::VOLUME, rat(1, 1000)),
        "mL" => linear(UnitDim::VOLUME, rat(1, 1_000_000)),

        // Temperature (Kelvin + affine Celsius / Fahrenheit)
        "K" => linear(UnitDim::TEMPERATURE, Rational::one()),
        "C" | "°C" | "degC" => UnitExpr {
            dim: UnitDim::TEMPERATURE,
            scale: Rational::one(),
            pi_pow: 0,
            affine_offset: Some(rat_dec("273.15")),
        },
        "F" | "°F" | "degF" => UnitExpr {
            dim: UnitDim::TEMPERATURE,
            scale: rat(5, 9),
            pi_pow: 0,
            affine_offset: Some(rat_dec("459.67")),
        },

        other => return Err(UnitError::UnknownUnit(other.to_owned())),
    };
    Ok(res)
}

// ============================================================================
// Compound Unit Expression Parser (`kg*m/s^2`, `m/s^2`, `1/s`, `(N*m)/s`)
// ============================================================================

#[derive(Clone, Debug, PartialEq, Eq)]
enum UTok {
    Ident(String),
    Int(i8),
    Star,
    Slash,
    Caret,
    LParen,
    RParen,
}

fn tokenize_unit(src: &str) -> Result<Vec<UTok>, UnitError> {
    let mut out = Vec::new();
    let mut chars = src.chars().peekable();
    while let Some(&ch) = chars.peek() {
        if ch.is_whitespace() {
            chars.next();
            continue;
        }
        match ch {
            '*' | '·' => {
                chars.next();
                out.push(UTok::Star);
            }
            '/' => {
                chars.next();
                out.push(UTok::Slash);
            }
            '^' => {
                chars.next();
                out.push(UTok::Caret);
            }
            '(' => {
                chars.next();
                out.push(UTok::LParen);
            }
            ')' => {
                chars.next();
                out.push(UTok::RParen);
            }
            '-' | '0'..='9' => {
                let mut s = String::new();
                if ch == '-' {
                    s.push('-');
                    chars.next();
                }
                while let Some(&d) = chars.peek() {
                    if d.is_ascii_digit() {
                        s.push(d);
                        chars.next();
                    } else {
                        break;
                    }
                }
                let val: i8 = s.parse().map_err(|_| UnitError::ExponentOverflow)?;
                if val.abs() > 16 {
                    return Err(UnitError::ExponentOverflow);
                }
                out.push(UTok::Int(val));
            }
            _ if is_unit_ident_start(ch) => {
                let mut sym = String::new();
                sym.push(ch);
                chars.next();
                while let Some(&c) = chars.peek() {
                    if is_unit_ident_continue(c) {
                        sym.push(c);
                        chars.next();
                    } else {
                        break;
                    }
                }
                out.push(UTok::Ident(sym));
            }
            _ => {
                return Err(UnitError::Parse {
                    expr: src.to_owned(),
                    reason: "unexpected character in unit expression",
                });
            }
        }
    }
    Ok(out)
}

fn is_unit_ident_start(ch: char) -> bool {
    ch.is_ascii_alphabetic() || matches!(ch, '°' | 'µ' | 'μ')
}

fn is_unit_ident_continue(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, '_' | '°' | 'µ' | 'μ')
}

struct UnitParser<'a> {
    src: &'a str,
    tokens: &'a [UTok],
    pos: usize,
}

impl UnitParser<'_> {
    fn peek(&self) -> Option<&UTok> {
        self.tokens.get(self.pos)
    }

    fn parse_mul_div(&mut self) -> Result<UnitExpr, UnitError> {
        let mut lhs = self.parse_pow()?;
        while let Some(tok) = self.peek() {
            match tok {
                UTok::Star => {
                    self.pos += 1;
                    let rhs = self.parse_pow()?;
                    lhs = combine_mul(lhs, rhs, self.src)?;
                }
                UTok::Slash => {
                    self.pos += 1;
                    let rhs = self.parse_pow()?;
                    lhs = combine_div(lhs, &rhs, self.src)?;
                }
                _ => break,
            }
        }
        Ok(lhs)
    }

    fn parse_pow(&mut self) -> Result<UnitExpr, UnitError> {
        let base = self.parse_atom()?;
        if matches!(self.peek(), Some(UTok::Caret)) {
            self.pos += 1;
            let Some(&UTok::Int(exp)) = self.peek() else {
                return Err(UnitError::Parse {
                    expr: self.src.to_owned(),
                    reason: "expected integer exponent after `^`",
                });
            };
            self.pos += 1;
            if base.affine_offset.is_some() {
                return Err(UnitError::AffineInCompound(self.src.to_owned()));
            }
            return Ok(UnitExpr {
                dim: base.dim.pow(exp)?,
                scale: rat_pow(&base.scale, exp)?,
                pi_pow: base
                    .pi_pow
                    .checked_mul(exp)
                    .ok_or(UnitError::ExponentOverflow)?,
                affine_offset: None,
            });
        }
        Ok(base)
    }

    fn parse_atom(&mut self) -> Result<UnitExpr, UnitError> {
        match self.peek().cloned() {
            Some(UTok::Ident(sym)) => {
                self.pos += 1;
                lookup_atomic_unit(&sym)
            }
            Some(UTok::Int(1)) => {
                self.pos += 1;
                Ok(UnitExpr {
                    dim: UnitDim::DIMENSIONLESS,
                    scale: Rational::one(),
                    pi_pow: 0,
                    affine_offset: None,
                })
            }
            Some(UTok::LParen) => {
                self.pos += 1;
                let inner = self.parse_mul_div()?;
                if !matches!(self.peek(), Some(UTok::RParen)) {
                    return Err(UnitError::Parse {
                        expr: self.src.to_owned(),
                        reason: "expected closing `)`",
                    });
                }
                self.pos += 1;
                Ok(inner)
            }
            _ => Err(UnitError::Parse {
                expr: self.src.to_owned(),
                reason: "expected unit symbol or `(`",
            }),
        }
    }
}

fn combine_mul(a: UnitExpr, b: UnitExpr, src: &str) -> Result<UnitExpr, UnitError> {
    if a.affine_offset.is_some() || b.affine_offset.is_some() {
        return Err(UnitError::AffineInCompound(src.to_owned()));
    }
    Ok(UnitExpr {
        dim: a.dim.checked_mul(b.dim)?,
        scale: a.scale * b.scale,
        pi_pow: a
            .pi_pow
            .checked_add(b.pi_pow)
            .ok_or(UnitError::ExponentOverflow)?,
        affine_offset: None,
    })
}

fn combine_div(a: UnitExpr, b: &UnitExpr, src: &str) -> Result<UnitExpr, UnitError> {
    if a.affine_offset.is_some() || b.affine_offset.is_some() {
        return Err(UnitError::AffineInCompound(src.to_owned()));
    }
    let inv_b = rat_inv(&b.scale)?;
    Ok(UnitExpr {
        dim: a.dim.checked_div(b.dim)?,
        scale: a.scale * inv_b,
        pi_pow: a
            .pi_pow
            .checked_sub(b.pi_pow)
            .ok_or(UnitError::ExponentOverflow)?,
        affine_offset: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cv(v: &str, from: &str, to: &str) -> ConvertedValue {
        let r = Rational::from_decimal_str(v).unwrap();
        convert_rational(&r, from, to).unwrap()
    }

    #[test]
    fn u01_length_metric_prefixes() {
        assert_eq!(cv("1", "km", "m").coeff, Rational::from(1000i64));
        assert_eq!(cv("2.5", "m", "cm").coeff, Rational::from(250i64));
        assert_eq!(cv("1", "m", "mm").coeff, Rational::from(1000i64));
    }

    #[test]
    fn u02_length_micro_and_nano() {
        assert_eq!(cv("1", "mm", "um").coeff, Rational::from(1000i64));
        assert_eq!(cv("1", "um", "nm").coeff, Rational::from(1000i64));
        assert_eq!(cv("1", "µm", "nm").coeff, Rational::from(1000i64));
    }

    #[test]
    fn u03_length_imperial_exact() {
        assert_eq!(cv("1", "ft", "in").coeff, Rational::from(12i64));
        assert_eq!(cv("1", "mi", "ft").coeff, Rational::from(5280i64));
        assert_eq!(cv("100", "in", "cm").coeff, Rational::from(254i64));
    }

    #[test]
    fn u04_time_seconds_and_subunits() {
        assert_eq!(cv("1", "s", "ms").coeff, Rational::from(1000i64));
        assert_eq!(cv("1", "ms", "us").coeff, Rational::from(1000i64));
        assert_eq!(cv("1", "µs", "ns").coeff, Rational::from(1000i64));
    }

    #[test]
    fn u05_time_min_hour_day() {
        assert_eq!(cv("2", "min", "s").coeff, Rational::from(120i64));
        assert_eq!(cv("1", "h", "s").coeff, Rational::from(3600i64));
        assert_eq!(cv("1", "day", "h").coeff, Rational::from(24i64));
    }

    #[test]
    fn u06_mass_metric() {
        assert_eq!(cv("1", "t", "kg").coeff, Rational::from(1000i64));
        assert_eq!(cv("1", "kg", "g").coeff, Rational::from(1000i64));
        assert_eq!(cv("1", "g", "mg").coeff, Rational::from(1000i64));
    }

    #[test]
    fn u07_mass_imperial_exact() {
        assert_eq!(cv("1", "lb", "oz").coeff, Rational::from(16i64));
        assert_eq!(cv("1", "lb", "kg").coeff, rat_dec("0.45359237"));
    }

    #[test]
    fn u08_force_newtons_and_compound_si() {
        assert_eq!(cv("1", "kN", "N").coeff, Rational::from(1000i64));
        assert_eq!(cv("1", "MN", "kN").coeff, Rational::from(1000i64));
        assert_eq!(cv("1", "kN", "kg*m/s^2").coeff, Rational::from(1000i64));
    }

    #[test]
    fn u09_force_lbf_to_newton() {
        assert!((convert_f64(1.0, "lbf", "N").unwrap() - 4.448_221_615_260_5).abs() < 1e-12);
    }

    #[test]
    fn u10_pressure_pascal_bar_atm() {
        assert_eq!(cv("1", "atm", "Pa").coeff, Rational::from(101_325i64));
        assert_eq!(cv("1", "atm", "kPa").coeff, rat_dec("101.325"));
        assert_eq!(cv("1", "bar", "kPa").coeff, Rational::from(100i64));
        assert_eq!(cv("1", "MPa", "bar").coeff, Rational::from(10i64));
    }

    #[test]
    fn u11_pressure_psi_and_compound_n_per_m2() {
        assert_eq!(cv("1", "N/m^2", "Pa").coeff, Rational::one());
        assert!((convert_f64(14.695_948_775_5, "psi", "atm").unwrap() - 1.0).abs() < 1e-9);
    }

    #[test]
    fn u12_energy_joule_wh_kwh() {
        assert_eq!(cv("1", "kJ", "J").coeff, Rational::from(1000i64));
        assert_eq!(cv("1", "Wh", "J").coeff, Rational::from(3600i64));
        assert_eq!(cv("1", "kWh", "MJ").coeff, rat(18, 5));
    }

    #[test]
    fn u13_energy_ev_and_nm_equivalence() {
        assert_eq!(cv("1", "eV", "J").coeff, rat_dec("1.602176634e-19"));
        assert_eq!(cv("1", "N*m", "J").coeff, Rational::one());
    }

    #[test]
    fn u14_power_watts_and_j_per_s() {
        assert_eq!(cv("1", "MW", "kW").coeff, Rational::from(1000i64));
        assert_eq!(cv("1", "kW", "W").coeff, Rational::from(1000i64));
        assert_eq!(cv("1", "J/s", "W").coeff, Rational::one());
    }

    #[test]
    fn u15_frequency_hz_and_reciprocal_second() {
        assert_eq!(cv("1", "GHz", "MHz").coeff, Rational::from(1000i64));
        assert_eq!(cv("1", "kHz", "Hz").coeff, Rational::from(1000i64));
        assert_eq!(cv("50", "Hz", "1/s").coeff, Rational::from(50i64));
    }

    #[test]
    fn u16_velocity_kmh_ms_mph_knots() {
        assert_eq!(cv("36", "km/h", "m/s").coeff, Rational::from(10i64));
        assert_eq!(cv("10", "m/s", "km/h").coeff, Rational::from(36i64));
        assert_eq!(cv("1", "kn", "km/h").coeff, rat_dec("1.852"));
        assert_eq!(cv("1", "mph", "km/h").coeff, rat_dec("1.609344"));
    }

    #[test]
    fn u17_acceleration_g0_and_m_per_s2() {
        assert_eq!(cv("1", "g0", "m/s^2").coeff, rat_dec("9.80665"));
        assert_eq!(parse_unit("m/s^2").unwrap().dim, UnitDim::ACCELERATION);
    }

    #[test]
    fn u18_volume_cubic_meters_to_liters() {
        assert_eq!(cv("1", "m^3", "L").coeff, Rational::from(1000i64));
        assert_eq!(cv("1", "L", "mL").coeff, Rational::from(1000i64));
    }

    #[test]
    fn u19_temperature_celsius_kelvin_exact() {
        assert_eq!(cv("0", "C", "K").coeff, rat_dec("273.15"));
        assert_eq!(cv("300", "K", "C").coeff, rat_dec("26.85"));
    }

    #[test]
    fn u20_temperature_celsius_fahrenheit_exact() {
        assert_eq!(cv("0", "C", "F").coeff, Rational::from(32i64));
        assert_eq!(cv("100", "C", "F").coeff, Rational::from(212i64));
        assert_eq!(cv("212", "°F", "°C").coeff, Rational::from(100i64));
    }

    #[test]
    fn u21_temperature_fixed_point_minus_40() {
        assert_eq!(cv("-40", "C", "F").coeff, Rational::from(-40i64));
        assert_eq!(cv("-40", "F", "C").coeff, Rational::from(-40i64));
    }

    #[test]
    fn u22_angle_deg_to_rad_exact_pi() {
        let r = cv("180", "deg", "rad");
        assert_eq!(r.coeff, Rational::one());
        assert_eq!(r.pi_pow, 1);
        assert!((convert_f64(180.0, "deg", "rad").unwrap() - std::f64::consts::PI).abs() < 1e-14);
    }

    #[test]
    fn u23_angle_rad_to_deg_exact_pi() {
        let d = cv("1", "rad", "deg");
        assert_eq!(d.coeff, Rational::from(180i64));
        assert_eq!(d.pi_pow, -1);
        assert!((convert_f64(std::f64::consts::PI, "rad", "deg").unwrap() - 180.0).abs() < 1e-12);
    }

    #[test]
    fn u24_dimension_arithmetic_and_display() {
        let force = UnitDim::MASS
            .checked_mul(UnitDim::LENGTH)
            .unwrap()
            .checked_div(UnitDim::TIME.pow(2).unwrap())
            .unwrap();
        assert_eq!(force, UnitDim::FORCE);
        assert_eq!(force.to_string(), "L·M·T^-2");
        assert!(UnitDim::DIMENSIONLESS.is_dimensionless());
        assert_eq!(UnitDim::DIMENSIONLESS.to_string(), "1");
    }

    #[test]
    fn u25_dimension_mismatch_rejects_m_to_kg_and_force_to_energy() {
        assert!(matches!(
            convert_rational(&Rational::from(10i64), "m", "kg"),
            Err(UnitError::DimensionMismatch { .. })
        ));
        assert!(matches!(
            convert_rational(&Rational::from(1i64), "N", "J"),
            Err(UnitError::DimensionMismatch { .. })
        ));
        assert!(matches!(
            convert_rational(&Rational::from(1i64), "Hz", "s"),
            Err(UnitError::DimensionMismatch { .. })
        ));
    }

    #[test]
    fn u26_affine_in_compound_and_unknown_unit_errors() {
        assert!(matches!(
            convert_rational(&Rational::from(25i64), "C*m", "K*m"),
            Err(UnitError::AffineInCompound(_))
        ));
        assert!(matches!(
            parse_unit("furlongs_per_fortnight"),
            Err(UnitError::UnknownUnit(_))
        ));
        assert!(matches!(parse_unit(""), Err(UnitError::Parse { .. })));
    }
}
