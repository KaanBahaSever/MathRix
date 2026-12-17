#![forbid(unsafe_code)]

//! Cooperative, budget-bounded symbolic rewrite framework for MathRix (ADR-0005, ADR-0006).
//!
//! Every rule attempt ticks [`RewriteCtx::tick`], enforcing the step attempt budget on every tick
//! and checking [`CancelToken`] plus wall-clock deadline every 1,024 ticks (Sprint 1 Contract §5).
//! Drivers [`bottom_up`] and [`fixpoint`] guarantee termination and record whole-expression
//! [`Step`] traces with exact [`ExprPath`] locations when a [`StepSink`] is enabled.

use std::fmt;
use std::time::Instant;

use mathrix_ir::{Arena, Budget, CancelToken, EvalContext, ExprId, Interrupted, Node, SymbolTable};
use mathrix_steps::{Assume, ExprPath, RuleId, Step, StepKind, StepLevel, StepSink, Template};
use smallvec::SmallVec;

/// Mask for periodic cooperative cancellation / deadline checks (every 1,024 rule attempts).
const CANCEL_CHECK_MASK: u64 = 1023;

/// Mutable execution state threaded through rule matching and rewriting.
pub struct RewriteCtx<'a> {
    /// Per-job expression arena.
    pub arena: &'a mut Arena,
    /// Per-session symbol table and assumptions.
    pub syms: &'a SymbolTable,
    /// Active evaluation context (angle mode, domain, digits).
    pub ctx: &'a EvalContext,
    /// Step and wall-clock budget.
    pub budget: &'a Budget,
    /// Cooperative cancellation handle.
    pub cancel: &'a CancelToken,
    /// Step recorder (`NoopSink` or `TraceSink`).
    pub sink: &'a mut dyn StepSink,
    steps_used: u64,
    assumptions_collected: Vec<Assume>,
}

impl fmt::Debug for RewriteCtx<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RewriteCtx")
            .field("steps_used", &self.steps_used)
            .field("max_steps", &self.budget.max_steps)
            .field("sink_enabled", &self.sink.enabled())
            .finish_non_exhaustive()
    }
}

impl<'a> RewriteCtx<'a> {
    /// Creates a new rewrite context.
    pub fn new(
        arena: &'a mut Arena,
        syms: &'a SymbolTable,
        ctx: &'a EvalContext,
        budget: &'a Budget,
        cancel: &'a CancelToken,
        sink: &'a mut dyn StepSink,
    ) -> Self {
        Self {
            arena,
            syms,
            ctx,
            budget,
            cancel,
            sink,
            steps_used: 0,
            assumptions_collected: Vec::new(),
        }
    }

    /// Number of rule attempt ticks consumed so far.
    #[inline]
    pub const fn steps_used(&self) -> u64 {
        self.steps_used
    }

    /// Side assumptions accumulated during this rewrite session (even when step tracing is off).
    pub fn assumptions(&self) -> &[Assume] {
        &self.assumptions_collected
    }

    /// Records a side assumption (deduplicated).
    pub fn record_assumption(&mut self, assume: Assume) {
        if !self.assumptions_collected.contains(&assume) {
            self.assumptions_collected.push(assume);
        }
    }

    /// Consumes one rule attempt tick.
    ///
    /// Checks `max_steps` on every tick and checks `cancel` + `deadline` every 1,024 ticks
    /// (plus immediately on the very first tick `steps_used == 1` so an already-cancelled token
    /// exits without wasting 1,024 attempts).
    #[inline]
    pub fn tick(&mut self) -> Result<(), Interrupted> {
        self.steps_used = self.steps_used.saturating_add(1);
        if self.steps_used > self.budget.max_steps {
            return Err(Interrupted::BudgetExceeded);
        }
        if self.steps_used == 1 || (self.steps_used & CANCEL_CHECK_MASK) == 0 {
            self.check_now()?;
        }
        Ok(())
    }

    /// Immediately checks cancellation token and wall-clock deadline.
    #[inline]
    pub fn check_now(&self) -> Result<(), Interrupted> {
        if self.cancel.is_cancelled() {
            return Err(Interrupted::Cancelled);
        }
        if let Some(deadline) = self.budget.deadline
            && Instant::now() >= deadline
        {
            return Err(Interrupted::Timeout);
        }
        Ok(())
    }
}

/// Outcome returned when a [`Rule`] fires on a node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rewrite {
    /// Replacement expression in the same arena.
    pub after: ExprId,
    /// Language-neutral explanation template.
    pub why: Template,
    /// Any side assumptions introduced by this rewrite.
    pub assumptions: SmallVec<[Assume; 2]>,
}

