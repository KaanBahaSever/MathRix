use crate::arena::{Constant, RelOp};

/// Byte-offset span `[start, end)` in the original source text.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Span {
    /// Start byte offset (inclusive).
    pub start: u32,
    /// End byte offset (exclusive).
    pub end: u32,
}

impl Span {
    /// Creates a span from byte offsets.
    #[inline]
    pub const fn new(start: u32, end: u32) -> Self {
        Self { start, end }
    }

    /// Merges two spans into the smallest covering span.
    #[inline]
    pub const fn merge(self, other: Self) -> Self {
        let start = if self.start < other.start {
            self.start
        } else {
            other.start
        };
        let end = if self.end > other.end {
            self.end
        } else {
            other.end
        };
        Self { start, end }
    }
}

/// Index into [`SurfaceAst::nodes`].
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct SId(pub u32);

/// Surface AST node faithful to what the user typed (ADR-0003).
///
/// Unlike `CoreIR`, `SurfaceAst` preserves `Sub`, `Div`, `Neg`, `Sqrt`, `Paren`,
/// `ImplicitMul`, `DecimalLit`, `Degree`, and `Error` nodes together with source [`Span`]s.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SNodeKind {
    /// Integer literal as written (non-negative digits).
    IntLit(String),
    /// Decimal or scientific literal as written (canonicalized with `.` decimal mark).
    DecimalLit(String),
    /// Identifier (variable or constant name as typed).
    Ident(String),
    /// Built-in constant literal (`pi`, `π`, `e`, `i`, `inf`, `∞`).
    Const(Constant),
    /// Parenthesized subexpression `(inner)`.
    Paren(SId),
    /// Unary negation `-x`.
    Neg(SId),
    /// Unary plus `+x`.
    Pos(SId),
    /// Binary addition `a + b`.
    Add(SId, SId),
    /// Binary subtraction `a - b`.
    Sub(SId, SId),
    /// Explicit multiplication `a * b`.
    Mul(SId, SId),
    /// Implicit multiplication `2x`, `2(x+1)`, `(a)(b)`.
    ImplicitMul(SId, SId),
    /// Division `a / b`.
    Div(SId, SId),
    /// Exponentiation `base ^ exp`.
    Pow(SId, SId),
    /// Postfix factorial `x!`.
    Factorial(SId),
    /// Explicit degree suffix `x°`.
    Degree(SId),
    /// Square root `sqrt(x)` or `√x` (optional nth-root index).
    Sqrt {
        /// Optional root index (`None` for square root).
        index: Option<SId>,
        /// Radicand expression.
        radicand: SId,
    },
    /// Function call `name(args...)`.
    Call {
        /// Function identifier as written.
        name: String,
        /// Argument list.
        args: Vec<SId>,
    },
    /// Binary relation `lhs op rhs`.
    Rel {
        /// Comparison operator.
        op: RelOp,
        /// Left-hand side.
        lhs: SId,
        /// Right-hand side.
        rhs: SId,
    },
    /// Quoted string literal (e.g. unit names `"m/s^2"` in `convert(...)`).
    StrLit(String),
    /// Matrix or row-vector literal `[[a, b], [c, d]]` or `[a, b, c]`.
    Matrix {
        /// Row-major grid of cell expression IDs (`rows.len() >= 1`).
        rows: Vec<Vec<SId>>,
    },
    /// Parse error recovery node preserving raw source fragment.
    Error(String),
}

/// Spanned surface AST node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SNode {
    /// Syntactic kind.
    pub kind: SNodeKind,
    /// Byte span in the source input.
    pub span: Span,
}

/// Owned, arena-backed surface syntax tree produced by `mathrix-syntax::parse`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SurfaceAst {
    /// Flat node storage indexed by [`SId`].
    pub nodes: Vec<SNode>,
    /// Root node index.
    pub root: SId,
}

impl SurfaceAst {
    /// Retrieves a node by its [`SId`].
    #[inline]
    pub fn get(&self, id: SId) -> &SNode {
        &self.nodes[id.0 as usize]
    }

    /// Returns `true` if any [`SNodeKind::Error`] exists inside the tree.
    pub fn has_errors(&self) -> bool {
        self.nodes
            .iter()
            .any(|n| matches!(n.kind, SNodeKind::Error(_)))
    }
}
