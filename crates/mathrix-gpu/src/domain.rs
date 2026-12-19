//! High-speed 2D Complex Domain Coloring rasterizer (`MIT OR Apache-2.0`).
//!
//! Maps complex function outputs `w = f(z)` into crisp HSV phase colors (`arg(w)`) overlaid with
//! smooth logarithmic modulus contours (`log2 |w|`) and phase-ray bands so zeros (dark wells),
//! poles (bright peaks), branch cuts, and essential singularities (`exp(1/z)`) stand out clearly.

use std::f64::consts::{E, PI, TAU};

use mathrix_ir::{Constant, SId, SNodeKind, SurfaceAst};
use mathrix_syntax::{ParseConfig, parse};

use crate::{ComputeBackend, GpuError};

/// Lightweight complex number `(re, im)` for fast domain coloring evaluation.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Complex64 {
    pub re: f64,
    pub im: f64,
}

impl Complex64 {
    #[inline]
    pub const fn new(re: f64, im: f64) -> Self {
        Self { re, im }
    }

    #[inline]
    pub fn abs(self) -> f64 {
        self.re.hypot(self.im)
    }

    #[inline]
    pub fn arg(self) -> f64 {
        self.im.atan2(self.re)
    }

    #[inline]
    pub fn is_finite(self) -> bool {
        self.re.is_finite() && self.im.is_finite()
    }

    #[inline]
    pub fn c_add(self, o: Self) -> Self {
        Self::new(self.re + o.re, self.im + o.im)
    }

    #[inline]
    pub fn c_sub(self, o: Self) -> Self {
        Self::new(self.re - o.re, self.im - o.im)
    }

    #[inline]
    pub fn c_neg(self) -> Self {
        Self::new(-self.re, -self.im)
    }

    #[inline]
    pub fn c_mul(self, o: Self) -> Self {
        Self::new(
            self.re * o.re - self.im * o.im,
            self.re * o.im + self.im * o.re,
        )
    }

    /// Overflow-safe complex division via Smith's scaling formula.
    #[inline]
    pub fn c_div(self, o: Self) -> Self {
        if o.re == 0.0 && o.im == 0.0 {
            return Self::new(f64::INFINITY, f64::INFINITY);
        }
        if o.re.abs() >= o.im.abs() {
            let r = o.im / o.re;
            let denom = o.re + o.im * r;
            if denom == 0.0 {
                return Self::new(f64::INFINITY, f64::INFINITY);
            }
            Self::new(
                (self.re + self.im * r) / denom,
                (self.im - self.re * r) / denom,
            )
        } else {
            let r = o.re / o.im;
            let denom = o.im + o.re * r;
            if denom == 0.0 {
                return Self::new(f64::INFINITY, f64::INFINITY);
            }
            Self::new(
                (self.re * r + self.im) / denom,
                (self.im * r - self.re) / denom,
            )
        }
    }

    #[inline]
    pub fn exp(self) -> Self {
        let r = self.re.exp();
        Self::new(r * self.im.cos(), r * self.im.sin())
    }

    #[inline]
    pub fn ln(self) -> Self {
        Self::new(self.abs().ln(), self.arg())
    }

    #[inline]
    pub fn sqrt(self) -> Self {
        let r = self.abs().sqrt();
        let half_t = self.arg() * 0.5;
        Self::new(r * half_t.cos(), r * half_t.sin())
    }

    #[inline]
    pub fn pow(self, exp: Self) -> Self {
        if exp.im.abs() < 1e-12 {
            let n_round = exp.re.round();
            if (exp.re - n_round).abs() < 1e-12 && n_round.abs() <= 16.0 {
                return self.powi(n_round as i32);
            }
        }
        if self.re == 0.0 && self.im == 0.0 {
            if exp.re > 0.0 {
                return Self::new(0.0, 0.0);
            }
            if exp.re < 0.0 {
                return Self::new(f64::INFINITY, f64::INFINITY);
            }
            return if exp.im == 0.0 {
                Self::new(1.0, 0.0)
            } else {
                Self::new(f64::NAN, f64::NAN)
            };
        }
        exp.c_mul(self.ln()).exp()
    }

    #[inline]
    pub fn powi(self, n: i32) -> Self {
        if n == 0 {
            return Self::new(1.0, 0.0);
        }
        let mut base = if n < 0 {
            Self::new(1.0, 0.0).c_div(self)
        } else {
            self
        };
        let mut k = n.unsigned_abs();
        let mut acc = Self::new(1.0, 0.0);
        while k > 0 {
            if (k & 1) == 1 {
                acc = acc.c_mul(base);
            }
            base = base.c_mul(base);
            k >>= 1;
        }
        acc
    }

    #[inline]
    pub fn sin(self) -> Self {
        Self::new(
            self.re.sin() * self.im.cosh(),
            self.re.cos() * self.im.sinh(),
        )
    }

    #[inline]
    pub fn cos(self) -> Self {
        Self::new(
            self.re.cos() * self.im.cosh(),
            -self.re.sin() * self.im.sinh(),
        )
    }

