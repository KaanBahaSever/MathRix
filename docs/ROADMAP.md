# MathRix — Roadmap, Workspace Architecture & Milestones

> [!NOTE]
> Related documents: [Overview](architecture/00-overview.md) · [Core Engine](architecture/03-core-engine.md) · [External AI / MCP / IPC](architecture/04-external-ai-mcp-ipc.md) · [Curriculum Map](architecture/05-curriculum-map.md) · [Active Checklist](TODO.md) · [ADR-0002](adr/ADR-0002.md) · [ADR-0012](adr/ADR-0012.md).
>
> All effort estimates assume a **single full-time developer** with `±50%` variance. Estimates are intentionally honest rather than optimistic.

---

## 1. Locked Pre-Implementation Decisions

All architectural and product decisions are locked before writing crate code:

- **Decimal separator:** User-configurable setting `Auto | Dot | Comma`. When comma is active in linear non-code entry, the argument separator switches to `;` (e.g., `max(1; 5)`). **Code Mode, CLI, and MCP always use `.` as decimal mark and `,` as argument separator** ([ADR-0008](adr/ADR-0008.md)).
- **`v0.1-alpha` UI strategy:** Code input + read-only 2D mathematical renderer (`mathrix-mathlayout` + `MathView`) first, growing directly into the full interactive 2D editor in `v0.1` using the exact same renderer (zero throwaway work).
- **Non-reactive worksheet:** Editing a definition (`f(x) := ...`) marks dependent cells `Stale` with a quiet badge and exposes a one-click **`Update all`** action in the top bar ([ADR-0009](adr/ADR-0009.md)).
- **Sprint 1 → Sprint 2 order:** Build and lock the headless core, isolated worker, and CLI in Sprint 1; attach the 120 FPS GPUI desktop window in Sprint 2.
- **Reusable rocket-simulator crates:** Maintain clean **MIT OR Apache-2.0** crate boundaries from Day 1 (`mathrix-linalg`, `mathrix-ode`, `mathrix-units`, `mathrix-plot`, `mathrix-gpu`, `mathrix-mathlayout`, `mathrix-theme`, `mathrix-ir`, `mathrix-num`, `mathrix-syntax`, `mathrix-eval-vm`, `mathrix-proto`, `mathrix-geom`, `mathrix-lean`), delivered cleanly at their respective milestones without rushing half-baked APIs.
- **Repository & UI languages:** 100% English repository (docs, ADRs, code, comments, commit messages); application UI ships with **English** (`locales/en.toml`) and **Turkish** (`locales/tr.toml`) and is extensible to additional locales ([ADR-0012](adr/ADR-0012.md)).
- **Neutral mathematical ink & dedicated Graphing Studio (Sprint 5B):** All mathematical formulas, answers, roots, steps, live previews, and keycaps render in clean neutral primary ink (`theme.colors.text`) using native Unicode Mathematical Italic glyphs on one consistent upright math font face (preventing DirectWrite italic fallback). Worksheet plots embed compactly inside cards (`⤢ Expand` fullscreen overlay + `Open in Graphing`) alongside a separate GeoGebra-style multi-curve `Graphing` page (`Worksheet | Graphing` in the top bar) rather than a cramped side drawer.
- **Zero GitHub Actions / CI:** All build, lint, test, and license-boundary checks run locally via `tools/check_local.ps1` (Windows) and `tools/check_local.sh` (macOS/Linux).

---

## 2. Target Directory & Cargo Workspace Layout

> [!TIP]
> **No Empty-Crate Bloat:** The tree below is the locked target workspace layout. Crates are created **incrementally at their scheduled milestones** rather than scaffolding 30 empty packages on Day 1.

