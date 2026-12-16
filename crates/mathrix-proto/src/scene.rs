use serde::{Deserialize, Serialize};

/// Canonical 21-variant visualization scene catalog shared by `mathrix-plot`,
/// `mathrix-scenes`, `mathrix-mcp` (`render_plot_scene`), and the curriculum map.
///
/// Postcard append-only rule: only append new variants at the end.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SceneKind {
    #[serde(rename = "curve_2d")]
    Curve2D,
    #[serde(rename = "implicit_2d")]
    Implicit2D,
    #[serde(rename = "surface_3d")]
    Surface3D,
    VectorField,
    PhasePortrait,
    #[serde(rename = "frenet_3d")]
    Frenet3D,
    Isometry,
    SurfaceCurvature,
    ConicQuadric,
    DomainColoring,
    NumericIterPlot,
    RealLineSet,
    FiniteStructure,
    #[serde(rename = "modular_ec")]
    ModularEC,
    MarkovChain,
    RiemannSum,
    DistPlot,
    PdeGridAnim,
    LpPolytope,
    ConvexEpigraph,
    #[serde(rename = "polar_2d")]
    Polar2D,
}

impl SceneKind {
    /// Returns all 21 canonical scene kinds in contract order.
    pub const ALL: [Self; 21] = [
        Self::Curve2D,
        Self::Implicit2D,
        Self::Surface3D,
        Self::VectorField,
        Self::PhasePortrait,
        Self::Frenet3D,
        Self::Isometry,
        Self::SurfaceCurvature,
        Self::ConicQuadric,
        Self::DomainColoring,
        Self::NumericIterPlot,
        Self::RealLineSet,
        Self::FiniteStructure,
        Self::ModularEC,
        Self::MarkovChain,
        Self::RiemannSum,
        Self::DistPlot,
        Self::PdeGridAnim,
        Self::LpPolytope,
        Self::ConvexEpigraph,
        Self::Polar2D,
    ];
}
