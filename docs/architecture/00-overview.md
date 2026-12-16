# 00 — MathRix System Overview

> **Status: Locked Master Blueprint.** This is the entry point to MathRix's technical documentation. It summarizes the system vision, core pillars, crate dependency and license boundaries, and reading order.

---

## 1. Vision

**MathRix** is a local, deterministic, GPU-accelerated mathematics workstation for Windows, macOS and Linux, written in Rust with a GPUI desktop interface. It combines the approachable desktop spirit of Microsoft Mathematics 4.0 with modern symbolic, numerical and verification engineering:

- **Built for humans:** warm, uncluttered themes (*Defter*, *Gökyüzü*, *Prizma*), a hybrid 2D-math and code editor, preserved unsolved worksheet history, progressive-disclosure smart chips, and real step-by-step explanations for both students and engineers.
- **Ready for AI agents, with zero embedded AI:** no built-in LLM, no API keys, no cloud, no telemetry. External AI agents (Antigravity, Claude Code, Codex, local models) call `mathrix` over CLI, MCP (JSON-RPC 2.0), or an opt-in Live IPC bridge as a deterministic, zero-hallucination math verifier and live plotting canvas.

---

## 2. Core Architectural Pillars

| Pillar | Locked design | Controlling ADR |
| :--- | :--- | :---: |
| **Rust brain + FLINT 3 muscle** | Parsing, representation, simplification, rewrite rules, step traces, solvers, 1000+ op registry and structure/proof engine are written in Rust. Heavy number, polynomial, algebraic (`qqbar`) and rigorous ball (`arb`/`acb`) arithmetic use **FLINT 3** via a runtime-loaded C-ABI bridge DLL inside the worker only. | [ADR-0001](../adr/ADR-0001.md) |
| **Split licensing with a hard wall** | Reusable infrastructure crates (15 crates, including units, ODE, linear algebra, plotting, GPU, math layout, export and protocol DTOs) are **MIT OR Apache-2.0**. The desktop app, CAS, structure/proof engine, worker and front ends are **GPL-3.0-or-later**. Per-crate `cargo deny` enforces zero MIT→GPL leakage. | [ADR-0002](../adr/ADR-0002.md) |
| **Four-layer representation** | `SourceDoc`/`EditTree` → `SurfaceAST` → per-job hash-consed arena DAG `CoreIR` (radians, exact rationals, no `Ord` on `ExprId`) → `DisplayIR`. Minimal automatic simplification preserves pedagogical steps. | [ADR-0003](../adr/ADR-0003.md) |
| **Exact + guaranteed decimal + 3-valued truth** | Symbolic exact form paired with adaptive ball arithmetic (every displayed digit certified, `p_max` cap). Zero equivalence and property decisions are strictly three-valued: `True/Proven`, `False/Refuted` (concrete counterexample), or `Unknown`. Pre-evaluation `pow_result_bits` guards against `2^(2^30)` OOM. | [ADR-0004](../adr/ADR-0004.md), [ADR-0011](../adr/ADR-0011.md) |
| **Honest step-by-step** | Three tiers: real Rust rewrite steps, oracle result + cheap Rust verification step, or an honest *"verified"* badge with zero fabricated prose. | [ADR-0005](../adr/ADR-0005.md) |
| **Never-freeze isolated workers** | All CAS and FFI runs inside dual `mathrix worker --stdio` subprocesses (interactive + heavy, plus a warm spare), with 100 ms cooperative-to-hard-kill cancellation (`TerminateJobObject`/`SIGKILL`), stateless `SessionLog` replay, and a three-layer memory guard. | [ADR-0006](../adr/ADR-0006.md) |
| **Silent CPU SIMD + `wgpu` dispatch** | Precision tags (`Exact`, `Guaranteed`, `Answer`, `Visual`, `Statistical`) route work silently. Exact and `verify` always run on CPU; `wgpu` powers visualization (zero-copy VRAM within `wgpu`, async double-buffered readback to GPUI in v0.3) and Freivalds-checked large GEMM / Monte Carlo, chunked to 10–16 ms to avoid Windows TDR. | [ADR-0007](../adr/ADR-0007.md) |
| **Clean, predictable UX** | Default UI mode is `ℝ + Degree (°)` (TI-Nspire consistent); external API defaults to `real + rad`. User-selectable decimal mark (`Auto | Dot | Comma`; Code Mode/CLI/MCP always `.`). Non-reactive worksheet (`Stale` badges + one-click *Update all*), max `1 + ≤3` chips (+ `⋯`), 34 courses tucked behind `Ctrl+K` and a single *Courses* drawer. | [ADR-0008](../adr/ADR-0008.md), [ADR-0009](../adr/ADR-0009.md) |
| **External AI without bloat or risk** | Single `mathrix` binary, JSON schema `1.0`, deterministic exit codes `0..4`, 9 orthogonal MCP tools, opt-in Live IPC (Windows DACL Named Pipe / POSIX `0600` UDS, 256-bit token, append-only `[AI]` cells, zero filesystem/shell surface). | [ADR-0010](../adr/ADR-0010.md) |
| **Portable worksheets & honest export** | User documents are diffable UTF-8 JSON `*.mathrix` files (atomic save, untrusted result cache, opening never evaluates); large data uses an opt-in `*.mathrixz` bundle; SQLite holds only disposable app-local state. The MIT `mathrix-export` crate writes LaTeX/Typst/Markdown/HTML+MathML/PDF/SVG/PNG/CSV/JSON/NPY/3D meshes without ever writing uncertified digits. | [ADR-0013](../adr/ADR-0013.md) |
| **Local-only quality & English codebase** | Zero GitHub Actions / cloud CI; all checks run locally via `tools/check_local.ps1` / `tools/check_local.sh`. 100% English repo, extensible `en`/`tr` UI localization via `locales/*.toml`. | [ADR-0012](../adr/ADR-0012.md) |