```text
mathrix/
├── Cargo.toml                         # Workspace root (resolver = "2", rust-version = "1.86")
├── Cargo.lock
├── rust-toolchain.toml                # channel = "stable", components = ["clippy", "rustfmt"]
├── rustfmt.toml
├── deny.toml                          # Root workspace cargo-deny policy (GPL-3.0-or-later)
├── LICENSE-GPL-3.0                    # Main application, CAS, structures & proof crates
├── LICENSE-MIT                        # Reusable infrastructure crates (dual MIT OR Apache-2.0)
├── LICENSE-APACHE-2.0                 # Reusable infrastructure crates (dual MIT OR Apache-2.0)
├── README.md
├── CONTRIBUTING.md
├── CODE_OF_CONDUCT.md
├── SECURITY.md
├── assets/
│   ├── fonts/                         # Inter, STIX Two Math, New CM Math (opt.), JetBrains Mono
│   ├── icons/                         # Porcelain M-Saddle + solution dot (SVG, ICO, ICNS, tray)
│   └── themes/                        # defter.toml, gokyuzu.toml, prizma.toml (6 WCAG palettes)
├── locales/
│   ├── en.toml                        # English UI & step templates
│   └── tr.toml                        # Turkish UI & step templates
├── docs/
│   ├── ROADMAP.md
│   ├── TODO.md
│   ├── architecture/                  # 00-overview.md .. 05-curriculum-map.md
│   └── adr/                           # ADR-0001.md .. ADR-0012.md
├── tools/                             # LOCAL-ONLY SCRIPTS (ZERO GitHub Actions!)
│   ├── deny-mit.toml                  # Strict permissive allowlist for MIT/Apache crates
│   ├── check_local.ps1                # Windows local fmt + clippy + test + dual cargo-deny
│   ├── check_local.sh                 # macOS / Linux local verification script
│   ├── fetch_flint.ps1                # v0.2: prebuilt conda-forge/pixi libflint (win-64) helper
│   └── diff_fuzz_sympy.py             # Dev-time differential fuzzing vs SymPy (no runtime dep)
├── bridges/
│   └── mathrix-flint-bridge/          # [GPL-3.0+] Separate CMake/C-ABI shim DLL (loaded via libloading)
└── crates/
    ├── # --- REUSABLE INFRASTRUCTURE CRATES (MIT OR Apache-2.0 — 15 CRATES) ---
    ├── mathrix-syntax/                # EditTree (CST), incremental parser, LaTeX/Typst/code emitters
    ├── mathrix-mathlayout/            # OpenType MATH + TeX box layout -> DisplayList (GPUI-free)
    ├── mathrix-theme/                 # Pure-data theme tokens & 6 WCAG palettes (GPUI-free)
    ├── mathrix-export/                # LaTeX/Typst/MD/HTML+MathML/PDF/SVG/PNG/CSV/NPY/3D exporters (ADR-0013)
    ├── mathrix-ir/                    # SurfaceAST, CoreIR arena DAG, DisplayIR, assumptions, structures
    ├── mathrix-num/                   # dashu number tower + pure-Rust ball arithmetic
    ├── mathrix-eval-vm/               # f64x4 SIMD + Interval64 (next_up/next_down) plot bytecode VM
    ├── mathrix-linalg/                # [rocket] Pure-Rust exact rational + numerical LU/QR/SVD/Eigen (Sprint 8)
    ├── mathrix-ode/                   # [rocket] Symbolic dsolve + Dormand-Prince RK45 adaptive solver (Sprint 10)
    ├── mathrix-units/                 # [rocket] Pure-Rust 7-dim SI units, compound parser & affine °C/°F/K (Sprint 8)
    ├── mathrix-plot/                  # [rocket] gpui-plot drawing primitives (2D/3D, TimeSeriesStream)
    ├── mathrix-gpu/                   # [rocket] wgpu compute: VRAM raster, df64 GEMM, Monte Carlo
    ├── mathrix-geom/                  # [14th MIT wall] Constraint geometry solver (analytic LM) & triangle solver (Sprint 13)
    ├── mathrix-lean/                  # [15th MIT wall] External Lean 4 LSP JSON-RPC client & theorem emitter (Sprint 13)
    ├── mathrix-proto/                 # MXP1 binary framing + JSON 1.0 DTOs + 20-variant SceneKind
    │
    ├── # --- APPLICATION, CAS, STRUCTURES/PROOF & FRONTENDS (GPL-3.0-or-later) ---
    ├── mathrix-classify/              # <1ms deterministic contextual chip classifier (1 + <=3 chips)
    ├── mathrix-steps/                 # Step model, en/tr templates, student/engineer folding
    ├── mathrix-rules/                 # AC pattern matcher, compile-time discrimination tree, rewriter
    ├── mathrix-simplify/              # Minimal auto-simplifier + radical/trig/rational simplifiers
    ├── mathrix-calculus/              # Differentiation, symbolic limit engine (Sprint 6), Rubi Ph1 integration (Sprint 7), series
    ├── mathrix-nt/                    # Pure-Rust Number Theory & Crypto (isprime/factor/gcd/lcm/egcd/modpow/modinv/totient/divisors/crt/jacobi)
    ├── mathrix-solve/                 # Equations, inequalities, systems, extraneous checks, symbolic ODE
    ├── mathrix-registry/              # Declarative OpSpec / PropSpec registry (no linker magic)
    ├── mathrix-ops-elementary/        # Elementary algebra, exp/log, trig, radicals
    ├── mathrix-ops-calculus/          # Analysis 1–4, Integral Calculus, Complex & Advanced Analysis ops
    ├── mathrix-ops-nt/                # Number Theory, Cryptography (RSA/DH/LFSR/AES/ECC), Elliptic, Coding
    ├── mathrix-ops-linalg/            # Exact & numeric linear algebra + SNF module decomposition ops
    ├── mathrix-ops-special/           # Special functions (data-driven FLINT/Arb dispatch)
    ├── mathrix-ops-stats/             # Probability, Math Statistics, Stochastic Processes (Markov/queues)
    ├── mathrix-ops-numeric/           # Numerical Analysis (iter tables), LP (Simplex/B&B), Convex, Finance
    ├── mathrix-ops-geometry/          # Analytic & Differential Geometry (Frenet, I/II forms, isometry)
    ├── mathrix-eval/                  # Exact/decimal pipeline, 3-valued zero test, verify, libloading
    ├── mathrix-structures/            # Finite structures (bitset/atom), 1D Tarski RealSet/Lebesgue, Borel (Sprint 13)
    ├── mathrix-proof/                 # Verdict (Proven/Refuted/Unknown), certificates, proof notebook L1/L2 (Sprint 13)
    ├── mathrix-stats/                 # Descriptive stats, distributions, tests, exact Q Markov/queues, convex, PDEs (Sprint 13)
    ├── mathrix-editor/                # GPUI MathView + interactive MathEditor (IME, undo, code sync)
    ├── mathrix-scenes/                # Course scene composition (20 SceneKind implementations)
    ├── mathrix-engine/                # Job API, SessionLog, HardwarePlanner coordination
    ├── mathrix-worker/                # Isolated subprocess (2x workers, 3-layer memory guard, hard-kill)
    ├── mathrix-cli/                   # Command-line interface & --json schema 1.0 formatter
    ├── mathrix-mcp/                   # JSON-RPC 2.0 MCP server + Live IPC client
    └── mathrix-app/                   # GPUI desktop app, worksheet, palette, drawers, Live IPC, .mathrix, state.db
```

