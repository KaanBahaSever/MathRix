#![forbid(unsafe_code)]

//! Pedagogical step-by-step trace data model and `en`/`tr` template localizer (ADR-0005,
//! ADR-0012).
//!
//! The symbolic engine emits language-neutral [`Template`] keys referencing flat quoted keys
//! under `[steps]` in `locales/en.toml` and `locales/tr.toml`. Presentation layers render
//! localized prose through [`Localizer::render`], passing an expression formatter closure so
//! `mathrix-steps` stays free of a `mathrix-syntax` dependency.

use std::collections::HashMap;

use mathrix_ir::ExprId;
use mathrix_proto::{LangDto, StepDto, StepLevelDto};
use smallvec::SmallVec;

const LOCALE_EN_TOML: &str = include_str!("../../../locales/en.toml");
const LOCALE_TR_TOML: &str = include_str!("../../../locales/tr.toml");

/// Stable public identifier for a symbolic rewrite or verification rule
/// (e.g., `"arith.fold_add"`, `"radical.extract_square"`).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct RuleId(pub &'static str);

impl RuleId {
    /// Returns the canonical string identifier.
    #[inline]
    pub const fn as_str(self) -> &'static str {
        self.0
    }
}

/// Classification of a step entry in a derivation trace.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum StepKind {
    /// Direct traceable rewrite rule application.
    Rewrite,
    /// High-level pedagogical strategy framing nested sub-steps.
    Strategy,
    /// Raw result produced by a heavy algorithmic oracle (e.g. FLINT).
    OracleResult,
    /// Cheap mathematical verification step (multiply back, substitute, differentiate).
    Verify,
    /// Domain or sign case split (e.g. `|x - 1| = 3` → `x >= 1` vs `x < 1`).
    CaseSplit,
}

/// Detail level attached to a [`Step`] (controls student vs. engineer folding).
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StepLevel {
    /// Most detailed: expands every elementary step.
    Student,
    /// Balanced textbook detail.
    Standard,
    /// Concise: hides trivial arithmetic steps.
    Engineer,
}

impl StepLevel {
    /// Returns `true` if a step tagged with `self` should be shown when the caller requested
    /// `requested_level`.
    ///
    /// - `Student` shows `Student`, `Standard`, and `Engineer`.
    /// - `Standard` shows `Standard` and `Engineer`.
    /// - `Engineer` shows only `Engineer`.
    #[inline]
    pub const fn visible_at(self, requested_level: Self) -> bool {
        (self as u8) >= (requested_level as u8)
    }

    /// Converts from protocol [`StepLevelDto`] (`None` maps to `Option::None`).
    pub const fn from_dto(dto: StepLevelDto) -> Option<Self> {
        match dto {
            StepLevelDto::None => None,
            StepLevelDto::Student => Some(Self::Student),
            StepLevelDto::Standard => Some(Self::Standard),
            StepLevelDto::Engineer => Some(Self::Engineer),
        }
    }

    /// Converts to protocol [`StepLevelDto`].
    pub const fn to_dto(self) -> StepLevelDto {
        match self {
            Self::Student => StepLevelDto::Student,
            Self::Standard => StepLevelDto::Standard,
            Self::Engineer => StepLevelDto::Engineer,
        }
    }
}

/// Child-index path locating the rewritten subexpression inside `Step::before`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct ExprPath(pub SmallVec<[u16; 8]>);

impl ExprPath {
    /// Root path (empty index sequence).
    pub fn root() -> Self {
        Self(SmallVec::new())
    }

    /// Returns a child path extended with `child_index`.
    pub fn push(&self, child_index: u16) -> Self {
        let mut next = self.0.clone();
        next.push(child_index);
        Self(next)
    }
}

/// Side assumption required for a rewrite step to remain mathematically valid.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Assume {
    /// Expression must be non-zero (`expr != 0`, e.g., `x^0 = 1`).
    NonZero(ExprId),
    /// Expression must be non-negative (`expr >= 0`, e.g., real square root).
    NonNegative(ExprId),
    /// Expression must be strictly positive (`expr > 0`).
    Positive(ExprId),
}