---

## 3. System Topology

```mermaid
flowchart TD
    subgraph FRONT["Front Ends (GPL-3.0-or-later) — single `mathrix` binary"]
        APP["mathrix-app (GPUI): worksheet, mathrix-editor, mathrix-scenes, Live IPC gate"]
        CLI["mathrix-cli: eval, solve, verify, decide, measure, numeric, units, plot"]
        MCP["mathrix-mcp: 9 orthogonal MCP tools (stdio / opt. loopback HTTP)"]
    end

    subgraph LOCAL["In-Process Fast Paths (MIT OR Apache-2.0)"]
        SYN["mathrix-syntax + mathrix-mathlayout + mathrix-theme"]
        VM["mathrix-eval-vm (f64x4 / Interval64)"]
        PLOT["mathrix-plot + mathrix-gpu (wgpu)"]
        NUMFAST["mathrix-linalg (faer) + mathrix-ode + mathrix-units"]
    end

    subgraph WORKER["Isolated Worker Subprocess (GPL-3.0-or-later): `mathrix worker --stdio`"]
        ENG["mathrix-engine + mathrix-worker (MXP1, SessionLog, 3-layer mem guard)"]
        CAS["mathrix-rules, simplify, calculus, solve, steps, registry, ops-*, eval"]
        STR["mathrix-structures + mathrix-proof (Proven / Refuted / Unknown)"]
        CORE["mathrix-ir + mathrix-num (MIT OR Apache-2.0)"]
    end

    subgraph NATIVE["Runtime-Loaded Native Bridge (v0.2+)"]
        FB["mathrix_flint_bridge (C-ABI, libloading)"]
        FL["FLINT 3 + GMP + MPFR (LGPL-3.0+)"]
    end

    APP --> SYN
    APP --> VM --> PLOT
    APP --> NUMFAST --> PLOT
    APP -- "MXP1 IPC" --> ENG
    CLI -- "MXP1 IPC" --> ENG
    MCP -- "MXP1 IPC" --> ENG
    MCP -. "Opt-in Live IPC" .-> APP
    ENG --> CAS --> CORE
    ENG --> STR --> CORE
    CAS -. "coarse typed calls" .-> FB --> FL
    STR -. "coarse typed calls" .-> FB
```