    #[inline]
    pub fn tan(self) -> Self {
        self.sin().c_div(self.cos())
    }

    #[inline]
    pub fn sinh(self) -> Self {
        Self::new(
            self.re.sinh() * self.im.cos(),
            self.re.cosh() * self.im.sin(),
        )
    }

    #[inline]
    pub fn cosh(self) -> Self {
        Self::new(
            self.re.cosh() * self.im.cos(),
            self.re.sinh() * self.im.sin(),
        )
    }

    #[inline]
    pub fn tanh(self) -> Self {
        self.sinh().c_div(self.cosh())
    }
}

/// Configuration for [`render_domain_coloring_rgba`].
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct DomainColoringConfig {
    /// Image width in pixels (`16..=2048`).
    pub width: u32,
    /// Image height in pixels (`16..=2048`).
    pub height: u32,
    /// Left real-axis bound (`Re(z)`).
    pub re_min: f64,
    /// Right real-axis bound (`Re(z)`).
    pub re_max: f64,
    /// Bottom imaginary-axis bound (`Im(z)`).
    pub im_min: f64,
    /// Top imaginary-axis bound (`Im(z)`).
    pub im_max: f64,
    /// Draw smooth `log2|f(z)|` magnitude contour rings.
    pub magnitude_contours: bool,
}

impl Default for DomainColoringConfig {
    fn default() -> Self {
        Self {
            width: 320,
            height: 320,
            re_min: -3.0,
            re_max: 3.0,
            im_min: -3.0,
            im_max: 3.0,
            magnitude_contours: true,
        }
    }
}

/// Rendered straight RGBA8 domain coloring image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DomainColoringImage {
    pub width: u32,
    pub height: u32,
    /// Tightly packed straight RGBA8 buffer (`width * height * 4` bytes).
    pub rgba: Vec<u8>,
    pub backend: ComputeBackend,
}

/// Renders a complex expression `f(z)` (e.g. `"(z^2 - 1)/(z^2 + 1)"`, `"exp(1/z)"`, `"sin(z)"`)
/// into a crisp HSV phase + magnitude-contour RGBA8 bitmap.
pub fn render_domain_coloring_rgba(
    expr: &str,
    cfg: &DomainColoringConfig,
) -> Result<DomainColoringImage, GpuError> {
    let trimmed = expr.trim();
    if trimmed.is_empty() {
        return Err(GpuError::InvalidExpression(
            "empty complex expression".to_owned(),
        ));
    }
    let parsed = parse(trimmed, &ParseConfig::default());
    if parsed.ast.has_errors() {
        let msg = parsed.diagnostics.first().map_or_else(
            || "invalid complex expression".to_owned(),
            |d| d.message.clone(),
        );
        return Err(GpuError::InvalidExpression(msg));
    }

    let w = cfg.width.clamp(16, 2048);
    let h = cfg.height.clamp(16, 2048);
    let re_span = (cfg.re_max - cfg.re_min).max(1e-9);
    let im_span = (cfg.im_max - cfg.im_min).max(1e-9);

    let mut rgba = vec![0u8; (w as usize) * (h as usize) * 4];
    for py in 0..h {
        // Screen top corresponds to im_max, bottom to im_min.
        let im = cfg.im_max - (f64::from(py) + 0.5) / f64::from(h) * im_span;
        let row_base = (py as usize) * (w as usize) * 4;
        for px in 0..w {
            let re = cfg.re_min + (f64::from(px) + 0.5) / f64::from(w) * re_span;
            let z = Complex64::new(re, im);
            let val = eval_complex_snode(&parsed.ast, parsed.ast.root, z, 0);
            let [r, g, b, a] = complex_to_rgba(val, cfg.magnitude_contours);
            let off = row_base + (px as usize) * 4;
            rgba[off] = r;
            rgba[off + 1] = g;
            rgba[off + 2] = b;
            rgba[off + 3] = a;
        }
    }

    Ok(DomainColoringImage {
        width: w,
        height: h,
        rgba,
        backend: ComputeBackend::CpuDeterministic,
    })
}

/// Maps a complex value `w = r * e^{i theta}` to an HSV domain-coloring RGBA8 pixel.
#[inline]
pub fn complex_to_rgba(w: Complex64, contours: bool) -> [u8; 4] {
    if w.re.is_nan() || w.im.is_nan() {
        // Undefined / NaN renders distinct neutral slate gray (never confused with a white pole!).
        return [96, 100, 110, 255];
    }
    if !w.is_finite() {
        // Pole / infinity renders crisp luminous white.
        return [252, 252, 255, 255];
    }
    let mag = w.abs();
    if mag < 1e-14 {
        // Zero renders deep obsidian black.
        return [12, 14, 18, 255];
    }
    let phase = w.arg(); // [-pi, pi]
    let hue = ((phase + PI) / TAU).rem_euclid(1.0); // [0, 1)

    // Map magnitude r in (0, inf) smoothly to lightness in (0, 1): L = (2/pi)*atan(r^0.65)
    let log2_r = mag.log2();
    let base_l = (2.0 / PI) * (mag.powf(0.55)).atan();
    let contour_mod = if contours {
        let frac = log2_r.rem_euclid(1.0);
        // Subtle crisp darker step every power-of-2 modulus contour.
        let band = 0.86 + 0.14 * frac;
        let phase_frac = (hue * 12.0).rem_euclid(1.0);
        let ray = 0.94 + 0.06 * phase_frac;
        band * ray
    } else {
        1.0
    };

    let l = (base_l * contour_mod).clamp(0.04, 0.98);
    let s = 0.86_f64;
    hsl_to_rgba(hue, s, l)
}