impl Assume {
    /// Formats this side assumption using `format_expr` for display / DTO export.
    pub fn format_with(&self, format_expr: &dyn Fn(ExprId) -> String) -> String {
        match self {
            Self::NonZero(id) => format!("{} != 0", format_expr(*id)),
            Self::NonNegative(id) => format!("{} >= 0", format_expr(*id)),
            Self::Positive(id) => format!("{} > 0", format_expr(*id)),
        }
    }
}

/// Positional argument substituted into `{0}`, `{1}`, ... placeholders of a [`Template`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TemplateArg {
    /// Expression rendered via the caller's formatter closure.
    Expr(ExprId),
    /// Exact integer value.
    Int(i64),
    /// Static text fragment (e.g. a counterexample point string).
    Text(String),
}

/// Language-neutral step explanation template referencing a `[steps]` locale key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Template {
    /// Flat key under `[steps]` in `locales/{en,tr}.toml` (defaults to the `RuleId` string).
    pub key: &'static str,
    /// Positional substitution arguments (`{0}`, `{1}`, ...).
    pub args: SmallVec<[TemplateArg; 4]>,
}

impl Template {
    /// Creates a template with no positional arguments.
    pub fn simple(key: &'static str) -> Self {
        Self {
            key,
            args: SmallVec::new(),
        }
    }

    /// Creates a template with a single expression argument (`{0}`).
    pub fn with_expr(key: &'static str, expr: ExprId) -> Self {
        let mut args = SmallVec::new();
        args.push(TemplateArg::Expr(expr));
        Self { key, args }
    }

    /// Creates a template with a single text argument (`{0}`).
    pub fn with_text(key: &'static str, text: impl Into<String>) -> Self {
        let mut args = SmallVec::new();
        args.push(TemplateArg::Text(text.into()));
        Self { key, args }
    }
}

/// A single recorded derivation or verification step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    /// Canonical rule identifier.
    pub rule: RuleId,
    /// Step category.
    pub kind: StepKind,
    /// Location of the rewritten subexpression inside `before`.
    pub path: ExprPath,
    /// Whole expression before applying the rule.
    pub before: ExprId,
    /// Whole expression after applying the rule.
    pub after: ExprId,
    /// Language-neutral explanation template.
    pub why: Template,
    /// Pedagogical detail level.
    pub level: StepLevel,
    /// Assumptions introduced by this step (e.g. `x != 0`).
    pub assumptions: SmallVec<[Assume; 2]>,
    /// Optional nested sub-steps (collapsed in engineer view).
    pub children: Vec<Step>,
}

/// Sink receiving steps emitted during rewriting.
pub trait StepSink {
    /// Returns `true` if steps are actively being collected.
    ///
    /// Callers check `enabled()` before building [`Template`] arguments so [`NoopSink`] stays
    /// zero-cost.
    fn enabled(&self) -> bool;

    /// Records a single [`Step`].
    fn record(&mut self, step: Step);
}

/// Zero-overhead sink used when step-by-step tracing is disabled.
#[derive(Copy, Clone, Debug, Default)]
pub struct NoopSink;

impl StepSink for NoopSink {
    #[inline]
    fn enabled(&self) -> bool {
        false
    }

    #[inline]
    fn record(&mut self, _step: Step) {}
}

/// Collecting sink storing steps up to a configured [`StepLevel`] filter.
#[derive(Clone, Debug)]
pub struct TraceSink {
    /// Recorded steps in emission order.
    pub steps: Vec<Step>,
    /// Minimum level to retain (default: [`StepLevel::Student`], retains everything).
    pub min_level: StepLevel,
}

impl Default for TraceSink {
    fn default() -> Self {
        Self::new(StepLevel::Student)
    }
}

impl TraceSink {
    /// Creates a collecting sink keeping steps visible at `min_level`.
    pub fn new(min_level: StepLevel) -> Self {
        Self {
            steps: Vec::new(),
            min_level,
        }
    }

    /// Converts collected steps into localized protocol [`StepDto`] values.
    pub fn to_dtos(
        &self,
        localizer: &Localizer,
        format_expr: &dyn Fn(ExprId) -> String,
    ) -> Vec<StepDto> {
        self.steps
            .iter()
            .filter(|s| s.level.visible_at(self.min_level))
            .map(|s| StepDto {
                rule: s.rule.0.to_owned(),
                level: s.level.to_dto(),
                before: format_expr(s.before),
                after: format_expr(s.after),
                why: localizer.render(&s.why, format_expr),
            })
            .collect()
    }