---

## 3. Local-Only Verification Pipeline (Zero CI)

All checks run locally via `.\tools\check_local.ps1` (Windows) or `./tools/check_local.sh` (macOS/Linux):

1. **Formatting:** `cargo fmt --all -- --check`
2. **Linting:** `cargo clippy --workspace --all-targets -- -D warnings`
3. **Tests:** `cargo test --workspace` (unit tests, `OpSpec` golden examples, worker hard-kill & OOM tests, MCP schema contract tests, WCAG contrast tests)
4. **Two-Layer License Firewall (`cargo-deny`):**
   - **Permissive Wall (`tools/deny-mit.toml`):** Executed individually against every **MIT OR Apache-2.0** crate manifest. Strictly rejects any `GPL`, `LGPL`, `AGPL`, `MPL`, or source-available transitive dependency.
   - **Root Workspace Wall (`deny.toml`):** Executed against the root workspace. Permits `GPL-3.0-or-later` and `LGPL-3.0-or-later`, while banning `GPL-2.0-only` and non-OSI / source-available licenses (e.g., Symbolica).
5. **Optional Differential Fuzzing (dev-time only):** `python tools/diff_fuzz_sympy.py` compares randomized symbolic expressions against SymPy (BSD) with zero runtime dependency.

---

## 4. Milestones, Definition of Done & 34-Course Activation Map

Synchronized across [02-ui-and-2d-editor.md](architecture/02-ui-and-2d-editor.md), [03-core-engine.md](architecture/03-core-engine.md), and [05-curriculum-map.md](architecture/05-curriculum-map.md) (**5 departments, 34 courses**, **20 `SceneKind` variants**, total **~3.5–4.5 years solo to `v0.5`**).