fn hsl_to_rgba(h: f64, s: f64, l: f64) -> [u8; 4] {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let h6 = h * 6.0;
    let x = c * (1.0 - (h6.rem_euclid(2.0) - 1.0).abs());
    let (r1, g1, b1) = if h6 < 1.0 {
        (c, x, 0.0)
    } else if h6 < 2.0 {
        (x, c, 0.0)
    } else if h6 < 3.0 {
        (0.0, c, x)
    } else if h6 < 4.0 {
        (0.0, x, c)
    } else if h6 < 5.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    let m = l - 0.5 * c;
    [
        ((r1 + m).clamp(0.0, 1.0) * 255.0).round() as u8,
        ((g1 + m).clamp(0.0, 1.0) * 255.0).round() as u8,
        ((b1 + m).clamp(0.0, 1.0) * 255.0).round() as u8,
        255,
    ]
}

fn eval_complex_snode(ast: &SurfaceAst, id: SId, z: Complex64, depth: u32) -> Complex64 {
    if depth >= 64 {
        return Complex64::new(f64::NAN, f64::NAN);
    }
    let next = depth + 1;
    match &ast.get(id).kind {
        SNodeKind::IntLit(s) | SNodeKind::DecimalLit(s) => {
            Complex64::new(s.parse::<f64>().unwrap_or(f64::NAN), 0.0)
        }
        SNodeKind::Ident(name) => match name.as_str() {
            "z" | "x" | "t" => z,
            "i" | "I" => Complex64::new(0.0, 1.0),
            "pi" | "π" => Complex64::new(PI, 0.0),
            "e" => Complex64::new(E, 0.0),
            _ => Complex64::new(f64::NAN, f64::NAN),
        },
        SNodeKind::Const(c) => match c {
            Constant::Pi => Complex64::new(PI, 0.0),
            Constant::E => Complex64::new(E, 0.0),
            Constant::I => Complex64::new(0.0, 1.0),
            Constant::EulerGamma => Complex64::new(0.577_215_664_901_532_9, 0.0),
            Constant::Infinity => Complex64::new(f64::INFINITY, 0.0),
            _ => Complex64::new(f64::NAN, f64::NAN),
        },
        SNodeKind::Paren(inner) | SNodeKind::Pos(inner) => eval_complex_snode(ast, *inner, z, next),
        SNodeKind::Neg(inner) => eval_complex_snode(ast, *inner, z, next).c_neg(),
        SNodeKind::Add(a, b) => {
            eval_complex_snode(ast, *a, z, next).c_add(eval_complex_snode(ast, *b, z, next))
        }
        SNodeKind::Sub(a, b) => {
            eval_complex_snode(ast, *a, z, next).c_sub(eval_complex_snode(ast, *b, z, next))
        }
        SNodeKind::Mul(a, b) | SNodeKind::ImplicitMul(a, b) => {
            eval_complex_snode(ast, *a, z, next).c_mul(eval_complex_snode(ast, *b, z, next))
        }
        SNodeKind::Div(a, b) => {
            eval_complex_snode(ast, *a, z, next).c_div(eval_complex_snode(ast, *b, z, next))
        }
        SNodeKind::Pow(a, b) => {
            eval_complex_snode(ast, *a, z, next).pow(eval_complex_snode(ast, *b, z, next))
        }
        SNodeKind::Sqrt { radicand, .. } => eval_complex_snode(ast, *radicand, z, next).sqrt(),
        SNodeKind::Call { name, args } if args.len() == 1 => {
            let v = eval_complex_snode(ast, args[0], z, next);
            match name.to_ascii_lowercase().as_str() {
                "sin" => v.sin(),
                "cos" => v.cos(),
                "tan" => v.tan(),
                "sinh" => v.sinh(),
                "cosh" => v.cosh(),
                "tanh" => v.tanh(),
                "exp" => v.exp(),
                "ln" | "log" => v.ln(),
                "sqrt" => v.sqrt(),
                "abs" => Complex64::new(v.abs(), 0.0),
                "conj" => Complex64::new(v.re, -v.im),
                "re" => Complex64::new(v.re, 0.0),
                "im" => Complex64::new(v.im, 0.0),
                _ => Complex64::new(f64::NAN, f64::NAN),
            }
        }
        SNodeKind::Rel { rhs, .. } => eval_complex_snode(ast, *rhs, z, next),
        _ => Complex64::new(f64::NAN, f64::NAN),
    }
}
