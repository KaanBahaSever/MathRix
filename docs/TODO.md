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
- [x] Lock Sprint 1 Rust public API & crate dependency contract (`@opus-architect` + `@neon-systems`)

---

## Sprint 1 — Headless Core, Isolated Worker & CLI Verification (Weeks 1–2)
- [x] Configure root `Cargo.toml` workspace members, `[workspace.lints]`, and shared `[workspace.dependencies]`
- [x] **`mathrix-num` (MIT/Apache):** `Integer` / `Rational` (`dashu`), pure-Rust midpoint-radius `Ball` (zero platform `libm`), guaranteed decimal rounding, `pow_result_bits` & `estimate_pow_decimal` (`2^(2^30)` guard)
- [x] **`mathrix-ir` (MIT/Apache):** `SurfaceAst`, per-job hash-consed arena DAG `CoreIR` (`ExprId(u32)`), Structural Normal Form (SNF), deterministic Cohen total order (`Arena::cmp`), `DisplayIR`, `AngleMode`/`DomainMode`/`EvalContext`, `SymbolTable` + `Assumptions`, `CancelToken`/`Budget`
- [x] **`mathrix-syntax` (MIT/Apache):** `SourceText`, never-panicking Pratt parser (`DecimalMark::Dot | Comma`), lossless `print_code` round-trip tests, `print_latex` and `print_unicode` emitters
- [x] **`mathrix-proto` (MIT/Apache):** `MXP1` binary IPC framing + `Hello { build_id }` handshake + `postcard` wire types, JSON `schema_version: "1.0"` envelope & exit codes `0..=4`, 20-variant `SceneKind` enum
- [x] **`mathrix-steps` (GPL-3.0+):** `RuleId`, `Step`, `StepKind`, `StepLevel`, `NoopSink`/`TraceSink`, `Localizer` (`en`/`tr`) verified for all 18 Sprint 1 rule IDs
- [x] **`mathrix-rules` & `mathrix-simplify` (GPL-3.0+):** Cooperative budget-bounded `bottom_up`/`fixpoint`, minimal automatic simplification (ASF), expansion (`SimplifyGoal::Expand`), radical extraction/rationalization/denesting (`sqrt(8) -> 2*sqrt(2)`, `sqrt(3+2*sqrt(2)) -> 1+sqrt(2)`), exact special-angle trig table (`π/12` grid), 64 Mbit power-folding guard, `eval_ball`/`eval_guaranteed_decimal`
- [x] **`mathrix-worker` (GPL-3.0+):** `mathrix worker --stdio` subprocess, `WorkerHandle` + `Supervisor` (warm standby + `SessionLogDto` replay), Windows Job Object (`KILL_ON_JOB_CLOSE` + `PROCESS_MEMORY`) + POSIX `RLIMIT_AS`/`SIGKILL`, 3-layer memory guard (`CountingAlloc` `_exit(42)`/`ExitProcess(42)` + OS limit + 25 ms RSS watchdog), 4-step `verify` ladder
- [x] **`mathrix-cli` (GPL-3.0+):** Multi-call `mathrix` binary (`eval`, `verify`, hidden `worker --stdio`), `--json` `schema_version: "1.0"`, deterministic exit codes `0/1/2/3/4`, binary-level `#[global_allocator]`
- [x] Verify `.\tools\check_local.ps1` passes 100% (fmt, clippy `-D warnings`, all unit/proptest/CLI integration/cancel/OOM tests, dual `cargo-deny` firewall)

---

