use mathrix_ir::Span;
use unicode_ident::{is_xid_continue, is_xid_start};

/// Decimal separator mode for parsing linear mathematical expressions (ADR-0008).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum DecimalMark {
    /// `.` is the decimal mark and `,` separates function arguments.
    /// Mandatory for Code Mode, CLI, MCP, and `.mathrix` worksheets.
    #[default]
    Dot,
    /// `,` is the decimal mark and `;` separates function arguments (GUI linear input only).
    Comma,
}

impl DecimalMark {
    /// Returns the decimal mark character (`'.'` or `','`).
    #[inline]
    pub const fn char(self) -> char {
        match self {
            Self::Dot => '.',
            Self::Comma => ',',
        }
    }
}

/// Configuration passed to [`crate::parse`].
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct ParseConfig {
    /// Decimal separator convention (`Dot` by default).
    pub decimal: DecimalMark,
}

/// Lexer token kind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum TokenKind {
    /// Integer digits (`"42"`).
    Int(String),
    /// Decimal / scientific literal canonicalized to `.` (`"1.5e-3"`).
    Decimal(String),
    /// Identifier (`"x"`, `"sin"`, `"x_1"`, `"α"`).
    Ident(String),
    /// Short quoted string literal (e.g. `"+"` or `"-"` for one-sided limits).
    Str(String),
    /// `+`
    Plus,
    /// `-` or `−` (U+2212)
    Minus,
    /// `*`, `·`, `×`
    Star,
    /// `/`, `÷`
    Slash,
    /// `^`
    Caret,
    /// `!`
    Bang,
    /// `°`
    Degree,
    /// Unicode superscript integer exponent (`²`, `³`, `⁻²`, etc.) normalized to ASCII digits.
    Superscript(String),
    /// `√`
    Sqrt,
    /// `(`
    LParen,
    /// `)`
    RParen,
    /// `[`
    LBracket,
    /// `]`
    RBracket,
    /// Argument separator (`,` in `Dot` mode, `;` in `Comma` mode).
    ArgSep,
    /// `=` or `==`
    Eq,
    /// `!=` or `≠`
    Ne,
    /// `<`
    Lt,
    /// `<=` or `≤`
    Le,
    /// `>`
    Gt,
    /// `>=` or `≥`
    Ge,
    /// Unrecognized character fragment (recovered into an Error node, never panics).
    Unknown(String),
    /// End of input.
    Eof,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Token {
    pub(crate) kind: TokenKind,
    pub(crate) span: Span,
    /// Whether whitespace occurred immediately before this token (used to distinguish `2x` vs
    /// `x y` and `f(x)` vs `f (x)`).
    pub(crate) had_whitespace: bool,
}

