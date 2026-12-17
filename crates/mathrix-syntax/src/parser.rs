use mathrix_ir::{Constant, RelOp, SId, SNode, SNodeKind, Span, SurfaceAst};

use crate::lexer::{ParseConfig, Token, TokenKind, lex};

/// Diagnostic severity for parser feedback.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum DiagnosticSeverity {
    /// Recoverable syntax error (`SNodeKind::Error` emitted).
    Error,
    /// Valid parse with an ambiguity or style hint (e.g. `1/2x`).
    Warning,
}

/// Structured parser diagnostic with machine-readable code and source span.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    /// Stable diagnostic code (e.g. `"AmbiguousImplicitMul"`, `"UnexpectedToken"`).
    pub code: &'static str,
    /// Human-readable English diagnostic message.
    pub message: String,
    /// Source byte span.
    pub span: Span,
    /// Severity level.
    pub severity: DiagnosticSeverity,
}

/// Output of [`parse`]: always returns a valid [`SurfaceAst`] plus any diagnostics.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseOutput {
    /// Parsed surface tree (broken spans are represented as [`SNodeKind::Error`]).
    pub ast: SurfaceAst,
    /// Syntax errors and ambiguity warnings.
    pub diagnostics: Vec<Diagnostic>,
}

/// Maximum syntactic nesting depth allowed by [`parse`] before cleanly recovering with a
/// `RecursionLimit` error node (prevents stack overflows on adversarial inputs like 2000 nested
/// parentheses or power towers).
pub const MAX_PARSE_DEPTH: u32 = 128;

/// Parses linear mathematical code into a [`SurfaceAst`] using a never-panicking Pratt parser.
///
/// Precedence (lowest to highest, Sprint 1 Contract §3):
/// 1. Relations `= != < <= > >=` (non-associative)
/// 2. `+ -` (left-associative)
/// 3. `* /` and implicit multiplication (left-associative; `1/2x = (1/2)*x` emits
///    `AmbiguousImplicitMul`)
/// 4. Unary `-` / `+`
/// 5. `^` (right-associative; RHS allows unary minus so `2^-1` parses cleanly)
/// 6. Postfix `!`, `°`, Unicode superscripts (`²`, `³`, `⁻²`)
/// 7. Function call `f(...)`, prefix `√`, atoms
pub fn parse(src: &str, cfg: &ParseConfig) -> ParseOutput {
    let tokens = lex(src, *cfg);
    let mut parser = Parser {
        src,
        tokens,
        pos: 0,
        depth: 0,
        depth_exceeded: false,
        nodes: Vec::new(),
        diagnostics: Vec::new(),
    };
    let root = parser.parse_top();
    ParseOutput {
        ast: SurfaceAst {
            nodes: parser.nodes,
            root,
        },
        diagnostics: parser.diagnostics,
    }
}

struct Parser<'a> {
    src: &'a str,
    tokens: Vec<Token>,
    pos: usize,
    depth: u32,
    depth_exceeded: bool,
    nodes: Vec<SNode>,
    diagnostics: Vec<Diagnostic>,
}

// Binding powers (left, right).
const BP_REL: u8 = 10;
const BP_ADD: u8 = 20;
const BP_MUL: u8 = 30;
const BP_UNARY: u8 = 40;
const BP_POW_L: u8 = 51;
const BP_POW_R: u8 = 50; // right-associative; < BP_POW_L, > BP_UNARY so `-x^2 = -(x^2)`
const BP_POSTFIX: u8 = 60;

impl<'a> Parser<'a> {
    fn push(&mut self, kind: SNodeKind, span: Span) -> SId {
        let id = SId(self.nodes.len() as u32);
        self.nodes.push(SNode { kind, span });
        id
    }

    fn peek(&self) -> &Token {
        self.tokens
            .get(self.pos)
            .unwrap_or_else(|| self.tokens.last().expect("tokens always ends with Eof"))
    }

    fn peek_at(&self, offset: usize) -> &Token {
        self.tokens
            .get(self.pos + offset)
            .unwrap_or_else(|| self.tokens.last().expect("tokens always ends with Eof"))
    }

