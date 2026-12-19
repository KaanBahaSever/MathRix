//! Exact-geometry triangle solver supporting SSS, SAS, ASA, AAS, and the ambiguous SSA case
//! (0, 1, or 2 valid triangles) along with area, perimeter, inradius, and circumradius.

use std::f64::consts::PI;

use crate::GeomError;

/// Triangle specification kind.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum TriangleKind {
    /// Three sides `(a, b, c)`.
    Sss,
    /// Two sides and included angle `(a, C, b)`.
    Sas,
    /// Two angles and included side `(A, c, B)`.
    Asa,
    /// Two angles and non-included side opposite the first angle `(A, B, a)`.
    Aas,
    /// Two sides and non-included angle opposite the first side `(a, b, A)` (ambiguous case!).
    Ssa,
}

impl TriangleKind {
    /// Parses case-insensitive `"SSS"`, `"SAS"`, `"ASA"`, `"AAS"`, `"SSA"`.
    pub fn parse(raw: &str) -> Result<Self, GeomError> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "SSS" => Ok(Self::Sss),
            "SAS" => Ok(Self::Sas),
            "ASA" => Ok(Self::Asa),
            "AAS" => Ok(Self::Aas),
            "SSA" => Ok(Self::Ssa),
            other => Err(GeomError::InvalidTriangle(format!(
                "unknown triangle specification `{other}` (expected SSS, SAS, ASA, AAS, or SSA)"
            ))),
        }
    }
}

/// One complete valid triangle solution (angles stored in radians).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct TriangleSolution {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub angle_a: f64,
    pub angle_b: f64,
    pub angle_c: f64,
    pub area: f64,
    pub perimeter: f64,
    pub inradius: f64,
    pub circumradius: f64,
}

impl TriangleSolution {
    fn from_sides_and_angles(
        a: f64,
        b: f64,
        c: f64,
        angle_a: f64,
        angle_b: f64,
        angle_c: f64,
    ) -> Result<Self, GeomError> {
        if !(a > 0.0 && b > 0.0 && c > 0.0 && a.is_finite() && b.is_finite() && c.is_finite()) {
            return Err(GeomError::InvalidTriangle(
                "triangle sides must be finite and strictly positive".to_owned(),
            ));
        }
        // Scale sides by `max(a, b, c)` so Heron's formula, triangle inequality, and circumradius
        // NEVER underflow (`1e-8`) or overflow (`1e100`)!
        let scale = a.max(b).max(c);
        let (sa, sb, sc) = (a / scale, b / scale, c / scale);
        if sa + sb <= sc + 1e-12 || sa + sc <= sb + 1e-12 || sb + sc <= sa + 1e-12 {
            return Err(GeomError::InvalidTriangle(format!(
                "triangle inequality violated for sides ({a}, {b}, {c})"
            )));
        }
        let s_scaled = 0.5 * (sa + sb + sc);
        let area_sq_scaled =
            (s_scaled * (s_scaled - sa) * (s_scaled - sb) * (s_scaled - sc)).max(0.0);
        let area_scaled = area_sq_scaled.sqrt();
        if area_scaled <= 1e-14 {
            return Err(GeomError::InvalidTriangle(
                "degenerate zero-area triangle".to_owned(),
            ));
        }
        let perimeter = scale * (sa + sb + sc);
        let area = (area_scaled * scale) * scale;
        let inradius = scale * (area_scaled / s_scaled);
        let circumradius = scale * ((sa * sb * sc) / (4.0 * area_scaled));
        if !perimeter.is_finite()
            || !area.is_finite()
            || !inradius.is_finite()
            || !circumradius.is_finite()
        {
            return Err(GeomError::InvalidTriangle(
                "triangle metrics overflowed f64 range".to_owned(),
            ));
        }
        Ok(Self {
            a,
            b,
            c,
            angle_a,
            angle_b,
            angle_c,
            area,
            perimeter,
            inradius,
            circumradius,
        })
    }
}

