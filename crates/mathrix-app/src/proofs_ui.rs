//! Human-readable `Proofs / İspatlar` & Finite Structures Studio (Sprint 14B).
//!
//! Zero cryptic raw strings (`t0=true`) or unexplained leading numbers: every field is clearly
//! labeled with live mathematical previews (`X = {0, 1, 2}`), explicit axiom checklists, concrete
//! counterexamples, and clean EN/TR verdict cards across 4 sub-tabs:
//! 1. **Proof Verifier** (`Claim` + `Step-by-Step` including `ε-δ` limit proofs)
//! 2. **Topology Inspector** (`|X|`, `τ`, subset `A` -> 4 axioms, `T₀..T₄`, Connected, `int/cl/∂`)
//! 3. **σ-Algebra & Lebesgue Measure** (minimal atoms `|σ(G)| = 2^k` + `RealSet` `m(A)` + badges)
//! 4. **Finite Groups & Rings** (interactive Cayley tables, associativity witnesses, orders,
//!    subgroups, normal subgroups, zero divisors, units, integral domains & fields)

use gpui::{Context, Entity, Window, div, prelude::*, px};
use mathrix_editor::render_math_box;
use mathrix_ir::{AngleMode, CancelToken, DomainMode, EvalContext};
use mathrix_mathlayout::ColorRole;
use mathrix_proof::{ProofCheckResult, Verdict, decide, proof_check};
use mathrix_proto::{AngleDto, DomainDto, LangDto};
use mathrix_structures::{
    GroupCheckResult, MeasureValue, RingCheckResult, SetClassification, SigmaAlgebraGenerated,
    TopologyCheckResult, format_mask, group_check, parse_real_set, ring_check, set_classify,
    sigma_algebra_generate, topology_boundary, topology_check, topology_closure, topology_interior,
};
use mathrix_syntax::ParseConfig;
use mathrix_theme::Theme;

use crate::input::{ExprInput, InputPalette};
use crate::theme_adapter::{CODE_FONT_FAMILY, MATH_FONT_FAMILY, card_shadow, to_gpui};
use crate::workspace::MathrixWorkspace;

/// Sub-tab inside the `Proofs / İspatlar` studio.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum ProofsTab {
    #[default]
    Verifier,
    Topology,
    SigmaMeasure,
    GroupsRings,
}

impl ProofsTab {
    pub(crate) const ALL: [Self; 4] = [
        Self::Verifier,
        Self::Topology,
        Self::SigmaMeasure,
        Self::GroupsRings,
    ];

    pub(crate) const fn label(self, is_tr: bool) -> &'static str {
        match (self, is_tr) {
            (Self::Verifier, true) => "İspat Doğrulayıcı",
            (Self::Verifier, false) => "Proof Verifier",
            (Self::Topology, true) => "Topoloji İnceleyici",
            (Self::Topology, false) => "Topology Inspector",
            (Self::SigmaMeasure, true) => "σ-Cebir & Ölçü",
            (Self::SigmaMeasure, false) => "σ-Algebra & Measure",
            (Self::GroupsRings, true) => "Gruplar & Halkalar",
            (Self::GroupsRings, false) => "Groups & Rings",
        }
    }

    pub(crate) const fn subtitle(self, is_tr: bool) -> &'static str {
        match (self, is_tr) {
            (Self::Verifier, true) => "Tek iddia · adım adım · ε-δ",
            (Self::Verifier, false) => "Claims · step chains · ε-δ",
            (Self::Topology, true) => "4 aksiyom · T₀–T₄ · int/cl/∂",
            (Self::Topology, false) => "4 axioms · T₀–T₄ · int/cl/∂",
            (Self::SigmaMeasure, true) => "Atomlar · RealSet · m(A)",
            (Self::SigmaMeasure, false) => "Atoms · RealSet · m(A)",
            (Self::GroupsRings, true) => "Cayley · alt grup · cisim",
            (Self::GroupsRings, false) => "Cayley · subgroups · fields",
        }
    }
}

/// Mode inside `Proof Verifier`.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum VerifierMode {
    #[default]
    Claim,
    StepByStep,
}

/// Built-in Cayley table showcase presets for `Groups & Rings`.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum AlgebraPreset {
    #[default]
    Z4Group,
    Z5Group,
    S3Group,
    KleinV4,
    NonAssociative,
    Z6Ring,
    F5Field,
}

impl AlgebraPreset {
    pub(crate) const ALL: [Self; 7] = [
        Self::Z4Group,
        Self::Z5Group,
        Self::S3Group,
        Self::KleinV4,
        Self::NonAssociative,
        Self::Z6Ring,
        Self::F5Field,
    ];

    pub(crate) const fn label(self, is_tr: bool) -> &'static str {
        match (self, is_tr) {
            (Self::Z4Group, _) => "ℤ/4ℤ",
            (Self::Z5Group, _) => "ℤ/5ℤ",
            (Self::S3Group, _) => "S₃ (Simetrik)",
            (Self::KleinV4, _) => "Klein V₄",
            (Self::NonAssociative, true) => "Birleşmeli Değil",
            (Self::NonAssociative, false) => "Non-Associative",
            (Self::Z6Ring, true) => "ℤ/6ℤ Halkası",
            (Self::Z6Ring, false) => "ℤ/6ℤ Ring",
            (Self::F5Field, true) => "𝔽₅ Cismi",
            (Self::F5Field, false) => "𝔽₅ Field",
        }
    }
}

/// Detailed 4-axiom topology audit supplementing [`TopologyCheckResult`].
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TopologyDetailedReport {
    pub(crate) n: usize,
    pub(crate) has_empty: bool,
    pub(crate) has_full: bool,
    pub(crate) union_closed: bool,
    pub(crate) union_witness: Option<String>,
    pub(crate) inter_closed: bool,
    pub(crate) inter_witness: Option<String>,
    pub(crate) check: TopologyCheckResult,
    pub(crate) subset_mask: u32,
    pub(crate) interior: Option<String>,
    pub(crate) closure: Option<String>,
    pub(crate) boundary: Option<String>,
}

/// Evaluated group or ring report.
#[derive(Clone, Debug)]
pub(crate) enum AlgebraReport {
    Group {
        name: String,
        table: Vec<Vec<usize>>,
        res: GroupCheckResult,
    },
    Ring {
        name: String,
        add_table: Vec<Vec<usize>>,
        mul_table: Vec<Vec<usize>>,
        res: RingCheckResult,
    },
}

/// Complete state of the `Proofs / İspatlar` studio page.
#[derive(Debug)]
pub(crate) struct ProofsState {
    pub(crate) active_tab: ProofsTab,
    // 1. Proof Verifier
    pub(crate) verifier_mode: VerifierMode,
    pub(crate) claim_input: Entity<ExprInput>,
    pub(crate) step_inputs: Vec<Entity<ExprInput>>,
    pub(crate) claim_verdict: Option<Verdict>,
    pub(crate) step_result: Option<ProofCheckResult>,
    // 2. Topology Inspector
    pub(crate) topo_n: usize,
    pub(crate) topo_opens_input: Entity<ExprInput>,
    pub(crate) topo_subset_input: Entity<ExprInput>,
    // 3. Sigma-Algebra & Lebesgue Measure
    pub(crate) sigma_n: usize,
    pub(crate) sigma_gens_input: Entity<ExprInput>,
    pub(crate) realset_input: Entity<ExprInput>,
    // 4. Groups & Rings
    pub(crate) algebra_preset: AlgebraPreset,
}

impl ProofsState {
    pub(crate) fn new(
        palette: InputPalette,
        window: &Window,
        cx: &mut Context<'_, MathrixWorkspace>,
    ) -> Self {
        let mk = |placeholder: &'static str,
                  initial: &'static str,
                  size_px: f32,
                  cx: &mut Context<'_, MathrixWorkspace>| {
            cx.new(|cx| {
                let mut inp = ExprInput::new(placeholder, palette, cx);
                inp.set_text_size(size_px, cx);
                if !initial.is_empty() {
                    inp.set_text(initial, window, cx);
                }
                inp
            })
        };

        let claim_input = mk("x^2 >= 0", "x^2 >= 0", 14.0, cx);
        let step_inputs = vec![
            mk("Step 1", "x^2 - 2*x + 2", 13.5, cx),
            mk("Step 2", "(x - 1)^2 + 1", 13.5, cx),
            mk("Step 3", ">= 1", 13.5, cx),
            mk("Step 4 (optional)", "", 13.5, cx),
        ];

        let topo_opens_input = mk(
            "{}, {0}, {0, 1}, {0, 1, 2}",
            "{}, {0}, {0, 1}, {0, 1, 2}",
            13.5,
            cx,
        );
        let topo_subset_input = mk("{1}", "{1}", 13.5, cx);

        let sigma_gens_input = mk("{0, 1}, {1, 2}", "{0, 1}, {1, 2}", 13.5, cx);
        let realset_input = mk("fat_cantor(1/3)", "fat_cantor(1/3)", 14.0, cx);

        let init_verdict = decide("x^2 >= 0", EvalContext::default(), &CancelToken::default());

        Self {
            active_tab: ProofsTab::Verifier,
            verifier_mode: VerifierMode::Claim,
            claim_input,
            step_inputs,
            claim_verdict: Some(init_verdict),
            step_result: None,
            topo_n: 3,
            topo_opens_input,
            topo_subset_input,
            sigma_n: 4,
            sigma_gens_input,
            realset_input,
            algebra_preset: AlgebraPreset::S3Group,
        }
    }

    pub(crate) fn sync_palette(&self, pal: InputPalette, cx: &mut Context<'_, MathrixWorkspace>) {
        self.claim_input
            .update(cx, |i, cx| i.set_palette_only(pal, cx));
        for s in &self.step_inputs {
            s.update(cx, |i, cx| i.set_palette_only(pal, cx));
        }
        self.topo_opens_input
            .update(cx, |i, cx| i.set_palette_only(pal, cx));
        self.topo_subset_input
            .update(cx, |i, cx| i.set_palette_only(pal, cx));
        self.sigma_gens_input
            .update(cx, |i, cx| i.set_palette_only(pal, cx));
        self.realset_input
            .update(cx, |i, cx| i.set_palette_only(pal, cx));
    }
}

