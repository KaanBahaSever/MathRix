# MathRix — Active Implementation Checklist

> [!NOTE]
> Track concrete engineering deliverables here as milestones progress. No GitHub Actions or cloud CI workflows are ever added; verify every completed item locally via `.\tools\check_local.ps1` (Windows) or `./tools/check_local.sh` (macOS/Linux).

---

## Phase A — Repository Foundation & Contracts
- [x] Verify clean workspace & upgrade local Rust toolchain (`rustc 1.100.1`, `clippy`, `rustfmt`, MSVC VS 18 Community)
- [x] Initialize local Git repository (`git init -b main`, no remote push until user confirms)
- [x] Install `cargo-deny` locally and configure two-layer license firewall (`deny.toml` + `tools/deny-mit.toml`)
- [x] Add root configs (`.gitignore`, `.editorconfig`, `rust-toolchain.toml`, `rustfmt.toml`, `LICENSE-GPL-3.0`, `LICENSE-MIT`, `LICENSE-APACHE-2.0`)
- [x] Add local verification scripts (`tools/check_local.ps1`, `tools/check_local.sh`)
- [x] Add theme definitions (`assets/themes/{defter,gokyuzu,prizma}.toml`) and localization files (`locales/{en,tr}.toml`)
- [x] Publish English root docs, architecture docs (`docs/architecture/00..05.md`), ADRs (`docs/adr/ADR-0001..0012.md`), `docs/ROADMAP.md`, and `docs/TODO.md`
- [ ] Lock Sprint 1 Rust public API & crate dependency contract (`@opus-architect` + `@neon-systems`)

---

## Sprint 1 — Headless Core, Isolated Worker & CLI Verification (Weeks 1–2)
- [ ] Configure root `Cargo.toml` workspace members, `[workspace.lints]`, and shared `[workspace.dependencies]`
- [ ] **`mathrix-num` (MIT/Apache):** `SmallInt` / `BigInt` / `BigRat` (`dashu`), pure-Rust `Ball`, `e·log₂(b)` digit-count pre-estimator (`2^(2^30)` guard), deterministic primality helpers
- [ ] **`mathrix-ir` (MIT/Apache):** `SurfaceAST`, per-job hash-consed arena DAG `CoreIR` (`ExprId(u32)`), platform-independent structural `Ord`, `DisplayIR`, `AngleMode`/`DomainMode`/`DecimalFormat`, assumptions
- [ ] **`mathrix-syntax` (MIT/Apache):** `EditTree`, incremental code parser (with locale decimal/separator rules for linear mode and strict dot/comma for Code Mode), lossless `print(EditTree)` round-trip tests, LaTeX emitter
- [ ] **`mathrix-proto` (MIT/Apache):** `MXP1` binary IPC framing + `postcard` wire types, JSON `schema_version: "1.0"` DTOs, 20-variant `SceneKind` enum
- [ ] **`mathrix-steps` (GPL-3.0+):** `Step`, `StepKind`, `StepTrace`, `Level` (Student/Standard/Engineer), EN/TR template formatting
- [ ] **`mathrix-rules` & `mathrix-simplify` (GPL-3.0+):** Minimal automatic simplification (Cohen level), exact radical extraction/rationalization (`sqrt(8) -> 2*sqrt(2)`), exact special-angle trig table, `Step` emission
- [ ] **`mathrix-worker` (GPL-3.0+):** `mathrix worker` subprocess, 2-worker supervisor (`interactive` + `heavy`), warm standby spawn, `SessionLog` replay (`session_rev`), Windows `Job Object` + POSIX `SIGKILL` hard-kill, 3-layer memory guard (`_exit(42)` in allocator hooks + OS limit + RSS watchdog)
- [ ] **`mathrix-cli` (GPL-3.0+):** Multi-call `mathrix` binary (`eval`, `verify`, `worker`), `--json` `schema_version: "1.0"`, deterministic exit codes `0/1/2/3/4`
- [ ] Verify `.\tools\check_local.ps1` passes 100% (fmt, clippy `-D warnings`, unit/integration/OOM/cancel tests, dual `cargo-deny` firewall)

---