pub(crate) fn lex(src: &str, cfg: ParseConfig) -> Vec<Token> {
    let bytes = src.as_bytes();
    let len = src.len();
    let mut i = 0usize;
    let mut out = Vec::new();

    while i < len {
        let ws_start = i;
        while i < len {
            let ch = src[i..].chars().next().expect("i < len");
            if ch.is_whitespace() {
                i += ch.len_utf8();
            } else {
                break;
            }
        }
        let had_whitespace = i > ws_start;
        if i >= len {
            break;
        }

        let start = i;
        let ch = src[i..].chars().next().expect("i < len");

        // Numbers: starts with ASCII digit, or leading decimal mark followed by ASCII digit.
        let dec_char = cfg.decimal.char();
        let starts_leading_dec =
            ch == dec_char && i + ch.len_utf8() < len && bytes[i + ch.len_utf8()].is_ascii_digit();

        if ch.is_ascii_digit() || starts_leading_dec {
            let (kind, end) = lex_number(src, start, dec_char);
            out.push(Token {
                kind,
                span: Span::new(start as u32, end as u32),
                had_whitespace,
            });
            i = end;
            continue;
        }

        // Unicode superscript exponents: `²`, `³`, `⁻²`, `¹⁰`, etc.
        if let Some((sup, end)) = lex_superscript(src, start) {
            out.push(Token {
                kind: TokenKind::Superscript(sup),
                span: Span::new(start as u32, end as u32),
                had_whitespace,
            });
            i = end;
            continue;
        }

        // Short quoted string literals (e.g. `"+"` / `"-"` in `limit(1/x, x, 0, "+")`).
        if ch == '"' {
            i += 1;
            let content_start = i;
            let mut closed = false;
            while i < len {
                let c = src[i..].chars().next().expect("i < len");
                if c == '"' {
                    let content = src[content_start..i].to_owned();
                    i += 1;
                    out.push(Token {
                        kind: TokenKind::Str(content),
                        span: Span::new(start as u32, i as u32),
                        had_whitespace,
                    });
                    closed = true;
                    break;
                }
                i += c.len_utf8();
            }
            if !closed {
                out.push(Token {
                    kind: TokenKind::Unknown(src[start..i].to_owned()),
                    span: Span::new(start as u32, i as u32),
                    had_whitespace,
                });
            }
            continue;
        }

        // Fillable 2D template placeholder slot `□` (U+25A1) lexes as a standalone identifier
        // so templates like `(□)/(□)`, `sqrt(□)`, and `comb(□, □)` parse cleanly for live 2D preview.
        if ch == '\u{25A1}' {
            i += ch.len_utf8();
            out.push(Token {
                kind: TokenKind::Ident("\u{25A1}".to_owned()),
                span: Span::new(start as u32, i as u32),
                had_whitespace,
            });
            continue;
        }

        // Identifiers (Unicode XID start, including Greek letters; allows `_`, digit/subscript
        // continuation, and trailing derivative prime marks `'` / `′` like `y'`, `y''`).
        if ch == '_' || is_xid_start(ch) {
            i += ch.len_utf8();
            while i < len {
                let c = src[i..].chars().next().expect("i < len");
                if c == '_' || is_xid_continue(c) {
                    i += c.len_utf8();
                } else {
                    break;
                }
            }
            let mut ident = src[start..i].to_owned();
            while i < len {
                let c = src[i..].chars().next().expect("i < len");
                if c == '\'' || c == '\u{2032}' {
                    ident.push('\'');
                    i += c.len_utf8();
                } else {
                    break;
                }
            }
            out.push(Token {
                kind: TokenKind::Ident(ident),
                span: Span::new(start as u32, i as u32),
                had_whitespace,
            });
            continue;
        }

        // Multi-character & single-character operators/punctuation.
        let rest = &src[i..];
        let (kind, advance) = if rest.starts_with("==") {
            (TokenKind::Eq, 2)
        } else if rest.starts_with("!=") {
            (TokenKind::Ne, 2)
        } else if rest.starts_with("<=") {
            (TokenKind::Le, 2)
        } else if rest.starts_with(">=") {
            (TokenKind::Ge, 2)
        } else {
            let adv = ch.len_utf8();
            let k = match ch {
                '+' => TokenKind::Plus,
                '-' | '\u{2212}' => TokenKind::Minus,
                '*' | '\u{00B7}' | '\u{00D7}' => TokenKind::Star,
                '/' | '\u{00F7}' => TokenKind::Slash,
                '^' => TokenKind::Caret,
                '!' => TokenKind::Bang,
                '\u{00B0}' => TokenKind::Degree,
                '\u{221A}' => TokenKind::Sqrt,
                '(' => TokenKind::LParen,
                ')' => TokenKind::RParen,
                '[' => TokenKind::LBracket,
                ']' => TokenKind::RBracket,
                '=' => TokenKind::Eq,
                '\u{2260}' => TokenKind::Ne,
                '<' => TokenKind::Lt,
                '\u{2264}' => TokenKind::Le,
                '>' => TokenKind::Gt,
                '\u{2265}' => TokenKind::Ge,
                '\u{221E}' => TokenKind::Ident("inf".to_owned()),
                ',' if cfg.decimal == DecimalMark::Dot => TokenKind::ArgSep,
                ';' if cfg.decimal == DecimalMark::Comma => TokenKind::ArgSep,
                _ => TokenKind::Unknown(ch.to_string()),
            };
            (k, adv)
        };
        i += advance;
        out.push(Token {
            kind,
            span: Span::new(start as u32, i as u32),
            had_whitespace,
        });
    }

    out.push(Token {
        kind: TokenKind::Eof,
        span: Span::new(len as u32, len as u32),
        had_whitespace: false,
    });
    out
}