    /// Collects all unique formatted assumptions across recorded steps in deterministic order.
    pub fn formatted_assumptions(&self, format_expr: &dyn Fn(ExprId) -> String) -> Vec<String> {
        let mut out = Vec::new();
        for step in &self.steps {
            for a in &step.assumptions {
                let s = a.format_with(format_expr);
                if !out.contains(&s) {
                    out.push(s);
                }
            }
        }
        out
    }
}

impl StepSink for TraceSink {
    #[inline]
    fn enabled(&self) -> bool {
        true
    }

    fn record(&mut self, step: Step) {
        if step.level.visible_at(self.min_level) {
            self.steps.push(step);
        }
    }
}

/// Supported UI/step localization languages.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum Lang {
    /// English (`locales/en.toml`).
    #[default]
    En,
    /// Turkish (`locales/tr.toml`).
    Tr,
}

impl From<LangDto> for Lang {
    fn from(dto: LangDto) -> Self {
        match dto {
            LangDto::En => Self::En,
            LangDto::Tr => Self::Tr,
        }
    }
}

impl From<Lang> for LangDto {
    fn from(lang: Lang) -> Self {
        match lang {
            Lang::En => Self::En,
            Lang::Tr => Self::Tr,
        }
    }
}

/// Renders [`Template`] keys using the embedded `locales/{en,tr}.toml` `[steps]` tables.
#[derive(Clone, Debug)]
pub struct Localizer {
    lang: Lang,
    steps: HashMap<String, String>,
}

impl Localizer {
    /// Loads the embedded locale table for `lang`.
    pub fn load(lang: Lang) -> Self {
        let raw = match lang {
            Lang::En => LOCALE_EN_TOML,
            Lang::Tr => LOCALE_TR_TOML,
        };
        let parsed: toml::Value =
            toml::from_str(raw).expect("embedded MathRix locale TOML must be valid");
        let mut steps = HashMap::new();
        if let Some(table) = parsed.get("steps").and_then(toml::Value::as_table) {
            for (k, v) in table {
                if let Some(s) = v.as_str() {
                    steps.insert(k.clone(), s.to_owned());
                }
            }
        }
        Self { lang, steps }
    }

    /// Returns the active language.
    pub const fn lang(&self) -> Lang {
        self.lang
    }

    /// Looks up the raw template string for `key` under `[steps]`.
    pub fn raw_template(&self, key: &str) -> Option<&str> {
        self.steps.get(key).map(String::as_str)
    }

    /// Renders `template` by substituting `{0}`, `{1}`, ... using `format_expr` for expression
    /// arguments. Falls back to the raw key if a key is missing.
    pub fn render(&self, template: &Template, format_expr: &dyn Fn(ExprId) -> String) -> String {
        let Some(base) = self.steps.get(template.key) else {
            return template.key.to_owned();
        };
        let mut rendered = base.clone();
        for (idx, arg) in template.args.iter().enumerate() {
            let placeholder = format!("{{{idx}}}");
            let replacement = match arg {
                TemplateArg::Expr(id) => format_expr(*id),
                TemplateArg::Int(v) => v.to_string(),
                TemplateArg::Text(s) => s.clone(),
            };
            rendered = rendered.replace(&placeholder, &replacement);
        }
        rendered
    }
}

/// All 18 canonical Sprint 1 `RuleId`s that must have localized `[steps]` templates in every
/// bundled locale (Contract v1.1 §8.3).
pub const SPRINT1_RULE_IDS: &[RuleId] = &[
    RuleId("arith.fold_add"),
    RuleId("arith.fold_mul"),
    RuleId("arith.fold_pow"),
    RuleId("alg.combine_like_terms"),
    RuleId("alg.combine_like_bases"),
    RuleId("alg.pow_zero"),
    RuleId("alg.pow_one"),
    RuleId("alg.distribute"),
    RuleId("alg.binomial_expand"),
    RuleId("radical.extract_square"),
    RuleId("radical.extract_power"),
    RuleId("radical.rationalize"),
    RuleId("radical.denest"),
    RuleId("trig.exact_value"),
    RuleId("angle.degree_to_radian"),
    RuleId("verify.zero_by_simplification"),
    RuleId("verify.ball_excludes_zero"),
    RuleId("verify.counterexample_point"),
];

