# 02 — UI and 2D Math Editor Architecture

> [!NOTE]
> **Status:** Locked (Stage 2). This is a planning document: it describes the GPUI user interface, the 2D math editor, visualization, export, and the asset pipeline for icons and themes.
>
> Builds on:
> - Stage 1 brand lock: `MathRix`; Porcelain M-Saddle icon with solution dot; Defter / Gökyüzü / Prizma themes; Inter + STIX Two Math + JetBrains Mono — see [01-brand-and-design-system.md](01-brand-and-design-system.md).
> - Engine decisions K1–K10 — see [03-core-engine.md](03-core-engine.md).
> - External AI access (MCP / CLI / Live IPC) — see [04-external-ai-mcp-ipc.md](04-external-ai-mcp-ipc.md).
> - Course coverage — see [05-curriculum-map.md](05-curriculum-map.md). Product context — see [00-overview.md](00-overview.md). Release plan — see [ROADMAP.md](../ROADMAP.md).
>
> Effort estimates assume one person working full time (±50%).

---

## 0. Summary

- **The largest thing on screen is the mathematics.** The main screen keeps the studio-grade simplicity of the design prototype: top bar, left keypad, worksheet, right drawer, and the hybrid input at the bottom. This layout never changes.
- **All 15+ courses** are reached through three doors: **at most 3–4 chips** that appear based on the object (plus `⋯`), the `Ctrl+K` command palette, and a single **Courses** drawer. There are no course buttons on the main screen.
- **The biggest technical risk is the 2D math editor.** We write our own box-layout engine, `mathrix-mathlayout`, on top of the OpenType MATH table and TeX rules. The editor runs on top of it with a MathLive-style cursor model.
- **v0.1-alpha** starts with code input and a **read-only 2D** renderer. Because the alpha renderer and the full editor's renderer are **the same code**, no work is thrown away.
- **The honest cost of 3D:** GPUI does not accept external GPU textures. In v0.3, 3D scenes are displayed by reading frames back from the GPU to the CPU (readback). Platform texture sharing comes in a later phase and will require patching GPUI.

---

## 1. Red Line: 15+ Courses, Zero Clutter

### 1.1 Fixed window layout

```mermaid
flowchart TB
    subgraph WIN["MathRix window"]
        TOP["Top bar 42px: icon, MathRix, worksheet name — Split · Worksheet · Plot — Ctrl+K · Courses — ℝ/ℂ · Degrees/Radians · Exact+Decimal · Theme"]
        subgraph MID["Body"]
            KEY["Left: 2D keypad ~250px, collapsible"]
            subgraph CEN["Center"]
                WS["Worksheet: virtualized cell stream"]
                INP["Bottom: hybrid input, Visual 2D or Code mode"]
            end
            DRW["Right drawer: Plot · Scene · Steps · Certificate"]
        end
    end
    TOP --> MID
```

| Region | Rule |
| :--- | :--- |
| **Top bar (52 px)** | Left: brand mark + `MathRix` + clean **`Worksheet \| Graphing`** (`Defter \| Grafik`) page switcher. Center: single unified Search / Command bar (`Ctrl+K`) with **no duplicate `⋯` overflow menu** — commands, file I/O, export (LaTeX/Typst/Markdown/HTML+MathML), Live AI, settings, and rich 2D math reference all live in one spacious search door. Right: consolidated `ℝ\|ℂ \| Deg\|Rad` pill, `EN/TR`, and Theme switcher (engine decision K7, see [03-core-engine.md](03-core-engine.md) and [ADR-0008](../adr/ADR-0008.md)). |
| **Visual 2D keypad** | Collapsible via a dedicated toggle beside the input dock (canvas stays spacious when closed). Four tabs: `Basic · Algebra & Comb · Calculus · Trig & Polar`. Every keycap renders real 2D math in clean neutral ink through `MathView` (`mathrix-mathlayout::LayoutItem::SlotBox` for calm neutral `□` slots), auto-selects the first `□` on insertion, and supports `Tab` / `Shift+Tab` slot jumping. |
| **Worksheet & inline plots** | Full-width centered airy cards over a whisper-subtle 24 px canvas dot-grid (`theme.grid`) — **zero cramped side plot drawer**. All math renders in neutral primary ink (`theme.colors.text`, never blue) with native Unicode Mathematical Italic glyphs on a single upright math face and continuous vectorized `√`, vinculum, and stretchy delimiters. Cell plots embed compactly (`232 px`) directly inside the result card with `⤢ Expand` (fullscreen overlay modal, `Esc` to close) and `Open in Graphing`. |
| **Dedicated `Graphing` studio** | Separate GeoGebra-style page (`Worksheet \| Graphing`): 292 px left multi-curve panel (Cartesian `f(x)` + Polar `r(θ)`, color dot visibility toggles, 2D formula labels, quick "+ Add curve" input) paired with a 100% full-canvas interactive multi-curve GPU `PlotView`. |
| **Hybrid input** | Live 2D `MathView` preview strip right above the input dock renders stacked fractions, continuous 2D radicals, exponents, and calm neutral `□` placeholder slots as the user types. |

### 1.2 Progressive disclosure: three doors

1. **Contextual chips:** per cell, **1 filled primary + at most 3 secondary + `⋯`**.
   - Chips are produced by `mathrix-classify` in under 1 ms, looking only at the AST and type information. **No computation is ever triggered to show chips.**
   - Ordering is deterministic: object type → most recently opened course context → local usage frequency.
   - The same input always yields the same chips. Usage frequency only affects the order inside `⋯`.