## Sprint 2 — 120 FPS GPUI Window Shell, Worksheet, Cancel & Differentiation (Weeks 3–4)
- [x] **`mathrix-theme` (MIT/Apache):** Pure-data TOML loader (`HslaColor`, `RgbColor`, `Theme`, 6 palettes) + automated WCAG AA ≥ 4.5:1 (and light `secondary_text` ≥ 5.4:1) contrast test suite across all 6 palettes
- [x] **`mathrix-classify` (GPL-3.0+):** `<1 ms` deterministic AST chip classifier (`1 primary + <=3 secondary + More`) with Polar Coordinates (`PolarCurve` / `Polar2D`) and zero speculative computation
- [x] **`mathrix-calculus` (GPL-3.0+):** 100% rule-based symbolic differentiation (`diff`, `diff_nth`, `eval_diff_calls`, `polar_slope`) with EN/TR step traces and TI-Nspire `π/180` degree-mode chain factor + `DegreeCalculusHint`
- [x] **`mathrix-app` (GPL-3.0+):** GPUI 0.3 desktop shell (Windows DX11 + DirectWrite), 42 px top bar (`ℝ/ℂ`, `Deg/Rad`, `Exact+Dec`, `EN/TR`, 6-palette theme switcher, `Ctrl+K` Command Palette with Turkish-aware folding, `Update all`), warm 4-starter welcome screen, non-reactive worksheet stream, IME `ExprInput` + decimal separator toggle, async isolated worker bridge with 150 ms progress threshold and real hard-kill `Cancel` (`Esc`), `locales/{en,tr}.toml` loader, and brand SVG icons (`assets/icons/mathrix-{icon,tray}.svg`)

---

## Sprint 3 — First 2D Plot, `mathrix-mcp`, Live IPC & Basic Solver (Weeks 5–6)
- [x] **`mathrix-eval-vm` (MIT/Apache):** `CoreIR -> Program` bytecode compiler with batched `eval_batch_1d` + conservative `Interval64` (`f64::next_up`/`next_down`, exact trig extrema/pole flags, asymptote-safe 2D Cartesian & `Polar2D` samplers)
- [x] **`mathrix-plot` (MIT/Apache):** Reusable 120 FPS GPUI `PlotView` supporting `Curve2D` (Cartesian grid, axes, pan/zoom, asymptote splitting, bisection + exact root markers, hover `(x, y)`) and `Polar2D` (radial rings, angular spokes, negative `r(θ)` fidelity, hover `(r, θ)`)
- [x] **`mathrix-solve` (GPL-3.0+):** Exact linear, quadratic, factored, pure-power, biquadratic, rational, radical, and absolute-value equation solver with ascending root ordering, EN/TR steps, mandatory extraneous root verification, and `ℝ/ℂ` branch handling
- [x] **`mathrix-mcp` (GPL-3.0+):** `stdio` JSON-RPC 2.0 server (`mathrix_evaluate`, `mathrix_solve`, `mathrix_verify`, `mathrix_session`, `mathrix_live_canvas`) wired into `mathrix mcp` + `mathrix solve`
- [x] **Live IPC Gate:** Windows Named Pipe (protected user-SID DACL + `PIPE_REJECT_REMOTE_CLIENTS`) / POSIX UDS (`0600`), opt-in via `Ctrl+K`, top-bar active pill with token copy & disconnect, 256-bit OS-CSPRNG constant-time token verification, 3 scopes (`read_worksheet`, `append_cell` tagged `[AI]`, `render_plot_scene`)
- [x] **`.mathrix` Worksheet Persistence ([ADR-0013](adr/ADR-0013.md)):** Canonical deterministic UTF-8 JSON (`mathrix-proto::worksheet`), crash-safe atomic save/load (with Windows ~2 s sharing-violation retry backoff), untrusted stamped `cache`, newer-MAJOR read-only guard, and zero auto-evaluation on open

---