    fn bump(&mut self) -> Token {
        let tok = self.peek().clone();
        if !matches!(tok.kind, TokenKind::Eof) {
            self.pos += 1;
        }
        tok
    }

    fn span_of(&self, id: SId) -> Span {
        self.nodes[id.0 as usize].span
    }

    fn error_node(&mut self, code: &'static str, msg: impl Into<String>, span: Span) -> SId {
        let message = msg.into();
        let raw = self.slice(span).to_owned();
        self.diagnostics.push(Diagnostic {
            code,
            message,
            span,
            severity: DiagnosticSeverity::Error,
        });
        self.push(SNodeKind::Error(raw), span)
    }

    fn slice(&self, span: Span) -> &'a str {
        let start = (span.start as usize).min(self.src.len());
        let end = (span.end as usize).min(self.src.len()).max(start);
        &self.src[start..end]
    }

    fn parse_top(&mut self) -> SId {
        if matches!(self.peek().kind, TokenKind::Eof) {
            return self.error_node("EmptyInput", "expected an expression", Span::new(0, 0));
        }
        let expr = self.parse_expr(0);
        if !self.depth_exceeded && !matches!(self.peek().kind, TokenKind::Eof) {
            let start = self.peek().span.start;
            let end = self.src.len() as u32;
            let span = Span::new(start, end);
            let msg = if matches!(self.peek().kind, TokenKind::Ident(_))
                && matches!(
                    self.nodes[expr.0 as usize].kind,
                    SNodeKind::Ident(_) | SNodeKind::Const(_)
                ) {
                "unexpected identifier after identifier; use `*` for multiplication (e.g. `x * y`)"
                    .to_owned()
            } else {
                format!("unexpected trailing input `{}`", self.slice(span))
            };
            return self.error_node("TrailingTokens", msg, span);
        }
        expr
    }

    fn parse_expr(&mut self, min_bp: u8) -> SId {
        if self.depth >= MAX_PARSE_DEPTH || self.depth_exceeded {
            return self.hit_depth_limit();
        }
        self.depth += 1;
        let result = self.parse_expr_inner(min_bp);
        self.depth -= 1;
        result
    }

    fn hit_depth_limit(&mut self) -> SId {
        let span = self.peek().span;
        // Skip remaining tokens so outer loops terminate immediately without cascading errors.
        self.pos = self.tokens.len().saturating_sub(1);
        if self.depth_exceeded {
            self.push(SNodeKind::Error(String::new()), span)
        } else {
            self.depth_exceeded = true;
            self.error_node(
                "RecursionLimit",
                format!("expression nesting exceeds maximum depth of {MAX_PARSE_DEPTH}"),
                span,
            )
        }
    }

    fn parse_expr_inner(&mut self, min_bp: u8) -> SId {
        let mut lhs = self.parse_prefix();
        let mut seen_rel = false;

        loop {
            if self.depth_exceeded {
                break;
            }
            // 1. Postfix operators (`!`, `°`, Unicode superscripts `²`, `³`, `⁻²`)
            if BP_POSTFIX >= min_bp {
                match self.peek().kind {
                    TokenKind::Bang => {
                        let op = self.bump();
                        let span = self.span_of(lhs).merge(op.span);
                        lhs = self.push(SNodeKind::Factorial(lhs), span);
                        continue;
                    }
                    TokenKind::Degree => {
                        let op = self.bump();
                        let span = self.span_of(lhs).merge(op.span);
                        lhs = self.push(SNodeKind::Degree(lhs), span);
                        continue;
                    }
                    TokenKind::Superscript(_) => {
                        let op = self.bump();
                        let TokenKind::Superscript(raw_exp) = op.kind else {
                            unreachable!();
                        };
                        let exp_node = if let Some(digits) = raw_exp.strip_prefix('-') {
                            let inner = self.push(SNodeKind::IntLit(digits.to_owned()), op.span);
                            self.push(SNodeKind::Neg(inner), op.span)
                        } else {
                            self.push(SNodeKind::IntLit(raw_exp), op.span)
                        };
                        let span = self.span_of(lhs).merge(op.span);
                        lhs = self.push(SNodeKind::Pow(lhs, exp_node), span);
                        continue;
                    }
                    _ => {}
                }
            }

            // 2. Implicit multiplication (Contract §3):
            //    Triggers only on:
            //    - number followed by ident / `(` / `√` (`2x`, `2(x+1)`, `3sqrt(2)`, `2pi`, `2√2`)
            //    - `)` followed by `(` or ident or `√` (`(a)(b)`, `(a+1)x`, `(a)pi`)
            //    Does NOT trigger on ident followed by ident (`x y` is a syntax error with hint).
            if BP_MUL >= min_bp && self.can_implicit_mul(lhs) {
                let is_after_div = matches!(self.nodes[lhs.0 as usize].kind, SNodeKind::Div(_, _));
                let rhs = self.parse_expr(BP_MUL + 1);
                let span = self.span_of(lhs).merge(self.span_of(rhs));
                if is_after_div {
                    self.diagnostics.push(Diagnostic {
                        code: "AmbiguousImplicitMul",
                        message: "implicit multiplication after `/` binds left-to-right like `(a/b)*c`; write `1/(2x)` or `(1/2)*x` to be explicit".to_owned(),
                        span,
                        severity: DiagnosticSeverity::Warning,
                    });
                }
                lhs = self.push(SNodeKind::ImplicitMul(lhs, rhs), span);
                continue;
            }

            // 3. Explicit infix operators
            let (l_bp, r_bp, op_kind) = match self.peek().kind {
                TokenKind::Eq => (BP_REL, BP_REL + 1, InfixOp::Rel(RelOp::Eq)),
                TokenKind::Ne => (BP_REL, BP_REL + 1, InfixOp::Rel(RelOp::Ne)),
                TokenKind::Lt => (BP_REL, BP_REL + 1, InfixOp::Rel(RelOp::Lt)),
                TokenKind::Le => (BP_REL, BP_REL + 1, InfixOp::Rel(RelOp::Le)),
                TokenKind::Gt => (BP_REL, BP_REL + 1, InfixOp::Rel(RelOp::Gt)),
                TokenKind::Ge => (BP_REL, BP_REL + 1, InfixOp::Rel(RelOp::Ge)),
                TokenKind::Plus => (BP_ADD, BP_ADD + 1, InfixOp::Add),
                TokenKind::Minus => (BP_ADD, BP_ADD + 1, InfixOp::Sub),
                TokenKind::Star => (BP_MUL, BP_MUL + 1, InfixOp::Mul),
                TokenKind::Slash => (BP_MUL, BP_MUL + 1, InfixOp::Div),
                TokenKind::Caret => (BP_POW_L, BP_POW_R, InfixOp::Pow),
                _ => break,
            };

            if l_bp < min_bp {
                break;
            }

            if matches!(op_kind, InfixOp::Rel(_)) {
                if seen_rel {
                    let bad = self.bump();
                    return self.error_node(
                        "ChainedRelation",
                        "chained relations are not supported in Sprint 1; write a single relation",
                        bad.span,
                    );
                }
                seen_rel = true;
            }

            self.bump();
            // For `^`, allow unary `-`/`+` on the RHS (`2^-1` => `2^(-1)`).
            let rhs = if matches!(op_kind, InfixOp::Pow)
                && matches!(self.peek().kind, TokenKind::Minus | TokenKind::Plus)
            {
                self.parse_expr(BP_UNARY)
            } else {
                self.parse_expr(r_bp)
            };
            let span = self.span_of(lhs).merge(self.span_of(rhs));
            let kind = match op_kind {
                InfixOp::Add => SNodeKind::Add(lhs, rhs),
                InfixOp::Sub => SNodeKind::Sub(lhs, rhs),
                InfixOp::Mul => SNodeKind::Mul(lhs, rhs),
                InfixOp::Div => SNodeKind::Div(lhs, rhs),
                InfixOp::Pow => SNodeKind::Pow(lhs, rhs),
                InfixOp::Rel(op) => SNodeKind::Rel { op, lhs, rhs },
            };
            lhs = self.push(kind, span);
        }

        lhs
    }

    fn can_implicit_mul(&self, lhs: SId) -> bool {
        let rhs_ok = matches!(
            self.peek().kind,
            TokenKind::Ident(_) | TokenKind::LParen | TokenKind::LBracket | TokenKind::Sqrt
        );
        if !rhs_ok {
            return false;
        }
        // Check what `lhs` syntactically ends with.
        match &self.nodes[lhs.0 as usize].kind {
            // Number or `)` followed by ident / `(` / `√`: e.g. `2x`, `2(x+1)`, `(a)(b)`, `(a+1)x`.
            SNodeKind::IntLit(_) | SNodeKind::DecimalLit(_) | SNodeKind::Paren(_) => true,
            // Division ending in a number or paren: `1/2x` -> triggers with AmbiguousImplicitMul.
            SNodeKind::Div(_, den) => matches!(
                self.nodes[den.0 as usize].kind,
                SNodeKind::IntLit(_) | SNodeKind::DecimalLit(_) | SNodeKind::Paren(_)
            ),
            // Multiplication/Power/Degree/Factorial followed by `(`: e.g. `x^2(x+1)` or `2!(3)`.
            SNodeKind::Pow(_, _) | SNodeKind::Factorial(_) | SNodeKind::Degree(_) => {
                matches!(self.peek().kind, TokenKind::LParen)
            }
            _ => false,
        }
    }

    fn parse_prefix(&mut self) -> SId {
        let tok = self.peek().clone();
        match tok.kind {
            TokenKind::Int(s) => {
                self.bump();
                self.push(SNodeKind::IntLit(s), tok.span)
            }
            TokenKind::Decimal(s) => {
                self.bump();
                self.push(SNodeKind::DecimalLit(s), tok.span)
            }
            TokenKind::Ident(name) => {
                self.bump();
                // 1. Explicit parenthesized call `f(...)`
                if matches!(self.peek().kind, TokenKind::LParen)
                    && (!self.peek().had_whitespace || is_known_fn_name(&name))
                {
                    self.parse_call(name, tok.span)
                // 2. Natural prefix integral syntax: `integral cosx`, `integral cos(x)`, `int x^2`, `int cos(x) dx`
                } else if is_integral_keyword(&name) && self.can_start_prefix_expr() {
                    self.parse_prefix_integral(tok.span)
                // 3. Natural spaced unary function call: `cos x`, `sin 2x`, `ln x`, `sqrt x`
                } else if is_spaced_unary_fn(&name) && self.can_start_unary_arg() {
                    let arg = self.parse_expr(BP_MUL);
                    let span = tok.span.merge(self.span_of(arg));
                    if name.eq_ignore_ascii_case("sqrt") {
                        self.push(
                            SNodeKind::Sqrt {
                                index: None,
                                radicand: arg,
                            },
                            span,
                        )
                    } else {
                        self.push(
                            SNodeKind::Call {
                                name: name.to_ascii_lowercase(),
                                args: vec![arg],
                            },
                            span,
                        )
                    }
                // 4. Exact built-in constant (`pi`, `e`, `i`, `inf`, ...)
                } else if let Some(c) = constant_from_ident(&name) {
                    self.push(SNodeKind::Const(c), tok.span)
                // 5. Compact mathematical shorthand (`cosx`, `sinx`, `cos2x`, `sin3x`, `lnx`, `expx`, `sinhx`, `coshx`, ...)
                } else if let Some(shorthand) = self.try_parse_joined_fn_shorthand(&name, tok.span)
                {
                    shorthand
                } else {
                    self.push(SNodeKind::Ident(name), tok.span)
                }
            }
            TokenKind::Minus => {
                self.bump();
                let operand = self.parse_expr(BP_UNARY);
                let span = tok.span.merge(self.span_of(operand));
                self.push(SNodeKind::Neg(operand), span)
            }
            TokenKind::Plus => {
                self.bump();
                let operand = self.parse_expr(BP_UNARY);
                let span = tok.span.merge(self.span_of(operand));
                self.push(SNodeKind::Pos(operand), span)
            }
            TokenKind::Sqrt => {
                self.bump();
                // `√8`, `√(x+1)`, `√x^2` -> binds like unary/power atom.
                let rad = self.parse_expr(BP_POW_L);
                let span = tok.span.merge(self.span_of(rad));
                self.push(
                    SNodeKind::Sqrt {
                        index: None,
                        radicand: rad,
                    },
                    span,
                )
            }
            TokenKind::Str(s) => {
                self.bump();
                self.push(SNodeKind::StrLit(s), tok.span)
            }
            TokenKind::LBracket => self.parse_bracket_literal(),
            TokenKind::LParen => {
                let open = self.bump();
                if matches!(self.peek().kind, TokenKind::RParen) {
                    let close = self.bump();
                    let span = open.span.merge(close.span);
                    return self.error_node("EmptyParens", "empty parentheses `()`", span);
                }
                let inner = self.parse_expr(0);
                if matches!(self.peek().kind, TokenKind::RParen) {
                    let close = self.bump();
                    let span = open.span.merge(close.span);
                    self.push(SNodeKind::Paren(inner), span)
                } else if self.depth_exceeded {
                    self.push(SNodeKind::Error(String::new()), open.span)
                } else {
                    let end = self.peek().span.end;
                    let span = open.span.merge(Span::new(end, end));
                    self.error_node("UnclosedParen", "expected closing `)`", span)
                }
            }
            TokenKind::Unknown(ref s) => {
                self.bump();
                self.error_node(
                    "UnexpectedChar",
                    format!("unexpected character `{s}`"),
                    tok.span,
                )
            }
            TokenKind::Eof => self.error_node("UnexpectedEof", "unexpected end of input", tok.span),
            _ => {
                self.bump();
                let raw = self.slice(tok.span).to_owned();
                self.error_node(
                    "UnexpectedToken",
                    format!("expected expression, found `{raw}`"),
                    tok.span,
                )
            }
        }
    }

    fn parse_bracket_literal(&mut self) -> SId {
        let open = self.bump(); // `[`
        if matches!(self.peek().kind, TokenKind::RBracket) {
            let close = self.bump();
            let span = open.span.merge(close.span);
            return self.error_node("EmptyMatrix", "empty matrix/vector `[]`", span);
        }
        let mut elems = Vec::new();
        loop {
            elems.push(self.parse_expr(0));
            if matches!(self.peek().kind, TokenKind::ArgSep) {
                self.bump();
                if matches!(self.peek().kind, TokenKind::RBracket | TokenKind::Eof) {
                    let sp = self.peek().span;
                    elems.push(self.error_node(
                        "TrailingSeparator",
                        "expected element after separator",
                        sp,
                    ));
                    break;
                }
            } else {
                break;
            }
        }
        let close_span = if matches!(self.peek().kind, TokenKind::RBracket) {
            self.bump().span
        } else if self.depth_exceeded {
            return self.push(SNodeKind::Error(String::new()), open.span);
        } else {
            let end = self.peek().span.end;
            let span = open.span.merge(Span::new(end, end));
            return self.error_node("UnclosedBracket", "expected closing `]`", span);
        };
        let span = open.span.merge(close_span);

        // If every element is itself a single-row `[...]` literal, form a 2D matrix `[[...], [...]]`.
        let all_row_vecs = elems.iter().all(|&id| {
            matches!(
                &self.nodes[id.0 as usize].kind,
                SNodeKind::Matrix { rows } if rows.len() == 1
            )
        });
        if all_row_vecs {
            let mut rows = Vec::with_capacity(elems.len());
            for id in elems {
                if let SNodeKind::Matrix { rows: mut r } = self.nodes[id.0 as usize].kind.clone() {
                    rows.push(r.remove(0));
                }
            }
            self.push(SNodeKind::Matrix { rows }, span)
        } else {
            self.push(SNodeKind::Matrix { rows: vec![elems] }, span)
        }
    }

    fn parse_call(&mut self, name: String, name_span: Span) -> SId {
        let open = self.bump(); // `(`
        let mut args = Vec::new();
        let is_limit = name.eq_ignore_ascii_case("limit") || name.eq_ignore_ascii_case("lim");
        if !matches!(self.peek().kind, TokenKind::RParen | TokenKind::Eof) {
            loop {
                if is_limit && args.len() == 3 {
                    let dir_arg = match self.peek().kind.clone() {
                        TokenKind::Str(ref s)
                            if s == "+"
                                || s.eq_ignore_ascii_case("plus")
                                || s.eq_ignore_ascii_case("right") =>
                        {
                            let sp = self.bump().span;
                            Some(self.push(SNodeKind::Ident("plus".to_owned()), sp))
                        }
                        TokenKind::Str(ref s)
                            if s == "-"
                                || s == "\u{2212}"
                                || s.eq_ignore_ascii_case("minus")
                                || s.eq_ignore_ascii_case("left") =>
                        {
                            let sp = self.bump().span;
                            Some(self.push(SNodeKind::Ident("minus".to_owned()), sp))
                        }
                        TokenKind::Plus if matches!(self.peek_at(1).kind, TokenKind::RParen) => {
                            let sp = self.bump().span;
                            Some(self.push(SNodeKind::Ident("plus".to_owned()), sp))
                        }
                        TokenKind::Minus if matches!(self.peek_at(1).kind, TokenKind::RParen) => {
                            let sp = self.bump().span;
                            Some(self.push(SNodeKind::Ident("minus".to_owned()), sp))
                        }
                        _ => None,
                    };
                    if let Some(d) = dir_arg {
                        args.push(d);
                    } else {
                        args.push(self.parse_expr(0));
                    }
                } else {
                    args.push(self.parse_expr(0));
                }
                if matches!(self.peek().kind, TokenKind::ArgSep) {
                    self.bump();
                    if matches!(self.peek().kind, TokenKind::RParen | TokenKind::Eof) {
                        let sp = self.peek().span;
                        args.push(self.error_node(
                            "TrailingSeparator",
                            "expected argument after separator",
                            sp,
                        ));
                        break;
                    }
                } else {
                    break;
                }
            }
        }
        let end_span = if matches!(self.peek().kind, TokenKind::RParen) {
            self.bump().span
        } else if self.depth_exceeded {
            return self.push(SNodeKind::Error(String::new()), name_span);
        } else {
            let sp = self.peek().span;
            return self.error_node(
                "UnclosedCall",
                format!("expected closing `)` for `{name}(...)`"),
                open.span.merge(sp),
            );
        };
        let span = name_span.merge(end_span);

        if name.eq_ignore_ascii_case("sqrt") && args.len() == 1 {
            return self.push(
                SNodeKind::Sqrt {
                    index: None,
                    radicand: args[0],
                },
                span,
            );
        }

        // Prevent unused helper warning by keeping peek_at exercised only when needed.
        let _ = self.peek_at(0);
        self.push(SNodeKind::Call { name, args }, span)
    }

    fn can_start_prefix_expr(&self) -> bool {
        matches!(
            self.peek().kind,
            TokenKind::Int(_)
                | TokenKind::Decimal(_)
                | TokenKind::Ident(_)
                | TokenKind::LParen
                | TokenKind::Sqrt
                | TokenKind::Minus
                | TokenKind::Plus
        )
    }

    fn can_start_unary_arg(&self) -> bool {
        matches!(
            self.peek().kind,
            TokenKind::Int(_)
                | TokenKind::Decimal(_)
                | TokenKind::Ident(_)
                | TokenKind::Sqrt
                | TokenKind::Minus
                | TokenKind::Plus
        )
    }

    /// Parses natural prefix integral syntax: `integral cosx`, `integral cos(x) dx`, `int x^2`.
    fn parse_prefix_integral(&mut self, kw_span: Span) -> SId {
        let integrand = self.parse_expr(BP_REL + 1);
        let mut end_span = self.span_of(integrand);

        // Optional trailing differential `dx`, `dt`, `du`, `dθ`, etc.
        let mut explicit_var: Option<String> = None;
        if let TokenKind::Ident(ref tok_name) = self.peek().kind
            && let Some(rest) = tok_name.strip_prefix('d')
            && is_short_math_var(rest)
        {
            explicit_var = Some(rest.to_owned());
            end_span = self.bump().span;
        }

        let var_name = explicit_var.unwrap_or_else(|| self.infer_primary_var(integrand));
        let var_node = self.push(SNodeKind::Ident(var_name), end_span);
        let span = kw_span.merge(end_span);
        self.push(
            SNodeKind::Call {
                name: "integrate".to_owned(),
                args: vec![integrand, var_node],
            },
            span,
        )
    }

    fn infer_primary_var(&self, root: SId) -> String {
        let mut vars = Vec::new();
        let mut stack = vec![root];
        while let Some(id) = stack.pop() {
            match &self.nodes[id.0 as usize].kind {
                SNodeKind::Ident(name) => {
                    if !vars.contains(name) {
                        vars.push(name.clone());
                    }
                }
                SNodeKind::Paren(a)
                | SNodeKind::Neg(a)
                | SNodeKind::Pos(a)
                | SNodeKind::Factorial(a)
                | SNodeKind::Degree(a) => stack.push(*a),
                SNodeKind::Add(a, b)
                | SNodeKind::Sub(a, b)
                | SNodeKind::Mul(a, b)
                | SNodeKind::ImplicitMul(a, b)
                | SNodeKind::Div(a, b)
                | SNodeKind::Pow(a, b)
                | SNodeKind::Rel { lhs: a, rhs: b, .. } => {
                    stack.push(*a);
                    stack.push(*b);
                }
                SNodeKind::Sqrt { index, radicand } => {
                    if let Some(i) = index {
                        stack.push(*i);
                    }
                    stack.push(*radicand);
                }
                SNodeKind::Call { args, .. } => stack.extend(args.iter().copied()),
                SNodeKind::Matrix { rows } => {
                    for r in rows {
                        stack.extend(r.iter().copied());
                    }
                }
                SNodeKind::IntLit(_)
                | SNodeKind::DecimalLit(_)
                | SNodeKind::Const(_)
                | SNodeKind::StrLit(_)
                | SNodeKind::Error(_) => {}
            }
        }
        for pref in ["x", "t", "u", "theta", "θ", "y", "z"] {
            if vars.iter().any(|v| v == pref) {
                return pref.to_owned();
            }
        }
        vars.into_iter().next().unwrap_or_else(|| "x".to_owned())
    }

    /// Recognizes compact natural math shorthands like `cosx`, `sinx`, `cos2x`, `sin3x`, `lnx`,
    /// `expx`, `sinhx`, `coshx`, `tanhx`, `asinx`, `acosx`, `atanx` without breaking multi-letter
    /// builtin names (`sinh`, `cosh`, `tanh`, `log10`, etc.).
    fn try_parse_joined_fn_shorthand(&mut self, ident: &str, span: Span) -> Option<SId> {
        const PREFIXES: &[&str] = &[
            "arcsin", "arccos", "arctan", "sinh", "cosh", "tanh", "asin", "acos", "atan", "sqrt",
            "cbrt", "sin", "cos", "tan", "cot", "sec", "csc", "exp", "log", "ln",
        ];
        let lower = ident.to_ascii_lowercase();
        // Never split exact known function names (`sinh`, `cosh`, `tanh`, `log10`, `sqrt`, ...).
        if is_known_fn_name(&lower) {
            return None;
        }
        for &prefix in PREFIXES {
            let Some(rest) = ident
                .get(prefix.len()..)
                .filter(|_| lower.starts_with(prefix))
            else {
                continue;
            };
            if rest.is_empty() {
                continue;
            }
            // Split optional leading positive digits: e.g. `cos2x` -> `2`, `x`; `sin3theta` -> `3`, `theta`.
            let digit_end = rest.bytes().take_while(u8::is_ascii_digit).count();
            let (digits, tail) = rest.split_at(digit_end);
            if tail.is_empty() || !is_shorthand_var_or_const(tail) {
                continue;
            }
            let prefix_end = span.start.saturating_add(prefix.len() as u32);
            let digits_end = prefix_end.saturating_add(digits.len() as u32);
            let tail_span = Span::new(digits_end, span.end);
            let tail_node = if let Some(c) = constant_from_ident(tail) {
                self.push(SNodeKind::Const(c), tail_span)
            } else {
                self.push(SNodeKind::Ident(tail.to_owned()), tail_span)
            };
            let arg_node = if digits.is_empty() {
                tail_node
            } else {
                let num_span = Span::new(prefix_end, digits_end);
                let num_node = self.push(SNodeKind::IntLit(digits.to_owned()), num_span);
                self.push(
                    SNodeKind::ImplicitMul(num_node, tail_node),
                    num_span.merge(tail_span),
                )
            };
            return Some(if prefix == "sqrt" {
                self.push(
                    SNodeKind::Sqrt {
                        index: None,
                        radicand: arg_node,
                    },
                    span,
                )
            } else {
                self.push(
                    SNodeKind::Call {
                        name: prefix.to_owned(),
                        args: vec![arg_node],
                    },
                    span,
                )
            });
        }
        None
    }
}