```mermaid
flowchart LR
    A["v0.1-alpha (3-4 mo): Code + read-only 2D, CoreIR, diff, worker+cancel, CLI/MCP"] --> B["v0.1 (9-12 mo total): Full 2D Editor, school algebra, gpui-plot 2D, Live IPC"]
    B --> C["v0.2 (+6-8 mo): FLINT 3 bridge, qqbar/ball, factoring, Rubi Ph1, Crypto"]
    C --> D1["v0.3 (+6-9 mo): Linear Algebra, ODE, Units, Numeric, 3D+Frenet"]
    D1 --> D2["v0.3.x (+4-6 mo): Complex, Integral Calc, LP, Finance, ECC/Coding"]
    D2 --> E1["v0.4 (+5-7 mo): structures+L1 (Logic, Algebra 1-4, Measure, Topology, Prob)"]
    E1 --> E2["v0.4.x (+4-6 mo): Stats, Markov, Convex, PDE, Dual/B&B, GPU GEMM+Freivalds"]
    E2 --> F["v0.5 (+5-7 mo): Proof Notebook (L2), Rubi Ph2 compiler"]
    F --> G["v0.6+: Lean 4 LSP, Geometry Solver, opt. PARI/GAP"]
```

| Release | Solo Effort | Crates Introduced / Expanded | Active MCP Tools | Activated Curriculum Courses (34/34 Complete) | Measurable Definition of Done (DoD) |
| :--- | :---: | :--- | :--- | :--- | :--- |
| **`v0.1-alpha`** | ~3–4 mo | `syntax`, `mathlayout` (read-only 2D), `theme`, `ir`, `num`, `eval-vm`, `steps`, `rules`, `simplify`, `calculus` (diff), `proto`, `worker`, `cli`, `mcp`, `editor` (`MathView`), `app` | `evaluate`, `verify`, `session` | Basic algebra, **Analysis 2 (derivatives)**, **Computer Programming** *(CLI `--json` verification)* | `tools/check_local` green; GPUI window opens at 120 FPS; `2^(2^30)` prints digit estimate without OOM; `Cancel` kills hung worker in <150 ms; external agent verifies derivatives over `mathrix mcp`. |
| **`v0.1`** | ~9–12 mo *(total)* | + Full `editor::MathEditor`, `classify`, `solve`, `registry`, `ops-elementary`, `plot` (2D), `export` (base), `.mathrix` format + SQLite `state.db`, Live IPC | + `solve`, `live_canvas` *(2D)* | **Analysis 1 (foundations)**, **Analytic Geometry (2D)**, **Computer Applications in Math** *(core workstation)* | Bidirectional 2D visual editor ↔ Code Mode (`parse(print(T)) == T`); school algebra EN/TR steps + extraneous root check; `1 + <=3` chips; `1/(x-1)` asymptote-breaking 2D plot; Live IPC pushes live 2D plot + `[AI]` cell into open window. |
| **`v0.2`** | +6–8 mo | + `mathrix-flint-bridge` (`libloading` + `conda-forge` `win-64`), `ops-nt`, `calculus` (Rubi Phase 1: 300–500 rules + Gruntz limits), Courses drawer (`Ctrl+D`) | + `numeric` *(crypto + root finding)* | **Number Theory (1 & 2)**, **Cryptography (RSA/DH/ElGamal/classic)**, **Elliptic Curves (base $\mathbb{F}_p$)**, **Analysis 2 (Rubi Ph1, limits)**, **Numerical Analysis (roots + iter tables)** | With FLINT DLL: `qqbar`, guaranteed-digit Arb ball, multivariate factoring, APR-CL primality, 3-valued `verify`. Without DLL: `cargo build` stays green and returns honest `BackendUnavailable`. Zero silent errors across 1,000+ SymPy fuzz cases. |
| **`v0.3`** | +6–9 mo | + `linalg` (`faer`), `ode`, `units`, `gpu` (`wgpu` + async double-buffered readback), `plot` (3D primitives), `export` (`*.mathrixz` bundle, 3D OBJ/STL/glTF, tables), `scenes` (`Surface3D`, `VectorField`, `PhasePortrait`, `Frenet3D`, `Isometry`, `SurfaceCurvature`, `ConicQuadric`), `ops-linalg`, `ops-special`, `ops-numeric` (numerical), `ops-geometry`, `ops-calculus` | + `units`, `numeric` *(ode/linalg/num)*, `live_canvas` *(3D/Frenet)* | **Linear Algebra (full)**, **Differential Equations (ODE)**, **Analysis 3–4**, **Differential Geometry 1–2** (Frenet `(T,N,B)`, `κ,τ`, I/II forms, `K,H`, isometry), **Analytic Geometry (3D quadrics)**, **Numerical Analysis (full)**, **Scientific Computing with Python** *(local + CLI)* | `mathrix-units`, `mathrix-ode`, and `mathrix-plot` compile and run cleanly in a standalone rocket-simulator test project with zero CAS dependencies; smooth 3D surfaces & Frenet playback; zero Windows TDR triggers; verified iteration/error tables. |
| **`v0.3.x`** | +4–6 mo | + `scenes` (`DomainColoring`, `LpPolytope`, `ModularEC`), `ops-numeric` (`lp`, `finance`), `ops-nt` (ECC/LFSR/AES, base coding), `ops-calculus` (Complex, Integral Calc, Advanced Analysis) | `numeric` *(+ lp/finance/coding)*, `live_canvas` *(+ domain coloring/LP/EC)* | **Complex Analysis**, **Integral Calculus** (Green/Stokes/Divergence), **Advanced Analysis**, **Linear Programming (Simplex)**, **Financial Mathematics**, **Cryptography (ECC/LFSR/AES)**, **Elliptic Curves (lattice + anim)**, **Coding Theory (base $\mathbb{F}_q$)** | Real-time GPU `DomainColoring` + contour residue sum; exact $\mathbb{Q}$ Simplex and amortization tables verified; ECC $\mathbb{F}_p$ lattice & AES $\mathbb{F}_{2^8}$ step viewer active. |
| **`v0.4`** | +5–7 mo | + `structures`, `proof` (Layer 1: `Proven`/`Refuted`/`Unknown`), `ops-stats` (Probability), `scenes` (`FiniteStructure`, `RealLineSet`, `DistPlot`) | + `decide`, `measure` | **Foundations & Logic**, **Abstract Algebra 1–4** (Groups, Rings/Ideals, Field Extensions, Modules/SNF), **Real Analysis** (Lebesgue measure `m(A)`, Cantor & fat Cantor `m(C_α)=1-α`, Borel/`F_σ`/`G_δ`), **Topology**, **Probability Theory**, **Functional Analysis** *(honest finite scope)* | Zero false `Proven` verdicts on `{1/n}`, `ℚ`, `Cantor`, `C_α`, finite topologies, σ-algebras, groups, rings; concrete counterexamples on all refutations; minimal-atom decomposition handles $|X|=20$ σ-algebras without $2^{20}$ blowup. |
| **`v0.4.x`** | +4–6 mo | + `ops-stats` (Statistics, Stochastic Processes/Markov), `ops-numeric` (Convex, LP Dual/B&B), `ops-nt` (full Coding), `scenes` (`MarkovChain`, `ConvexEpigraph`, `PdeGridAnim`), `gpu` (df64 GEMM + Freivalds + Monte Carlo) | `numeric` *(+ monte_carlo)*, `live_canvas` *(+ Markov/PDE/epigraph)* | **Mathematical Statistics**, **Stochastic Processes** (Markov `N,B`/queues), **Convex Analysis**, **Partial Differential Equations (PDE)**, **Coding Theory (full)**, **Linear Programming (Dual/B&B)** | Exact $\mathbb{Q}$ Markov stationary distributions; smooth GPU 2D PDE grid; GPU `Answer` GEMM passes startup `df64` self-test and falls back silently to CPU `faer` if Freivalds residual exceeds threshold. |
| **`v0.5`** | +5–7 mo | + `proof` (Layer 2: Interactive Proof Notebook), Rubi Phase 2 (compile-time rule compiler) | `verify` *(proof step)* | Structured line-by-line proof checking across all 34 courses + **Analysis 2–3 (Rubi Ph2)** | Student enters line-by-line algebraic/inequality/1D ε-δ proof steps; invalid transitions return concrete counterexamples (e.g., `x = -1`); Rubi rule tables compile at build time. |
| **`v0.6+`** | Ongoing | + `lean` (external Lean 4 LSP), `geom` (LM/DogLeg), optional PARI/GAP backends | `verify(kind="lean")` | Abstract proofs (**Functional Analysis**, advanced **Topology / Algebra / Real Analysis** → Lean 4) | External AI agent or student submits Lean proof and receives deterministic verification via local `lean --server`. |