/// Solves a triangle given `(kind, p1, p2, p3)`.
///
/// Angles in `(p1, p2, p3)` are interpreted in **radians** unless `angles_in_degrees` is `true`.
/// Returns `1` solution for SSS/SAS/ASA/AAS, or `1`–`2` solutions for SSA (returning
/// `Err(GeomError::InvalidTriangle)` when no valid triangle exists).
pub fn solve_triangle(
    kind: TriangleKind,
    p1: f64,
    p2: f64,
    p3: f64,
    angles_in_degrees: bool,
) -> Result<Vec<TriangleSolution>, GeomError> {
    if !p1.is_finite() || !p2.is_finite() || !p3.is_finite() {
        return Err(GeomError::InvalidTriangle(
            "triangle parameters must be finite".to_owned(),
        ));
    }
    let to_rad = |ang: f64| {
        if angles_in_degrees {
            ang.to_radians()
        } else {
            ang
        }
    };

    match kind {
        TriangleKind::Sss => {
            let (a, b, c) = (p1, p2, p3);
            if a <= 0.0 || b <= 0.0 || c <= 0.0 {
                return Err(GeomError::InvalidTriangle(format!(
                    "SSS sides ({a}, {b}, {c}) must be strictly positive"
                )));
            }
            let scale = a.max(b).max(c);
            let (sa, sb, sc) = (a / scale, b / scale, c / scale);
            if sa + sb <= sc || sa + sc <= sb || sb + sc <= sa {
                return Err(GeomError::InvalidTriangle(format!(
                    "SSS sides ({a}, {b}, {c}) violate triangle inequality"
                )));
            }
            let cos_a = ((sb * sb + sc * sc - sa * sa) / (2.0 * sb * sc)).clamp(-1.0, 1.0);
            let cos_b = ((sa * sa + sc * sc - sb * sb) / (2.0 * sa * sc)).clamp(-1.0, 1.0);
            let angle_a = cos_a.acos();
            let angle_b = cos_b.acos();
            let angle_c = PI - angle_a - angle_b;
            Ok(vec![TriangleSolution::from_sides_and_angles(
                a, b, c, angle_a, angle_b, angle_c,
            )?])
        }
        TriangleKind::Sas => {
            let a = p1;
            let angle_c = to_rad(p2);
            let b = p3;
            if a <= 0.0 || b <= 0.0 || angle_c <= 0.0 || angle_c >= PI {
                return Err(GeomError::InvalidTriangle(
                    "SAS requires positive sides and included angle in (0, pi)".to_owned(),
                ));
            }
            let scale = a.max(b);
            let (sa, sb) = (a / scale, b / scale);
            let sc2 = sa * sa + sb * sb - 2.0 * sa * sb * angle_c.cos();
            if sc2 <= 0.0 {
                return Err(GeomError::InvalidTriangle(
                    "SAS produces degenerate opposite side".to_owned(),
                ));
            }
            let sc = sc2.sqrt();
            let c = sc * scale;
            let cos_a = ((sb * sb + sc * sc - sa * sa) / (2.0 * sb * sc)).clamp(-1.0, 1.0);
            let angle_a = cos_a.acos();
            let angle_b = PI - angle_a - angle_c;
            Ok(vec![TriangleSolution::from_sides_and_angles(
                a, b, c, angle_a, angle_b, angle_c,
            )?])
        }
        TriangleKind::Asa => {
            let angle_a = to_rad(p1);
            let c = p2;
            let angle_b = to_rad(p3);
            if c <= 0.0 || angle_a <= 0.0 || angle_b <= 0.0 || angle_a + angle_b >= PI {
                return Err(GeomError::InvalidTriangle(
                    "ASA requires positive side and A + B < pi".to_owned(),
                ));
            }
            let angle_c = PI - angle_a - angle_b;
            let scale = c / angle_c.sin();
            let a = scale * angle_a.sin();
            let b = scale * angle_b.sin();
            Ok(vec![TriangleSolution::from_sides_and_angles(
                a, b, c, angle_a, angle_b, angle_c,
            )?])
        }
        TriangleKind::Aas => {
            let angle_a = to_rad(p1);
            let angle_b = to_rad(p2);
            let a = p3;
            if a <= 0.0 || angle_a <= 0.0 || angle_b <= 0.0 || angle_a + angle_b >= PI {
                return Err(GeomError::InvalidTriangle(
                    "AAS requires positive side and A + B < pi".to_owned(),
                ));
            }
            let angle_c = PI - angle_a - angle_b;
            let scale = a / angle_a.sin();
            let b = scale * angle_b.sin();
            let c = scale * angle_c.sin();
            Ok(vec![TriangleSolution::from_sides_and_angles(
                a, b, c, angle_a, angle_b, angle_c,
            )?])
        }
        TriangleKind::Ssa => {
            let a = p1;
            let b = p2;
            let angle_a = to_rad(p3);
            if a <= 0.0 || b <= 0.0 || angle_a <= 0.0 || angle_a >= PI {
                return Err(GeomError::InvalidTriangle(
                    "SSA requires positive sides (a, b) and angle A in (0, pi)".to_owned(),
                ));
            }
            let sin_b = b * angle_a.sin() / a;
            if sin_b > 1.0 + 1e-12 {
                return Err(GeomError::InvalidTriangle(format!(
                    "SSA has no solution: a = {a} < b*sin(A) = {:.6}",
                    b * angle_a.sin()
                )));
            }
            let sin_b_clamped = sin_b.clamp(-1.0, 1.0);
            let b1 = sin_b_clamped.asin();
            let b2 = PI - b1;
            let mut sols = Vec::new();
            for cand_b in [b1, b2] {
                // Skip duplicate right-angle case (`b1 ≈ b2 ≈ π/2`).
                if sols
                    .iter()
                    .any(|s: &TriangleSolution| (s.angle_b - cand_b).abs() < 1e-10)
                {
                    continue;
                }
                let cand_c = PI - angle_a - cand_b;
                if cand_b > 1e-12 && cand_c > 1e-12 {
                    let c = a * cand_c.sin() / angle_a.sin();
                    if let Ok(tri) =
                        TriangleSolution::from_sides_and_angles(a, b, c, angle_a, cand_b, cand_c)
                    {
                        sols.push(tri);
                    }
                }
            }
            if sols.is_empty() {
                return Err(GeomError::InvalidTriangle(
                    "SSA yields no valid triangle".to_owned(),
                ));
            }
            Ok(sols)
        }
    }
}