fn is_integral_keyword(name: &str) -> bool {
    name.eq_ignore_ascii_case("integral") || name.eq_ignore_ascii_case("int")
}

fn is_spaced_unary_fn(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "sin"
            | "cos"
            | "tan"
            | "cot"
            | "sec"
            | "csc"
            | "asin"
            | "arcsin"
            | "acos"
            | "arccos"
            | "atan"
            | "arctan"
            | "sinh"
            | "cosh"
            | "tanh"
            | "exp"
            | "ln"
            | "log"
            | "log10"
            | "sqrt"
            | "cbrt"
            | "abs"
    )
}

fn is_short_math_var(s: &str) -> bool {
    matches!(
        s,
        "x" | "y" | "z" | "t" | "u" | "v" | "w" | "r" | "s" | "theta" | "θ" | "phi" | "φ"
    )
}

fn is_shorthand_var_or_const(s: &str) -> bool {
    matches!(
        s,
        "x" | "y"
            | "z"
            | "t"
            | "u"
            | "v"
            | "w"
            | "r"
            | "theta"
            | "θ"
            | "phi"
            | "φ"
            | "alpha"
            | "α"
            | "beta"
            | "β"
            | "pi"
            | "π"
    )
}

#[derive(Copy, Clone)]
enum InfixOp {
    Add,
    Sub,
    Mul,
    Div,
    Pow,
    Rel(RelOp),
}