## Sprint 2 — 120 FPS GPUI Window Shell, Worksheet, Cancel & Differentiation (Weeks 3–4)
- [ ] **`mathrix-theme` (MIT/Apache):** Pure-data TOML loader (`HslaColor`, `ThemePalette`) + automated WCAG AA ≥ 4.5:1 contrast test suite across all 6 palettes
- [ ] **`mathrix-classify` (GPL-3.0+):** `<1 ms` deterministic AST chip classifier (`1 primary + <=3 secondary + More`) with zero speculative computation
- [ ] **`mathrix-calculus` (GPL-3.0+):** 100% rule-based symbolic differentiation with step traces and TI-Nspire `π/180` degree-mode chain factor
- [ ] **`mathrix-app` (GPL-3.0+):** GPUI desktop shell (Windows DX11 + DirectWrite), top bar (`ℝ/ℂ`, `Deg/Rad`, theme switcher, `Update all`), virtualized non-reactive worksheet, interim Unicode linear result cards, async worker client with 150 ms progress threshold and real hard-kill `Cancel` (`Esc`), `locales/{en,tr}.toml` loader

---

## Sprint 3 — First 2D Plot, `mathrix-mcp`, Live IPC & Basic Solver (Weeks 5–6)
- [ ] **`mathrix-eval-vm` (MIT/Apache):** `CoreIR -> FastEvalBytecode` compiler with `f64x4` SIMD + conservative `Interval64` (`f64::next_up`/`next_down`, transcendental margin)
- [ ] **`mathrix-plot` (MIT/Apache):** `gpui-plot` 2D curve primitives with asymptote/discontinuity breaking (`1/(x-1)`) and parameter sliders
- [ ] **`mathrix-solve` (GPL-3.0+):** Linear, quadratic, rational, and radical equations with EN/TR steps, extraneous root verification, and `ℝ/ℂ` branch handling
- [ ] **`mathrix-mcp` (GPL-3.0+):** `stdio` JSON-RPC 2.0 server (`mathrix_evaluate`, `mathrix_solve`, `mathrix_verify`, `mathrix_session`, `mathrix_live_canvas`)
- [ ] **Live IPC Gate:** Windows Named Pipe (user-SID DACL) / POSIX UDS (`0600`), opt-in via `Ctrl+K` / Settings, top-bar active pill, 256-bit CSPRNG token, 3 scopes (`read_worksheet`, `append_cell`, `render_plot_scene`)
- [ ] **`.mxw` Worksheet Persistence:** Canonical human-readable JSON save/load with stamped `results_cache`

---

## Upcoming Milestones (Tracked in `docs/ROADMAP.md`)
- [ ] **Sprints 4–6 (`v0.1-alpha`):** `mathrix-mathlayout` (MIT, OpenType `MATH` + TeX Appendix G) + `mathrix-editor::MathView` (read-only 2D typography)
- [ ] **`v0.1`:** Interactive `MathEditor`, full `OpSpec` registry, SVG/PDF (`krilla`)/PNG (`tiny-skia`) export
- [ ] **`v0.2`:** `bridges/mathrix-flint-bridge` (`libloading` + `conda-forge` `win-64`), `qqbar`, Arb guaranteed digits, `ops-nt` (Number Theory + Cryptography), Rubi Phase 1, Courses drawer (`Ctrl+D`)
- [ ] **`v0.3` & `v0.3.x`:** `mathrix-linalg` (`faer`), `mathrix-ode`, `mathrix-units`, `mathrix-gpu` (`wgpu` + async readback), `mathrix-scenes` (Frenet, DomainColoring, NumericIterPlot, LP, ModularEC)
- [ ] **`v0.4` & `v0.4.x`:** `mathrix-structures` + `mathrix-proof` Layer 1 (`Proven`/`Refuted`/`Unknown`), Lebesgue measure, Borel/Baire, finite topologies/σ-algebras/groups, Markov, PDE grids, GPU `df64` GEMM + Freivalds
- [ ] **`v0.5`:** Interactive Proof Notebook (Layer 2), Rubi Phase 2 compile-time rule compiler
- [ ] **`v0.6+`:** `mathrix-lean` (external Lean 4 LSP), `mathrix-geom` (LM/DogLeg), optional PARI/GAP