#[cfg(test)]
mod tests {
    use mathrix_ir::{Arena, SymbolTable};

    use super::*;

    #[test]
    fn all_18_sprint1_rule_ids_render_in_en_and_tr() {
        let mut arena = Arena::default();
        let mut syms = SymbolTable::new();
        let x = arena.sym(syms.intern("x")).unwrap();
        let fmt_expr = |id: ExprId| {
            if id == x {
                "x".to_owned()
            } else {
                "?".to_owned()
            }
        };

        for lang in [Lang::En, Lang::Tr] {
            let loc = Localizer::load(lang);
            for &rule in SPRINT1_RULE_IDS {
                assert!(
                    loc.raw_template(rule.as_str()).is_some(),
                    "missing [steps] key `{}` in locale {lang:?}",
                    rule.as_str()
                );
                let tmpl = match rule.as_str() {
                    "alg.pow_zero" => Template::with_expr(rule.as_str(), x),
                    "verify.counterexample_point" => Template::with_text(rule.as_str(), "x = 2"),
                    _ => Template::simple(rule.as_str()),
                };
                let rendered = loc.render(&tmpl, &fmt_expr);
                assert!(!rendered.is_empty());
                assert!(
                    !rendered.contains("{0}"),
                    "unsubstituted placeholder in `{}` ({lang:?}): {rendered}",
                    rule.as_str()
                );
            }
        }
    }

    #[test]
    fn step_level_filtering_and_noop_sink() {
        let mut arena = Arena::default();
        let a = arena.int(2i64).unwrap();
        let b = arena.int(4i64).unwrap();

        let mut noop = NoopSink;
        assert!(!noop.enabled());
        noop.record(Step {
            rule: RuleId("arith.fold_add"),
            kind: StepKind::Rewrite,
            path: ExprPath::root(),
            before: a,
            after: b,
            why: Template::simple("arith.fold_add"),
            level: StepLevel::Student,
            assumptions: SmallVec::new(),
            children: Vec::new(),
        });

        let mut eng_sink = TraceSink::new(StepLevel::Engineer);
        eng_sink.record(Step {
            rule: RuleId("arith.fold_add"),
            kind: StepKind::Rewrite,
            path: ExprPath::root(),
            before: a,
            after: b,
            why: Template::simple("arith.fold_add"),
            level: StepLevel::Student,
            assumptions: SmallVec::new(),
            children: Vec::new(),
        });
        assert!(eng_sink.steps.is_empty());

        eng_sink.record(Step {
            rule: RuleId("radical.denest"),
            kind: StepKind::Rewrite,
            path: ExprPath::root(),
            before: a,
            after: b,
            why: Template::simple("radical.denest"),
            level: StepLevel::Engineer,
            assumptions: SmallVec::new(),
            children: Vec::new(),
        });
        assert_eq!(eng_sink.steps.len(), 1);
    }

    #[test]
    fn all_locale_step_keys_match_and_have_no_unresolved_placeholders() {
        let en = Localizer::load(Lang::En);
        let tr = Localizer::load(Lang::Tr);
        assert_eq!(
            en.steps.len(),
            tr.steps.len(),
            "en.toml and tr.toml [steps] key counts diverged"
        );

        let mut arena = Arena::default();
        let mut syms = SymbolTable::new();
        let x = arena.sym(syms.intern("x")).unwrap();
        let fmt_expr = |id: ExprId| {
            if id == x {
                "x".to_owned()
            } else {
                "?".to_owned()
            }
        };

        for key in en.steps.keys() {
            assert!(
                tr.raw_template(key).is_some(),
                "key `{key}` exists in en.toml but missing in tr.toml"
            );
            for loc in [&en, &tr] {
                let raw = loc.raw_template(key).unwrap();
                assert!(!raw.trim().is_empty(), "empty template for `{key}`");
                // Substitute `{0}` if the template expects a positional argument.
                let rendered = if raw.contains("{0}") {
                    raw.replace("{0}", &fmt_expr(x))
                } else {
                    raw.to_owned()
                };
                assert!(
                    !rendered.contains('{') && !rendered.contains('}'),
                    "unresolved placeholder in `{key}` ({:?}): {rendered}",
                    loc.lang()
                );
            }
        }
    }
}