## Sprint 4 — Pure-Rust 2D Math Typesetting, GPUI `MathView`, Native Icon & UI Polish (`v0.1-alpha`)
- [x] **`mathrix-mathlayout` (MIT/Apache):** OpenType `MATH` table + TeX Appendix G 2D box layout engine (`MathMetrics`, `MathBox`, `LayoutItem`, stacked fractions, true 2D radicals/nth-roots, superscripts/subscripts, auto-stretching delimiters, `hit_test`, SVG export, 512-case `proptest`)
- [x] **`mathrix-editor::MathView` (GPL-3.0+):** 120 FPS GPUI 0.3 read-only 2D math renderer with theme-independent `Arc<MathBox>` caching and zero relayout on theme switch
- [x] **Real 2D Math Rendering in `mathrix-app`:** Render calculation inputs, `= Exact` answers, solver roots, step expressions, welcome starters, and a live 2D math preview strip above the input box via `MathView`
- [x] **UI Polish — Faint Subtle Canvas Dot-Grid:** Paint a subtle 24 px notebook dot-grid across the worksheet canvas background (`theme.grid`)
- [x] **UI Polish — Clean, Spacious, Uncluttered Top Bar (`52 px`):** Prominent wide search / command palette bar (`Ctrl+K`), clean document badge, and tidy consolidated mode controls (`ℝ|ℂ` + `Deg|Rad`, `Plot`, `EN/TR`, theme, `⋯`)
- [x] **UI Polish — Richer Formula Input Dock:** Live 2D `MathView` preview strip + organized quick-insert formula pills (`a/b`, `√□`, `xⁿ`, `|x|`, `π`, `θ`, `°`, `d/dx`, `solve`, `r(θ)`)
- [x] **UI Polish — Native Windows Window & Taskbar Icon (`build.rs`):** Embed `assets/icons/mathrix-icon.ico` as Win32 icon resource `#1` so Explorer, Taskbar, Alt-Tab, and GPUI's native `HWND` display the Porcelain Prism M-Saddle + Coral Dot icon

---

## Sprint 5A — Unified `Ctrl+K` 2D Math Reference, Exact `comb`/`perm` & 2D `MathView` Visual Keypad
- [x] **Single Unified Top-Bar Search (No Duplicate `⋯`):** Removed redundant `⋯` menu from top bar; the spacious center `Ctrl+K` Search/Command bar is the single unified door for commands, file I/O, Live AI, settings, and math reference
- [x] **Rich Split-Detail 2D Math Reference inside `Ctrl+K`:** Bilingual (EN/TR, Turkish-aware folded search for e.g. `kombinasyon`, `permütasyon`, `türev`, `karekök`, `kutupsal`, `faktöriyel`, `denklem`) showing real 2D `MathView` formula cards, "What it computes", "How to use & syntax", plus 1-click **Insert template** (auto-selecting first `□`) and **Try example** actions
- [x] **Exact OOM-Guarded `comb(n, k)` & `perm(n, k)`:** Added `BuiltinFn::Comb` (`comb`/`ncr`/`binomial`) and `BuiltinFn::Perm` (`perm`/`npr`) in `mathrix-ir` (MIT) and multiplicative exact arbitrary-precision evaluators with bit-length OOM guard in `mathrix-simplify` + localized EN/TR steps
- [x] **Collapsible 2D `MathView`-Rendered Visual Math Keypad + `Tab` / `Shift+Tab` Slot Navigation:** 4 categorized tabs (`Basic`, `Algebra & Comb`, `Calculus`, `Trig & Polar`) where every keycap renders real 2D math via `MathView` + accented `□` placeholder slot boxes (`LayoutItem::SlotBox`) and `Tab` / `Shift+Tab` slot jumping in `ExprInput`

---