---

## 5. First 3 Sprints — Immediate Execution Plan

> [!NOTE]
> Each sprint targets 2 full-time weeks (`±1 week` variance). The OpenType `MATH` read-only 2D layout engine (`mathrix-mathlayout` + `MathView`) takes ~1.5–2 months on its own and therefore follows in Sprints 4–6 to complete `v0.1-alpha` (~3–4 months total).

### Sprint 1 (Weeks 1–2, ±1 wk) — Headless Core, Isolated Worker & CLI Verification
- **Crates:** `mathrix-num`, `mathrix-ir`, `mathrix-syntax`, `mathrix-proto` (**MIT OR Apache-2.0**); `mathrix-steps`, `mathrix-rules`, `mathrix-simplify`, `mathrix-worker`, `mathrix-cli` (**GPL-3.0-or-later**).
- **Deliverables:**
  1. Hash-consed `CoreIR` arena DAG with platform-independent structural total ordering, minimal automatic simplification, and `dashu` exact + pure-Rust ball arithmetic.
  2. Code parser (`sqrt(8) + 2`, `sin(30°)`, `diff(x^3, x)`), LaTeX/code emitters, `2^(2^30)` bit-size guard, and `DecimalFormat` / `AngleMode` / `DomainMode` config types.
  3. `mathrix worker` subprocess: `MXP1` + `postcard` framing, Windows `Job Object` (`TerminateJobObject` + memory limit) / POSIX `SIGKILL`, `SessionLog` replay, `_exit(42)` allocator guard.
  4. `mathrix eval` and `mathrix verify --json` (`schema_version: "1.0"`, exit codes `0/1/2/3/4`).