---

## 4. Workspace Crate & License Map

Crates are introduced incrementally by milestone (see [ROADMAP.md](../ROADMAP.md)) rather than as empty shells on day 1. Every edge crosses at most **one way**: GPL crates may depend on MIT/Apache crates; **MIT/Apache crates never depend on GPL crates**.

### 4.1 Reusable Infrastructure Crates (`MIT OR Apache-2.0`)

| Crate | Responsibility | Internal deps (target) | Rocket-sim reusable | First milestone |
| :--- | :--- | :--- | :---: | :---: |
| `mathrix-num` | `Integer` (`dashu`), `Rational`, rigorous `Ball`, `pow_result_bits`, `Tri` | none | ✅ | **Sprint 1** |
| `mathrix-ir` | `SurfaceAST`, per-job arena DAG `CoreIR`, structural total order, `DisplayIR`, `EvalContext` | `num` | ✅ | **Sprint 1** |
| `mathrix-syntax` | Pratt code parser, `EditTree` (2D), code/LaTeX/Unicode/Typst printers | `ir`, `num` | ✅ | **Sprint 1** |
| `mathrix-proto` | `MXP1` binary frames, JSON `1.0` DTOs, `SceneKind` (20 canonical scenes) | none | ✅ (AI SDKs) | **Sprint 1** |
| `mathrix-theme` | Pure-data WCAG palettes (`defter`, `gokyuzu`, `prizma`), semantic math color roles | none | ✅ | **Sprint 2** |
| `mathrix-eval-vm` | `f64x4` SIMD + conservative `Interval64` plotting bytecode VM | `ir` | ✅ | **Sprint 3** |
| `mathrix-plot` | `gpui-plot` 2D/3D drawing primitives, `TimeSeriesStream` | `eval-vm`, `theme`, `gpu` (v0.3) | ✅ | **Sprint 3** |
| `mathrix-mathlayout` | GPUI-independent OpenType `MATH` + TeX box layout → `DisplayList` | `syntax`, `theme` | ✅ | **Sprint 4–6** |
| `mathrix-units` | Compile-time `Quantity<Dim, f64>` + dynamic SI dimensions (`°C` vs `ΔK`) | `num` (opt.) | ✅ | **Sprint 3** (skeleton) / **v0.3** |
| `mathrix-linalg` | `faer` dense/sparse LU/QR/Cholesky/SVD/Eigen wrapper | none | ✅ | **v0.3** |
| `mathrix-ode` | DOPRI5, DOP853, Radau IIA5, BDF/ESDIRK + zero-crossing event detection | `linalg` | ✅ | **v0.3** |
| `mathrix-gpu` | `wgpu` compute: zero-copy VRAM visuals, `df64` self-test, Freivalds GEMM, Monte Carlo | `linalg` | ✅ | **v0.3 / v0.4.x** |
| `mathrix-geom` | 2D/3D numeric geometry constraint solver (LM/DogLeg + DOF rank analysis) | `linalg` | ✅ | **v0.6+** |
| `mathrix-lean` | External `lean --server` LSP client + `CoreIR`/step-chain Lean 4 emitter | `ir`, `proto` | ✅ | **v0.6+** |
| `mathrix-export` | Multi-format export (LaTeX, Typst, Markdown, HTML+MathML, PDF, SVG, PNG, CSV/TSV, JSON, NPY, OBJ/STL/glTF, opt. Parquet) from MIT inputs only | `proto`, `ir`, `mathlayout`, `plot` | ✅ | **v0.1** (text) / **v0.3** (3D, Parquet) |

### 4.2 Application, CAS & Curriculum Crates (`GPL-3.0-or-later`)

