# 03 — Core Engine Architecture

> [!NOTE]
> **Status: Locked (K1–K10).** This document specifies the MathRix computation engine: CAS, arithmetic, licensing, the operation registry, the structure/proof engine, process isolation, FFI, numerics, GPU dispatch and extensibility. It is a design document; it describes architecture, not existing code. Effort estimates assume one developer working full time and may deviate by ±50%. There are no open questions at this stage. The next layer, external AI integration (MCP / CLI / live IPC), is specified in [04-external-ai-mcp-ipc.md](04-external-ai-mcp-ipc.md).
>
> Related documents: [00-overview.md](00-overview.md) · [01-brand-and-design-system.md](01-brand-and-design-system.md) · [02-ui-and-2d-editor.md](02-ui-and-2d-editor.md) · [05-curriculum-map.md](05-curriculum-map.md) · [ROADMAP](../ROADMAP.md)

---

## 0. Locked Decisions (At a Glance)

| # | Decision | Lock | ADR |
| :-: | :--- | :--- | :--- |
| K1 | **Brain** | Rust. Expression representation, parsing, simplification, the rule engine, step traces, solvers, the 1000+ operation registry and the structure/proof engine are all written in Rust. | [ADR-0001](../adr/ADR-0001.md) |
| K2 | **Number and polynomial power** | **FLINT 3** (including Arb and Calcium). Used only inside the isolated worker process, through a bridge DLL loaded at runtime. | [ADR-0001](../adr/ADR-0001.md) |
| K3 | **Licensing** | The application, CAS, structure/proof engine and worker are **GPL-3.0-or-later**. Standalone infrastructure crates are **MIT OR Apache-2.0** (§6). | [ADR-0002](../adr/ADR-0002.md) |
| K4 | **FLINT supply on Windows** | Development: pure Rust, a single `cargo build`. Release: conda-forge/pixi `libflint` (win-64) + `libloading` bridge. Fallback: vcpkg `flint:x64-windows`. | [ADR-0001](../adr/ADR-0001.md) |
| K5 | **Legacy C++ library** | **Dropped.** No bridge, no port. The architecture is built from scratch. | [ADR-0001](../adr/ADR-0001.md) |
| K6 | **Step honesty** | No fake steps. Where steps cannot be produced, an "Algorithmic result ✓ verified" (Algoritmik sonuç ✓ doğrulandı) badge is shown. | [ADR-0005](../adr/ADR-0005.md) |
| K7 | **Default domain** | **ℝ + Degree (°)**. `ℝ/ℂ` and `Degree/Radian` are toggled with one click in the top bar. CoreIR always stores radians (§3.3). The decimal separator is a user setting: `Auto \| Dot \| Comma` (§3.3). | [ADR-0008](../adr/ADR-0008.md) |
| K8 | **Hardware** | Exact, symbolic and verification work always runs on the CPU (Rust + FLINT). The GPU (`wgpu`) is used for visualization and verified bulk numerics; the choice is automatic and silent (§11). | [ADR-0007](../adr/ADR-0007.md) |
| K9 | **University curriculum** | `mathrix-structures` + `mathrix-proof` crates: Proven / Counterexample / Undecided (§12). Lean 4 at a later stage. | [ADR-0011](../adr/ADR-0011.md) |
| K10 | **Red line** | The UI stays clean: at most 3–4 contextual chips per cell (+ `⋯`), the curriculum is visible only via `Ctrl+K` and the "Courses" (Dersler) drawer, and hardware selection is invisible (§15). | [ADR-0009](../adr/ADR-0009.md) |

---

## 1. Requirements Mapped to Architecture