## Sprint 5B — Neutral Ink Typography, Vectorized Symbols, Inline/Fullscreen & Graphing Studio, and MIT `mathrix-export`
- [x] **Zero Blue Math Text (`mathrix-editor`, `mathrix-app`):** Switched all mathematical formulas, answers, roots, steps, live 2D previews, reference formulas, and keypad keycaps to clean neutral primary ink (`theme.colors.text` / `theme.colors.muted`), keeping accent color strictly on minimal UI controls
- [x] **Consistent Font/Baseline & Readable Scaling (`mathrix-mathlayout`, `mathrix-editor`):** Eliminated Windows DirectWrite `Cambria Math` faux-italic font fallback by mapping variables to native Unicode Mathematical Italic codepoints rendered on a single upright `Cambria Math` / `STIX Two Math` face; lifted script/fraction ratios (`Text 0.92`, `Script 0.78`, `ScriptScript 0.64`, min `11 px`) and cell/keypad sizes
- [x] **Crisp Vectorized Math Symbols (`mathrix-mathlayout`, `mathrix-editor`):** Continuous 5-point vector `RadicalPath` (`√` hook + seamless overbar), crisp fraction vinculum, smooth 20-segment `StretchyDelim` curves, and calm neutral `SlotBox` placeholder frames (zero blue fill)
- [x] **Inline Compact Cell Plot + Fullscreen Overlay + Dedicated GeoGebra-Style `Graphing` Page (`mathrix-plot`, `mathrix-app`):** Removed the cramped side plot drawer; plots now embed compactly (`232 px`) directly inside calculation cards with `⤢ Expand` (in-window fullscreen modal, `Esc` to close) and `Open in Graphing`; top bar switches cleanly between `Worksheet | Graphing` (`Defter | Grafik`), where `Graphing` pairs a 292 px multi-curve sidebar (`f(x)` + `r(θ)`, color dot visibility toggle, delete, quick add) with a 100% full-canvas multi-curve `PlotView`
- [x] **`mathrix-export` (9th `MIT OR Apache-2.0` Crate) + `mathrix export` CLI + `Ctrl+K` / Card Exports:** Deterministic **LaTeX**, **Typst** (`frac`, `sqrt`, `root`, `binom`, `pi`, `theta`), **Markdown**, **HTML + Presentation MathML**, **2D SVG** (`layout_to_svg`), **CSV**, and **JSON** exporters; `mathrix export` CLI subcommand for single expressions and `.mathrix` files; 1-click `LaTeX` / `Typst` card copy pills and `Ctrl+K` Markdown / HTML+MathML worksheet exports

---

## Sprint 6 — Symbolic `limit` Engine, `mathrix-nt` Number Theory & Crypto, and Smart Integer Chips (`v0.2` Core Phase 1)
- [x] **Symbolic `limit` Solver (`mathrix-ir`, `mathrix-calculus`, `mathrix-syntax`, `mathrix-mathlayout`, `mathrix-export`, `mathrix-worker`):** Implemented `BuiltinFn::Limit` (`limit(expr, var, point[, dir])`) covering direct substitution, one-sided (`+`/`-`/`right`/`left`), infinite (`±inf`), oscillatory/jump `DNE`, and all 7 indeterminate forms (`0/0`, `∞/∞`, `0·∞`, `∞−∞`, `1^∞`, `0^0`, `∞^0`) via Puiseux/Laurent series, asymptotic dominance, conjugate rationalization, exponential-log rewriting, and budget-bounded L'Hôpital's rule with localized EN/TR steps and 2D `\lim_{x \to a}` layout/LaTeX/Typst/MathML export; un-ignored all 5 `v0.2` contract tests (`0 ignored` across workspace) + 50+ edge-case tests
- [x] **Number Theory & Cryptography Crate (`crates/mathrix-nt`, `GPL-3.0-or-later`, `#![forbid(unsafe_code)]`):** Pure-Rust arbitrary-precision `isprime` (deterministic 64-bit MR + BPSW), `factor` (trial division + Brent–Pollard Rho), `gcd`, `lcm`, `egcd`, `modpow` (2048-bit+ RSA-ready), `modinv`, `totient`/`phi`, OOM-guarded `divisors`, `crt`, and `jacobi` with cooperative cancellation, EN/TR steps, and full worker/CLI/MCP integration
- [x] **Smart Integer Chips, 2D Keypad & `Ctrl+K` Reference (`mathrix-classify`, `mathrix-app`):** Wired 1-click integer chips (`Is Prime?`, `Prime Factors`, `φ(n) Totient`, `Divisors` respecting K10 `1 + <=3`), added `limit(□, x, □)` to Calculus keypad and `factor`/`isprime`/`gcd`/`modpow` to Algebra & Comb keypad, and added 7 EN/TR 2D `Ctrl+K` math reference entries (`limit`, `isprime`, `factor`, `gcd`, `modpow`, `totient`, `crt`)