// ============================================================================
// Pure Testable Parsers & Structure Analyzers
// ============================================================================

/// Formats the ground set preview `X = {0, 1, ..., n-1}` cleanly.
pub(crate) fn format_ground_set(n: usize) -> String {
    if n == 0 {
        return "X = ∅".to_owned();
    }
    if n <= 8 {
        let elems: Vec<String> = (0..n).map(|i| i.to_string()).collect();
        format!("X = {{{}}}", elems.join(", "))
    } else {
        format!("X = {{0, 1, ..., {}}}", n - 1)
    }
}

/// Parses a single subset written as `{0, 2}`, `[0, 2]`, `{}`, `∅`, or `0, 2` into a bitmask.
pub(crate) fn parse_subset_mask(raw: &str, n: usize) -> Result<u64, String> {
    let trimmed = raw
        .trim()
        .trim_start_matches(['{', '['])
        .trim_end_matches(['}', ']'])
        .trim();
    if trimmed.is_empty() || trimmed == "∅" || trimmed.eq_ignore_ascii_case("empty") {
        return Ok(0);
    }
    let mut mask = 0u64;
    for tok in trimmed.split(|c: char| c == ',' || c.is_whitespace()) {
        if tok.is_empty() {
            continue;
        }
        let idx: usize = tok.parse().map_err(|_| {
            format!(
                "Invalid set element `{tok}` (expected integer 0..{})",
                n.saturating_sub(1)
            )
        })?;
        if idx >= n {
            return Err(format!(
                "Element {idx} is outside ground set X = {{0..{}}}",
                n.saturating_sub(1)
            ));
        }
        mask |= 1u64 << idx;
    }
    Ok(mask)
}

/// Parses a family of subsets written in natural math syntax (`{}, {0}, {0,1}, {0,1,2}`) OR JSON
/// syntax (`[[], [0], [0,1], [0,1,2]]`).
pub(crate) fn parse_subset_family(raw: &str, n: usize) -> Result<Vec<u64>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    // Strip outer `[ ... ]` or `{ ... }` only when enclosing nested brackets/braces (JSON-style).
    let inner = if trimmed.starts_with("[[") && trimmed.ends_with("]]") {
        &trimmed[1..trimmed.len() - 1]
    } else {
        trimmed
    };

    let mut groups: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut depth = 0i32;
    let mut saw_delim = false;

    for ch in inner.chars() {
        match ch {
            '{' | '[' => {
                saw_delim = true;
                if depth == 0 {
                    cur.clear();
                } else {
                    cur.push(ch);
                }
                depth += 1;
            }
            '}' | ']' => {
                depth -= 1;
                if depth < 0 {
                    return Err("Unmatched closing brace/bracket in subset family.".to_owned());
                }
                if depth == 0 {
                    groups.push(cur.clone());
                    cur.clear();
                } else {
                    cur.push(ch);
                }
            }
            '∅' if depth == 0 => {
                saw_delim = true;
                groups.push(String::new());
            }
            _ => {
                if depth > 0 {
                    cur.push(ch);
                }
            }
        }
    }
    if depth != 0 {
        return Err("Unclosed `{` or `[` in subset family.".to_owned());
    }
    if !saw_delim {
        return Err("Write subsets as `{}, {0}, {0, 1}` (or `[[], [0], [0, 1]]`).".to_owned());
    }
    let mut out = Vec::with_capacity(groups.len());
    for g in groups {
        out.push(parse_subset_mask(&g, n)?);
    }
    Ok(out)
}

/// Runs the complete human-readable Topology inspection (all 4 individual axioms + `T₀..T₄` +
/// connectedness + `int(A)`, `cl(A)`, `∂A`).
pub(crate) fn inspect_topology(
    n: usize,
    opens_raw: &str,
    subset_raw: &str,
) -> Result<TopologyDetailedReport, String> {
    if n == 0 || n > 12 {
        return Err(format!(
            "Base set size |X| must be between 1 and 12 (got {n})."
        ));
    }
    let masks_u64 = parse_subset_family(opens_raw, n)?;
    let opens: Vec<u32> = masks_u64.into_iter().map(|m| m as u32).collect();
    let subset_mask = parse_subset_mask(subset_raw, n)? as u32;

    let full: u32 = (1u32 << n) - 1;
    let mut uniq = opens.clone();
    uniq.sort_unstable();
    uniq.dedup();
    let contains = |m: u32| uniq.binary_search(&m).is_ok();

    let has_empty = contains(0);
    let has_full = contains(full);

    let mut union_closed = true;
    let mut union_witness = None;
    'u_loop: for i in 0..uniq.len() {
        for j in i..uniq.len() {
            let u = uniq[i] | uniq[j];
            if !contains(u) {
                union_closed = false;
                union_witness = Some(format!(
                    "{} ∪ {} = {} ∉ τ",
                    format_mask(u64::from(uniq[i]), n),
                    format_mask(u64::from(uniq[j]), n),
                    format_mask(u64::from(u), n),
                ));
                break 'u_loop;
            }
        }
    }

    let mut inter_closed = true;
    let mut inter_witness = None;
    'i_loop: for i in 0..uniq.len() {
        for j in i..uniq.len() {
            let k = uniq[i] & uniq[j];
            if !contains(k) {
                inter_closed = false;
                inter_witness = Some(format!(
                    "{} ∩ {} = {} ∉ τ",
                    format_mask(u64::from(uniq[i]), n),
                    format_mask(u64::from(uniq[j]), n),
                    format_mask(u64::from(k), n),
                ));
                break 'i_loop;
            }
        }
    }

    let check = topology_check(n, &opens).map_err(|e| e.to_string())?;
    let (interior, closure, boundary) = if check.valid {
        let i_m = topology_interior(n, &opens, subset_mask).map_err(|e| e.to_string())?;
        let c_m = topology_closure(n, &opens, subset_mask).map_err(|e| e.to_string())?;
        let b_m = topology_boundary(n, &opens, subset_mask).map_err(|e| e.to_string())?;
        (
            Some(format_mask(u64::from(i_m), n)),
            Some(format_mask(u64::from(c_m), n)),
            Some(format_mask(u64::from(b_m), n)),
        )
    } else {
        (None, None, None)
    };

    Ok(TopologyDetailedReport {
        n,
        has_empty,
        has_full,
        union_closed,
        union_witness,
        inter_closed,
        inter_witness,
        check,
        subset_mask,
        interior,
        closure,
        boundary,
    })
}

/// Evaluates a built-in Group or Ring Cayley-table preset via `mathrix-structures`.
pub(crate) fn evaluate_algebra_preset(preset: AlgebraPreset) -> Result<AlgebraReport, String> {
    let mod_add = |n: usize| -> Vec<Vec<usize>> {
        (0..n)
            .map(|a| (0..n).map(|b| (a + b) % n).collect())
            .collect()
    };
    let mod_mul = |n: usize| -> Vec<Vec<usize>> {
        (0..n)
            .map(|a| (0..n).map(|b| (a * b) % n).collect())
            .collect()
    };

    match preset {
        AlgebraPreset::Z4Group => {
            let t = mod_add(4);
            let res = group_check(&t).map_err(|e| e.to_string())?;
            Ok(AlgebraReport::Group {
                name: "ℤ/4ℤ (Cyclic Group of Order 4)".to_owned(),
                table: t,
                res,
            })
        }
        AlgebraPreset::Z5Group => {
            let t = mod_add(5);
            let res = group_check(&t).map_err(|e| e.to_string())?;
            Ok(AlgebraReport::Group {
                name: "ℤ/5ℤ (Prime Cyclic Group of Order 5)".to_owned(),
                table: t,
                res,
            })
        }
        AlgebraPreset::S3Group => {
            // S₃: 0=e, 1=r, 2=r², 3=s, 4=rs, 5=r²s
            let t = vec![
                vec![0, 1, 2, 3, 4, 5],
                vec![1, 2, 0, 4, 5, 3],
                vec![2, 0, 1, 5, 3, 4],
                vec![3, 5, 4, 0, 2, 1],
                vec![4, 3, 5, 1, 0, 2],
                vec![5, 4, 3, 2, 1, 0],
            ];
            let res = group_check(&t).map_err(|e| e.to_string())?;
            Ok(AlgebraReport::Group {
                name: "S₃ (Symmetric Group of Order 6)".to_owned(),
                table: t,
                res,
            })
        }
        AlgebraPreset::KleinV4 => {
            // Klein 4-group V₄ (XOR on 0..4)
            let t = vec![
                vec![0, 1, 2, 3],
                vec![1, 0, 3, 2],
                vec![2, 3, 0, 1],
                vec![3, 2, 1, 0],
            ];
            let res = group_check(&t).map_err(|e| e.to_string())?;
            Ok(AlgebraReport::Group {
                name: "V₄ (Klein Four-Group)".to_owned(),
                table: t,
                res,
            })
        }
        AlgebraPreset::NonAssociative => {
            // Subtraction mod 3: a ⊖ b = (a - b) mod 3 (NOT associative!)
            let t = vec![vec![0, 2, 1], vec![1, 0, 2], vec![2, 1, 0]];
            let res = group_check(&t).map_err(|e| e.to_string())?;
            Ok(AlgebraReport::Group {
                name: "(ℤ/3ℤ, −) — Non-Associative Counterexample".to_owned(),
                table: t,
                res,
            })
        }
        AlgebraPreset::Z6Ring => {
            let add_table = mod_add(6);
            let mul_table = mod_mul(6);
            let res = ring_check(&add_table, &mul_table).map_err(|e| e.to_string())?;
            Ok(AlgebraReport::Ring {
                name: "(ℤ/6ℤ, +, ×) — Commutative Ring with Zero Divisors".to_owned(),
                add_table,
                mul_table,
                res,
            })
        }
        AlgebraPreset::F5Field => {
            let add_table = mod_add(5);
            let mul_table = mod_mul(5);
            let res = ring_check(&add_table, &mul_table).map_err(|e| e.to_string())?;
            Ok(AlgebraReport::Ring {
                name: "(𝔽₅, +, ×) — Finite Prime Field".to_owned(),
                add_table,
                mul_table,
                res,
            })
        }
    }
}