| # | Requirement | Architectural answer | Honest limit |
| :-: | :--- | :--- | :--- |
| 1 | Exact + Decimal | Symbolic exact form in `CoreIR` + ball evaluation with **guaranteed digits** (§4) | Zero testing is undecidable in general (Richardson's theorem). In that case the result is `Unknown`. |
| 2 | Very large numbers | `dashu` in the IR, FLINT for heavy work (FFT multiplication, ECM/QS, APR-CL) | 1M digits of π and proven primality require FLINT |
| 3 | Step-by-step | Rust rule engine + `Step` trace + verification of oracle results (§7) | No pedagogical steps for Risch, Gruntz or large factorizations; a badge is shown instead |
| 4 | No freezing + cancellation | Lightweight in-process pool + 2 isolated workers + real process kill (§9) | IPC has a cost; session state must be replayed |
| 5 | 1000+ operations | Declarative `OpSpec` / `PropSpec` registry (§8) | 0.5–2 days per op. 1000 ops take years. |
| 6 | Hybrid Rust + C | The only C dependency is FLINT/GMP/MPFR, via a C-ABI bridge DLL (§10) | Building GMP on Windows is painful |
| 7 | Reusable crates + future hooks | `units`/`ode`/`plot`/`linalg`/`gpu`/`geom` are MIT/Apache. Rules carry a `lean_lemma` tag. | The Lean hook depends on the assumption system |
| 8 | CPU SIMD + multi-core + GPU | `HardwarePlanner` + precision contract + Freivalds verification (§11) | WGSL has no f64. The GPU loses on small jobs. |
| 9 | University curriculum + property/proof evaluation | 3 layers: decision + certificate, proof notebook, Lean (§12) | Honestly `Undecided` on abstract and arbitrary statements |

---

## 2. System Architecture

```mermaid
flowchart TD
    subgraph UI["mathrix-app (GPUI, main process)"]
        ED["Editor: SourceDoc / EditTree"]
        SYN["mathrix-syntax: incremental parse"]
        CLS["mathrix-classify: sub-1 ms chips, at most 3-4"]
        VM["mathrix-eval-vm: f64x4 + Interval64 bytecode"]
        GPUA["mathrix-gpu: wgpu compute"]
        PLOT["mathrix-plot (gpui-plot)"]
        NUM["mathrix-linalg (faer) + mathrix-ode"]
        SUP["Supervisor: SessionLog, RSS watchdog, cancellation"]
        HWP["HardwarePlanner: silent CPU/GPU selection"]
    end

    subgraph EXT["Outside world"]
        CLI["mathrix-cli"]
        MCP["mathrix-mcp (JSON-RPC 2.0)"]
        AI["External AI agents"]
    end

    subgraph WK["mathrix --worker (isolated process x2: interactive + heavy)"]
        ENG["mathrix-engine: job API"]
        IR["mathrix-ir: hash-consed arena DAG"]
        RUL["mathrix-rules: pattern matching + rewrite + Step"]
        CAS["simplify / calculus / solve"]
        STR["mathrix-structures: sets, families, algebraic structures, sequences, distributions"]
        PRF["mathrix-proof: Verdict, certificates, theorem library"]
        REG["mathrix-registry + ops-* (OpSpec / PropSpec)"]
        EVAL["mathrix-eval: exact/decimal, zero test, verify"]
        NUMP["mathrix-num: dashu + pure Rust ball"]
        GPUW["mathrix-gpu: bulk GEMM / Monte Carlo"]
        LOAD["libloading bridge loader"]
    end

    subgraph NAT["Dynamic native bridge (separate DLL/dylib/so)"]
        FB["mathrix_flint_bridge: C-ABI shim"]
        FL["FLINT 3 + GMP + MPFR (LGPL-3.0+)"]
    end

    ED --> SYN --> CLS
    SYN -- "lightweight IR lowering" --> VM
    VM --> GPUA
    VM -- "2D f64x4 / Interval64" --> PLOT
    GPUA -- "zero-copy VRAM" --> PLOT
    NUM --> PLOT
    HWP --> GPUA
    HWP --> NUM
    SYN -- "job submission" --> SUP
    SUP -- "internal binary IPC (MXP1 + postcard)" --> ENG
    AI --> MCP
    AI --> CLI
    CLI -- "same internal protocol" --> ENG
    MCP -- "same internal protocol" --> ENG
    MCP -. "live plot IPC (optional)" .-> SUP
    ENG --> CAS
    ENG --> STR
    STR --> PRF
    STR --> CAS
    CAS --> REG
    STR --> REG
    CAS --> RUL --> IR
    CAS --> EVAL --> NUMP
    EVAL --> REG
    EVAL --> LOAD
    CAS --> LOAD
    STR --> LOAD
    CAS --> GPUW
    LOAD --> FB --> FL
```

**Core rule:** the execution route is chosen by **risk, not by language**. Every job that touches the CAS, and every numeric job estimated to take longer than roughly 200 ms, runs in a worker process. Only the following stay in the main process: parsing, chip classification, plot bytecode, GPU visualization and tightly budgeted `faer`/ODE previews.

---

## 3. Mathematical Representation

See [ADR-0003](../adr/ADR-0003.md) (four-layer representation + arena).

### 3.1 Four layers

| Layer | What it holds | Why it is separate |
| :--- | :--- | :--- |
| **`SourceDoc` / `EditTree`** | The raw structure the user typed: empty slots, parentheses, 2D templates, unevaluated input such as `(2+4)/2` | **Never mutated.** Unevaluated history is preserved here. A half-typed expression never causes a crash. |
| **`SurfaceAST`** | A semantic tree faithful to what the user wrote: `√8`, `x/2`, term order, source spans, `AngleUnit` markers | Step-by-step display must start from the form the user wrote |
| **`CoreIR`** | Canonical form: n-ary `Add`/`Mul` flattened, `a−b → a+(−1)·b`, `a/b → a·b⁻¹`, `√x → x^(1/2)`, deterministic total ordering, **radians** | The single correct form for equality, caching and rule matching |
| **`DisplayIR`** | De-canonicalized form (`x·y⁻¹ → x/y`, polynomials in descending degree, `30°` display in degree mode). Targets: 2D layout, LaTeX, Typst, MathRix code, MathML. | The canonical form is unreadable for humans |

### 3.2 CoreIR design
- **Hash-consed arena DAG:** nodes are identified by `ExprId(u32)` and are immutable. Structural equality costs O(1). Common subexpressions are shared. Memo caches keyed by `ExprId` are kept for derivatives, simplification and numeric values.
- **Per-job arena:** each job uses its own arena, single-threaded and lock-free. Persistent results are re-interned into the session arena. There is no global locked interner.
- **Determinism:** ordering is based on structure, not on IDs, pointers or hash seeds. The same input produces bit-identical output on every platform.
- **Minimal automatic simplification** (Cohen level). `expand`, `factor`, `together`, `apart`, `radsimp` and `trigsimp` run only when requested.
- **The assumption system is mandatory:** assumptions such as `real`, `positive`, `integer`, `nonzero`, and branch cuts, are part of the IR. The rewrite `√(x²) = |x|` can only be done correctly with this information.
- **Units:** a `Quantity(value, unit)` node carries a dimension vector. For example, `5 m/s · 3 s = 15 m`.
- **Structure types** (§12) are first-class nodes in the same arena: `SetExpr`, `FamilyExpr`, `AlgStruct`, `RelFn`, `SeqExpr`, `SeriesExpr`, `DistExpr`.

### 3.3 Default domain, angle semantics and number formatting (K7)

See [ADR-0008](../adr/ADR-0008.md).

- **ℝ mode:**
  - `√(−4)` → "Undefined in ℝ" (ℝ'de tanımsız), accompanied by a "Compute in ℂ" (ℂ'de hesapla) chip.
  - `∛(−8) = −2` (real branch). In ℂ mode the same expression yields the principal branch, `1+√3 i`. This difference is stated explicitly in the steps.
  - Polynomial roots are shown with real roots only; a "Complex roots" (Karmaşık kökler) chip is offered separately.
- **Degree mode is global and consistent** (TI-Nspire semantics):
  - CoreIR stores radians; `° = π/180` is a constant.
  - In degree mode, `sin(x)` means `sin(πx/180)`. So after defining `f(x)=sin x`, `f(30) = 1/2`, with no inconsistency.
  - In calculus, the `π/180` chain factor is applied automatically and shown in the steps: `d/dx sin x = (π/180)·cos x`.
  - When a derivative, integral, series or limit is computed with degree mode on, a calm one-line notice and a "Switch to radians" (Radyana geç) chip appear.
- **In the external API (MCP/CLI), `angle_unit` and `domain` fields are always explicit.** Defaults follow mathematical convention: `angle_unit: "rad"` and `domain: "real"`. The mode is recorded in the `SessionLog`; this keeps the worker stateless.
- **Decimal separator (user setting `Auto | Dot | Comma`):**
  - `Auto` follows the operating system locale; `Dot` and `Comma` force the choice.
  - The setting applies only to UI display and linear input in the GUI. When the comma is the decimal mark, the argument separator in linear input becomes `;` (for example `max(1,5; 2)`).
  - **Code Mode, the CLI and MCP always use `.` as the decimal mark and `,` as the argument separator**, regardless of the setting. Code is portable and the machine contract is locale-independent.
  - The separator is resolved at the input/display boundary (`mathrix-syntax` linear lexer and `DisplayIR` rendering). It never reaches `CoreIR` or the worker protocol.

### 3.4 Number tower

| Type | Representation | Backend (development / release) |
| :--- | :--- | :--- |
| `SmallInt` | i64 fast path | Rust |
| `BigInt` / `BigRat` | arbitrary integer/rational | `dashu` / FLINT `fmpz`/`fmpq` for heavy work |
| `Algebraic` | minimal polynomial + isolating ball | limited Rust / FLINT `qqbar` |
| `BigFloat(prec)` | correctly rounded binary floating point | `dashu-float` / `arb` |
| `Ball` | midpoint ± radius, rigorous | simple Rust ball / FLINT `arb`/`acb` |
| `Complex*` | complex variants | same |
| Constants | `π, e, γ, i, ∞, °` | symbolic |

`2 + 2√2` is stored in CoreIR as `Add(2, Mul(2, Pow(2, 1/2)))`. `qqbar` is used only for canonical verification and comparison.

---

## 4. Exact + Decimal Pipeline

See [ADR-0004](../adr/ADR-0004.md) (exact + ball + three-valued zero test).

```mermaid
flowchart LR
    A["Input: SurfaceAST"] --> B["CoreIR canonical"]
    B --> C["Exact simplification: radicals, rationals, trig table"]
    C --> D["Exact result: 2 + 2√2"]
    D --> E["Ball evaluation, prec p"]
    E --> F{"radius below 10^-d?"}
    F -- "no, and p below p_max: p = 2p" --> E
    F -- "yes" --> G["Guaranteed digits: ≈ 4.828427124746190..."]
    F -- "no, and p at p_max" --> K["± interval or Unknown"]
    D --> H["Zero test: True / False / Unknown"]
```

- **Guaranteed digits:** ball evaluation is repeated with precision doubling on each round (the Arb approach). Every digit shown on screen is correct. **A `p_max` ceiling is mandatory:** if the result is exactly zero, or lies exactly on a rounding boundary, the loop never terminates on its own. When the ceiling is reached, the result is shown as a `±` interval.
- **Radical simplification:**
  - Perfect-power extraction: `√8 → 2√2`.
  - Denominator rationalization.
  - Nested radical denesting: via the `√(a±√b)` formula, plus the Landau/BFHT algorithms in limited scope. Example: `√(3+2√2) = 1+√2`.
- **Exact trigonometry:**
  - A table is used for multiples of `π/12, π/10, π/8, π/5` (multiples of 15°, 18°, 22.5°, 36° in degree mode).
  - General `cos(pπ/q)` values are computed exactly with `qqbar`.
  - `cos(π/9)` cannot be written with real radicals (*casus irreducibilis*), so it is left as is.
- **Three-valued zero test:** the following steps are tried in order.
  1. Structural equality.
  2. If the ball excludes 0, the expression is provably ≠ 0.
  3. If the expression is algebraic, `qqbar` decides exactly.
  4. Calcium `ca` is tried.
  5. If free variables are present, a fixed-seed Schwartz–Zippel point test is run. A nonzero value gives a definite `False` (counterexample). A zero value **is not a proof**; the result is `Unknown` / `numerically_consistent`.
  6. If none of the above decides, `Unknown`.
- **Huge-number guard:** before computing `2^(2^30)`, the bit size of the result is estimated (`e·log₂ b`). The result is displayed as "**323,228,497 digits**, `4.1971…×10^323228496`". Full expansion happens only on confirmation and within the memory budget.
- **In verification mode, the platform libm and the GPU are forbidden.** f64 is used only for plotting and numeric previews.
- **Primality labels:** "proven prime" (APR-CL, or deterministic Miller–Rabin for n < 3.3·10²⁴) and "probable prime (BPSW)" are shown as distinct labels.

---

## 5. Computation Backend Selection (Comparison)

| Library | License | Windows / build | Strength | Weakness | Step trace | Decision |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **FLINT 3** (+Arb, Calcium) | LGPL-3.0+ | Requires GMP/MPFR. Reasonable with prebuilt binaries. | Balls, rigorous special functions, `qqbar`/`ca`, multivariate factorization, ECM/QS, APR-CL, `acb_calc_integrate`, exact matrix operations | No symbolic calculus, no cancellation hook | ❌ black box | ✅ **Release backend** |
| **GMP / MPFR / MPC** | LGPL-3.0+ | Does not officially support MSVC | Raw speed | Arithmetic only | ❌ | Comes in as a FLINT dependency |
| **SymEngine** | MIT | MSVC + CMake, needs an exception shim | Fast expand/diff/series | **No integration, limits or ODEs**; a twin of our IR | ❌ | ❌ |
| **GiNaC / CLN** | GPL-2.0+ | Hard | Symbolic C++ | No indefinite integration | ❌ | ❌ (license is now compatible, but low technical value) |
| **Symbolica** | Source-available | Rust | Very fast | Not OSI open source | ❌ | ❌ |
| **malachite** | LGPL-3.0 | Pure Rust | FFT multiplication | No balls | — | ❌ (would carry static LGPL into MIT crates) |
| **dashu** | MIT/Apache | Pure Rust | Clean license | Slow on very large numbers | — | ✅ **IR number type** |
| **rug** | LGPL-3.0+ | Requires MSYS2 | GMP speed | Build friction | — | ❌ |
| **Custom Rust CAS** | GPL-3.0+ | `cargo build` | Step traces, determinism, control | Years of work | ✅ | ✅ **Brain** |

> [!IMPORTANT]
> No embeddable C/C++ library implements the Risch algorithm. Risch lives in FriCAS (BSD, Lisp) and Maxima (GPL). **We** write the symbolic calculus. What we take from FLINT is number, polynomial and ball power.

> [!WARNING]
> The pure Rust development profile has no `qqbar`, no rigorous special functions, no multivariate factorization and no huge-integer factorization. In this profile the corresponding ops return `BackendUnavailable` instead of fabricating results.

---

## 6. Licensing (Locked, K3)

See [ADR-0002](../adr/ADR-0002.md).

| Layer | Crates | License |
| :--- | :--- | :--- |
| **Standalone infrastructure** | `mathrix-syntax`, `-ir`, `-num`, `-eval-vm`, `-linalg`, `-ode`, `-units`, `-plot`, `-gpu`, `-geom`, `-lean`, **`-proto`** | **MIT OR Apache-2.0** |
| **Application + CAS + structure/proof** | `mathrix-app`, `-classify`, `-rules`, `-simplify`, `-calculus`, `-solve`, `-steps`, `-registry`, `-ops-*`, `-eval`, `-structures`, `-proof`, `-engine`, `-worker`, `-cli`, `-mcp`, `-flint-bridge` | **GPL-3.0-or-later** |

**Rationale:**
1. It matches the project owner's preference for GPL and protects the CAS and GUI from closed-source clones.
2. LGPL-3.0+ (FLINT/GMP/MPFR) is compatible with GPL-3, with no compliance bureaucracy. GPL engines such as PARI/GP (GPL-2+) and GAP can later become optional backends inside the worker. Had we chosen the MIT route, this door would stay closed.
3. Infrastructure crates stay MIT/Apache. The rocket simulator (a separate project) and the wider Rust ecosystem can use them without restriction. Apache-2.0 is one-way compatible with GPL-3.
4. `mathrix-proto` is MIT. External AI clients can implement the protocol freely. Agents that talk to MathRix over MCP/CLI are separate programs and are not affected by the GPL.

**Rules:**
- **An MIT crate may never depend on a GPL crate.** A separate `cargo-deny` license check runs for every MIT crate (local `just check` target).
- **DCO/CLA** is required for external contributions from day one. This keeps the option of dual licensing or an app-store additional permission open.
- The `mathrix_flint_bridge` bridge exists **for build hygiene, not for licensing**: `cargo build` does not break without FLINT.

> [!CAUTION]
> **The price:** the Mac App Store's terms are practically incompatible with GPLv3. Distribution is direct: DMG, Windows installer, winget, Homebrew. If a store ever becomes mandatory, an "app-store distribution additional permission" can be added under GPL-3 §7. That also requires every contribution to be covered by the CLA.

---

## 7. Step-by-Step and Symbolic Solver Strategy

See [ADR-0005](../adr/ADR-0005.md) (honest steps).

### 7.1 Three tiers
1. **Traceable rules (Rust):** every rule application produces a `Step`. AC (associative-commutative) matching is used; rules are indexed at compile time with a discrimination tree.
2. **Oracle-assisted steps:** only typed coarse-grained requests go to FLINT: `FactorPoly`, `PolyGcd`, `RootIsolate`, `FactorInt`, `BallEval`, `ExactMatSolve`. Rust verifies the returned result cheaply and presents it as a step. Example: *"Factors: (x²+2x+2)(x²−2x+2). Verification: expanding gives x⁴+4."*
3. **Stepless but verified (K6):** the Risch-style fallback, Gruntz and large factorizations fall in this group. No fake steps are produced; an "Algorithmic result ✓ verified by differentiation" (Algoritmik sonuç ✓ türev alınarak doğrulandı) badge is shown.

### 7.2 Step data model

```rust
struct Step {
    rule: RuleId,              // "alg.distribute", "calc.chain_rule"
    kind: StepKind,            // Rewrite | Strategy | OracleResult | Verify | CaseSplit
    path: ExprPath,            // location of the changed subexpression
    before: ExprId,
    after: ExprId,
    why: Template,             // localizable rationale (TR/EN)
    level: Level,              // Student | Standard | Engineer
    assumptions: Vec<Assume>,  // x ≠ 0, x > 0 ...
    children: Vec<Step>,
}
```

The model supports:
- Level folding.
- Case branches (`|x−1|=3`).
- Extraneous-root checks (mandatory for squared equations).

### 7.3 Coverage by area

| Area | Real steps | Oracle + verification | Stepless (badged) |
| :--- | :--- | :--- | :--- |
| Arithmetic, fractions, exponents, radicals | ✅ | — | — |
| Equations, inequalities | ✅ + extraneous-root check | High-degree root isolation | — |
| Factoring | Common factor, identities, rational root theorem | High degree, multivariate | — |
| Derivatives | ✅ 100% | — | — |
| Indefinite integrals | Table, Rubi, u-substitution, integration by parts, partial fractions | Factoring the denominator | Risch-style fallback. If nothing is found, the result is reported as **"not found"**, never as "does not exist". |
| Definite integrals | ✅ when a closed form exists | — | Rigorous numeric ball |
| Limits | Algebraic route, standard limits, L'Hôpital | — | Gruntz |
| ODEs | Classical classes + Laplace | Characteristic roots | Numeric solution |
| Linear algebra | Row operations, determinant | Large exact matrices + `A·x=b` check | Numeric |
| Number theory | Euclid, CRT, modular inverse | ECM/QS + product check + primality certificate | — |

### 7.4 Integration: Rubi (MIT, about 7000 rules)
Rules are not ported by hand; they are transformed by a **rule compiler that runs at build time**. SymPy once integrated Rubi and later withdrew it because of load time and slow matching. The lesson: interpreting the rules at runtime is not enough. The plan has two phases:
- Phase 1: 300–500 rules, 2–3 months.
- Phase 2: automatic compiler, 3–6 months.

### 7.5 Quality assurance
- During development, differential testing against SymPy (BSD) runs on random expressions.
- Every `OpSpec` example doubles as a golden test.
- Every integral is verified automatically by differentiation, and every root by substitution.

---

## 8. The 1000+ Operation Registry

```rust
op! {
    id: "elem.sqrt",
    names: { en: "sqrt", tr: "karekök", latex: "\\sqrt{#1}", cli: "sqrt" },
    signature: (x: Expr) -> Expr,
    attrs: [NumericFunction],
    domain: Real(x >= 0) | Complex(principal, branch_cut: "(-inf, 0]"),
    to_core: |x| pow(x, rat(1, 2)),
    exact: radicals::sqrt_exact,             // √8 → 2√2, √(3+2√2) → 1+√2
    ball: Ball::sqrt,
    f64: f64::sqrt,                          // plotting path only
    derivative: |x, dx| dx / (2 * sqrt(x)),
    steps: ["radical.extract_square", "radical.denest", "radical.rationalize"],
    chips: [Chip::Decimal, Chip::Simplify],
    courses: ["foundations-logic", "analysis-1"],  // "Courses" drawer tag
    lean_lemma: "Real.sqrt",
    cost: Interactive,                       // Interactive | Heavy
    precision: Answer,                       // Answer | Visual | Statistical (§11)
    backend: Pure,                           // Pure | Flint
    examples: ["sqrt(8) = 2*sqrt(2)", "sqrt(3+2*sqrt(2)) = 1+sqrt(2)"],
}
```

- Property queries (`top.is_compact`, `seq.is_cauchy`, `alg.is_group`) live in the same registry but are defined with a separate template: **`PropSpec`** (§12.3).
- **Organization:**
  - Domain crates: `mathrix-ops-elementary`, `-nt`, `-linalg`, `-stats`, `-special`, `-calculus`, `-units`, `-geometry`, `-topology`, `-algebra`, `-probability`.
  - Each crate registers explicitly via a `pub fn register(r: &mut Registry)` function. No `inventory`/`linkme` linker magic.
- **Compile time:** if the CAS is packed into one giant crate, incremental compilation dies. It is therefore split into separate crates: `rules`, `simplify`, `calculus`, `solve`, `steps`, `registry` and `ops-*`.
- **Honest cost:** a fully featured op takes 0.5–2 days. With Arb wrappers this drops to about 1 hour per special function. A priority order is therefore essential.

---

## 9. Execution, Cancellation and Memory

See [ADR-0006](../adr/ADR-0006.md) (workers, cancellation, memory).

### 9.1 Two-tier execution
- **Tier A (main process):** `rayon` + `AtomicBool` cancellation token + node budget. Parsing, chips, plotting, GPU visualization and short numeric previews run here.
- **Tier B (worker processes):** the same binary runs in `mathrix --worker` mode; there are two workers, one **interactive** and one **heavy**. While a 30-second `factor(2^256+1)` runs in cell 5, `diff(sin x)` in cell 6 returns in under 5 ms.
- **FLINT runs on a single dedicated thread.** In the heavy worker, FLINT's own internal parallelism (`flint_set_num_threads`) can be enabled.
- **Global thread budget:** `rayon`, `faer` and FLINT threads share one budget. The total never exceeds the core count, so there is no oversubscription.
- **Cancellation:** Rust code uses cooperative cancellation (`ctx.check()?`, a single atomic load). FLINT has no cancellation hook. The only safe way to cancel it is to **kill the process**.

> [!CAUTION]
> Forcibly killing a thread inside an FFI call is undefined behavior (UB): the allocator can deadlock and the heap can be corrupted. GMP calls `abort()` when it runs out of memory. This is why FLINT **never runs in the main process**.

```mermaid
sequenceDiagram
    participant U as User
    participant G as GUI Supervisor
    participant W as Heavy Worker
    participant S as Standby Worker
    U->>G: Cancel
    G->>W: Cancel(job_id) gentle signal
    alt Response within 50-100 ms
        W-->>G: Cancelled
    else No response, stuck inside FFI
        G->>W: TerminateJobObject / SIGKILL
        G->>S: Activate standby
        G->>S: SessionLog replay (session_rev)
        S-->>G: Ready
        G->>G: Spawn new standby worker (background)
    end
    G-->>U: Cell cancelled, worksheet intact
```

### 9.2 Stateless worker + `SessionLog`
- The authoritative state lives on the GUI/CLI side: definitions, assumptions, `AngleMode`, `Domain`, precision and `session_rev`. This keeps the worker stateless.
- A pre-spawned standby worker replays this log within milliseconds. On Windows, process startup takes 10–30 ms including Defender scanning, which is why the standby is kept warm from the start.

### 9.3 Three-layer memory protection
1. **In-process counter:** a Rust `#[global_allocator]` wrapper and the GMP `mp_set_memory_functions` hook count memory. When the budget is exceeded, **`_exit(42)` is called directly**. Raising a `panic!` and unwinding from inside a C callback is UB and therefore forbidden.
2. **Operating system limit:** `JOB_OBJECT_LIMIT_PROCESS_MEMORY` on Windows, `RLIMIT_AS`/cgroup on Linux. macOS does not effectively enforce `RLIMIT_AS`.
3. **Supervisor RSS watchdog:** the worker's memory usage is sampled every 25–50 ms and the process is killed when the limit is exceeded. This layer also catches direct `malloc` calls that bypass the GMP hook.

---

## 10. FFI Boundary and Build

See [ADR-0001](../adr/ADR-0001.md) (Rust brain + FLINT bridge).

### 10.1 Bridge DLL
- `mathrix-worker` loads the versioned C-ABI shim library `mathrix_flint_bridge` **at runtime** via `libloading`. This library is dynamically linked against FLINT, GMP and MPFR.
- **ABI rules:**
  - Only an `extern "C"` interface crosses the boundary. No exceptions or STL types.
  - Objects travel as opaque handles.
  - Versions are checked with `mx_bridge_abi_version()`.
  - Each side frees the memory it allocated, so there is no CRT mismatch.
  - Big integers are copied as u64 limb arrays (O(n)).
- **No chatty FFI:** there is no per-IR-node call; only coarse-grained requests are sent.

### 10.2 Windows reality (no CI, local builds)

All builds and verification are local; see [ADR-0012](../adr/ADR-0012.md).

> [!WARNING]
> GMP does not build with plain MSVC `cl.exe`. vcpkg's `gmp` port downloads MSYS2 and autotools behind the scenes and uses Clang (`--target=x86_64-pc-windows-msvc`) for the assembly. The `flint:x64-windows` port is built with the MSVC ABI and does not require the `libgcc` DLL. The first from-scratch build **takes 20–45 minutes and is fragile**. Neither route currently supports Windows ARM64.

| Profile | Contents | Build | Capability |
| :--- | :--- | :--- | :--- |
| **Development** | Pure Rust: `dashu`, simple ball, `faer`, ODE, units, plot, gpu | Single command: `cargo build` | Sufficient for the MVP. Ops that need FLINT return `BackendUnavailable`. |
| **Release** | Development profile + bridge + conda-forge/pixi `libflint` (win-64). Fallback: vcpkg. | The bridge is built separately | Full capability |

---

## 11. Hardware Dispatch Policy: CPU SIMD + Multi-core + GPU (K8)

See [ADR-0007](../adr/ADR-0007.md).

### 11.1 Hard truths
- **WGSL has no standard `f64`.** wgpu's `SHADER_F64` feature does not exist on Metal (Apple Silicon) at all. On consumer GeForce/Radeon cards, f64 throughput is 1/32–1/64 of f32.
- **df64 (double-float from two f32s, ~48-bit mantissa) is fragile.** If the driver fuses TwoSum/Dekker sequences into FMA or reorders operations, the error guarantee collapses. A **per-device self-test** therefore runs at startup; on failure the work falls back to the CPU. In addition, the f32 exponent range is limited to ±10³⁸, so overflow is a risk.
- **The latency wall:** upload + dispatch + readback together add a fixed 0.15–1 ms latency. An N=1024 matrix multiplication (2 GFLOP) takes about 10–20 ms with multi-core `faer` (AVX2/AVX-512/NEON). The GPU only pulls meaningfully ahead around N ≥ 2048–4096.
- **Windows TDR (2 s watchdog):** a compute shader running longer than 2 seconds triggers a driver reset. **Rule:** every GPU job is split into 10–16 ms slices. This avoids TDR, keeps the UI responsive and lets cancellation run between slices. On `DeviceLost`, the work silently falls back to the CPU.
- **GPU reductions are not bit-deterministic.** The GPU is therefore never used in verification mode (`verify`).
- Maintaining three separate SDKs for CUDA/ROCm/Metal is unsustainable for a single developer without CI. **`wgpu` is the only GPU layer** (DX12, Metal, Vulkan).

### 11.2 Precision contract and dispatch matrix

Every op and job carries a precision tag: `Exact | Guaranteed(d) | Answer | Visual | Statistical`.

| Job | Tag | Hardware |
| :--- | :--- | :--- |
| Exact, symbolic, rigorous ball, AI `verify`, exact matrices | `Exact` / `Guaranteed` | **Always CPU:** Rust + FLINT/Arb inside the worker |
| Small/medium numeric linear algebra (GEMM N < threshold, LU/QR/SVD/Eigen), stiff ODEs | `Answer` | **Always CPU SIMD + multi-core** (`faer` + `rayon`, IEEE f64) |
| Large GEMM / batched matrices (N ≥ measured threshold, typically 2048+) | `Answer` | **GPU df64 + Freivalds** if a discrete GPU is present and the self-test passed. Otherwise CPU `faer`. |
| Large GEMM, approximate consumer (simulation step, visuals) | `Visual` / `Statistical` | GPU f32 + Freivalds |
| 2D/3D plots, Marching Cubes, vector/phase fields, domain coloring, PDE grids (visual) | `Visual` | **GPU compute, result rendered zero-copy from VRAM** |
| Monte Carlo / parameter sweeps (10⁵–10⁷ samples) | `Statistical` | GPU + Philox4x32 (seed-reproducible) + Welford/Kahan reduction + final merge on CPU in f64. Results are reported **with a confidence interval**. Without a GPU (headless CLI/MCP), `rayon`. |

### 11.3 Zero-silent-error shield (GPU GEMM)
1. If `NaN`/`Inf` or scale overflow appears in the output, the job is immediately recomputed on the CPU with `faer` in f64.
2. **Freivalds check (CPU f64, O(n²)):** for 3–5 fixed-seed random vectors `r`, compute `y = A(Br) − Cr`. Each component must satisfy:
   `|yᵢ| ≤ c · γₙ · (|A|(|B||r|))ᵢ`, where `γₙ = n·u / (1 − n·u)`. For f32, `u = 2⁻²⁴`; for df64, `u ≈ 2⁻⁴⁸`.
   If the condition fails, the result is silently recomputed on the CPU.
3. **Honest note:** Freivalds catches driver bugs, bit flips and gross errors. Deviations below the error bound are already within the contract. For f32 the worst-case bound is large (relative ~2.4·10⁻⁴ at n=4096). This is why `Answer`-tagged jobs run on the GPU **only with df64**, and the number of displayed digits is derived from that bound.
4. Linear systems use GPU f32 LU + CPU f64 iterative refinement. f64 emulation via the Ozaki scheme is deferred to a later phase.

### 11.4 `HardwarePlanner` (silent and automatic)
- Thresholds are measured by a micro-benchmark on first launch and cached per device. Measured: the GEMM crossover point, the df64 self-test, and integrated vs. discrete GPU detection.
- **There is no CPU/GPU choice in the UI.** Which job ran where is visible only on the Settings → Diagnostics page.
- `mathrix-gpu` (MIT) can also be used by the rocket simulator.

---

## 12. University Curriculum: Structure and Proof Evaluation Engine (K9)

See [ADR-0011](../adr/ADR-0011.md) (structures + certificates) and [05-curriculum-map.md](05-curriculum-map.md).

### 12.1 Principle: soundness before completeness
Every query is answered with one of three outcomes:

```rust
enum Verdict {
    Proven  { certificate: Certificate, lean_hint: Option<LeanRef> },        // "Yes (proven)"
    Refuted { counterexample: Witness, violated: AxiomId, steps: Vec<Step> },// "No (counterexample)"
    Unknown { reason: Reason, partial_facts: Vec<Fact> },                    // "Undecided"
}
```

- A `Certificate` is a chain of justification nodes. Each node is one of: `Definition`, `Theorem(ref, TR/EN name, Mathlib name)` or `Computation` (for example, a root isolation result).
- **Numerical evidence never produces `Proven`.** `Refuted` is issued only with an exactly verified counterexample. There is no heuristic "probably yes" answer.

### 12.2 Crates and structure types
- **`mathrix-structures`:**
  - **Types:**
    - `SetExpr`: finite sets, intervals, univariate semi-algebraic sets, parametric sets such as `{1/n}`, `ℕ/ℤ/ℚ/ℝ∖ℚ/Cantor`, and their finite/countable unions, intersections and complements.
    - `FamilyExpr`: `τ ⊆ P(X)`.
    - `AlgStruct`: finite groups/rings/fields/ideals, `ℤ/nℤ`, `Sₙ`, `Dₙ`, FLINT-backed `𝔽ₚ[x]/(p)`.
    - `RelFn`: domain and codomain are mandatory.
    - `SeqExpr`, `SeriesExpr`, `DistExpr` (PDF/PMF/CDF).
  - **Decision procedures:** each type has its own decision procedures. The same crate also contains the counterexample generators.
- **`mathrix-proof`:** the `Verdict` and `Certificate` model, a curated theorem library (each theorem entry has hypotheses, conclusion, TR/EN name and a Mathlib mapping), and the proof notebook checker.
- **`mathrix-lean`** (MIT, later stage): Lean 4 LSP client and emitter.

### 12.3 Layer 1: Deterministic decision and certificates

| Area | Method | Decision power |
| :--- | :--- | :--- |
| **Finite topology / σ-algebra / algebra** | Bitset axiom check (in a finite family, arbitrary unions reduce to binary unions). On violation, a concrete pair is returned: "A∪B ∉ τ". | **Complete** |
| **Generated topology / σ-algebra** | **Minimal atom decomposition**, cost O(\|𝒜\|·\|X\|). \|σ(𝒜)\| = 2ᵏ. The full list is expanded only if k ≤ 10; above that the atom basis is shown (avoids the 2²⁰ blow-up). | **Complete** |
| **Finite group / ring / field** | Cayley table: closure, associativity (O(n³)), identity, inverses, distributivity. On violation, a counterexample triple (a,b,c) is returned. Subgroups, normality, quotients, homomorphisms, order and cyclicity are examined. | **Complete** (small n). Schreier–Sims for large permutation groups in a later phase; GAP optional. |
| **Relations / functions (finite)** | Reflexivity, symmetry, antisymmetry, transitivity, equivalence, partial order. Well-definedness, injectivity, surjectivity. Counterexample pairs for all of them. | **Complete** |
| **Sets in ℝ (1D semi-algebraic)** | Canonical form via real root isolation: intervals + isolated points (1D Tarski, decidable). Open, closed, bounded, compact (Heine–Borel), connected, interior, closure, boundary, accumulation points, sup/inf (exact algebraic), Lebesgue measure. | **Complete** |
| **Borel hierarchy** | Structural closure rules + theorem references. `ℚ`: F_σ, ¬G_δ by the Baire category theorem. `ℝ∖ℚ`: G_δ, ¬F_σ. Intervals and `[a,b)`: both. `{1/n}`: both. Every constructed set is Borel (with a constructive certificate). | Complete for constructed sets. `Unknown` for sets defined with arbitrary quantifiers. |
| **Sequences / series** | Step-by-step tests: n-th term, geometric, p-series, comparison and limit comparison, ratio, root, integral, Leibniz, Raabe, Cauchy condensation, Dirichlet/Abel. Also absolute/conditional convergence, boundedness, monotonicity (derivative sign of the continuous extension, via root isolation), Cauchy sequence check. | Partial: sound but not complete. `Unknown` when out of scope. |
| **Function properties** | Injectivity (monotonicity, or an `f(a)=f(b)` counterexample), surjectivity (limits + intermediate value theorem), continuity, uniform continuity (compact ⇒ uniformly continuous; bounded derivative ⇒ Lipschitz; otherwise counterexample sequences, e.g. `1/x` on `(0,1)`). | Strong for elementary functions, `Unknown` beyond |
| **Probability** | PDF/PMF validity: `f ≥ 0` (sign analysis) and `∫f = 1` (exact or Arb ball). CDF axioms, `E[X]`, `Var`, MGF, 1D change of variables, standard convolutions, Markov chain stationary distribution (exact over ℚ). Inequalities are verified on concrete instances. | Complete for concrete distributions. Abstract measurability is `Unknown`. |

**Example output for `S = {1/n : n ≥ 1}`:**
- **Closed? No.** Counterexample: `0` is an accumulation point (`1/n → 0`) but `0 ∉ S`. Reason: a closed set contains all its accumulation points.
- **Compact? No.** By Heine–Borel, a compact set must be closed.
- **Closure:** `S ∪ {0}`. **Boundary:** `S ∪ {0}`. **Interior:** `∅`. **sup:** 1 (a maximum). **inf:** 0 (not a minimum).
- **F_σ? Yes.** S is a countable union of closed singletons.
- **G_δ? Yes.** `S = S̄ ∩ (ℝ∖{0})`. In a metric space, closed sets are G_δ, and their intersection with an open set is also G_δ.

**`PropSpec` and the property lattice:** every property is a registry entry. Its fields: applicable types, an ordered list of decision procedures, a counterexample generator, implications (compact ⇒ closed ∧ bounded in ℝⁿ; continuous ⇒ Borel measurable), the Mathlib name, explanation templates, chips and a `courses` tag. Discovered properties accumulate in a `PropCache`. If a result can be derived through the lattice, it is not recomputed.

### 12.4 Layer 2: Interactive proof notebook (v0.5)
- The student enters a proof line by line in **structured** form: formula lines plus a justification chosen from a list. Each transition is checked individually:
  - **Algebraic equivalence:** via the zero test.
  - **Inequality steps:** via sign conditions. For example, multiplying by a negative number flips the direction.
  - **Theorem application:** hypotheses are checked.
  - **1D polynomial/rational ε-δ templates:** checks whether the chosen δ satisfies `|x−a|<δ ⇒ |f(x)−L|<ε`, using the 1D semi-algebraic decision procedure.
- Each line receives one of: **✓ valid**, **✗ invalid** (with a counterexample) or **? could not be verified**.
  - Example: the step `x² > x ⇒ x > 1` is ✗, counterexample `x = −1`.
- **Honest limit:** this is not a theorem prover. Free-form prose proofs are not checked, and no AI is embedded.

### 12.5 Layer 3: Lean 4 / Mathlib bridge (v0.6+)
- `mathrix-lean` has two parts: an emitter that turns the step chain and theorem references into a Lean skeleton, and a client that talks to `lean --server` on the user's machine.
- **Hidden cost:** Lean and Mathlib take several GB of disk space and require downloading the Mathlib cache. They are therefore not bundled; they are optional.
- **Synergy with external AI** (see [04-external-ai-mcp-ipc.md](04-external-ai-mcp-ipc.md)): external AI agents write Lean proofs, MathRix checks them through Lean and turns the outcome into a deterministic verdict.

### 12.6 Curriculum coverage (honest table)

| Course | Computation | Decision / certificate | Weak spots |
| :--- | :--- | :--- | :--- |
| Foundations, logic, sets, relations, functions | Truth tables, tautology (SAT), finite set operations | **Complete** on finite structures | Quantified statements over infinite domains → Lean |
| Linear algebra | RREF steps over ℚ, ℚ(α) and 𝔽ₚ, rank, det, inverse, kernel/image, exact eigenvalues (`qqbar`), diagonalizability, Jordan form, Gram–Schmidt | **Complete** for concrete matrices | Abstract vector space proofs → Layer 2/3 |
| Abstract algebra | `ℤ/nℤ`, small `Sₙ`, `Dₙ`, cosets, quotients, `𝔽ₚ[x]` irreducibility (FLINT), ideals in ℤ and F[x], field extension degree | **Complete** on finite and small structures | Large groups (GAP optional), abstract ring theory |
| Number theory | Legendre/Jacobi, primitive roots, CRT, continued fractions, Pell, linear Diophantine | **Complete** (computable questions) | — |
| Analysis 1–4 | Limits, derivatives, integrals, series; partial derivatives, gradient, Jacobian, Hessian, **saddle point** classification, multiple/line/surface integrals, concrete Green/Stokes checks | Strong for elementary functions | Uniform convergence: decided via sup-norm if the family is well-behaved, otherwise `Unknown` |
| Real analysis / measure | 1D Borel/F_σ/G_δ, Lebesgue measure of constructed sets, finite σ-algebras | **Complete** on constructed objects | Abstract measure theorems → Lean |
| Complex analysis | Cauchy–Riemann (exact), residues, Laurent series, singularity classification, contour integrals, GPU domain coloring | **Complete** for elementary functions | General region arguments |
| Functional analysis | Norms/operator norms in finite dimensions, `ℓᵖ` membership for concrete sequences | Limited | Abstract Banach/Hilbert results → `Unknown`/Lean (**honestly weak**) |
| Topology | Finite topologies, named topologies (discrete, indiscrete, cofinite, Sorgenfrey), 1D in ℝ | **Complete** in finite and 1D cases | 2D+ semi-algebraic (CAD is expensive), abstract compactness/connectedness |
| Differential / analytic geometry | Curvature, torsion, Frenet frame, first and second fundamental forms, Gaussian/mean curvature, conic and quadric classification | **Complete** for parametric objects | — |
| ODE / PDE | Classical ODE classes, PDE type classification, separation of variables for standard heat/wave/Laplace, characteristics, GPU visual grid | Partial | General PDEs |
| Probability and statistics | Distribution library, `E`, `Var`, MGF, transformations, Markov chains, tests and confidence intervals (exact distribution functions via Arb) | **Complete** on concrete objects | Abstract measurability |

---

## 13. Protocols

See [ADR-0010](../adr/ADR-0010.md) and [04-external-ai-mcp-ipc.md](04-external-ai-mcp-ipc.md).

| Boundary | Format | Note |
| :--- | :--- | :--- |
| **Internal IPC** (GUI ↔ worker, CLI ↔ worker) | `[magic "MXP1" \| proto_ver u16 \| msg_type u16 \| len u32]` + `postcard` | A single binary, so no version skew |
| **External contract** (CLI `--json`, MCP, AI agents) | Self-describing, schema-versioned JSON (`schema_version: "1.0"`, MCP JSON-RPC 2.0), `mathrix-proto` (MIT) | The internal binary format never leaks outside |

External response fields:
- Result and accuracy: `exact_latex`, `exact_code`, `decimal_guaranteed`, `error_bound`, `zero_equiv`.
- Context: `assumptions`, `angle_unit`, `domain`.
- Traceability: `steps`, `backend_used`, `hardware_used`.
- Verdicts: `verdict` (`proven` / `refuted` / `unknown`, with a certificate or counterexample) and `verification` (`proven` / `disproven` / `numerically_consistent(digits)` / `unknown`).

Numbers in the external contract always use `.` as the decimal mark and `,` as the argument separator, independent of the GUI decimal separator setting (§3.3). The full external contract is specified in [04-external-ai-mcp-ipc.md](04-external-ai-mcp-ipc.md).

---

## 14. 120 FPS Plotting Bridge
- `CoreIR` is compiled to `FastEvalBytecode` for plotting (`mathrix-eval-vm`).
  - **`f64x4` SIMD:** 50k points are evaluated in under 0.5 ms.
  - **`Interval64`:** used for implicit curves and for asymptote and discontinuity detection. The plot of `1/(x−1)` shows no spurious vertical line.
- **Outward rounding** is done with `f64::next_up`/`next_down` (requires Rust 1.86+). For the four basic operations and `sqrt`, 1 ulp suffices. Transcendental functions from the platform libm (`sin`, `cos`, `exp`, `ln`, `pow`), however, can deviate by 1–4 ulp, so a 2–4 ulp margin or a `core-math` port is required.
- **GPU path (`mathrix-gpu` → `mathrix-plot`):** Marching Cubes, 3D surfaces, vector/phase fields and domain coloring are computed in compute shaders. Output is written **zero-copy** directly into the `wgpu` render buffer; there is no PCIe readback.
- Pixels that remain ambiguous at deep zoom are lazily sent to the CPU: first f64/Interval, then, if needed, an Arb ball in the worker.
- **The hidden cost of 3D:** GPUI's 2D pipeline does not support z-buffered 3D rendering. The solution is to render offscreen with `wgpu` and hand the result to GPUI.
  - **"Zero-copy" holds only within `wgpu`** (compute → render).
  - GPUI uses its own renderer (DX11 on Windows, Metal on macOS, Vulkan/Blade on Linux) and has no ready-made API for importing an external GPU texture. So in v0.3 the final frame is read back from GPU to CPU and uploaded to GPUI as an image. For a 1600×1000 RGBA frame this costs about 1–3 ms.
  - Platform-specific texture sharing (IOSurface, DX shared handles, Vulkan external memory) comes in a later phase and will require patching GPUI. Details are in [02-ui-and-2d-editor.md](02-ui-and-2d-editor.md).
  - GPUI and `wgpu` version compatibility needs continuous tracking.

---

## 15. Red Line: A Clean and Friendly UI (Architectural Rule, K10)

See [ADR-0009](../adr/ADR-0009.md) (non-reactive worksheet + clean UI).

1. **Chips:** `mathrix-classify` produces **at most 3–4 contextual chips** (+ `⋯`) per cell, based on the entered object. Examples:
   - Set → "Open/Closed?" (Açık/Kapalı?), "Interior·Closure·Boundary" (İç·Kapanış·Sınır), "Compact?" (Kompakt mı?)
   - Family of sets → "Topology?" (Topoloji mi?), "σ-algebra?" (σ-cebir mi?), "Generated" (Üretilen)
   - Series → "Convergent?" (Yakınsak mı?), "Sum" (Toplam)
   - Integer → "Prime?" (Asal mı?), "Factor" (Çarpanlara ayır)

   Showing a chip never triggers computation. Computation runs only on click, or in a preview with a 15 ms budget.
2. **The curriculum is not visible on the main screen.** It opens only from the `Ctrl+K` command palette and a single, clean **"Courses"** (Dersler) drawer. The drawer contents are generated automatically from `courses` tags; no separate UI code is written.
3. **Hardware is invisible.** `HardwarePlanner` runs silently. It is visible only on the Settings → Diagnostics page.
4. **A clean result card:** the default view shows the exact result, `≈ decimal` and a single verdict badge ("✓ proven" (✓ kanıtlı) / "✗ counterexample" (✗ karşı örnek) / "? undecided" (? karar verilemedi)). Steps, certificates and theorem references open only on click (progressive disclosure).
5. **Mode switches:** `ℝ/ℂ` and `Degree/Radian` sit as two small toggles in the right cluster of the top bar (the same location as in the layout of [02-ui-and-2d-editor.md](02-ui-and-2d-editor.md)). Mode notices are one line; no modal dialog opens. The decimal separator (`Auto | Dot | Comma`) is a Settings entry, not a top-bar control.

---

## 16. Crate Map

| Crate | Responsibility | License | C dependency | Usable standalone? |
| :--- | :--- | :--- | :--- | :--- |
| `mathrix-syntax` | EditTree, parsing, LaTeX/Typst/code emitters | MIT/Apache | none | ✅ |
| `mathrix-ir` | SurfaceAST, CoreIR, DisplayIR, assumptions, structure nodes | MIT/Apache | none | ✅ |
| `mathrix-num` | dashu number tower + pure Rust ball | MIT/Apache | none | ✅ |
| `mathrix-eval-vm` | f64x4 / Interval64 bytecode | MIT/Apache | none | ✅ |
| `mathrix-linalg` | `faer` wrapper | MIT/Apache | none | ✅ **rocket** |
| `mathrix-ode` | DOPRI5, DOP853, Radau IIA5, BDF/ESDIRK, event detection | MIT/Apache | none | ✅ **rocket** |
| `mathrix-units` | Static + dynamic SI, `°C` vs. `ΔK` distinction | MIT/Apache | none | ✅ **rocket** |
| `mathrix-plot` | gpui-plot: 2D/3D, TimeSeriesStream | MIT/Apache | none | ✅ **rocket** |
| `mathrix-gpu` | wgpu compute: GEMM, Monte Carlo, Marching Cubes, df64 self-test | MIT/Apache | none | ✅ **rocket** |
| `mathrix-geom` | Constraint-based geometry (future) | MIT/Apache | none | ✅ |
| `mathrix-lean` | Lean 4 bridge (future) | MIT/Apache | none | ✅ |
| `mathrix-proto` | Internal binary protocol + external JSON schema | MIT/Apache | none | ✅ (AI clients) |
| `mathrix-classify` | Chip classifier | GPL-3.0+ | none | — |
| `mathrix-rules`, `-simplify`, `-calculus`, `-solve`, `-steps` | CAS core | GPL-3.0+ | none | — |
| `mathrix-registry`, `mathrix-ops-*` | `OpSpec` / `PropSpec` | GPL-3.0+ | none | — |
| `mathrix-eval` | Exact/decimal, zero test, verify | GPL-3.0+ | via bridge | — |
| `mathrix-structures` | Structure types + decision procedures + counterexamples | GPL-3.0+ | via bridge | — |
| `mathrix-proof` | Verdict, certificates, theorem library, proof notebook | GPL-3.0+ | none | — |
| `mathrix-engine`, `-worker`, `-cli`, `-mcp`, `-app` | Orchestration and front ends | GPL-3.0+ | none | — |
| `mathrix-flint-bridge` | C-ABI shim (separate dynamic library) | GPL-3.0+ | FLINT/GMP/MPFR | — |

"**rocket**" marks crates intended for reuse by the rocket simulator (a separate project).

---

## 17. Future Extension Points
- **Lean 4:** rules and theorems carry a `lean_lemma` tag from day one, so the step trace can be mapped onto a chain of Mathlib lemmas.
- **Geometry solver (`mathrix-geom`):** Levenberg–Marquardt / Powell DogLeg + `faer`, with degrees-of-freedom and over-constraint analysis.
- **Optional GPL backends:** thanks to the GPL-3 decision, PARI/GP (number theory) and GAP (group theory) can be added to the worker as optional backends. They are absent from the default install.
- **Ozaki scheme:** f64-accurate GEMM emulation on the GPU.

---

## 18. Realistic Phasing

The authoritative schedule is maintained in [ROADMAP.md](../ROADMAP.md).

| Version | Scope | Estimated effort |
| :--- | :--- | :--- |
| **v0.1-alpha** | Code input + read-only 2D output, CoreIR, derivatives, basic algebra, worker + cancellation | ~3–4 months |
| **v0.1** | 2D visual editor + OpenType MATH layout (~3–4 months on its own), school algebra solver (TR/EN), dashu exact + simple ball, `gpui-plot` 2D | ~9–12 months (total) |
| **v0.2** | FLINT bridge, qqbar, zero test, guaranteed digits, factorization, number theory, Rubi Phase 1, limits | ~6–8 months |
| **v0.3** | ODEs (symbolic + numeric), full linear algebra, special functions, units, 3D + GPU visualization, MCP. Courses: Linear Algebra, ODE, Analysis 3–4, Differential Geometry, Analytic Geometry 3D, Numerical Analysis | ~6–9 months |
| **v0.3.x** | Complex Analysis, Integral Calculus, Advanced Analysis, Linear Programming (Simplex), Finance, Cryptography (ECC/LFSR/AES), Coding Theory (basic) | ~4–6 months |
| **v0.4** | `mathrix-structures` + Layer 1 (finite structures, 1D RealSet, Borel, sequences/series, probability). Courses: Foundations, Abstract Algebra 1–4, Real Analysis, Topology, Probability Theory, Functional Analysis (finite) | ~5–7 months |
| **v0.4.x** | Mathematical Statistics, Stochastic Processes, Convex Analysis, PDE, Coding Theory (full), LP Duality/Branch-and-Bound, GPU GEMM/Monte Carlo + Freivalds | ~4–6 months |
| **v0.5** | Proof notebook (Layer 2), theorem library expansion, Rubi Phase 2 | ~5–7 months |
| **v0.6+** | Lean bridge, geometry solver, optional PARI/GAP | — |

> [!WARNING]
> The total time to v0.5 is **~3.5–4.5 years** for one person. This is an honest estimate, revised after accounting for full coverage of the 34 courses on `acik-matematik.com` (see [05-curriculum-map.md](05-curriculum-map.md)). The v0.3.x and v0.4.x intermediate releases were added for this reason. The registry architecture makes every new op and property cheaper, but it does not eliminate the work.

---

## 19. Risks

| Risk | Impact | Mitigation |
| :--- | :--- | :--- |
| Windows FLINT build | Release delay | Bridge + prebuilt binaries + pure Rust development profile |
| AC matching and Rubi performance | Integration stays slow | Compile-time indexing, budgets |
| Assumption and branch-cut bugs | Silent wrong results | Assumptions in the IR, cross-checking with balls |
| Calculus in degree mode | Student confusion | Consistent semantics, `π/180` shown in steps, "Switch to radians" chip |
| df64 driver fragility | Wrong GPU results | Per-device self-test, Freivalds, CPU fallback |
| Windows TDR | UI crash | 10–16 ms slices, CPU fallback on `DeviceLost` |
| Scope expectations for the structure engine | "It proves everything" perception | Three-valued verdict, honest curriculum table |
| Mixing GPL and MIT crates | License violation | Per-crate `cargo-deny` + CLA |
| Bloat of the 1000-op target | Quality drops | Mandatory example/test per op, priority list |

---

## 20. Locked Summary and Hand-off to External AI Integration

No open questions remain for the core engine. K1–K10 are locked. External AI integration (MCP / CLI / live IPC), specified in [04-external-ai-mcp-ipc.md](04-external-ai-mcp-ipc.md), builds on:

- **Ready foundation:** `mathrix-proto` (MIT, external JSON schema), the worker's shared internal protocol for GUI, CLI and MCP, the `Verdict` and `zero_equiv` verdicts, the `SessionLog`, the `angle_unit`/`domain` fields, the precision contract and `hardware_used` reporting, and the locale-independent number format (`.` decimal, `,` argument separator).
- **Locked in 04-external-ai-mcp-ipc.md:**
  - The MCP tool set: `evaluate`, `simplify`, `solve`, `verify`, `decide_property`, `plot_live`, `steps`.
  - Live plot IPC (MCP → Supervisor).
  - The session and permission model.
  - The schema versioning policy.
  - The verification flow for agent-written Lean proofs.