---

## Sprint 7 — Rubi Phase 1 Symbolic/Definite Integration, Vector 2D `∫`, `Courses` Drawer (`Ctrl+D`) & Preferences Persistence (`v0.2` Core Phase 2)
- [x] **Rubi Phase 1 Symbolic & Definite Integral Engine (`mathrix-ir`, `mathrix-num`, `mathrix-simplify`, `mathrix-calculus/src/integrate.rs`, `mathrix-worker`):** Added `BuiltinFn::Integrate` (`integrate`/`int`, 2 or 4 args) + inverse trig / hyperbolic / `cot` builtins (`asin`, `acos`, `atan`, `sinh`, `cosh`, `tanh`, `cot`) with zero-`libm` arbitrary-precision `Ball` evaluators, derivatives, and limits; implemented linearity, power, reciprocal, elementary, smart `u`-substitution, LIATE & cyclic integration by parts, polynomial long division & partial fractions, improper `±inf` integrals via Sprint 6 `limit(...)`, and mandatory interior pole/singularity detection (`integrate(1/x^2, x, -1, 1) = inf`, `integrate(1/x, x, -1, 1) = undefined`); verified with 40+ tests including automatic `diff(F(x), x) == f(x)` cross-checks and EN/TR steps
- [x] **2D Vector Integral Sign & Multi-Format Export (`mathrix-mathlayout`, `mathrix-editor`, `mathrix-syntax`, `mathrix-export`):** Added smooth 24-point neutral-ink `LayoutItem::IntegralPath` (`∫` with optional lower/upper limits + `dx`, zero blue ink) painted in `MathView` and exported cleanly to LaTeX (`\int` / `\int_{a}^{b}`), Typst (`integral` / `integral_(a)^(b)`), MathML (`<msubsup><mo>∫</mo>`), and SVG
- [x] **`Courses / Dersler` Drawer (`Ctrl+D`) & Integral UI (`mathrix-classify`, `mathrix-app/src/courses.rs`):** Structured all 5 departments / 34 undergraduate courses from `05-curriculum-map.md` (EN/TR titles, active/planned badges, department filters, Turkish-folded search, 1-click **Try in Worksheet** / **Open in Graphing**); promoted `Integrate` chip on function expressions (preserving K10 `1 + <=3`), added `integrate(□, x)` & `integrate(□, x, □, □)` 2D keypad keys and EN/TR `Ctrl+K` reference cards
- [x] **Atomic Local Preferences Persistence (`crates/mathrix-app/src/prefs.rs`, `ADR-0013`):** Zero-C pure-Rust `serde_json` atomic temp+rename persistence in `%LOCALAPPDATA%\MathRix\state.json` / `~/.local/share/mathrix/state.json` storing theme, dark/light mode, language, `Deg/Rad`, `ℝ/ℂ`, decimal mark, active page, and recent `.mathrix` paths with silent default fallback on missing/corrupt files

---