2. **Unified `Ctrl+K` search, command palette & 2D math reference:**
   - Single split-detail modal covering all commands, settings, and a bilingual (EN/TR) **Math Reference** catalog.
   - Selecting or searching any math concept (e.g. `kombinasyon`, `combination`, `permütasyon`, `türev`, `karekök`, `kutupsal`, `denklem`) opens a live detail pane on the right with its **real 2D `MathView` formula**, *"What it computes"*, *"How to use & syntax"*, and 1-click **Insert template** (auto-selecting the first `□` slot) and **Try example** buttons.
   - Search uses **Turkish-aware case folding**: `ı/i`, `İ/i`, `ş/s`, `ğ/g`, etc. (Rust's `"İ".to_lowercase()` produces a combining dot `i̇`, so a dedicated folding table is mandatory).
3. **"Courses" drawer:**
   - A **single `Courses` button** sits next to the `Ctrl+K` search in the top bar; the drawer also opens with `Ctrl+D`. It shows the 5 main branches (Foundations and Algebra; Analysis; Geometry and Differential Equations; Probability and Statistics; Applied Mathematics) as an accordion.
   - Hierarchy: course → topic → template. One click on a template inserts it as a new cell at the cursor, focuses the first empty slot, and **closes the drawer**.
   - Drawer content is never hand-written. Its sources are the `courses` tags on `OpSpec`/`PropSpec` and the curriculum map ([05-curriculum-map.md](05-curriculum-map.md)). Adding a new course requires no UI code.

### 1.3 Result card simplicity

- The default view contains three things:
  - The **exact result** (28 px, `= Exact result` badge).
  - **`≈ decimal`** (15 px, mono).
  - If applicable, **a single verdict badge**: `✓ proven`, `✗ counterexample`, or `? undecided`.
- Steps, certificates, theorem references, the backend used, and hardware details open only via `Show steps ▾` or by clicking the badge.
- **Huge numbers:** numbers longer than 12 digits are written in groups of three separated by thin spaces.
  - Beyond 200 digits, the card shows a collapsed view: "**3,011 digits** · `19950631168807583848…` · `…8212890625`".
  - `Expand` opens a virtualized monospaced text block; `Copy` always copies the full value.
- **Mode warnings** (e.g. differentiating in degree mode) are a single line under the card with a single chip next to it (`Switch to radians`). No modal dialog is opened.

---

## 2. GPUI Component and State Architecture

### 2.1 Realistic GPUI notes

- GPUI building blocks: `Entity<T>` state holders, the `Render` trait, `div()` + Taffy flex layout, `list()` / `uniform_list()` virtualization, `canvas()` for custom painting, `actions!` + `KeyBinding` + key contexts, `FocusHandle`, `cx.spawn` / `background_executor`, and `Task` drop semantics for cancellation.

> [!WARNING]
> **API churn.** GPUI lives in the Zed monorepo and crates.io releases are infrequent. The **git revision is pinned**, and upgrades are deliberate and batched. Expect breaking changes at every upgrade.

- **Ready-made components option:** `gpui-component` (Longbridge, Apache-2.0; buttons, inputs, popovers, virtual lists, docking) can shorten generic widget work. The cost: a second dependency chain tied to the GPUI version. Decision: used only for generic widgets, with a pinned version. The math editor and layout stay entirely in-house.

> [!WARNING]
> **Accessibility gap.** GPUI has no mature screen reader (AccessKit) integration. Reading mathematics with a screen reader is **not possible today**.
> - Mitigations: full keyboard access, high contrast, UI scaling, MathML and LaTeX export.
> - Integration will be done once GPUI supports AccessKit. This is a gap that must be stated honestly.

- **IME:** the editor implements GPUI's `EntityInputHandler` interface, so dead keys on the Turkish Q keyboard (`^` → AltGr+3, a dead key), composed characters, and Asian IMEs work correctly.
- **Localization:** all UI strings come from `locales/en.toml` and `locales/tr.toml` (English and Turkish ship in v0.1); the set is extensible to further locales without code changes.

### 2.2 Entity / view tree

```mermaid
flowchart TD
    APP["MathRixApp: globals Theme, Settings, WorkerClient, ChipCatalog, CourseCatalog"]
    WSP["Entity Workspace (window)"]
    TB["TopBar (stateless render)"]
    KP["Entity Keypad"]
    WS["Entity Worksheet: ListState"]
    CELL["Entity Cell x N"]
    IC["InputCard: MathView"]
    CH["ChipRow"]
    RC["ResultCard x k: exact, approx, verdict"]
    HI["Entity MathEditor: hybrid input"]
    DR["Entity Drawer: Plot, Scene, Steps, Certificate"]
    PAL["Entity CommandPalette (modal)"]
    CRS["Entity CoursesDrawer"]

    APP --> WSP
    WSP --> TB
    WSP --> KP
    WSP --> WS --> CELL
    CELL --> IC
    CELL --> CH
    CELL --> RC
    WSP --> HI
    WSP --> DR
    WSP --> PAL
    WSP --> CRS
```

- **`Cell` model:**
  - `id`, `input: EditTree` (immutable revisions and history).
  - `chips`, `results: Vec<ResultCard>`, `status: Idle | Running(job) | Done | Error | Cancelled | Stale`.
  - `session_rev` and `task: Option<Task<()>>`.
- **Input is never erased:** editing a solved input creates a new revision. Old result cards fade with a "stale" badge, and the revision history stays on the cell's undo stack.
- **Dependency policy (v0.1):** the worksheet is **not reactive** (no Pluto/Observable-style automatic recomputation). See [ADR-0009](../adr/ADR-0009.md).
  - When a definition such as `f(x):=…` changes, dependent cells become `Stale` and get a "stale" badge.
  - The top bar offers a one-click **Update all** (Tümünü güncelle).
  - Rationale: reactive recomputation complicates the worker's ordering and cancellation semantics and produces surprise freezes on heavy cells.

### 2.3 120 FPS render budget

| Item | Budget (8.33 ms/frame) | How |
| :--- | :--- | :--- |
| Layout (Taffy + visible cells) | ≤ 2 ms | `list()` measures only visible cells; a height cache is kept |
| Math layout | ~0 ms (cached) | The `MathLayout` display list is computed **in the background** and cached, keyed by `(EditTree hash, font size, theme metrics)` |
| Painting | ≤ 3 ms | Glyph + rule (line) + border lists, visible area only |
| Chip classification | ≤ 1 ms | In the same frame as the edit |
| Animation | GPUI `with_animation` | Chips staggered by 40 ms (160 ms), result card 180 ms `cubic-bezier(.16,1,.3,1)` |

- GPUI paints on demand: no frames are produced without changes. This keeps idle battery usage low.
- **1000+ cells:** all `Cell` entities stay in memory (they are lightweight). View construction, layout, and painting happen only for visible cells. Heavy results (huge numbers, large matrices) are rendered on demand.

### 2.4 Worker flow, cancellation, and progress binding

```mermaid
sequenceDiagram
    participant C as Cell (UI)
    participant WC as WorkerClient
    participant W as mathrix --worker
    C->>WC: submit(job, session_rev)
    WC->>W: MXP1 Request
    Note over C: still running after 150 ms - thin progress line and Cancel
    W-->>WC: Progress(%) (throttled per frame)
    WC-->>C: update progress
    alt user presses Cancel or Esc
        C->>WC: Task drop
        WC->>W: Cancel(job_id), hard-kill if needed
        C->>C: status = Cancelled, input stays in place
    else completed
        W-->>WC: Result(exact, decimal, verdict, steps_ref)
        WC-->>C: append card, cx.notify()
    end
```

- The progress line appears only **after 150 ms**, so fast jobs do not flicker.
- Steps and certificates are loaded **lazily**. The result message carries only a `steps_ref`; steps are requested when the drawer opens. This reduces IPC load.
- Hard-kill semantics follow the engine's cancellation model ([03-core-engine.md](03-core-engine.md)).
- If the worker crashes, the cell shows the line "Worker restarted, computation cancelled" and the worksheet stays intact.

---

## 3. Interactive 2D Math Editor (The Most Critical Risk)

### 3.1 Layers

| Layer | Crate | License | Responsibility |
| :--- | :--- | :--- | :--- |
| `EditTree` | `mathrix-syntax` | MIT/Apache | Structural document model + code parse/print |
| `MathLayout` | **`mathrix-mathlayout`** (new) | MIT/Apache | TeX-style box layout → display list. Independent of GPUI; reusable, e.g. for rocket-simulator labels. |
| `MathView` | `mathrix-editor` (new) | GPL-3.0+ | Paints the display list in GPUI (read-only) |
| `MathEditor` | `mathrix-editor` | GPL-3.0+ | Cursor, selection, commands, IME, undo/redo, code sync |

### 3.2 `EditTree` nodes

- `Row(Vec<Node>)`: an editable horizontal sequence. **The cursor is always inside a Row.**
- **Leaf nodes:** `Char`, `Number`, `Ident`, `Operator`, `Symbol` (π, ∞, ∈ …), `Text`, `Placeholder` (empty slot), `Error(raw)` (an unparseable code fragment; it does not break the 2D preview).
- **Structural nodes (each composed of Rows):**
  - `Fraction{num, den}`, `Radical{index?, body}`, `Scripts{base, sub?, sup?}`.
  - `Delimited{open, close, body}`: stretchy `( ) [ ] { } | | ‖ ‖ ⟨ ⟩`.
  - `BigOp{op: ∑∏∫∮⋃⋂, lower?, upper?, body}`, `Limit{var, to, body}`.
  - `Matrix{rows×cols, delim}`, `Cases{rows}`, `SetBuilder{elem, cond}`, `Interval{left: '['|'(', a, b, right}`.
  - `FuncApp{name, args}`, `Derivative{order, var, body}`, `Accent{ ̂ ̄ ⃗ ˙ }`.
- Every node carries a persistent `NodeId`. Layout boxes keep this ID. **Mapping between cursor and screen coordinates, and click-to-position,** are built on this link.

### 3.3 Layout engine (`mathrix-mathlayout`)

- **Font data:** the OpenType MATH table is read with `ttf-parser` (MIT/Apache). Used: MathConstants (fraction rule thickness, superscript/subscript shifts, radical gaps), glyph variants, **glyph assembly** (top/middle/bottom pieces + extenders for stretchy `∫`, `√`, and delimiters), and italic correction.
- **Rules:** TeX's Appendix G (TeXbook Appendix G) and the MATH table constants. The math layout of Typst and ReX is studied as a visual reference; no code is copied.
- **Styles:** display / text / script / scriptscript. An inter-atom spacing table is used for atom classes (ord, op, bin, rel, open, close, punct).
- **Output:** a GPUI-independent `DisplayList`: glyphs (font, glyph_id, position, color role), rules (fraction/radical bars), box borders, a `NodeId` ↔ rectangle map, and cursor stops.
  - On the painting side, GPUI's glyph painting (`paint_glyph`) and quad painting are used. STIX Two Math is loaded into GPUI's text system as a bundled font. GPUI's `FontId` and `ttf-parser`'s glyph IDs **must come from the same font file**.
  - The font file is therefore a single source of truth and is embedded in the application (`assets/fonts`).

> [!WARNING]
> **API insurance for `paint_glyph`.** `paint_glyph` is a low-level API; its signature may change or it may become private across GPUI upgrades. A fallback path is kept ready: `ttf-parser` glyph outline → `PathBuilder` → `paint_path`. The glyph atlas cache is lost, but it works with the public API.

- **Color roles:** variable, constant, unit, exact, approx, placeholder, and error. No color values are hard-coded; theme tokens are used (§5.2).
- **Effort:** read-only layout ~1.5–2 months. Editor interaction a further ~1.5–2 months.

### 3.4 Cursor, selection, navigation

| Action | Behavior |
| :--- | :--- |
| `←/→` | Moves character by character within a Row, entering and leaving structures (in-order traversal) |
| `↑/↓` | Moves between numerator and denominator, superscript and subscript, matrix rows. If there is no counterpart, moves to the previous/next cell. |
| `Tab / Shift+Tab` | Next/previous **empty slot** (Placeholder). If none remain, the next Row of the structure. |
| `Backspace` | At the start of an empty structure, **unwraps** it. Example: Backspace in an empty denominator removes the fraction and keeps the numerator. |
| Selection (`Shift+arrow`, drag) | Selects a range within the same Row. A selection spanning different Rows expands to their common ancestor Row. |
| Template on a selection | The selection is wrapped into the template's first slot. Example: with `x+1` selected, `/` → `(x+1)/□`. |
| Copy / paste | The clipboard carries three formats: MathRix code, LaTeX, and plain text. On paste, LaTeX and MathRix code are detected automatically. |

**Auto-conversions** (while typing, MathLive style; each is undoable with `Ctrl+Z`):
- `/` → fraction, `^` → superscript, `_` → subscript.
- `sqrt` → √, `pi` → π, `int` → ∫ template, `sum` → ∑ template, `lim` → limit template, `inf` → ∞.
- `<=` → ≤, `->` → →, `in` → ∈ (only in a set context), `R` → ℝ (only via `\R` or the keypad).

Ambiguous conversions (`in`, `R`) are conditioned on context; otherwise they remain variable names.

### 3.5 Partial-expression repair

- The editor never has an "invalid state". Missing parts are filled with `Placeholder`. Unparseable code fragments become `Error(raw)` nodes shown with a red wavy underline. The 2D preview and chips do not break.
- An expression containing an empty slot is not evaluated. A "Fill the empty box" hint replaces the primary chip, and `Tab` jumps to the first empty slot.

### 3.6 Bidirectional sync with `</>` Code mode

- The two views are two **projections** of the same `EditTree`:
  - **In 2D mode**, the source of truth is the `EditTree`. Code text is produced by `print(EditTree)` (canonical form, lossless).
  - **In Code mode**, the source of truth is the text. The `EditTree` is re-derived on every keystroke by incremental parsing, and the live 2D preview is fed from it.
- **Cursor mapping:** thanks to parse spans ↔ `NodeId`, the cursor stays at the semantically same position when switching modes.
- **Losslessness requirement:** the test suite checks `parse(print(T)) == T` and that `print(parse(s))` is idempotent, using fuzz testing.
- **Decimal separator:** Code mode, CLI, and MCP always use `.` as the decimal mark and `,` as the argument separator. The 2D display and linear input follow the user's decimal setting (`Auto | Dot | Comma`); see §9, decision D1, and [ADR-0008](../adr/ADR-0008.md).

### 3.7 Undo / redo

- Every edit is recorded as a **transaction**: node insert/delete/wrap + cursor state. Consecutive character typing is merged into one transaction.
- Cell-level undo stack + worksheet-level structural undo (cell insert/delete/move).
- Evaluation is not on the undo stack. Result cards are bound to the cell revision.

### 3.8 Keyboard shortcuts (core set)

| Shortcut | Action |
| :--- | :--- |
| `Enter` | In the hybrid input: creates the cell in the worksheet and runs the primary chip |
| `Shift+Enter` | Inserts the cell without evaluating |
| `Ctrl+K` | Command palette |
| `Ctrl+/` | Toggle `</>` Code mode |
| `Ctrl+D` | "Courses" drawer |
| `Ctrl+1..4` | Runs the corresponding chip (primary = 1) |
| `Esc` | Cancels the running computation. If none, closes the palette, drawer, or selection. |
| `Ctrl+G` | Right plot drawer |
| `Ctrl+Z / Ctrl+Shift+Z` | Undo / redo |

On macOS, `Cmd` replaces `Ctrl`. All bindings are defined through key contexts (`MathEditor`, `Worksheet`, `Palette`) and are user-editable (`keymap.toml`).

### 3.9 Bridge from v0.1-alpha to the full editor (v0.1)

| | **Option A: Code input + read-only 2D (chosen)** | Option B: Minimal 2D slot editor |
| :--- | :--- | :--- |
| What the user does in alpha | Types in Code mode (`int(x^2, x, 0, 2)`), sees a live 2D preview and cards. The keypad inserts code snippets. | Edits fractions, powers, radicals, and parentheses in 2D |
| Extra effort | 0 (the renderer is needed anyway) | +1.5–2 months |
| Wasted work | **None**: `MathView` and `MathLayout` are reused as-is in the full editor | None, but alpha is delayed |
| Risk | The first impression may "smell like code" to students | A half-finished editor with missing slot types may leave a poor first impression |
| Alpha duration | ~3–4 months | ~5–6 months |

**Option A is locked** (§9, decision D2). In alpha, the welcome screen and chips already appear in 2D. The full editor lands in v0.1 on top of the same layout engine.

---

## 4. Interactive Visualization and Course Scenes

### 4.1 Render paths

| Path | Used for | Technique |
| :--- | :--- | :--- |
| **GPUI path (2D)** | Function plots, number lines, cobweb (iteration) diagrams, Markov diagrams | Samples from `mathrix-eval-vm` + GPUI `PathBuilder` for strokes and fills. 120 FPS at a few thousand segments. |
| **wgpu compute + render (dense 2D / 3D)** | Domain coloring, vector/phase fields, implicit surfaces (Marching Cubes), 3D surfaces/curves, large point clouds | `mathrix-gpu` → `wgpu` offscreen render target |
| **wgpu → GPUI composition** | Bringing the image above into the window | **v0.3:** the final frame is read back from GPU to CPU and uploaded to GPUI as an image (~1–3 ms/frame for 1600×1000 RGBA). Runs continuously only during interaction (rotation, sliders); when idle, a single frame remains. **v0.4+:** platform texture sharing (macOS IOSurface, Windows DX shared handle, Linux Vulkan dma-buf) + a GPUI patch. |

**Readback rules:**
- **The UI thread is never blocked.** Synchronous `device.poll(Wait)` is forbidden; otherwise the pipeline stalls and frame rate drops to 40–60 FPS.
- **A double-buffered asynchronous staging ring is used:** `map_async` completes in the background, and the ready frame is swapped in via `RenderImage`. The cost is roughly one frame (~8 ms) of display latency.
- **The boundary is clear:** between `mathrix-gpu` compute and the `wgpu` 3D rasterizer, data stays in VRAM with **zero copies**. Readback only carries the final RGBA frame to GPUI.

> [!WARNING]
> **The honest cost:** GPUI has its own renderer (DX11 on Windows, Metal on macOS, Vulkan/Blade on Linux) and offers no ready API for importing external textures. The readback path is simple and portable, but it adds PCIe bandwidth and 1–3 ms of latency. Texture sharing means **forking or patching** GPUI, i.e. a permanent maintenance burden. We therefore start with readback in v0.3 and enable sharing only if profiling data demands it.

### 4.2 Standard plots

- 2D: function, parametric, polar, and implicit (`Interval64` quadtree) plots. Roots and extrema are labeled; the area is shaded for definite integrals.
- Vector fields, phase portraits, ODE trajectories. Initial points are added by clicking.
- 3D: surface, parametric surface, implicit surface, space curve. Level curves are painted from the same palette as the bands in the icon language.
- Sliders: free parameters in an expression automatically become sliders (e.g. damping ζ). When a slider changes, the `f64x4` VM resamples in the same frame.

### 4.3 Course scenes (`mathrix-scenes`, GPL-3.0+)

Every scene implements a `Scene` trait: parameters, timeline, render path, linked table, and export. A scene opens in the right drawer; the card shows a small preview.

- **Layer separation:** drawing primitives live in `mathrix-plot` and `mathrix-gpu` (MIT): 3D arrows, curves, surfaces, the domain-coloring shader, number lines. Course logic and scene composition live in `mathrix-scenes` (GPL).
- **Shared identifiers:** scene IDs are defined in the `SceneKind` enum in `mathrix-proto` (MIT). The `render_plot_scene` scope of the Live AI bridge uses the same list ([04-external-ai-mcp-ipc.md](04-external-ai-mcp-ipc.md)).

| Scene (`SceneKind`) | Course | Content | Path |
| :--- | :--- | :--- | :--- |
| **Frenet player** (`Frenet3D`) | Differential geometry | 3D curve + moving `(T, N, B)` arrows, osculating plane, `κ(t)` and `τ(t)` plots, play/pause, t slider | wgpu 3D + GPUI 2D plot |
| **Isometry slider** (`Isometry`) | Analytic / differential geometry | Interpolation of the transformation from identity to target, live measurement of preserved distances, determinant sign (orientation) | GPUI 2D / wgpu 3D |
| **Surface curvature** (`SurfaceCurvature`) | Differential geometry | Surface colored by Gaussian `K` and mean `H` curvature, first and second fundamental form panel | wgpu 3D |
| **Conic / quadric** (`ConicQuadric`) | Analytic geometry | Eigenvector axes, canonical-form transformation animation | GPUI 2D / wgpu 3D |
| **Domain coloring** (`DomainColoring`) | Complex analysis | Hue = arg f, brightness = log\|f\| contours. Zeros and poles marked; drawing a contour shows the residue sum. | wgpu compute |
| **Iteration table + plot** (`NumericIterPlot`) | Numerical analysis | Newton / secant / bisection / fixed point: cobweb or interval-shrinking plot. **Table row ↔ plot step** highlighted bidirectionally. Error and order-of-convergence columns. | GPUI 2D |
| **Real line set / measure** (`RealLineSet`) | Real analysis, topology | `RealSet` drawing (open/closed endpoints, isolated points), interior/closure/boundary layers, Cantor and fat Cantor iteration slider, measure bar `m(A)` | GPUI 2D |
| **Finite structure view** (`FiniteStructure`) | Topology, abstract algebra | Hasse diagram of a topology / σ-algebra, atom decomposition, Cayley table heat map. Violating pairs or triples are highlighted. | GPUI 2D |
| **Modular / elliptic curve** (`ModularEC`) | Cryptography, number theory | `ℤₙ` clock face, elliptic-curve point lattice over 𝔽ₚ, point addition animation, RSA/DH step cards | GPUI 2D |
| **Markov chain** (`MarkovChain`) | Probability, stochastic processes | State diagram (force-directed layout), transition matrix, stationary distribution bar, simulation path | GPUI 2D + GPU Monte Carlo |
| **Riemann sum / area** (`RiemannSum`) | Analysis 1 | Left/right/midpoint/trapezoid rectangles, n slider, error plot | GPUI 2D |
| **Standard plots** (`Curve2D`, `Polar2D`, `Implicit2D`, `Surface3D`, `PhasePortrait`) | All courses | §4.2 (including polar curves `r = f(θ)`, polar grid, area & slope) | GPUI 2D / wgpu |
| **Additional scenes** (from the curriculum map): `VectorField`, `DistPlot`, `PdeGridAnim`, `LpPolytope`, `ConvexEpigraph` | Linear algebra / Analysis 4 / Integral Calculus; Probability / Statistics / Finance; PDE; Linear Programming; Convex Analysis | Arrow field and streamlines; PDF/CDF and critical region; heat/wave grid animation; feasible region and simplex vertex walk; epigraph and supporting hyperplane | wgpu / GPUI 2D |

In total there are **21 canonical `SceneKind`s**. All 34 courses are covered by this list (see [05-curriculum-map.md](05-curriculum-map.md)).

The scene list is kept in one-to-one alignment with the curriculum map (§8). Any scene that appears in the map but is missing here is added to this table.

### 4.4 Export (`mathrix-export`, MIT OR Apache-2.0)

Export lives in the reusable `mathrix-export` crate (**MIT OR Apache-2.0**), taking MIT inputs only (`mathrix-proto`, `mathrix-ir::DNode`, `mathrix-mathlayout::DisplayList`, `mathrix-plot`). In the GUI, export is accessed through a single **`Export…` (`Ctrl+E`)** dialog plus quick-copy actions inside each cell's `⋯` overflow menu (preserving K10 surface restraint). See [ADR-0013](../adr/ADR-0013.md) for full format, honesty, and CLI/MCP contracts.

| Family | Formats | Path & notes |
| :--- | :--- | :--- |
| **Documents & markup** | **LaTeX**, **Typst**, **Markdown**, **HTML + MathML Core**, **JSON** | `mathrix-syntax` / `mathrix-export` emitters; MathML Core serves accessibility and external tools |
| **Vector & print** | **SVG**, **PDF** | SVG: `DisplayList` → glyph outlines (`ttf-parser`) → paths (no font embedding). PDF: `krilla` (MIT/Apache) with font subsetting and selectable text |
| **Raster** | **PNG** (150 / 300 / 600 DPI) | `DisplayList` rasterization via `tiny-skia` (BSD-3); `wgpu` frame capture for 3D/scenes |
| **Tables & scientific data** | **CSV / TSV** (*Standard* `,`+`.` and *Excel TR* `;`+`,` + opt. BOM), **JSONL**, LaTeX `bmatrix`, **MATLAB `.m`**, **NumPy `.npy`**, opt-in **Parquet** | Exact strings + guaranteed decimals + `error_bound`; float-only targets are explicitly labeled lossy. Uncertified digits are never written |
| **3D meshes (v0.3+)** | **OBJ**, **STL**, **glTF (`.glb`)** | Exported from `mathrix-plot` 3D surface/curve primitives |
| **Worksheet** | **`.mathrix`** (+ opt-in **`*.mathrixz`**) | §4.5 |

### 4.5 `.mathrix` worksheet format

Controlled by [ADR-0013](../adr/ADR-0013.md):

- **Canonical, diffable UTF-8 JSON (`*.mathrix`):** `"format": "mathrix-worksheet"`, `"format_version": "1.0"`, DTOs owned by MIT `mathrix-proto::doc`. Serialized deterministically (stable key order, 2-space indent, LF, trailing newline, exact numbers as strings) with **no volatile fields** (no timestamps, `session_rev`, window geometry, or absolute paths) so Git diffs stay clean.
- **Source of truth & compatibility:** canonical MathRix code in each cell's `input_code` (always `.` decimal and `,` argument separator); `EditTree` is derived losslessly. Cell IDs are stable and never renumbered. Unknown fields round-trip via a flattened `extra` map; newer `MAJOR` versions open read-only.
- **Atomic save & security:** saves write to a sibling temp file → `sync_all` → atomic rename (with Windows sharing-violation retry backoff; never truncating in place). **Opening a `.mathrix` file never executes code and never auto-evaluates** (DoS-by-document defense). Optional `cache` entries (stamped with `build_id` + input hash, 64 KiB cap per cell) are displayed with a *"From cache"* badge and never trusted for verification.
- **Large data (`*.mathrixz`, v0.3+):** opt-in ZIP bundle via explicit *Save as bundle* or a prompt above 2 MiB (never silently switching extension), or relative-path + SHA-256 linked data; readers enforce zip-slip and zip-bomb caps.
- **App-local SQLite `state.db`:** disposable app-local cache (WAL mode, linked **only** in GPL `mathrix-app`) holding recent-files index, FTS5 search, idle crash-recovery autosave (≤ 10 s), per-file UI fold/window state, and `HardwarePlanner` cache.
- **Live AI `append_cell`:** uses the same canonical `input_code`, appended at the end with an `[AI]` badge; existing user cells cannot be modified or deleted at the protocol level.

---

## 5. Final Icon and Theme Asset Pipeline

### 5.1 Icon: Porcelain M-Saddle + solution dot (locked)

> [!IMPORTANT]
> The existing icon renders are **AI-generated JPEGs**. They are valuable as concepts but **are not production assets**: the geometry is not exactly `z = x² − y²`, they are not reproducible, and they have no pixel alignment at small sizes. The full icon specification is in [01-brand-and-design-system.md](01-brand-and-design-system.md) §2.

| Asset | Production | Notes |
| :--- | :--- | :--- |
| **Master render, 1024 px** | Blender (or, later, MathRix's own 3D engine) with the **real `z = x² − y²` geometry**, porcelain material, 5 contour bands, coral solution sphere at the saddle point | A reproducible `.blend` + parameter file is kept in the repository |
| **Squircle-masked app icon** | 1024 → macOS squircle (4× AA); square + rounded-corner variant for Windows/Linux | 48 px "tooth" risk: slim the legs, raise edge contrast, slightly enlarge the sphere |
| **16 / 24 / 32 px vectors** | Hand-drawn, pixel-aligned SVG. Bands reduced to 2; the sphere is kept. | Never obtained by downscaling the render |
| **Monochrome tray glyph** | M-strip with an **open** bottom edge (so it does not read as a crown or book), 2 px stroke at 16 px, black + alpha template | macOS template image |
| **`.mathrix` file icon** | Notebook-enamel variant | Distinguishable from the app icon |
| **Packages** | Windows `.ico` (16, 20, 24, 32, 40, 48, 64, 256), macOS `.icns` (16–1024, @1x/@2x), Linux hicolor PNG + scalable SVG + `.desktop` | The macOS 26 layered icon format (Icon Composer) is evaluated separately |

### 5.2 Theme tokens → GPUI `Theme`

- The 6 palettes (Defter, Gökyüzü, Prizma × Light/Dark) are stored in `assets/themes/*.toml` and embedded into the binary with `include_str!`. TOML was chosen because it allows comments (WCAG notes, the `secondary` rule).
- The token dictionary is identical to the brand document: `bg`, `sidebar`, `canvas`, `card`, `inputWell`, `stepBg`, `border`, `text`, `muted`, `primary`, `secondary`, `secondaryText`, `exact`, `exactBadge`, `approx`, `chipPrimary`, `chip`, `chipDone`, `slot`, `slotActive`, `plot1–6`.
- In addition, **math color roles**: `mathVar`, `mathConst`, `mathUnit`, `placeholder`, `error`. For verdict badges: `verdictProven`, `verdictRefuted`, `verdictUnknown`.

```rust
// mathrix-theme (MIT): pure data, no GPUI dependency
struct Theme {
    name: String,
    appearance: Appearance,         // Light | Dark
    colors: ThemeColors,            // the tokens above, HslaColor([f32; 4])
    math: MathColors,               // mathVar, mathConst, mathUnit, exact, approx, placeholder, error
    plot: [HslaColor; 6],           // Okabe-Ito based
    radii: Radii,                   // slot 6, card 14, panel 20, chip fully rounded
    shadow: ShadowSet,              // light / dark shadow sets
    grid: Option<DotGrid>,          // Defter: 24 px dot grid
}
// mathrix-app / mathrix-plot: impl From<HslaColor> for gpui::Hsla (adapter)
```

- `mathrix-theme` **does not depend on GPUI**. Headless SVG/PDF/PNG exporters and the CLI `plot` command therefore do not pull in the GPUI windowing stack. Conversion to GPUI types happens in an adapter on the application side.
- The theme is set with `cx.set_global(...)` (through the adapter). When it changes, all windows repaint. The math layout cache is **color-independent** (it only carries roles), so a theme change does not require re-layout.
- **WCAG check:** a ≥ 4.5:1 contrast test for every palette runs inside the local `cargo test` (including the `secondary` rule from the brand document).
- **Fonts:** Inter, STIX Two Math (plus New Computer Modern Math as the "Classic TeX" option), and JetBrains Mono ship embedded under `assets/fonts`. There is no dependency on system fonts.

---

## 6. Crate Impact (input to the workspace layout)

| Crate | License | Notes |
| :--- | :--- | :--- |
| `mathrix-mathlayout` | **MIT/Apache** | New. GPUI-independent TeX-style layout; reusable in the rocket simulator. |
| `mathrix-theme` | **MIT/Apache** | New. Token model and palettes, shared with `mathrix-plot`. |
| `mathrix-export` | **MIT/Apache** | New ([ADR-0013](../adr/ADR-0013.md)). Multi-format document, vector/raster, table, and 3D mesh exporters (MIT inputs only). |
| `mathrix-editor` | GPL-3.0+ | New. `MathView` + `MathEditor` (GPUI). |
| `mathrix-scenes` | GPL-3.0+ | New. Course scenes, built on `mathrix-plot` and `mathrix-gpu`. |
| `mathrix-app` | GPL-3.0+ | Workspace, worksheet, palette, drawers, app-local SQLite `state.db` |
| `mathrix-classify` | GPL-3.0+ | Chip catalog + `courses` tags |

MIT crates must not depend on GPL crates. `mathrix-mathlayout`, `mathrix-theme`, and `mathrix-export` use only `mathrix-proto`, `mathrix-ir`, `mathrix-syntax`, `mathrix-plot`, `ttf-parser`, `krilla`, and similar MIT/Apache/BSD dependencies.

---

## 7. Effort and Sequencing (UI side)

| Item | Release | Effort |
| :--- | :--- | :--- |
| GPUI shell: window, top bar, theme, worksheet list, hybrid input (Code mode), worker binding, cancellation | v0.1-alpha | ~1–1.5 months |
| `mathrix-mathlayout` read-only + `MathView` | v0.1-alpha | ~1.5–2 months |
| Chips + `Ctrl+K` + welcome screen | v0.1-alpha | ~0.5 months |
| Full 2D editor: cursor, selection, templates, IME, undo, code sync | v0.1 | ~2–3 months |
| 2D plot drawer + sliders + `mathrix-export` (SVG/PDF/PNG) + `.mathrix` | v0.1 | ~1.5–2 months |
| "Courses" drawer (data-driven) | v0.2 | ~0.5 months |
| 3D + wgpu readback + first scenes (`Surface3D`, `VectorField`, `PhasePortrait`, `Frenet3D`, `Isometry`, `SurfaceCurvature`, `ConicQuadric`) | v0.3 | ~2–3 months |
| `DomainColoring`, `LpPolytope`, `ModularEC` scenes, iteration table maturation | v0.3.x | ~1–1.5 months |
| `FiniteStructure`, `RealLineSet`, `DistPlot` scenes + certificate drawer | v0.4 | ~1.5 months |
| `MarkovChain`, `ConvexEpigraph`, `PdeGridAnim` scenes | v0.4.x | ~1 month |
| Texture sharing (if needed), accessibility integration | v0.4+ | Unknown (depends on GPUI) |

See [ROADMAP.md](../ROADMAP.md) for how these items fit the overall release plan.

---

## 8. Cross-Alignment Checklist

- [x] **Curriculum map** ([05-curriculum-map.md](05-curriculum-map.md)): 34 courses, 5 main branches. Chips follow the 1 primary + at most 3 secondary rule. Visualizations map to the 21 canonical `SceneKind`s (including `Polar2D`). The drawer opens via `Ctrl+D` and the single top-bar button. Release targets are aligned with the v0.3/v0.3.x and v0.4/v0.4.x split.
- [x] **External AI and workspace** ([04-external-ai-mcp-ipc.md](04-external-ai-mcp-ipc.md), [ROADMAP.md](../ROADMAP.md)): the workspace contains `mathrix-mathlayout`, `mathrix-theme`, `mathrix-export` (MIT) and `mathrix-editor`, `mathrix-scenes` (GPL). `SceneKind` and `.mathrix` document DTOs live in `mathrix-proto`. `append_cell` uses the same `input_code` as `.mathrix`. The Live AI pill is in the top bar. Themes are TOML. GPUI on Windows = DX11. `ops-structures` was removed.
- [x] **Core engine** ([03-core-engine.md](03-core-engine.md)): the placement of mode switches, the 3D composition cost, and the release table (v0.3.x/v0.4.x) are updated to match this document.

---

## 9. Locked Decisions

These decisions replace the open questions of the original Stage 2 draft.

**D1. Decimal separator and argument separator.** See [ADR-0008](../adr/ADR-0008.md).
- The decimal mark is a user setting: `Auto | Dot | Comma`. `Auto` follows the UI language (comma for Turkish, dot for English).
- In the visual 2D editor there is no conflict: multi-argument functions are templates with separate slots.
- In linear input, when the comma is the decimal mark, the argument separator is `;` — e.g. `max(1; 5)`, matching the Turkish spreadsheet convention. When the dot is the decimal mark, the separator is `,` — e.g. `max(1, 5)`.
- **Code mode, CLI, and MCP always use `.` as the decimal mark and `,` as the argument separator**, regardless of the setting, so the canonical code and all machine-facing output remain deterministic.

**D2. v0.1-alpha first impression.**
- v0.1-alpha = **code input + read-only live 2D renderer** (~3–4 months).
- It grows into the **full 2D editor in v0.1**, built on the same `MathLayout` / `MathView` renderer, so no alpha work is discarded (§3.9).

**D3. Non-reactive worksheet.** See [ADR-0009](../adr/ADR-0009.md).
- When a definition changes, dependent cells get a **stale** badge, and a one-click **Update all** is offered in the top bar.
- No Pluto-style automatic recomputation: it would bring surprise waits on heavy cells and cancellation complexity.

**D4. UI languages.**
- The UI ships in **English and Turkish** from `locales/en.toml` and `locales/tr.toml`.
- The locale system is extensible: adding a language means adding a `locales/<code>.toml` file, with no UI code changes. Command-palette search applies language-aware case folding (e.g. the Turkish dotted/dotless i table, §1.2).