fn constant_from_ident(name: &str) -> Option<Constant> {
    match name {
        "pi" | "PI" | "\u{03C0}" => Some(Constant::Pi),
        "e" => Some(Constant::E),
        "i" => Some(Constant::I),
        "inf" | "infinity" | "\u{221E}" => Some(Constant::Infinity),
        "gamma" => Some(Constant::EulerGamma),
        "undefined" => Some(Constant::Undefined),
        "true" => Some(Constant::True),
        "false" => Some(Constant::False),
        _ => None,
    }
}

fn is_known_fn_name(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "sqrt"
            | "cbrt"
            | "root"
            | "nthroot"
            | "abs"
            | "sin"
            | "cos"
            | "tan"
            | "cot"
            | "sec"
            | "csc"
            | "asin"
            | "arcsin"
            | "acos"
            | "arccos"
            | "atan"
            | "arctan"
            | "sinh"
            | "cosh"
            | "tanh"
            | "exp"
            | "ln"
            | "log"
            | "log10"
            | "factorial"
            | "comb"
            | "ncr"
            | "binomial"
            | "perm"
            | "npr"
            | "diff"
            | "integrate"
            | "int"
            | "limit"
            | "lim"
            | "expand"
            | "simplify"
            | "list"
            | "isprime"
            | "factor"
            | "gcd"
            | "lcm"
            | "egcd"
            | "modpow"
            | "modinv"
            | "totient"
            | "phi"
            | "divisors"
            | "crt"
            | "jacobi"
            | "det"
            | "inv"
            | "transpose"
            | "trans"
            | "trace"
            | "tr"
            | "rank"
            | "rref"
            | "eig"
            | "eigenvalues"
            | "nullspace"
            | "ker"
            | "kernel"
            | "lu"
            | "qr"
            | "svd"
            | "dot"
            | "cross"
            | "norm"
            | "matsolve"
            | "linsolve"
            | "convert"
            | "dsolve"
            | "rk45"
    )
}