// ============================================================================
// Workspace Actions & GPUI Rendering for `Proofs / İspatlar`
// ============================================================================

impl MathrixWorkspace {
    pub(crate) fn open_proofs_tab(&mut self, tab: ProofsTab, cx: &mut Context<'_, Self>) {
        self.proofs.active_tab = tab;
        self.active_page = crate::workspace::AppPage::Proofs;
        cx.notify();
    }

    pub(crate) fn run_proof_verifier(&mut self, cx: &mut Context<'_, Self>) {
        let ctx = EvalContext {
            angle: match self.angle {
                AngleDto::Deg => AngleMode::Degree,
                AngleDto::Rad => AngleMode::Radian,
            },
            domain: match self.domain {
                DomainDto::Real => DomainMode::Real,
                DomainDto::Complex => DomainMode::Complex,
            },
            ..EvalContext::default()
        };
        let cancel = CancelToken::default();
        match self.proofs.verifier_mode {
            VerifierMode::Claim => {
                let claim = self.proofs.claim_input.read(cx).text().to_owned();
                self.proofs.claim_verdict = Some(decide(&claim, ctx, &cancel));
            }
            VerifierMode::StepByStep => {
                let steps: Vec<String> = self
                    .proofs
                    .step_inputs
                    .iter()
                    .map(|e| e.read(cx).text().trim().to_owned())
                    .filter(|s| !s.is_empty())
                    .collect();
                self.proofs.step_result = Some(proof_check(&steps, ctx, &cancel));
            }
        }
        cx.notify();
    }

    pub(crate) fn apply_verifier_claim_preset(
        &mut self,
        claim: &str,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.proofs.verifier_mode = VerifierMode::Claim;
        self.proofs
            .claim_input
            .update(cx, |i, cx| i.set_text(claim, window, cx));
        self.run_proof_verifier(cx);
    }

    pub(crate) fn apply_verifier_steps_preset(
        &mut self,
        steps: &[&str],
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.proofs.verifier_mode = VerifierMode::StepByStep;
        for (idx, inp) in self.proofs.step_inputs.iter().enumerate() {
            let val = steps.get(idx).copied().unwrap_or("");
            inp.update(cx, |i, cx| i.set_text(val, window, cx));
        }
        self.run_proof_verifier(cx);
    }

    pub(crate) fn apply_topology_preset(
        &mut self,
        n: usize,
        opens: &str,
        subset: &str,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.proofs.topo_n = n;
        self.proofs
            .topo_opens_input
            .update(cx, |i, cx| i.set_text(opens, window, cx));
        self.proofs
            .topo_subset_input
            .update(cx, |i, cx| i.set_text(subset, window, cx));
        cx.notify();
    }