## Sprint 8 — Matrices, Linear Algebra (`mathrix-linalg`), SI Units (`mathrix-units`) & 2D Matrix Layout (`v0.3` Phase 1)
- [x] **Matrix Syntax, CoreIR, 2D Stretchy Brackets & Multi-Format Export (`mathrix-ir`, `mathrix-syntax`, `mathrix-mathlayout`, `mathrix-editor`, `mathrix-export`):** Added `Node::Matrix { rows, cols, entries }`, `Node::Str`, and 16 built-ins (`det`, `inv`, `transpose`, `trace`, `rank`, `rref`, `eig`, `nullspace`, `lu`, `qr`, `svd`, `dot`, `cross`, `norm`, `matsolve`, `convert`); parsed `[[1, 2], [3, 4]]` matrices, `[1, 2, 3]` vectors, and quoted unit strings with lossless `print_code` round-trip; implemented neutral-ink aligned 2D `[ ... ]` matrix rendering in `mathrix-mathlayout` + `MathView` and LaTeX (`\begin{bmatrix}`), Typst (`mat(...)`), MathML (`<mtable>`), and SVG export
- [x] **Pure-Rust Linear Algebra Crate (`crates/mathrix-linalg`, 10th `MIT OR Apache-2.0` Wall, `#![forbid(unsafe_code)]`):** Zero external GPL/FFI dependencies; exact rational engine (`add/sub/mul/pow`, `A^(-1)`, `A^0 = I`, `transpose`, `trace`, exact `det` with zero rounding error on 4×4/5×5 Hilbert matrices, Gauss-Jordan `rref`, `rank`, `inv`, `nullspace`, `matsolve`, `dot`, 3D `cross`, exact `norm_sq`) plus numerically stable `f64` partial-pivoted `PA = LU`, Householder `QR`, one-sided Jacobi `SVD`, and Hessenberg + Francis double-shift QR `eig` (exact algebraic closed form for 2×2, `ℝ/ℂ`-aware), verified by 35+ unit/integration tests
- [x] **Pure-Rust SI Units & Dimensional Analysis (`crates/mathrix-units`, 11th `MIT OR Apache-2.0` Wall, `#![forbid(unsafe_code)]`):** 7-component SI base dimension vector `[L, M, T, I, Θ, N, J]`, compound expression parser (`kg*m/s^2`, `m/s^2`, `km/h`, `1/s`), exact 2019 SI definitions across length/time/mass/force/pressure/energy/power/frequency/angle (`π`-exact `deg↔rad`)/velocity/acceleration/affine temperature (`K`/`°C`/`°F`), explicit `DimensionMismatch` errors (zero silent fabrication), wired into `convert(val, "from", "to")` across worker/CLI/MCP
- [x] **Matrix Smart Chips, 2D Keypad, `Ctrl+K` Reference & Live `Courses` (`mathrix-classify`, `mathrix-app`):** Added K10-bounded matrix chips (`det(A)`, `A⁻¹`, `RREF`, `eig(A)`), 2D keypad buttons (`[[□,□],[□,□]]`, `det(□)`, `rref(□)`, `convert(□,"m","ft")`), 6 bilingual EN/TR `Ctrl+K` reference cards, and marked Linear Algebra & Scientific Computing/Units live in `Courses` (`Ctrl+D`)

---

## Sprint 9 — Natural Shorthands, Indefinite Integral Fix, In-Place 2D Input & Hardware-AA Symbols
- [x] **Natural Shorthands & Indefinite Integral Auto-Diff Fix (`mathrix-syntax`, `mathrix-ir`, `mathrix-classify`, `mathrix-app`):** Added joined (`cosx`, `sin2x`, `lnx`, `secx`, `cscx`), spaced (`cos x`, `sin 2x`), and prefix integral (`integral cosx`, `int x^2`) syntax; fixed 2-arg `integrate` classification so `integrate(cosx, x)` evaluates directly to `sin(x)` instead of auto-differentiating
- [x] **In-Place Interactive 2D Math Input & Crisp Hardware-AA Rendering (`mathrix-editor`, `mathrix-app`):** Replaced the separate top preview strip with live in-place 2D editing inside the input box (`2D | Kod`/`2D | Code` toggle, clickable `□` slots, `Tab`/`Shift+Tab`), eliminated aliased DX11 `PathBuilder::stroke` calls, and enlarged neutral-ink 2D keypad buttons

---