- **Exit Criteria:** `.\tools\check_local.ps1` green (including dual `cargo-deny` firewall); real binary evaluates `sqrt(8) + 2`, guards `2^(2^30)`, and survives hard-kill cancellation tests.

### Sprint 2 (Weeks 3–4, ±1 wk) — 120 FPS GPUI Window Shell, Worksheet, Cancel & Differentiation
- **Crates:** `mathrix-theme` (**MIT**); `mathrix-classify`, `mathrix-calculus` (100% rule-based differentiation), `mathrix-app` (**GPL-3.0-or-later**).
- **Deliverables:**
  1. GPUI desktop shell (`DirectX 11 + DirectWrite` on Windows): Defter/Gökyüzü/Prizma `*.toml` themes (with automated WCAG ≥ 4.5:1 contrast tests), `Inter` + `STIX Two Math` + `JetBrains Mono` fonts, top bar (`ℝ/ℂ`, `Deg/Rad`, theme switcher).
  2. Virtualized non-reactive worksheet preserving unsolved inputs, code input bar, interim **Unicode linear** result cards (`2 + 2√2`, `≈ 4.8284…`), `<1 ms` contextual chips (`1 + <=3`), and `en`/`tr` localization.
  3. Async worker bridge with 150 ms progress bar threshold and real hard-kill `Cancel` (`Esc`).

### Sprint 3 (Weeks 5–6, ±1 wk) — First 2D Plot, `mathrix-mcp`, Live IPC & Basic Solver
- **Crates:** `mathrix-eval-vm`, `mathrix-plot` (2D curves) (**MIT**); `mathrix-solve`, `mathrix-mcp` (**GPL-3.0-or-later**).
- **Deliverables:**
  1. `mathrix-eval-vm` (`f64x4` + `Interval64`) powering `gpui-plot` 2D curves with asymptote breaking (`1/(x-1)`) in the collapsible right drawer.
  2. `mathrix-solve`: linear, quadratic, rational, and radical equations with EN/TR step traces, mandatory extraneous root checking, and consistent `ℝ/ℂ` + TI-Nspire degree semantics.
  3. `mathrix mcp` (`stdio` JSON-RPC 2.0: `evaluate`, `solve`, `verify`, `session`, `live_canvas`) + Windows Named Pipe DACL / POSIX UDS `0600` Live IPC (opt-in `Ctrl+K` + top-bar pill + 256-bit token + 3 scopes).
  4. Canonical `.mathrix` JSON worksheet atomic save/load ([ADR-0013](adr/ADR-0013.md)).
- **Follow-on (Sprints 4–6, ~6–8 wk → `v0.1-alpha`):** `mathrix-mathlayout` (MIT, OpenType `MATH` + TeX Appendix G layout) and `mathrix-editor::MathView` upgrade all worksheet cards and live input previews to crisp 2D mathematical typography.