impl Rewrite {
    /// Convenience constructor for a simple rewrite with no extra assumptions.
    pub fn simple(after: ExprId, key: &'static str) -> Self {
        Self {
            after,
            why: Template::simple(key),
            assumptions: SmallVec::new(),
        }
    }
}

/// Single symbolic rewrite rule.
pub trait Rule: Send + Sync {
    /// Stable rule identifier (e.g. `"arith.fold_add"`).
    fn id(&self) -> RuleId;

    /// Pedagogical detail level of this rule.
    fn level(&self) -> StepLevel;

    /// Attempts to rewrite `e` at its root. Returns `Ok(None)` if the rule does not apply.
    fn apply(&self, cx: &mut RewriteCtx<'_>, e: ExprId) -> Result<Option<Rewrite>, Interrupted>;
}

/// Applies `rules` once in bottom-up post-order traversal over `e`.
///
/// Whenever a rule fires on a subexpression at `path`, if the step sink is enabled, a [`Step`] is
/// recorded with `before` and `after` referring to the **whole** root expression and `path`
/// locating the rewritten subterm (Contract §5).
pub fn bottom_up(
    cx: &mut RewriteCtx<'_>,
    e: ExprId,
    rules: &[&dyn Rule],
) -> Result<ExprId, Interrupted> {
    let mut root = e;
    let mut path = ExprPath::root();
    bottom_up_rec(cx, &mut root, e, &mut path, rules)?;
    Ok(root)
}

fn bottom_up_rec(
    cx: &mut RewriteCtx<'_>,
    root: &mut ExprId,
    current: ExprId,
    path: &mut ExprPath,
    rules: &[&dyn Rule],
) -> Result<ExprId, Interrupted> {
    cx.tick()?;

    // 1. Rewrite children first (post-order).
    let mut node = match cx.arena.get(current).clone() {
        Node::Integer(_)
        | Node::Rational(_)
        | Node::Symbol(_)
        | Node::Constant(_)
        | Node::Str(_) => current,
        Node::Matrix {
            rows,
            cols,
            entries,
        } => {
            let mut changed = false;
            let mut next = Vec::with_capacity(entries.len());
            for (idx, &entry) in entries.iter().enumerate() {
                path.0.push(idx as u16);
                let new_entry = bottom_up_rec(cx, root, entry, path, rules)?;
                path.0.pop();
                if new_entry != entry {
                    changed = true;
                }
                next.push(new_entry);
            }
            if changed {
                let rebuilt = cx.arena.matrix(rows, cols, next)?;
                *root = replace_at_path(cx.arena, *root, &path.0, rebuilt)?;
                rebuilt
            } else {
                current
            }
        }
        Node::Add(xs) => {
            let mut changed = false;
            let mut next = Vec::with_capacity(xs.len());
            for (idx, &child) in xs.iter().enumerate() {
                path.0.push(idx as u16);
                let new_child = bottom_up_rec(cx, root, child, path, rules)?;
                path.0.pop();
                if new_child != child {
                    changed = true;
                }
                next.push(new_child);
            }
            if changed {
                let rebuilt = cx.arena.add(next)?;
                *root = replace_at_path(cx.arena, *root, &path.0, rebuilt)?;
                rebuilt
            } else {
                current
            }
        }
        Node::Mul(xs) => {
            let mut changed = false;
            let mut next = Vec::with_capacity(xs.len());
            for (idx, &child) in xs.iter().enumerate() {
                path.0.push(idx as u16);
                let new_child = bottom_up_rec(cx, root, child, path, rules)?;
                path.0.pop();
                if new_child != child {
                    changed = true;
                }
                next.push(new_child);
            }
            if changed {
                let rebuilt = cx.arena.mul(next)?;
                *root = replace_at_path(cx.arena, *root, &path.0, rebuilt)?;
                rebuilt
            } else {
                current
            }
        }
        Node::Pow(base, exp) => {
            path.0.push(0);
            let nb = bottom_up_rec(cx, root, base, path, rules)?;
            path.0.pop();
            path.0.push(1);
            let ne = bottom_up_rec(cx, root, exp, path, rules)?;
            path.0.pop();
            if nb != base || ne != exp {
                let rebuilt = cx.arena.pow(nb, ne)?;
                *root = replace_at_path(cx.arena, *root, &path.0, rebuilt)?;
                rebuilt
            } else {
                current
            }
        }
        Node::Apply(func, args) => {
            let mut changed = false;
            let mut next = Vec::with_capacity(args.len());
            for (idx, &arg) in args.iter().enumerate() {
                path.0.push(idx as u16);
                let new_arg = bottom_up_rec(cx, root, arg, path, rules)?;
                path.0.pop();
                if new_arg != arg {
                    changed = true;
                }
                next.push(new_arg);
            }
            if changed {
                let rebuilt = cx
                    .arena
                    .intern(Node::Apply(func, next.into_boxed_slice()))?;
                *root = replace_at_path(cx.arena, *root, &path.0, rebuilt)?;
                rebuilt
            } else {
                current
            }
        }
        Node::Rel(op, lhs, rhs) => {
            path.0.push(0);
            let nl = bottom_up_rec(cx, root, lhs, path, rules)?;
            path.0.pop();
            path.0.push(1);
            let nr = bottom_up_rec(cx, root, rhs, path, rules)?;
            path.0.pop();
            if nl != lhs || nr != rhs {
                let rebuilt = cx.arena.rel(op, nl, nr)?;
                *root = replace_at_path(cx.arena, *root, &path.0, rebuilt)?;
                rebuilt
            } else {
                current
            }
        }
    };

    // 2. Apply rules at `node` (first matching rule in each pass; try remaining rules on the
    //    updated node in order).
    for &rule in rules {
        cx.tick()?;
        if let Some(rw) = rule.apply(cx, node)?
            && rw.after != node
        {
            for a in &rw.assumptions {
                cx.record_assumption(a.clone());
            }
            let before_root = *root;
            let after_root = replace_at_path(cx.arena, before_root, &path.0, rw.after)?;
            *root = after_root;
            if cx.sink.enabled() && before_root != after_root {
                cx.sink.record(Step {
                    rule: rule.id(),
                    kind: StepKind::Rewrite,
                    path: path.clone(),
                    before: before_root,
                    after: after_root,
                    why: rw.why,
                    level: rule.level(),
                    assumptions: rw.assumptions,
                    children: Vec::new(),
                });
            }
            node = rw.after;
        }
    }

    Ok(node)
}

/// Repeatedly runs [`bottom_up`] until a fixpoint is reached (`next == current`) or `max_rounds`
/// is exhausted.
///
/// If the expression still changes after `max_rounds` rounds, returns
/// [`Interrupted::BudgetExceeded`] — guaranteeing termination on cyclic rules (Contract §5).
pub fn fixpoint(
    cx: &mut RewriteCtx<'_>,
    e: ExprId,
    rules: &[&dyn Rule],
    max_rounds: u32,
) -> Result<ExprId, Interrupted> {
    let mut cur = e;
    for _ in 0..max_rounds {
        cx.check_now()?;
        let next = bottom_up(cx, cur, rules)?;
        if next == cur {
            return Ok(cur);
        }
        cur = next;
    }
    Err(Interrupted::BudgetExceeded)
}

/// Rebuilds the root expression replacing the subexpression at `path` with `replacement`.
///
/// If `path` becomes stale (e.g. an inner SNF flatten changed arity during child traversal),
/// gracefully falls back to returning `root` unchanged rather than panicking.
fn replace_at_path(
    arena: &mut Arena,
    root: ExprId,
    path: &[u16],
    replacement: ExprId,
) -> Result<ExprId, Interrupted> {
    let Some((&idx, rest)) = path.split_first() else {
        return Ok(replacement);
    };
    let i = idx as usize;
    match arena.get(root).clone() {
        Node::Add(xs) => {
            if i >= xs.len() {
                return Ok(root);
            }
            let updated = replace_at_path(arena, xs[i], rest, replacement)?;
            let mut next = xs.to_vec();
            next[i] = updated;
            arena.add(next)
        }
        Node::Mul(xs) => {
            if i >= xs.len() {
                return Ok(root);
            }
            let updated = replace_at_path(arena, xs[i], rest, replacement)?;
            let mut next = xs.to_vec();
            next[i] = updated;
            arena.mul(next)
        }
        Node::Pow(base, exp) => match i {
            0 => {
                let nb = replace_at_path(arena, base, rest, replacement)?;
                arena.pow(nb, exp)
            }
            1 => {
                let ne = replace_at_path(arena, exp, rest, replacement)?;
                arena.pow(base, ne)
            }
            _ => Ok(root),
        },
        Node::Apply(func, args) => {
            if i >= args.len() {
                return Ok(root);
            }
            let updated = replace_at_path(arena, args[i], rest, replacement)?;
            let mut next = args.to_vec();
            next[i] = updated;
            arena.intern(Node::Apply(func, next.into_boxed_slice()))
        }
        Node::Rel(op, lhs, rhs) => match i {
            0 => {
                let nl = replace_at_path(arena, lhs, rest, replacement)?;
                arena.rel(op, nl, rhs)
            }
            1 => {
                let nr = replace_at_path(arena, rhs, rest, replacement)?;
                arena.rel(op, lhs, nr)
            }
            _ => Ok(root),
        },
        Node::Matrix {
            rows,
            cols,
            entries,
        } => {
            if i >= entries.len() {
                return Ok(root);
            }
            let updated = replace_at_path(arena, entries[i], rest, replacement)?;
            let mut next = entries.to_vec();
            next[i] = updated;
            arena.matrix(rows, cols, next)
        }
        Node::Integer(_)
        | Node::Rational(_)
        | Node::Symbol(_)
        | Node::Constant(_)
        | Node::Str(_) => Ok(root),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use mathrix_ir::{Arena, Budget, CancelToken, EvalContext, SymbolTable};
    use mathrix_steps::{NoopSink, TraceSink};

    use super::*;

    /// Deliberately cyclic rule (`1 -> 2`, `2 -> 1`) to verify fixpoint non-termination guards.
    struct ToggleOneTwo;

    impl Rule for ToggleOneTwo {
        fn id(&self) -> RuleId {
            RuleId("test.toggle")
        }
        fn level(&self) -> StepLevel {
            StepLevel::Student
        }
        fn apply(
            &self,
            cx: &mut RewriteCtx<'_>,
            e: ExprId,
        ) -> Result<Option<Rewrite>, Interrupted> {
            match cx.arena.get(e) {
                Node::Integer(i) if *i == 1i64 => {
                    let two = cx.arena.int(2i64)?;
                    Ok(Some(Rewrite::simple(two, "arith.fold_add")))
                }
                Node::Integer(i) if *i == 2i64 => {
                    let one = cx.arena.int(1i64)?;
                    Ok(Some(Rewrite::simple(one, "arith.fold_add")))
                }
                _ => Ok(None),
            }
        }
    }

    #[test]
    fn cyclic_rule_hits_budget_exceeded_instead_of_hanging() {
        let mut arena = Arena::default();
        let syms = SymbolTable::new();
        let ctx = EvalContext::default();
        let budget = Budget::default();
        let cancel = CancelToken::new();
        let mut sink = NoopSink;
        let one = arena.int(1i64).unwrap();

        let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
        let err = fixpoint(&mut rcx, one, &[&ToggleOneTwo], 16).unwrap_err();
        assert_eq!(err, Interrupted::BudgetExceeded);
    }

    #[test]
    fn cancelled_token_stops_immediately() {
        let mut arena = Arena::default();
        let syms = SymbolTable::new();
        let ctx = EvalContext::default();
        let budget = Budget::default();
        let cancel = CancelToken::new();
        cancel.cancel();
        let mut sink = NoopSink;
        let one = arena.int(1i64).unwrap();

        let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
        let err = fixpoint(&mut rcx, one, &[&ToggleOneTwo], 100).unwrap_err();
        assert_eq!(err, Interrupted::Cancelled);
    }

    #[test]
    fn elapsed_deadline_returns_timeout() {
        let mut arena = Arena::default();
        let syms = SymbolTable::new();
        let ctx = EvalContext::default();
        let budget = Budget {
            max_steps: 1_000_000,
            deadline: Instant::now().checked_sub(Duration::from_millis(1)),
        };
        let cancel = CancelToken::new();
        let mut sink = NoopSink;
        let one = arena.int(1i64).unwrap();

        let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
        let err = fixpoint(&mut rcx, one, &[&ToggleOneTwo], 100).unwrap_err();
        assert_eq!(err, Interrupted::Timeout);
    }

    #[test]
    fn step_records_whole_root_and_path() {
        let mut arena = Arena::default();
        let mut syms = SymbolTable::new();
        let x = arena.sym(syms.intern("x")).unwrap();
        let one = arena.int(1i64).unwrap();
        let expr = arena.add(vec![x, one]).unwrap();

        let ctx = EvalContext::default();
        let budget = Budget::default();
        let cancel = CancelToken::new();
        let mut sink = TraceSink::default();

        let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
        let out = bottom_up(&mut rcx, expr, &[&ToggleOneTwo]).unwrap();

        let two = arena.int(2i64).unwrap();
        let expected = arena.add(vec![x, two]).unwrap();
        assert_eq!(out, expected);
        assert_eq!(sink.steps.len(), 1);
        assert_eq!(sink.steps[0].before, expr);
        assert_eq!(sink.steps[0].after, expected);
        assert_eq!(sink.steps[0].path.0.as_slice(), &[1]);
    }
}