## Sprint 10 — `mathrix-ode` (12th MIT Wall), Extensible 2D Typography, Live 2D Caret & Modal Polish (`v0.3` Phase 2)
- [x] **Pure-Rust Symbolic & Numerical ODE Crate (`crates/mathrix-ode`, 12th `MIT OR Apache-2.0` Wall, `#![forbid(unsafe_code)]`):** Reusable zero-GPL crate with adaptive Dormand–Prince 5(4) FSAL `rk45` vector/scalar solver (`CancelToken` + finiteness/step-budget guards) and exact symbolic `dsolve` (1st-order separable including logistic, 1st-order linear via integrating factor, 2nd-order constant-coefficient linear with distinct real / repeated / complex-conjugate roots, plus IVPs `y(x0)=y0`, `y'(x0)=v0`); prime derivative syntax (`y'`, `y''`) wired through `mathrix-syntax`, `mathrix-ir`, `mathrix-classify`, `mathrix-worker`, CLI, MCP, `Ctrl+K` reference, and `Ctrl+D` Courses (`25+` tests)
- [x] **2D Typography & Interactive 2D Editing Polish (`mathrix-mathlayout`, `mathrix-editor`, `mathrix-app`):** Fixed `Ctrl+K` overflow with width-fitted 2D showcase boxes (`layout_code_fitted`) + `min_w_0`/`overflow_x_scroll`; stopped modal scroll-wheel leakage across `Ctrl+K`, `Ctrl+D`, and Fullscreen Plot; attached AST source spans onto 2D boxes (`attach_source_spans`) for live character-level 2D caret/selection (`←`/`→`/`Backspace`/`Delete`/click) and post-slot `Tab` argument cycling; upgraded tall delimiters `( )`/`[ ]`/`{ }` and `∫` to uniform-weight Unicode extensible pieces and replaced the radical check with a seamless zero-gap filled TeX polygon (`PathBuilder::fill`)

---

## Sprint 11 — Embedded `STIX Two Math` OpenType `MATH` + `tiny-skia` Render Overhaul, Full Exporters & `mathrix-registry` (`v0.1` Complete)
- [x] **KaTeX/LaTeX-Grade 2D Math Renderer (`mathrix-mathlayout`, `mathrix-editor`, `mathrix-app`):** Embedded official SIL OFL-1.1 `STIXTwoMath-Regular.otf`, `Inter-Variable.ttf`, and `JetBrainsMono-Regular.ttf`; replaced all Unicode `⎛⎜⎝`/`⌠⎮⌡` stacks and GPUI `PathBuilder` radical patches with real OpenType `MATH` `constants` + `GlyphVariants` + `GlyphAssembly` (`vertical_constructions`) rasterized via HiDPI `>= 2.0x` anti-aliased `tiny-skia` `Pixmap` cached as premultiplied-BGRA GPUI `Arc<RenderImage>` (`window.paint_image(...)`) with 0-gap/0-overhang radical overbar alignment, preserved interactive selection/slot/caret overlays, and true `STIX Two Math` Blackboard Bold `ℝ | ℂ` toggle
- [x] **Binary, Vector PDF 1.4, 3D Mesh & Archive Exporters (`mathrix-export`, MIT/Apache-2.0 Wall Preserved):** Added HiDPI `STIX Two Math` PNG (`export_expr_png`, `export_worksheet_png`), pure-Rust infinite-zoom Vector PDF 1.4 (`export_expr_pdf`, `export_worksheet_pdf`), 3D surface Wavefront OBJ & ASCII/binary STL (`export_surface_obj`, `export_surface_stl`, `export_surface_stl_binary`), gzip `*.mathrixz` worksheet archives (`export_mathrixz`, `import_mathrixz`), `mathrix export` CLI flags, and `Ctrl+K` PNG/PDF worksheet exports
- [x] **Declarative Operation & Property Catalog (`crates/mathrix-registry`, `GPL-3.0-or-later`, `#![forbid(unsafe_code)]`):** Added `OpSpec`, `PropSpec`, `OpCategory`, `OpStatus`, and live `mathrix-worker` golden-example integration tests verifying every `Implemented` operation

---