    /// Renders the complete `Proofs / İspatlar` studio page.
    pub(crate) fn render_proofs_page(
        &self,
        theme: &Theme,
        cx: &mut Context<'_, Self>,
    ) -> gpui::Div {
        let c = theme.colors;
        let is_tr = self.lang == LangDto::Tr;
        let active = self.proofs.active_tab;

        div()
            .flex_1()
            .w_full()
            .min_h(px(0.0))
            .flex()
            .flex_row()
            // Left 236 px Proofs navigation sidebar
            .child(
                div()
                    .w(px(236.0))
                    .flex_shrink_0()
                    .h_full()
                    .bg(to_gpui(c.sidebar))
                    .border_r_1()
                    .border_color(to_gpui(c.border))
                    .p(px(12.0))
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .px(px(6.0))
                            .pb(px(4.0))
                            .text_size(px(11.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(to_gpui(c.muted))
                            .child(if is_tr {
                                "İSPAT & YAPI STÜDYOSU"
                            } else {
                                "PROOFS & STRUCTURES"
                            }),
                    )
                    .children(ProofsTab::ALL.into_iter().enumerate().map(|(idx, tab)| {
                        let sel = tab == active;
                        div()
                            .id(("proofs-tab-btn", idx))
                            .cursor_pointer()
                            .px(px(11.0))
                            .py(px(9.0))
                            .rounded(px(10.0))
                            .bg(to_gpui(if sel {
                                theme.math.exact_badge
                            } else {
                                c.card
                            }))
                            .border_1()
                            .border_color(to_gpui(if sel {
                                c.primary.with_alpha(0.45)
                            } else {
                                c.border
                            }))
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.proofs.active_tab = tab;
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .font_weight(if sel {
                                        gpui::FontWeight::SEMIBOLD
                                    } else {
                                        gpui::FontWeight::MEDIUM
                                    })
                                    .text_color(to_gpui(if sel {
                                        theme.math.exact
                                    } else {
                                        c.text
                                    }))
                                    .child(tab.label(is_tr)),
                            )
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(to_gpui(c.muted))
                                    .child(tab.subtitle(is_tr)),
                            )
                    })),
            )
            // Right spacious scrollable stage
            .child(
                div()
                    .id("proofs-stage-scroll")
                    .flex_1()
                    .min_w(px(0.0))
                    .h_full()
                    .overflow_y_scroll()
                    .bg(to_gpui(c.canvas))
                    .child(
                        div()
                            .w_full()
                            .flex_shrink_0()
                            .px(px(28.0))
                            .py(px(24.0))
                            .flex()
                            .flex_col()
                            .items_center()
                            .child(
                                div()
                                    .w_full()
                                    .max_w(px(880.0))
                                    .flex()
                                    .flex_col()
                                    .gap(px(16.0))
                                    .child(match active {
                                        ProofsTab::Verifier => {
                                            self.render_proof_verifier(theme, cx)
                                        }
                                        ProofsTab::Topology => {
                                            self.render_topology_inspector(theme, cx)
                                        }
                                        ProofsTab::SigmaMeasure => {
                                            self.render_sigma_measure(theme, cx)
                                        }
                                        ProofsTab::GroupsRings => {
                                            self.render_groups_rings(theme, cx)
                                        }
                                    }),
                            ),
                    ),
            )
    }

    fn render_proof_verifier(&self, theme: &Theme, cx: &mut Context<'_, Self>) -> gpui::Div {
        let c = theme.colors;
        let is_tr = self.lang == LangDto::Tr;
        let mode = self.proofs.verifier_mode;

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(proof_section_header(
                if is_tr {
                    "İspat Doğrulayıcı (Sıfır Yanlış Pozitif)"
                } else {
                    "Proof Verifier (Zero False Positives)"
                },
                if is_tr {
                    "Üç değerli deterministik karar motoru: İspatlandı (sertifikalı), Çürütüldü (somut karşı-örnekli) veya dürüst Belirsiz."
                } else {
                    "Three-valued deterministic verifier: Proven (certified), Refuted (concrete counterexample), or honest Unknown."
                },
                theme,
            ))
            // Form card
            .child(
                div()
                    .w_full()
                    .p(px(18.0))
                    .rounded(px(theme.radii.card))
                    .bg(to_gpui(c.card))
                    .border_1()
                    .border_color(to_gpui(c.border))
                    .shadow(card_shadow(theme))
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    // Claim vs Step-by-Step mode pills
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(mode_pill(
                                "pv-mode-claim",
                                if is_tr { "Tek İddia" } else { "Single Claim" },
                                mode == VerifierMode::Claim,
                                theme,
                                cx.listener(|this, _, _, cx| {
                                    this.proofs.verifier_mode = VerifierMode::Claim;
                                    this.run_proof_verifier(cx);
                                }),
                            ))
                            .child(mode_pill(
                                "pv-mode-steps",
                                if is_tr {
                                    "Adım Adım İspat"
                                } else {
                                    "Step-by-Step Proof"
                                },
                                mode == VerifierMode::StepByStep,
                                theme,
                                cx.listener(|this, _, _, cx| {
                                    this.proofs.verifier_mode = VerifierMode::StepByStep;
                                    this.run_proof_verifier(cx);
                                }),
                            )),
                    )
                    // Input fields
                    .when(mode == VerifierMode::Claim, |col| {
                        col.child(
                            div()
                                .flex()
                                .items_end()
                                .gap(px(10.0))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .flex()
                                        .flex_col()
                                        .gap(px(4.0))
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(to_gpui(c.muted))
                                                .child(if is_tr {
                                                    "Matematiksel İddia"
                                                } else {
                                                    "Mathematical Claim"
                                                }),
                                        )
                                        .child(self.proofs.claim_input.clone()),
                                )
                                .child(accent_btn(
                                    "pv-run-claim",
                                    if is_tr { "Doğrula" } else { "Verify" },
                                    theme,
                                    cx.listener(|this, _, _, cx| this.run_proof_verifier(cx)),
                                )),
                        )
                    })
                    .when(mode == VerifierMode::StepByStep, |col| {
                        col.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(8.0))
                                .children(self.proofs.step_inputs.iter().enumerate().map(
                                    |(i, inp)| {
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(8.0))
                                            .child(
                                                div()
                                                    .w(px(58.0))
                                                    .flex_shrink_0()
                                                    .text_size(px(11.5))
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(to_gpui(c.muted))
                                                    .child(if is_tr {
                                                        format!("Adım {}", i + 1)
                                                    } else {
                                                        format!("Step {}", i + 1)
                                                    }),
                                            )
                                            .child(div().flex_1().min_w(px(0.0)).child(inp.clone()))
                                    },
                                ))
                                .child(div().flex().child(accent_btn(
                                    "pv-run-steps",
                                    if is_tr {
                                        "Tüm Adımları Doğrula"
                                    } else {
                                        "Verify All Steps"
                                    },
                                    theme,
                                    cx.listener(|this, _, _, cx| this.run_proof_verifier(cx)),
                                ))),
                        )
                    })
                    // Ready showcase presets (both Proven and Refuted counterexamples!)
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(6.0))
                            .child(preset_chip(
                                "pv-pre-1",
                                "x² ≥ 0",
                                theme,
                                cx.listener(|this, _, window, cx| {
                                    this.apply_verifier_claim_preset("x^2 >= 0", window, cx);
                                }),
                            ))
                            .child(preset_chip(
                                "pv-pre-2",
                                if is_tr {
                                    "x/x = 1 (Tanım boşluğu!)"
                                } else {
                                    "x/x = 1 (Domain hole!)"
                                },
                                theme,
                                cx.listener(|this, _, window, cx| {
                                    this.apply_verifier_claim_preset("x/x = 1", window, cx);
                                }),
                            ))
                            .child(preset_chip(
                                "pv-pre-3",
                                "measure([0,1]) = 1",
                                theme,
                                cx.listener(|this, _, window, cx| {
                                    this.apply_verifier_claim_preset(
                                        "measure([0, 1]) = 1",
                                        window,
                                        cx,
                                    );
                                }),
                            ))
                            .child(preset_chip(
                                "pv-pre-4",
                                "(p → q) ↔ (¬p ∨ q)",
                                theme,
                                cx.listener(|this, _, window, cx| {
                                    this.apply_verifier_claim_preset(
                                        "(p -> q) <-> (!p | q)",
                                        window,
                                        cx,
                                    );
                                }),
                            ))
                            .child(preset_chip(
                                "pv-pre-5",
                                if is_tr {
                                    "ε-δ Limit İspatı"
                                } else {
                                    "ε-δ Limit Proof"
                                },
                                theme,
                                cx.listener(|this, _, window, cx| {
                                    this.apply_verifier_steps_preset(
                                        &["eps_delta: 2*x + 3, x, 1, 5, delta = eps/2"],
                                        window,
                                        cx,
                                    );
                                }),
                            ))
                            .child(preset_chip(
                                "pv-pre-6",
                                if is_tr {
                                    "Hatalı Adım (Karşı-Örnek)"
                                } else {
                                    "Faulty Step (Counterexample)"
                                },
                                theme,
                                cx.listener(|this, _, window, cx| {
                                    this.apply_verifier_steps_preset(
                                        &["x^2 - 1", "(x - 1)^2", "= 0"],
                                        window,
                                        cx,
                                    );
                                }),
                            )),
                    ),
            )
            // Verdict banner + optional per-step table
            .when(mode == VerifierMode::Claim, |col| {
                col.when_some(self.proofs.claim_verdict.as_ref(), |c2, v| {
                    c2.child(render_verdict_banner(v, is_tr, theme))
                })
            })
            .when(mode == VerifierMode::StepByStep, |col| {
                col.when_some(self.proofs.step_result.as_ref(), |c2, sr| {
                    c2.child(render_verdict_banner(&sr.verdict, is_tr, theme))
                        .child(
                            div()
                                .w_full()
                                .p(px(16.0))
                                .rounded(px(theme.radii.card))
                                .bg(to_gpui(c.card))
                                .border_1()
                                .border_color(to_gpui(c.border))
                                .shadow(card_shadow(theme))
                                .flex()
                                .flex_col()
                                .gap(px(8.0))
                                .children(sr.step_verdicts.iter().map(|sv| {
                                    let (tag, col_badge) = match &sv.verdict {
                                        Verdict::Proven { .. } => ("✓", theme.math.verdict_proven),
                                        Verdict::Refuted { .. } => ("✕", theme.math.verdict_refuted),
                                        Verdict::Unknown { .. } => ("?", theme.math.verdict_unknown),
                                    };
                                    div()
                                        .w_full()
                                        .p(px(10.0))
                                        .rounded(px(9.0))
                                        .bg(to_gpui(c.step_bg))
                                        .border_1()
                                        .border_color(to_gpui(col_badge.with_alpha(0.35)))
                                        .flex()
                                        .flex_col()
                                        .gap(px(3.0))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(8.0))
                                                .child(
                                                    div()
                                                        .font_weight(gpui::FontWeight::BOLD)
                                                        .text_size(px(13.0))
                                                        .text_color(to_gpui(col_badge))
                                                        .child(format!(
                                                            "{tag} {}",
                                                            if is_tr {
                                                                format!("Adım {}", sv.step_number)
                                                            } else {
                                                                format!("Step {}", sv.step_number)
                                                            }
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .font_family(CODE_FONT_FAMILY)
                                                        .text_size(px(12.5))
                                                        .text_color(to_gpui(c.text))
                                                        .child(sv.step_text.clone()),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .pl(px(18.0))
                                                .text_size(px(11.5))
                                                .text_color(to_gpui(c.muted))
                                                .child(sv.verdict.summary()),
                                        )
                                })),
                        )
                })
            })
    }

    fn render_topology_inspector(&self, theme: &Theme, cx: &mut Context<'_, Self>) -> gpui::Div {
        let c = theme.colors;
        let is_tr = self.lang == LangDto::Tr;
        let n = self.proofs.topo_n;
        let opens_raw = self.proofs.topo_opens_input.read(cx).text().to_owned();
        let subset_raw = self.proofs.topo_subset_input.read(cx).text().to_owned();
        let report = inspect_topology(n, &opens_raw, &subset_raw);

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(proof_section_header(
                if is_tr {
                    "Sonlu Topoloji İnceleyici (X, τ)"
                } else {
                    "Finite Topology Inspector (X, τ)"
                },
                if is_tr {
                    "Taban küme boyutu |X|, açık kümeler ailesi τ ve seçilen alt küme A için 4 topoloji aksiyomunu, T₀–T₄ ayırma özelliklerini, bağlantılılığı ve int(A), cl(A), ∂A kümelerini insan-okunur biçimde raporlar."
                } else {
                    "Inspects the 4 topology axioms, separation axioms T₀–T₄, connectedness, and int(A), cl(A), ∂A with crystal-clear human explanations and concrete missing-set counterexamples."
                },
                theme,
            ))
            // Form Card
            .child(
                div()
                    .w_full()
                    .p(px(18.0))
                    .rounded(px(theme.radii.card))
                    .bg(to_gpui(c.card))
                    .border_1()
                    .border_color(to_gpui(c.border))
                    .shadow(card_shadow(theme))
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    // Base Set Size |X| stepper + LIVE preview badge `X = {0, 1, 2}`
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(10.0))
                                    .child(
                                        div()
                                            .text_size(px(12.0))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(to_gpui(c.text))
                                            .child(if is_tr {
                                                "Taban Küme Boyutu |X|:"
                                            } else {
                                                "Base Set Size |X|:"
                                            }),
                                    )
                                    .child(stepper_btn(
                                        "topo-n-dec",
                                        "−",
                                        theme,
                                        cx.listener(|this, _, _, cx| {
                                            this.proofs.topo_n =
                                                this.proofs.topo_n.saturating_sub(1).max(1);
                                            cx.notify();
                                        }),
                                    ))
                                    .child(
                                        div()
                                            .min_w(px(28.0))
                                            .flex()
                                            .justify_center()
                                            .font_family(CODE_FONT_FAMILY)
                                            .text_size(px(14.0))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(to_gpui(c.text))
                                            .child(n.to_string()),
                                    )
                                    .child(stepper_btn(
                                        "topo-n-inc",
                                        "+",
                                        theme,
                                        cx.listener(|this, _, _, cx| {
                                            this.proofs.topo_n = (this.proofs.topo_n + 1).min(10);
                                            cx.notify();
                                        }),
                                    ))
                                    .child(
                                        div()
                                            .px(px(10.0))
                                            .py(px(4.0))
                                            .rounded_full()
                                            .bg(to_gpui(theme.math.exact_badge))
                                            .border_1()
                                            .border_color(to_gpui(c.primary.with_alpha(0.35)))
                                            .font_family(MATH_FONT_FAMILY)
                                            .text_size(px(13.0))
                                            .text_color(to_gpui(theme.math.exact))
                                            .child(format_ground_set(n)),
                                    ),
                            ),
                    )
                    // Open Sets Family τ + Inspect Subset A
                    .child(
                        div()
                            .flex()
                            .gap(px(12.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(to_gpui(c.muted))
                                            .child(if is_tr {
                                                "Açık Kümeler Ailesi τ (örn. {}, {0}, {0, 1}, {0, 1, 2})"
                                            } else {
                                                "Open Sets Family τ (e.g. {}, {0}, {0, 1}, {0, 1, 2})"
                                            }),
                                    )
                                    .child(self.proofs.topo_opens_input.clone()),
                            )
                            .child(
                                div()
                                    .w(px(170.0))
                                    .flex_shrink_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(to_gpui(c.muted))
                                            .child(if is_tr {
                                                "Alt Küme İncele A"
                                            } else {
                                                "Inspect Subset A"
                                            }),
                                    )
                                    .child(self.proofs.topo_subset_input.clone()),
                            ),
                    )
                    // 5 one-click topology presets
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(6.0))
                            .child(preset_chip(
                                "topo-pre-sier",
                                "Sierpiński (|X|=2)",
                                theme,
                                cx.listener(|this, _, window, cx| {
                                    this.apply_topology_preset(
                                        2,
                                        "{}, {1}, {0, 1}",
                                        "{1}",
                                        window,
                                        cx,
                                    );
                                }),
                            ))
                            .child(preset_chip(
                                "topo-pre-disc",
                                if is_tr {
                                    "Ayrık / Discrete (|X|=3)"
                                } else {
                                    "Discrete (|X|=3)"
                                },
                                theme,
                                cx.listener(|this, _, window, cx| {
                                    this.apply_topology_preset(
                                        3,
                                        "{}, {0}, {1}, {2}, {0, 1}, {0, 2}, {1, 2}, {0, 1, 2}",
                                        "{0}",
                                        window,
                                        cx,
                                    );
                                }),
                            ))
                            .child(preset_chip(
                                "topo-pre-indisc",
                                if is_tr {
                                    "Ayrıksız / Indiscrete (|X|=3)"
                                } else {
                                    "Indiscrete (|X|=3)"
                                },
                                theme,
                                cx.listener(|this, _, window, cx| {
                                    this.apply_topology_preset(
                                        3,
                                        "{}, {0, 1, 2}",
                                        "{0}",
                                        window,
                                        cx,
                                    );
                                }),
                            ))
                            .child(preset_chip(
                                "topo-pre-nest",
                                if is_tr {
                                    "İç İçe / Nested (|X|=3)"
                                } else {
                                    "Nested (|X|=3)"
                                },
                                theme,
                                cx.listener(|this, _, window, cx| {
                                    this.apply_topology_preset(
                                        3,
                                        "{}, {0}, {0, 1}, {0, 1, 2}",
                                        "{1}",
                                        window,
                                        cx,
                                    );
                                }),
                            ))
                            .child(preset_chip(
                                "topo-pre-bad",
                                if is_tr {
                                    "Topoloji Değil (Birleşim Eksik!)"
                                } else {
                                    "Not a Topology (Missing Union!)"
                                },
                                theme,
                                cx.listener(|this, _, window, cx| {
                                    this.apply_topology_preset(
                                        3,
                                        "{}, {0}, {1}, {0, 1, 2}",
                                        "{0}",
                                        window,
                                        cx,
                                    );
                                }),
                            )),
                    ),
            )
            // Human-Readable Topology Report
            .child(match report {
                Ok(rep) => {
                    let valid = rep.check.valid;
                    let banner_col = if valid {
                        theme.math.verdict_proven
                    } else {
                        theme.math.verdict_refuted
                    };
                    let subset_disp = format_mask(u64::from(rep.subset_mask), rep.n);
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(14.0))
                        // Top Status Banner + 4 Topology Axioms Checklist
                        .child(
                            div()
                                .w_full()
                                .p(px(16.0))
                                .rounded(px(theme.radii.card))
                                .bg(to_gpui(c.card))
                                .border_1()
                                .border_color(to_gpui(banner_col.with_alpha(0.5)))
                                .shadow(card_shadow(theme))
                                .flex()
                                .flex_col()
                                .gap(px(12.0))
                                .child(
                                    div()
                                        .text_size(px(15.0))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(to_gpui(banner_col))
                                        .child(if valid {
                                            if is_tr {
                                                format!("✓ Geçerli Topoloji · {}", format_ground_set(rep.n))
                                            } else {
                                                format!("✓ Valid Topology on {}", format_ground_set(rep.n))
                                            }
                                        } else if is_tr {
                                            "✕ Geçerli Topoloji Değil (Aksiyom İhlali)".to_owned()
                                        } else {
                                            "✕ Not a Valid Topology (Axiom Violated)".to_owned()
                                        }),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .gap(px(8.0))
                                        .child(axiom_check_card(
                                            "∅ ∈ τ",
                                            if is_tr { "Boş küme açık" } else { "Empty set is open" },
                                            rep.has_empty,
                                            None,
                                            theme,
                                        ))
                                        .child(axiom_check_card(
                                            "X ∈ τ",
                                            if is_tr {
                                                "Tüm taban küme açık"
                                            } else {
                                                "Ground set X is open"
                                            },
                                            rep.has_full,
                                            None,
                                            theme,
                                        ))
                                        .child(axiom_check_card(
                                            if is_tr { "Birleşim Kapalılığı" } else { "Closed Under Unions" },
                                            "U, V ∈ τ ⇒ U ∪ V ∈ τ",
                                            rep.union_closed,
                                            rep.union_witness.as_deref(),
                                            theme,
                                        ))
                                        .child(axiom_check_card(
                                            if is_tr {
                                                "Kesişim Kapalılığı"
                                            } else {
                                                "Closed Under Intersections"
                                            },
                                            "U, V ∈ τ ⇒ U ∩ V ∈ τ",
                                            rep.inter_closed,
                                            rep.inter_witness.as_deref(),
                                            theme,
                                        )),
                                ),
                        )
                        // Separation Axioms T₀–T₄ + Connectedness + int(A)/cl(A)/∂A
                        .when(valid, |col| {
                            col.child(
                                div()
                                    .w_full()
                                    .p(px(16.0))
                                    .rounded(px(theme.radii.card))
                                    .bg(to_gpui(c.card))
                                    .border_1()
                                    .border_color(to_gpui(c.border))
                                    .shadow(card_shadow(theme))
                                    .flex()
                                    .flex_col()
                                    .gap(px(10.0))
                                    .child(
                                        div()
                                            .text_size(px(13.0))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(to_gpui(c.text))
                                            .child(if is_tr {
                                                "Ayırma Aksiyomları & Bağlantılılık"
                                            } else {
                                                "Separation Axioms & Connectedness"
                                            }),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .gap(px(8.0))
                                            .child(axiom_check_card(
                                                "T₀ (Kolmogorov)",
                                                if is_tr {
                                                    "Farklı noktalar en az bir açık küme ile ayrılır"
                                                } else {
                                                    "Distinct points distinguished by some open set"
                                                },
                                                rep.check.t0,
                                                None,
                                                theme,
                                            ))
                                            .child(axiom_check_card(
                                                "T₁ (Fréchet)",
                                                if is_tr {
                                                    "Tekil noktalar kapalıdır"
                                                } else {
                                                    "Every singleton {x} is closed"
                                                },
                                                rep.check.t1,
                                                None,
                                                theme,
                                            ))
                                            .child(axiom_check_card(
                                                "T₂ (Hausdorff)",
                                                if is_tr {
                                                    "Ayrık açık komşuluklar vardır"
                                                } else {
                                                    "Disjoint open neighborhoods exist"
                                                },
                                                rep.check.t2,
                                                None,
                                                theme,
                                            ))
                                            .child(axiom_check_card(
                                                if is_tr {
                                                    "T₃ (Düzenli)"
                                                } else {
                                                    "T₃ (Regular)"
                                                },
                                                if is_tr {
                                                    "Nokta ve kapalı küme ayrık açılarla ayrılır"
                                                } else {
                                                    "Point & closed set separated by disjoint opens"
                                                },
                                                rep.check.t3,
                                                None,
                                                theme,
                                            ))
                                            .child(axiom_check_card(
                                                "T₄ (Normal)",
                                                if is_tr {
                                                    "Ayrık kapalı kümeler ayrık açıklarla ayrılır"
                                                } else {
                                                    "Disjoint closed sets separated by disjoint opens"
                                                },
                                                rep.check.t4,
                                                None,
                                                theme,
                                            ))
                                            .child(axiom_check_card(
                                                if is_tr {
                                                    "Bağlantılı (Connected)"
                                                } else {
                                                    "Connected"
                                                },
                                                if is_tr {
                                                    "∅ ve X dışında hem açık hem kapalı küme yok"
                                                } else {
                                                    "No non-trivial clopen subsets"
                                                },
                                                rep.check.connected,
                                                None,
                                                theme,
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .p(px(16.0))
                                    .rounded(px(theme.radii.card))
                                    .bg(to_gpui(c.card))
                                    .border_1()
                                    .border_color(to_gpui(c.border))
                                    .shadow(card_shadow(theme))
                                    .flex()
                                    .flex_col()
                                    .gap(px(10.0))
                                    .child(
                                        div()
                                            .text_size(px(13.0))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(to_gpui(c.text))
                                            .child(if is_tr {
                                                format!("Alt Küme İncelemesi: A = {subset_disp}")
                                            } else {
                                                format!("Subset Operators for A = {subset_disp}")
                                            }),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .gap(px(10.0))
                                            .child(info_tile(
                                                if is_tr { "İç · int(A)" } else { "Interior · int(A)" },
                                                rep.interior.unwrap_or_default(),
                                                theme,
                                            ))
                                            .child(info_tile(
                                                if is_tr {
                                                    "Kapanış · cl(A)"
                                                } else {
                                                    "Closure · cl(A)"
                                                },
                                                rep.closure.unwrap_or_default(),
                                                theme,
                                            ))
                                            .child(info_tile(
                                                if is_tr { "Sınır · ∂A" } else { "Boundary · ∂A" },
                                                rep.boundary.unwrap_or_default(),
                                                theme,
                                            )),
                                    ),
                            )
                        })
                }
                Err(msg) => proof_error_banner(&msg, theme),
            })
    }

    fn render_sigma_measure(&self, theme: &Theme, cx: &mut Context<'_, Self>) -> gpui::Div {
        let c = theme.colors;
        let is_tr = self.lang == LangDto::Tr;
        let sn = self.proofs.sigma_n;
        let gens_raw = self.proofs.sigma_gens_input.read(cx).text().to_owned();
        let sigma_res: Result<SigmaAlgebraGenerated, String> = (|| {
            let gens = parse_subset_family(&gens_raw, sn)?;
            sigma_algebra_generate(sn, &gens).map_err(|e| e.to_string())
        })();

        let rs_raw = self.proofs.realset_input.read(cx).text().to_owned();
        let rs_res: Result<SetClassification, String> = parse_real_set(&rs_raw)
            .map(|set| set_classify(&set))
            .map_err(|e| e.to_string());

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(16.0))
            .child(proof_section_header(
                if is_tr {
                    "σ-Cebir Üreteci & 1B Lebesgue Ölçüsü"
                } else {
                    "σ-Algebra Generator & 1D Lebesgue Measure"
                },
                if is_tr {
                    "Minimal atom ayrışımı (2^n patlaması olmadan |σ(G)| = 2^k) ve gerçek doğru alt kümelerinde tam Lebesgue ölçüsü + Borel/Baire sınıflandırması."
                } else {
                    "Minimal-atom partition refinement (|σ(G)| = 2^k without 2^n blowup) plus exact 1D Lebesgue measure and Borel/Baire classification."
                },
                theme,
            ))
            // 1. Finite σ-Algebra Card
            .child(
                div()
                    .w_full()
                    .p(px(18.0))
                    .rounded(px(theme.radii.card))
                    .bg(to_gpui(c.card))
                    .border_1()
                    .border_color(to_gpui(c.border))
                    .shadow(card_shadow(theme))
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(to_gpui(c.text))
                                    .child(if is_tr {
                                        "Sonlu σ-Cebir · Taban |X|:"
                                    } else {
                                        "Finite σ-Algebra · Base |X|:"
                                    }),
                            )
                            .child(stepper_btn(
                                "sigma-n-dec",
                                "−",
                                theme,
                                cx.listener(|this, _, _, cx| {
                                    this.proofs.sigma_n =
                                        this.proofs.sigma_n.saturating_sub(1).max(1);
                                    cx.notify();
                                }),
                            ))
                            .child(
                                div()
                                    .font_family(CODE_FONT_FAMILY)
                                    .text_size(px(13.5))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(to_gpui(c.text))
                                    .child(sn.to_string()),
                            )
                            .child(stepper_btn(
                                "sigma-n-inc",
                                "+",
                                theme,
                                cx.listener(|this, _, _, cx| {
                                    this.proofs.sigma_n = (this.proofs.sigma_n + 1).min(20);
                                    cx.notify();
                                }),
                            ))
                            .child(
                                div()
                                    .px(px(10.0))
                                    .py(px(3.0))
                                    .rounded_full()
                                    .bg(to_gpui(theme.math.exact_badge))
                                    .font_family(MATH_FONT_FAMILY)
                                    .text_size(px(12.5))
                                    .text_color(to_gpui(theme.math.exact))
                                    .child(format_ground_set(sn)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(to_gpui(c.muted))
                                    .child(if is_tr {
                                        "Üreteç Kümeler G (örn. {0, 1}, {1, 2})"
                                    } else {
                                        "Generator Sets G (e.g. {0, 1}, {1, 2})"
                                    }),
                            )
                            .child(self.proofs.sigma_gens_input.clone()),
                    )
                    .child(match sigma_res {
                        Ok(generated) => {
                            let atoms_str = generated
                                .atoms
                                .iter()
                                .map(|&m| format_mask(m, sn))
                                .collect::<Vec<_>>()
                                .join(" ,  ");
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(px(10.0))
                                .child(info_tile(
                                    if is_tr {
                                        "Minimal Atomlar"
                                    } else {
                                        "Minimal Atoms"
                                    },
                                    atoms_str,
                                    theme,
                                ))
                                .child(info_tile(
                                    if is_tr {
                                        "Atom Sayısı k"
                                    } else {
                                        "Atom Count k"
                                    },
                                    generated.atom_count.to_string(),
                                    theme,
                                ))
                                .child(info_tile(
                                    "|σ(G)| = 2^k",
                                    generated.size.to_string(),
                                    theme,
                                ))
                        }
                        Err(e) => proof_error_banner(&e, theme),
                    }),
            )
            // 2. RealSet & Exact Lebesgue Measure Card
            .child(
                div()
                    .w_full()
                    .p(px(18.0))
                    .rounded(px(theme.radii.card))
                    .bg(to_gpui(c.card))
                    .border_1()
                    .border_color(to_gpui(c.border))
                    .shadow(card_shadow(theme))
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(to_gpui(c.muted))
                                    .child(if is_tr {
                                        "1B Gerçel Küme (RealSet)"
                                    } else {
                                        "1D Real Set (RealSet)"
                                    }),
                            )
                            .child(self.proofs.realset_input.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(6.0))
                            .children(
                                [
                                    "[0, 1] U [2, 3]",
                                    "cantor",
                                    "fat_cantor(1/3)",
                                    "harmonic",
                                    "Q",
                                    "R\\Q",
                                ]
                                .into_iter()
                                .enumerate()
                                .map(|(idx, ex)| {
                                    preset_chip(
                                        match idx {
                                            0 => "rs-pre-0",
                                            1 => "rs-pre-1",
                                            2 => "rs-pre-2",
                                            3 => "rs-pre-3",
                                            4 => "rs-pre-4",
                                            _ => "rs-pre-5",
                                        },
                                        ex,
                                        theme,
                                        cx.listener(move |this, _, window, cx| {
                                            this.proofs
                                                .realset_input
                                                .update(cx, |i, cx| i.set_text(ex, window, cx));
                                            cx.notify();
                                        }),
                                    )
                                }),
                            ),
                    )
                    .child(match rs_res {
                        Ok(cl) => {
                            let m_code = match &cl.measure {
                                MeasureValue::Finite(r) => format!("m(A) = {r}"),
                                MeasureValue::Infinite => "m(A) = inf".to_owned(),
                            };
                            let m_box = self.math_cache.borrow_mut().layout_code(
                                &m_code,
                                &ParseConfig::default(),
                                24.0,
                                ColorRole::Ink,
                            );
                            let props: [(&str, bool); 10] = if is_tr {
                                [
                                    ("Açık", cl.open),
                                    ("Kapalı", cl.closed),
                                    ("Sınırlı", cl.bounded),
                                    ("Tıkız (Compact)", cl.compact),
                                    ("Bağlantılı", cl.connected),
                                    ("Yoğun", cl.dense),
                                    ("Hiçbir Yerde Yoğun Değil", cl.nowhere_dense),
                                    ("Borel", cl.borel),
                                    ("F_σ", cl.f_sigma),
                                    ("G_δ", cl.g_delta),
                                ]
                            } else {
                                [
                                    ("Open", cl.open),
                                    ("Closed", cl.closed),
                                    ("Bounded", cl.bounded),
                                    ("Compact", cl.compact),
                                    ("Connected", cl.connected),
                                    ("Dense", cl.dense),
                                    ("Nowhere Dense", cl.nowhere_dense),
                                    ("Borel", cl.borel),
                                    ("F_σ", cl.f_sigma),
                                    ("G_δ", cl.g_delta),
                                ]
                            };
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(12.0))
                                .child(
                                    div()
                                        .p(px(12.0))
                                        .rounded(px(10.0))
                                        .bg(to_gpui(c.step_bg))
                                        .child(match m_box {
                                            Some(b) => render_math_box(b, theme),
                                            None => div()
                                                .font_family(MATH_FONT_FAMILY)
                                                .text_size(px(22.0))
                                                .text_color(to_gpui(c.text))
                                                .child(m_code),
                                        }),
                                )
                                .child(
                                    div().flex().flex_wrap().gap(px(7.0)).children(
                                        props.into_iter().map(|(lbl, yes)| {
                                            let badge_col = if yes {
                                                theme.math.verdict_proven
                                            } else {
                                                c.muted
                                            };
                                            div()
                                                .px(px(10.0))
                                                .py(px(5.0))
                                                .rounded_full()
                                                .bg(to_gpui(if yes {
                                                    c.chip_done_bg
                                                } else {
                                                    c.bg
                                                }))
                                                .border_1()
                                                .border_color(to_gpui(if yes {
                                                    badge_col.with_alpha(0.4)
                                                } else {
                                                    c.border
                                                }))
                                                .text_size(px(11.5))
                                                .font_weight(if yes {
                                                    gpui::FontWeight::SEMIBOLD
                                                } else {
                                                    gpui::FontWeight::NORMAL
                                                })
                                                .text_color(to_gpui(badge_col))
                                                .child(format!(
                                                    "{} {lbl}",
                                                    if yes { "✓" } else { "✕" }
                                                ))
                                        }),
                                    ),
                                )
                        }
                        Err(e) => proof_error_banner(&e, theme),
                    }),
            )
    }

    fn render_groups_rings(&self, theme: &Theme, cx: &mut Context<'_, Self>) -> gpui::Div {
        let c = theme.colors;
        let is_tr = self.lang == LangDto::Tr;
        let active = self.proofs.algebra_preset;
        let report = evaluate_algebra_preset(active);

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(proof_section_header(
                if is_tr {
                    "Sonlu Gruplar, Halkalar & Cisimler (Cayley Tabloları)"
                } else {
                    "Finite Groups, Rings & Fields (Cayley Tables)"
                },
                if is_tr {
                    "Kapalılık, birleşmelilik (somut karşı-örnekli), birim, tersler, değişmelilik, eleman mertebeleri, alt gruplar, normal alt gruplar, sıfır bölenler ve cisim doğrulaması."
                } else {
                    "Verifies closure, associativity (with concrete witness), identity, inverses, commutativity, element orders, subgroups, normal subgroups, zero divisors, and field axioms."
                },
                theme,
            ))
            // Preset selector bar
            .child(
                div()
                    .w_full()
                    .p(px(14.0))
                    .rounded(px(theme.radii.card))
                    .bg(to_gpui(c.card))
                    .border_1()
                    .border_color(to_gpui(c.border))
                    .shadow(card_shadow(theme))
                    .flex()
                    .flex_wrap()
                    .gap(px(7.0))
                    .children(AlgebraPreset::ALL.into_iter().enumerate().map(|(idx, pre)| {
                        let sel = pre == active;
                        div()
                            .id(("alg-preset", idx))
                            .cursor_pointer()
                            .px(px(11.0))
                            .py(px(6.0))
                            .rounded(px(8.0))
                            .bg(to_gpui(if sel {
                                c.chip_primary_bg
                            } else {
                                c.bg
                            }))
                            .border_1()
                            .border_color(to_gpui(if sel {
                                c.chip_primary_bg
                            } else {
                                c.border
                            }))
                            .text_size(px(12.0))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(to_gpui(if sel {
                                c.chip_primary_text
                            } else {
                                c.text
                            }))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.proofs.algebra_preset = pre;
                                cx.notify();
                            }))
                            .child(pre.label(is_tr))
                    })),
            )
            // Report body
            .child(match report {
                Ok(AlgebraReport::Group { name, table, res }) => {
                    let badge_col = if res.valid {
                        theme.math.verdict_proven
                    } else {
                        theme.math.verdict_refuted
                    };
                    let orders_str = res
                        .element_orders
                        .iter()
                        .enumerate()
                        .map(|(el, &ord)| format!("ord({el})={ord}"))
                        .collect::<Vec<_>>()
                        .join(" · ");
                    let sub_str = res
                        .subgroups
                        .iter()
                        .map(|sg| {
                            format!(
                                "{{{}}}",
                                sg.iter()
                                    .map(usize::to_string)
                                    .collect::<Vec<_>>()
                                    .join(",")
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("  ");
                    let norm_str = res
                        .normal_subgroups
                        .iter()
                        .map(|sg| {
                            format!(
                                "{{{}}}",
                                sg.iter()
                                    .map(usize::to_string)
                                    .collect::<Vec<_>>()
                                    .join(",")
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("  ");
                    div()
                        .w_full()
                        .p(px(18.0))
                        .rounded(px(theme.radii.card))
                        .bg(to_gpui(c.card))
                        .border_1()
                        .border_color(to_gpui(badge_col.with_alpha(0.45)))
                        .shadow(card_shadow(theme))
                        .flex()
                        .flex_col()
                        .gap(px(14.0))
                        .child(
                            div()
                                .text_size(px(15.0))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(to_gpui(badge_col))
                                .child(format!(
                                    "{} {name}",
                                    if res.valid { "✓" } else { "✕" }
                                )),
                        )
                        .when_some(res.counterexample.clone(), |col, ce| {
                            col.child(proof_error_banner(&ce, theme))
                        })
                        .child(render_cayley_table("·", &table, theme))
                        .when(res.valid, |col| {
                            let ab_note = res
                                .non_abelian_witness
                                .map(|(a, b)| format!("{a}·{b} ≠ {b}·{a}"));
                            col.child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(8.0))
                                    .child(info_tile(
                                        if is_tr { "Mertebe |G|" } else { "Order |G|" },
                                        res.order.to_string(),
                                        theme,
                                    ))
                                    .child(info_tile(
                                        if is_tr { "Birim e" } else { "Identity e" },
                                        res.identity
                                            .map_or_else(|| "—".to_owned(), |e| e.to_string()),
                                        theme,
                                    ))
                                    .child(axiom_check_card(
                                        if is_tr {
                                            "Değişmeli (Abelian)"
                                        } else {
                                            "Abelian (Commutative)"
                                        },
                                        "∀ a,b: a·b = b·a",
                                        res.abelian,
                                        ab_note.as_deref(),
                                        theme,
                                    )),
                            )
                            .child(info_tile(
                                if is_tr {
                                    "Eleman Mertebeleri"
                                } else {
                                    "Element Orders"
                                },
                                orders_str,
                                theme,
                            ))
                            .child(info_tile(
                                if is_tr {
                                    "Alt Gruplar"
                                } else {
                                    "Subgroups"
                                },
                                sub_str,
                                theme,
                            ))
                            .child(info_tile(
                                if is_tr {
                                    "Normal Alt Gruplar (N ◁ G)"
                                } else {
                                    "Normal Subgroups (N ◁ G)"
                                },
                                norm_str,
                                theme,
                            ))
                        })
                }
                Ok(AlgebraReport::Ring {
                    name,
                    add_table,
                    mul_table,
                    res,
                }) => {
                    let badge_col = if res.valid {
                        theme.math.verdict_proven
                    } else {
                        theme.math.verdict_refuted
                    };
                    let units_str = format!(
                        "{{{}}}",
                        res.units
                            .iter()
                            .map(usize::to_string)
                            .collect::<Vec<_>>()
                            .join(", ")
                    );
                    let zd_str = if res.zero_divisors.is_empty() {
                        if is_tr { "Yok (∅)".to_owned() } else { "None (∅)".to_owned() }
                    } else {
                        res.zero_divisors
                            .iter()
                            .map(|(a, b)| format!("{a}×{b}=0"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    };
                    div()
                        .w_full()
                        .p(px(18.0))
                        .rounded(px(theme.radii.card))
                        .bg(to_gpui(c.card))
                        .border_1()
                        .border_color(to_gpui(badge_col.with_alpha(0.45)))
                        .shadow(card_shadow(theme))
                        .flex()
                        .flex_col()
                        .gap(px(14.0))
                        .child(
                            div()
                                .text_size(px(15.0))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(to_gpui(badge_col))
                                .child(format!(
                                    "{} {name}",
                                    if res.valid { "✓" } else { "✕" }
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(px(16.0))
                                .child(render_cayley_table("+", &add_table, theme))
                                .child(render_cayley_table("×", &mul_table, theme)),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(px(8.0))
                                .child(axiom_check_card(
                                    if is_tr { "Değişmeli Halka" } else { "Commutative Ring" },
                                    "a × b = b × a",
                                    res.commutative,
                                    None,
                                    theme,
                                ))
                                .child(axiom_check_card(
                                    if is_tr { "Tamlık Bölgesi" } else { "Integral Domain" },
                                    if is_tr {
                                        "Sıfır bölen yok"
                                    } else {
                                        "No zero divisors"
                                    },
                                    res.is_integral_domain,
                                    None,
                                    theme,
                                ))
                                .child(axiom_check_card(
                                    if is_tr { "Cisim (Field)" } else { "Field" },
                                    if is_tr {
                                        "0 dışı her elemanın tersi var"
                                    } else {
                                        "Every nonzero element is a unit"
                                    },
                                    res.is_field,
                                    None,
                                    theme,
                                ))
                                .child(info_tile(
                                    if is_tr { "Birimler (R×)" } else { "Units (R×)" },
                                    units_str,
                                    theme,
                                ))
                                .child(info_tile(
                                    if is_tr {
                                        "Sıfır Bölenler"
                                    } else {
                                        "Zero Divisors"
                                    },
                                    zd_str,
                                    theme,
                                )),
                        )
                }
                Err(msg) => proof_error_banner(&msg, theme),
            })
    }
}

// ============================================================================
// Clean Shared Visual Helpers
// ============================================================================

fn humanize_proof_method(method: &str, is_tr: bool) -> String {
    match method {
        "domain_hole" => if is_tr {
            "Tanım kümesi tekilliği (bölme veya logaritma tanım boşluğu)"
        } else {
            "Domain singularity (expression undefined at a point in its domain)"
        }
        .to_owned(),
        "symbolic_identity" => if is_tr {
            "Sembolik cebirsel özdeşlik sadeleştirmesi"
        } else {
            "Symbolic algebraic identity simplification"
        }
        .to_owned(),
        "quadratic_complete_square" => if is_tr {
            "Tam kareye tamamlama ile gerçel işaret analizi"
        } else {
            "Real sign analysis via completing the square"
        }
        .to_owned(),
        "propositional_truth_table" => if is_tr {
            "Kesin önermeler mantığı doğruluk tablosu"
        } else {
            "Exhaustive propositional logic truth table"
        }
        .to_owned(),
        "lebesgue_measure" => if is_tr {
            "Kesin 1B Tarski / Lebesgue ölçü hesabı"
        } else {
            "Exact 1D Tarski / Lebesgue measure evaluation"
        }
        .to_owned(),
        "real_set_property" => if is_tr {
            "Gerçel küme topolojik / Borel sınıflandırması"
        } else {
            "Real-set topological / Borel classification"
        }
        .to_owned(),
        "numeric_counterexample" => if is_tr {
            "Sayısal nokta değerlendirmesiyle karşı-örnek"
        } else {
            "Counterexample found by exact/numeric point evaluation"
        }
        .to_owned(),
        "step_proof_checker" => if is_tr {
            "Adım adım etkileşimli ispat doğrulayıcı"
        } else {
            "Line-by-line interactive proof checker"
        }
        .to_owned(),
        "eps_delta_limit" => if is_tr {
            "1B ε–δ limit tanımı doğrulayıcısı"
        } else {
            "1D ε–δ limit definition verifier"
        }
        .to_owned(),
        other => other.replace('_', " "),
    }
}

fn render_verdict_banner(v: &Verdict, is_tr: bool, theme: &Theme) -> gpui::Div {
    let c = theme.colors;
    let (badge, accent, detail, ce) = match v {
        Verdict::Proven {
            method,
            certificate,
        } => {
            let pretty = humanize_proof_method(method, is_tr);
            (
                if is_tr {
                    "✓ İSPATLANDI (PROVEN)"
                } else {
                    "✓ PROVEN"
                },
                theme.math.verdict_proven,
                match certificate {
                    Some(cert) => format!("{pretty} · {cert}"),
                    None => pretty,
                },
                None,
            )
        }
        Verdict::Refuted {
            method,
            counterexample,
        } => (
            if is_tr {
                "✕ ÇÜRÜTÜLDÜ (REFUTED)"
            } else {
                "✕ REFUTED"
            },
            theme.math.verdict_refuted,
            humanize_proof_method(method, is_tr),
            Some(counterexample.clone()),
        ),
        Verdict::Unknown { reason } => (
            if is_tr {
                "? BELİRSİZ (UNKNOWN)"
            } else {
                "? UNKNOWN"
            },
            theme.math.verdict_unknown,
            reason.clone(),
            None,
        ),
    };

    div()
        .w_full()
        .p(px(18.0))
        .rounded(px(theme.radii.card))
        .bg(to_gpui(c.card))
        .border_1()
        .border_color(to_gpui(accent.with_alpha(0.55)))
        .shadow(card_shadow(theme))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
                .text_size(px(16.0))
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(to_gpui(accent))
                .child(badge),
        )
        .child(
            div()
                .text_size(px(12.5))
                .text_color(to_gpui(c.text))
                .child(detail),
        )
        .when_some(ce, |col, witness| {
            col.child(
                div()
                    .mt(px(4.0))
                    .p(px(11.0))
                    .rounded(px(9.0))
                    .bg(to_gpui(c.step_bg))
                    .border_1()
                    .border_color(to_gpui(accent.with_alpha(0.4)))
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_size(px(11.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(to_gpui(accent))
                            .child(if is_tr {
                                "Somut Karşı-Örnek"
                            } else {
                                "Concrete Counterexample"
                            }),
                    )
                    .child(
                        div()
                            .font_family(CODE_FONT_FAMILY)
                            .text_size(px(13.0))
                            .text_color(to_gpui(c.text))
                            .child(witness),
                    ),
            )
        })
}

fn render_cayley_table(op: &'static str, table: &[Vec<usize>], theme: &Theme) -> gpui::Div {
    let c = theme.colors;
    let n = table.len();
    div()
        .p(px(10.0))
        .rounded(px(10.0))
        .bg(to_gpui(c.step_bg))
        .border_1()
        .border_color(to_gpui(c.border))
        .flex()
        .flex_col()
        .gap(px(3.0))
        // Header row
        .child(
            div()
                .flex()
                .gap(px(3.0))
                .child(
                    div()
                        .w(px(28.0))
                        .h(px(24.0))
                        .rounded(px(4.0))
                        .bg(to_gpui(c.card))
                        .flex()
                        .items_center()
                        .justify_center()
                        .font_family(MATH_FONT_FAMILY)
                        .text_size(px(13.0))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(to_gpui(c.primary))
                        .child(op),
                )
                .children((0..n).map(|j| {
                    div()
                        .w(px(28.0))
                        .h(px(24.0))
                        .rounded(px(4.0))
                        .bg(to_gpui(c.card))
                        .flex()
                        .items_center()
                        .justify_center()
                        .font_family(CODE_FONT_FAMILY)
                        .text_size(px(11.5))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(to_gpui(c.muted))
                        .child(j.to_string())
                })),
        )
        // Body rows
        .children(table.iter().enumerate().map(|(i, row)| {
            div()
                .flex()
                .gap(px(3.0))
                .child(
                    div()
                        .w(px(28.0))
                        .h(px(24.0))
                        .rounded(px(4.0))
                        .bg(to_gpui(c.card))
                        .flex()
                        .items_center()
                        .justify_center()
                        .font_family(CODE_FONT_FAMILY)
                        .text_size(px(11.5))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(to_gpui(c.muted))
                        .child(i.to_string()),
                )
                .children(row.iter().map(|&val| {
                    div()
                        .w(px(28.0))
                        .h(px(24.0))
                        .rounded(px(4.0))
                        .bg(to_gpui(c.bg))
                        .flex()
                        .items_center()
                        .justify_center()
                        .font_family(CODE_FONT_FAMILY)
                        .text_size(px(12.0))
                        .text_color(to_gpui(c.text))
                        .child(val.to_string())
                }))
        }))
}

fn axiom_check_card(
    title: &'static str,
    desc: &'static str,
    passed: bool,
    witness: Option<&str>,
    theme: &Theme,
) -> gpui::Div {
    let c = theme.colors;
    let accent = if passed {
        theme.math.verdict_proven
    } else {
        theme.math.verdict_refuted
    };
    div()
        .min_w(px(188.0))
        .flex_1()
        .p(px(10.0))
        .rounded(px(9.0))
        .bg(to_gpui(c.step_bg))
        .border_1()
        .border_color(to_gpui(accent.with_alpha(0.35)))
        .flex()
        .flex_col()
        .gap(px(3.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_size(px(12.5))
                        .text_color(to_gpui(accent))
                        .child(if passed { "✓" } else { "✕" }),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(to_gpui(c.text))
                        .child(title),
                ),
        )
        .child(
            div()
                .text_size(px(10.5))
                .text_color(to_gpui(c.muted))
                .child(desc),
        )
        .when_some(witness, |col, w| {
            col.child(
                div()
                    .mt(px(2.0))
                    .font_family(CODE_FONT_FAMILY)
                    .text_size(px(11.0))
                    .text_color(to_gpui(accent))
                    .child(w.to_owned()),
            )
        })
}

fn info_tile(label: &'static str, value: String, theme: &Theme) -> gpui::Div {
    let c = theme.colors;
    div()
        .min_w(px(140.0))
        .px(px(12.0))
        .py(px(8.0))
        .rounded(px(9.0))
        .bg(to_gpui(c.step_bg))
        .border_1()
        .border_color(to_gpui(c.border))
        .flex()
        .flex_col()
        .gap(px(2.0))
        .child(
            div()
                .text_size(px(10.5))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(to_gpui(c.muted))
                .child(label),
        )
        .child(
            div()
                .font_family(CODE_FONT_FAMILY)
                .text_size(px(13.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(to_gpui(c.text))
                .child(value),
        )
}

fn proof_section_header(title: &'static str, subtitle: &'static str, theme: &Theme) -> gpui::Div {
    let c = theme.colors;
    div()
        .flex()
        .flex_col()
        .gap(px(3.0))
        .child(
            div()
                .text_size(px(20.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(to_gpui(c.text))
                .child(title),
        )
        .child(
            div()
                .text_size(px(12.5))
                .text_color(to_gpui(c.muted))
                .child(subtitle),
        )
}

fn mode_pill(
    id: &'static str,
    label: &'static str,
    active: bool,
    theme: &Theme,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let c = theme.colors;
    div()
        .id(id)
        .cursor_pointer()
        .px(px(12.0))
        .py(px(6.0))
        .rounded_full()
        .bg(to_gpui(if active { c.chip_primary_bg } else { c.bg }))
        .border_1()
        .border_color(to_gpui(if active { c.chip_primary_bg } else { c.border }))
        .text_size(px(12.0))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(to_gpui(if active { c.chip_primary_text } else { c.text }))
        .on_click(on_click)
        .child(label)
}

fn accent_btn(
    id: &'static str,
    label: &'static str,
    theme: &Theme,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let c = theme.colors;
    div()
        .id(id)
        .cursor_pointer()
        .flex_shrink_0()
        .px(px(14.0))
        .py(px(8.0))
        .rounded(px(9.0))
        .bg(to_gpui(c.chip_primary_bg))
        .text_size(px(12.5))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(to_gpui(c.chip_primary_text))
        .on_click(on_click)
        .child(label)
}

fn preset_chip(
    id: &'static str,
    label: &'static str,
    theme: &Theme,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let c = theme.colors;
    div()
        .id(id)
        .cursor_pointer()
        .px(px(9.0))
        .py(px(4.0))
        .rounded(px(8.0))
        .bg(to_gpui(c.bg))
        .border_1()
        .border_color(to_gpui(c.border))
        .text_size(px(11.5))
        .text_color(to_gpui(c.text))
        .on_click(on_click)
        .child(label)
}

fn stepper_btn(
    id: &'static str,
    label: &'static str,
    theme: &Theme,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let c = theme.colors;
    div()
        .id(id)
        .cursor_pointer()
        .w(px(26.0))
        .h(px(26.0))
        .rounded(px(7.0))
        .bg(to_gpui(c.bg))
        .border_1()
        .border_color(to_gpui(c.border))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(14.0))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(to_gpui(c.text))
        .on_click(on_click)
        .child(label)
}

fn proof_error_banner(msg: &str, theme: &Theme) -> gpui::Div {
    let c = theme.colors;
    div()
        .w_full()
        .p(px(12.0))
        .rounded(px(10.0))
        .bg(to_gpui(c.step_bg))
        .border_1()
        .border_color(to_gpui(theme.math.error.with_alpha(0.45)))
        .text_size(px(12.5))
        .text_color(to_gpui(theme.math.error))
        .child(msg.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn topology_family_parser_accepts_natural_braces_and_json_arrays() {
        let a = parse_subset_family("{}, {0}, {0, 1}, {0, 1, 2}", 3).unwrap();
        let b = parse_subset_family("[[], [0], [0, 1], [0, 1, 2]]", 3).unwrap();
        assert_eq!(a, b);
        assert_eq!(a, vec![0b000, 0b001, 0b011, 0b111]);
    }

    #[test]
    fn topology_inspector_verifies_sierpinski_discrete_and_missing_union_counterexample() {
        let sier = inspect_topology(2, "{}, {1}, {0, 1}", "{1}").unwrap();
        assert!(sier.check.valid && sier.check.t0 && !sier.check.t1 && sier.check.connected);
        assert_eq!(sier.interior.as_deref(), Some("{1}"));
        assert_eq!(sier.closure.as_deref(), Some("{0, 1}"));
        assert_eq!(sier.boundary.as_deref(), Some("{0}"));

        let bad = inspect_topology(3, "{}, {0}, {1}, {0, 1, 2}", "{0}").unwrap();
        assert!(!bad.check.valid);
        assert!(bad.has_empty && bad.has_full && !bad.union_closed);
        assert!(bad.union_witness.as_deref().unwrap().contains("{0, 1}"));
    }

    #[test]
    fn algebra_presets_all_evaluate_with_expected_properties() {
        for pre in AlgebraPreset::ALL {
            let rep = evaluate_algebra_preset(pre).unwrap();
            match (pre, rep) {
                (AlgebraPreset::S3Group, AlgebraReport::Group { res, .. }) => {
                    assert!(res.valid && !res.abelian && res.order == 6);
                }
                (AlgebraPreset::NonAssociative, AlgebraReport::Group { res, .. }) => {
                    assert!(!res.valid && res.counterexample.is_some());
                }
                (AlgebraPreset::Z6Ring, AlgebraReport::Ring { res, .. }) => {
                    assert!(res.valid && !res.is_integral_domain && !res.zero_divisors.is_empty());
                }
                (AlgebraPreset::F5Field, AlgebraReport::Ring { res, .. }) => {
                    assert!(res.valid && res.is_field && res.is_integral_domain);
                }
                _ => {}
            }
        }
    }
}