| Crate(s) | Responsibility | First milestone |
| :--- | :--- | :---: |
| `mathrix-steps` | `Step`, `RuleId`, `Template`, `Localizer` (`locales/{en,tr}.toml`) | **Sprint 1** |
| `mathrix-rules` | `Rule` trait, cooperative `RewriteCtx::tick`, `bottom_up`/`fixpoint`, AC matching (v0.2+) | **Sprint 1** |
| `mathrix-simplify` | Automatic simplification (ASF), `Expand`, `Radicals`, exact trig tables | **Sprint 1** |
| `mathrix-worker` | Isolated `mathrix worker --stdio`, `WorkerHandle`, hard-kill, `SessionLog`, 3-layer mem guard | **Sprint 1** |
| `mathrix-cli` | `mathrix` binary entry point, subcommands, JSON `1.0`, exit codes `0..4` | **Sprint 1** |
| `mathrix-classify` | `<1 ms` deterministic smart-chip classifier (max `1 + ≤3` + `⋯`, zero computation) | **Sprint 2** |
| `mathrix-calculus` | Differentiation (100% stepped), Rubi integration (Phases 1–2), limits/Gruntz, series | **Sprint 2 / v0.2** |
| `mathrix-app` | GPUI desktop shell, worksheet, palettes, Live IPC gate, `.mathrix` persistence (atomic save), app-local SQLite state (`state.db`) | **Sprint 2** |
| `mathrix-solve` | Equations, inequalities, extraneous-root checks, systems, symbolic ODEs | **Sprint 3 / v0.3** |
| `mathrix-mcp` | JSON-RPC 2.0 MCP server (9 orthogonal tools) + Live IPC client | **Sprint 3** |
| `mathrix-editor` | GPUI `MathView` (read-only 2D in alpha) + full interactive `MathEditor` (v0.1) | **Sprint 4–6 / v0.1** |
| `mathrix-registry`, `mathrix-ops-*` | Declarative `OpSpec`/`PropSpec` registry + domain crates (`elementary`, `calculus`, `nt`, `linalg`, `special`, `stats`, `numeric`, `geometry`) | **v0.1 → v0.4** |
| `mathrix-eval`, `mathrix-engine` | Unified exact/decimal/verify pipeline, `SessionLog` & `HardwarePlanner` orchestration | **v0.1 / v0.2** |
| `mathrix-flint-bridge` | Separate CMake C-ABI shim DLL (`bridges/mathrix-flint-bridge/`) loaded at runtime | **v0.2** |
| `mathrix-scenes` | 20 canonical interactive course scenes (`Frenet3D`, `DomainColoring`, `RealLineSet`, …) | **v0.3 / v0.4** |
| `mathrix-structures`, `mathrix-proof` | Finite structures (bitset/atom), 1D Tarski `RealSet`, Borel/measure, `Verdict` certificates, Proof Notebook | **v0.4 / v0.5** |

---

## 5. Reading Guide

| Order | Document | Read this for |
| :---: | :--- | :--- |
| 1 | **[00-overview.md](00-overview.md)** *(this document)* | Big picture, pillars, crate/license boundaries |
| 2 | **[01-brand-and-design-system.md](01-brand-and-design-system.md)** | `MathRix` identity, Porcelain M-Saddle + dot icon spec, 6 WCAG themes, typography, red-line UX |
| 3 | **[02-ui-and-2d-editor.md](02-ui-and-2d-editor.md)** | GPUI architecture, 120 FPS budget, OpenType `MATH` layout engine, 2D editor, 20 scenes, `.mathrix` worksheets & export |
| 4 | **[03-core-engine.md](03-core-engine.md)** | 4-layer IR, exact/ball pipeline, 3-valued zero test, step policy, workers, GPU dispatch, curriculum structures |
| 5 | **[04-external-ai-mcp-ipc.md](04-external-ai-mcp-ipc.md)** | CLI contract, JSON `1.0` envelope, 9 MCP tools, Live IPC threat model |
| 6 | **[05-curriculum-map.md](05-curriculum-map.md)** | All 5 departments / 34 undergraduate courses mapped to solvers, certificates, scenes and chips |
| 7 | **[ADRs](../adr/README.md)** | Why each decision was made and what alternatives were rejected |
| 8 | **[ROADMAP.md](../ROADMAP.md)** & **[TODO.md](../TODO.md)** | `v0.1-alpha` → `v0.6+` milestones, DoD criteria, Sprint 1–3 checklist |