## Sprint 12 — `v0.2` FLINT 3 Dynamic Bridge + `v0.3`/`v0.3.x` GPU (`13th MIT Wall`), Numerical Analysis/LP/Finance, 3D/Rich Scenes & Crypto/Coding (`v0.2` & `v0.3.x` Complete)
- [x] **Optional Dynamic FLINT 3 / Arb / `qqbar` Bridge (`bridges/mathrix-flint-bridge/`, `tools/fetch_flint.ps1`, `crates/mathrix-eval`):** Real C11 shared library bridge (`flint_bridge.h`, `flint_bridge.c`, `CMakeLists.txt`, `README.md`) + local `conda-forge`/`pixi` `win-64` fetcher; isolated `libloading` dynamic loader (`FlintBackend::probe()`) with clean `BackendUnavailable` fallback to pure-Rust `dashu`/`Ball` + `flint_status()` worker/CLI diagnostic (`mathrix flint-status`)
- [x] **13th MIT/Apache Reusable Crate (`crates/mathrix-gpu`, `MIT OR Apache-2.0`, `#![forbid(unsafe_code)]`):** `wgpu 31` WGSL compute + deterministic CPU fallback with `df64` GEMM + seeded Freivalds verification (automatic exact `f64` fallback + startup self-test), HSV phase + modulus-contour 2D Complex Domain Coloring (`render_domain_coloring_rgba`), and deterministic `Xoshiro256++` Monte Carlo integrator (`monte_carlo_integrate` / `mc_integrate`)
- [x] **Numerical Analysis, Exact `ℚ` LP/ILP & Financial Math (`crates/mathrix-numeric`, `GPL-3.0-or-later`, `#![forbid(unsafe_code)]`):** `root_bisect`, `root_newton`, `root_secant`, `fixed_point` (with full iteration trace tables), exact rational `interp_lagrange`, `quad_simpson`, `quad_gauss`; zero-rounding-error 2-Phase Rational Simplex `lp_solve` (with dual shadow prices + unbounded/infeasible detection) + Branch-and-Bound `ilp_solve`; `npv`, `irr`, `amortize`, and `black_scholes` (Call/Put + analytical `Δ, Γ, Θ, Vega, ρ`)
- [x] **Differential/Analytic Geometry, Complex Residues & Multi-Scene 3D/Field/Complex Plotting (`crates/mathrix-scenes`, `crates/mathrix-plot`, `crates/mathrix-app`):** Exact symbolic `frenet`, `surface_curvature` (`E,F,G,L,M,N,K,H`), `conic_classify`, `isometry_2d`, and `residue`; interactive orbit-draggable `Surface3D` & `Frenet3D`, `VectorField` & RK45 `PhasePortrait`, GPU-backed `DomainColoring`, `LpPolytope`, and `ModularEC` inside `PlotView` + `2D | 3D | Field | Complex` (`2D | 3D | Alan | Kompleks`) mode switcher in `Graphing` studio
- [x] **Cryptography & Coding Theory (`crates/mathrix-nt`):** Elliptic curves over `𝔽_p` (`ec_add`, `ec_mul`, `ec_points`), Diffie–Hellman (`dh_exchange`), FIPS-197 `aes_sbox` & `aes_gf_mul`, `lfsr`, Hamming(7,4) `hamming_encode`/`hamming_decode` (syndrome single-bit repair), and exact binary linear code `d_min` (`linear_code_weight`); all 60+ `OpSpec`s live-verified in `mathrix-registry` and activated in `Ctrl+K` / `Ctrl+D` Courses

---

## Upcoming Milestones (Tracked in `docs/ROADMAP.md`)
- [ ] **`v0.4` & `v0.4.x`:** `mathrix-structures` + `mathrix-proof` Layer 1 (`Proven`/`Refuted`/`Unknown`), Lebesgue measure, Borel/Baire, finite topologies/σ-algebras/groups, Markov, PDE grids
- [ ] **`v0.5`:** Interactive Proof Notebook (Layer 2), Rubi Phase 2 compile-time rule compiler
- [ ] **`v0.6+`:** `mathrix-lean` (external Lean 4 LSP), `mathrix-geom` (LM/DogLeg), optional PARI/GAP