fn lex_number(src: &str, start: usize, dec_char: char) -> (TokenKind, usize) {
    let bytes = src.as_bytes();
    let len = src.len();
    let mut i = start;
    let mut canonical = String::new();
    let mut is_decimal = false;

    while i < len && bytes[i].is_ascii_digit() {
        canonical.push(bytes[i] as char);
        i += 1;
    }

    // Decimal fraction part: consume dec_char if followed by a digit (or if integer part exists
    // and next char is dec_char followed by digit; avoid eating trailing comma in ambiguous spots).
    if i < len {
        let ch = src[i..].chars().next().expect("i < len");
        if ch == dec_char {
            let after_dec = i + ch.len_utf8();
            if after_dec < len && bytes[after_dec].is_ascii_digit() {
                is_decimal = true;
                if canonical.is_empty() {
                    canonical.push('0');
                }
                canonical.push('.');
                i = after_dec;
                while i < len && bytes[i].is_ascii_digit() {
                    canonical.push(bytes[i] as char);
                    i += 1;
                }
            }
        }
    }

    // Optional scientific exponent `e[+-]?digits` or `E[+-]?digits` — only consume if actually
    // followed by optional sign + at least one ASCII digit (so `2e` remains implicit mul `2 * e`!).
    if i < len && (bytes[i] == b'e' || bytes[i] == b'E') {
        let mut j = i + 1;
        if j < len && (bytes[j] == b'+' || bytes[j] == b'-') {
            j += 1;
        }
        if j < len && bytes[j].is_ascii_digit() {
            is_decimal = true;
            canonical.push('e');
            if bytes[i + 1] == b'+' || bytes[i + 1] == b'-' {
                canonical.push(bytes[i + 1] as char);
            }
            while j < len && bytes[j].is_ascii_digit() {
                canonical.push(bytes[j] as char);
                j += 1;
            }
            i = j;
        }
    }

    if is_decimal {
        (TokenKind::Decimal(canonical), i)
    } else {
        (TokenKind::Int(canonical), i)
    }
}

fn superscript_digit(ch: char) -> Option<char> {
    match ch {
        '\u{2070}' => Some('0'),
        '\u{00B9}' => Some('1'),
        '\u{00B2}' => Some('2'),
        '\u{00B3}' => Some('3'),
        '\u{2074}' => Some('4'),
        '\u{2075}' => Some('5'),
        '\u{2076}' => Some('6'),
        '\u{2077}' => Some('7'),
        '\u{2078}' => Some('8'),
        '\u{2079}' => Some('9'),
        _ => None,
    }
}

fn lex_superscript(src: &str, start: usize) -> Option<(String, usize)> {
    let mut i = start;
    let mut out = String::new();
    let first = src[i..].chars().next()?;
    if first == '\u{207B}' {
        // Leading superscript minus `⁻` must be followed by at least one superscript digit.
        let after_minus = i + first.len_utf8();
        let next = src[after_minus..].chars().next()?;
        superscript_digit(next)?;
        out.push('-');
        i = after_minus;
    } else if superscript_digit(first).is_none() {
        return None;
    }

    while i < src.len() {
        let ch = src[i..].chars().next().expect("i < len");
        if let Some(d) = superscript_digit(ch) {
            out.push(d);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    Some((out, i))
}
