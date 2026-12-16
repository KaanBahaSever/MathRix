# External AI Integration: CLI, MCP, and Live GPUI IPC

> [!NOTE]
> Related documents: [Overview](00-overview.md) · [UI & 2D Editor](02-ui-and-2d-editor.md) · [Core Engine](03-core-engine.md) · [Curriculum Map](05-curriculum-map.md) · [Roadmap](../ROADMAP.md) · [ADR-0010](../adr/ADR-0010.md) · [ADR-0008](../adr/ADR-0008.md).

---

## 1. Philosophy and Zero-Hallucination Boundaries

MathRix contains **zero embedded AI** — no bundled LLMs, no API keys, no cloud calls, no telemetry, and no subscriptions. Instead, external AI agents (Antigravity, Claude Code, Codex, local Ollama/llama.cpp models) and shell scripts use MathRix as a **deterministic mathematical verifier and live visualization canvas**.

### Non-Negotiable API Invariants (Inherited from Core Engine K7–K9)

1. **International mathematical defaults on all external interfaces:** `angle_unit: "rad"`, `domain: "real"`, and decimal separator ALWAYS dot (`.`) with comma (`,`) argument separation. Desktop UI settings (`Deg (°)`, locale-specific decimal comma) **never** leak into CLI or MCP output ([ADR-0008](../adr/ADR-0008.md)).
2. **No GPU and no platform `libm` in verification paths:** `verify`, `decide`, and `measure` always run on the deterministic CPU path (Rust + FLINT 3 / Arb). GPU reductions are non-bit-deterministic and platform `libm` functions diverge in the last ULP across OSes.
3. **Honest uncertainty:** Whenever the engine can neither prove nor refute a claim (Richardson's theorem, unimplemented cases, budget exhaustion), it returns `zero_equiv: "unknown"` or `verdict: "unknown"`. Agents must never interpret `unknown` as truth.
4. **Hard isolation and resource limits:** Every CLI and MCP request executes inside the isolated `mathrix worker` subprocess under strict timeouts (default `15 s`, hard cap `120 s`) and the three-layer memory guard ([ADR-0006](../adr/ADR-0006.md)). Even if an agent submits `2^(2^30)` or a diverging rewrite rule, the MCP server stays alive, kills the worker cleanly, and returns a structured JSON error.

```mermaid
flowchart LR
    subgraph AGENTS["External AI Agents & Shell"]
        AI["Antigravity / Claude Code / Codex / Local LLM"]
        SH["User Terminal / Scripts"]
    end

    subgraph ENTRY["External Frontends (GPL-3.0-or-later)"]
        MCP["mathrix mcp (JSON-RPC 2.0: stdio / opt. localhost HTTP)"]
        CLI["mathrix cli (--json, schema 1.0)"]
    end

    subgraph COMPUTE["Deterministic Compute Layer"]
        WK["mathrix worker (isolated subprocess, MXP1 binary IPC)"]
        FL["FLINT 3 / Arb (dynamic C-ABI bridge DLL)"]
    end

    subgraph LIVE["Open MathRix GPUI Window (Opt-in)"]
        GATE["Live IPC Gate (Named Pipe / UDS + Token + Scopes)"]
        SUP["GUI Supervisor"]
        WS["Worksheet — new [AI]-badged cell"]
        PL["gpui-plot + wgpu Live Plot Drawer"]
    end

    AI -- "MCP JSON-RPC" --> MCP
    SH -- "CLI args" --> CLI
    AI -. "CLI --json" .-> CLI
    MCP -- "MXP1 internal IPC" --> WK
    CLI -- "MXP1 internal IPC" --> WK
    WK --> FL
    MCP -. "Live IPC (only when opted in)" .-> GATE
    CLI -. "plot --live (only when opted in)" .-> GATE
    GATE --> SUP
    SUP --> WS
    SUP --> PL
```

---

## 2. `mathrix-cli` Contract and Versioned JSON Envelope

All execution modes ship inside a **single multi-call binary** (`mathrix`). Shipping GUI, CLI, MCP, and the isolated worker in one binary eliminates version skew between client and worker.

### 2.1 Subcommand Catalog

| Command | Purpose | Example |
| :--- | :--- | :--- |
| `mathrix [file.mathrix]` | Launch the GPUI desktop application | `mathrix` / `mathrix analysis_hw.mathrix` |
| `mathrix eval <expr>` | Exact form + guaranteed decimal digits + optional steps | `mathrix eval "sqrt(8) + 2" --digits 20 --steps student --json` |
| `mathrix solve <eq>` | Equations, inequalities, systems, ODEs, linear systems | `mathrix solve "x^2 - 2 = 0" --var x --domain real --json` |
| `mathrix verify <claim>` | Three-valued verification (equivalence, diff/int, roots, proofs) | `mathrix verify "diff(sin(x^2), x) == 2*x*cos(x^2)" --json` |
| `mathrix decide <query>` | Undergraduate structure & property decisions with certificates/counterexamples | `mathrix decide "is_compact({1/n : n >= 1})" --json` |
| `mathrix measure <set>` | Lebesgue outer measure `m(A)` + interior/closure/boundary/sup/inf | `mathrix measure "Cantor" --json` |
| `mathrix numeric <subcmd>` | Numerical analysis, crypto, LP, finance, coding (`root`, `interp`, `quad`, `ode`, `linalg`, `crypto`, `lp`, `finance`, `coding`) | `mathrix numeric root "cos(x)-x" --method newton --x0 0.5 --table --json` |
| `mathrix units <expr>` | Dimensional analysis and unit conversion | `mathrix units "9.80665 m/s^2 * 120 kg" --to N --json` |
| `mathrix plot <expr>` | Headless SVG/PNG export or `--live` push to open GPUI window | `mathrix plot "sin(x)/x" --range -10:10 --out graph.svg` |
| `mathrix export <file.mathrix>` | Export a `.mathrix` worksheet or single cell via `mathrix-export` (`--format`, `--cell`, `--out`; [ADR-0013](../adr/ADR-0013.md)) | `mathrix export analysis_hw.mathrix --format pdf --out analysis_hw.pdf` |
| `mathrix mcp` | Run MCP server (`--transport stdio` default; `--transport http --bind 127.0.0.1:31415`) | `mathrix mcp` |
| `mathrix worker` | Internal isolated worker subprocess (`MXP1` binary IPC; internal use) | *(internal)* |

### 2.2 Deterministic Exit Codes

Designed for shell pipelines, differential testing, and agent automation:

- **`0`** — Success (and for `verify`/`decide`: **`proven` / `true`**)
- **`1`** — For `verify`/`decide`: **`refuted` / `false`** (verified counterexample or contradiction)
- **`2`** — For `verify`/`decide`: **`unknown`** (honest undecidability, not a runtime error)
- **`3`** — Syntax, type, or domain error (`SyntaxError` / `DomainError`)
- **`4`** — Timeout, memory limit exceeded (`OOM`), or missing optional backend (`BackendUnavailable`)

### 2.3 Versioned External JSON Schema (`mathrix-proto`, MIT OR Apache-2.0)

`mathrix-proto` is dual-licensed **MIT OR Apache-2.0** so external AI clients, Python helpers, and third-party SDKs can implement the protocol freely without copyleft obligations ([ADR-0002](../adr/ADR-0002.md)).

- **Schema evolution rule (`MAJOR.MINOR`):** Adding optional fields increments `MINOR` (`"1.1"`). Renaming, removing, or changing the semantics of existing fields requires a `MAJOR` bump (`"2.0"`).
- **Internal binary IPC (`MXP1` + `postcard`) never leaks externally.** All external interfaces speak self-describing versioned JSON.

```json
{
  "schema_version": "1.0",
  "ok": true,
  "command": "eval",
  "context": {
    "domain": "real",
    "angle_unit": "rad",
    "assumptions": ["x > 0"]
  },
  "result": {
    "exact_code": "2 + 2*sqrt(2)",
    "exact_latex": "2 + 2\\sqrt{2}",
    "decimal_guaranteed": "4.82842712474619009760",
    "error_bound": "1e-20",
    "zero_equiv": null,
    "verdict": null,
    "counterexample": null
  },
  "steps": [
    {
      "rule": "radical.extract_square",
      "before": "sqrt(8) + 2",
      "after": "2*sqrt(2) + 2",
      "why": "Extract the perfect square factor: 8 = 4 * 2, so sqrt(8) = 2*sqrt(2)."
    }
  ],
  "verification": {
    "status": "proven",
    "method": "ball_enclosure",
    "digits": 20
  },
  "meta": {
    "precision_tag": "Guaranteed",
    "backend_used": "flint3_arb",
    "hardware_used": "cpu_worker",
    "timing_ms": 2.4
  },
  "diagnostics": []
}
```

---

## 3. `mathrix-mcp` Tool Catalog (9 Orthogonal Tools — Zero Tool Bloat)

> [!IMPORTANT]
> **Anti-Bloat Rule:** Exposing hundreds of fine-grained math functions as separate MCP tools wastes LLM context tokens and degrades tool-selection accuracy. MathRix exposes its entire symbolic, numerical, 34-course undergraduate verification, and live-canvas surface through **exactly 9 orthogonal tools**.

### Transport & Network Security

- **Default transport (`stdio`):** JSON-RPC 2.0 over stdin/stdout. Zero open network ports; standard integration with Antigravity, Claude Code, and Codex.
- **Optional local Streamable HTTP:** Enabled only when explicitly launched via `mathrix mcp --transport http --bind 127.0.0.1:31415`. Binding to `0.0.0.0` is **rejected by default**. Every HTTP request must pass strict `Origin` header validation (DNS-rebinding defense) and carry a per-run `Bearer` token.

### Tool Table

| # | MCP Tool | Purpose | Key Input Parameters | Key Output Fields | Target Release |
| :-: | :--- | :--- | :--- | :--- | :-: |
| **1** | `mathrix_evaluate` | Exact simplification + guaranteed decimal digits + optional step trace | `expr`, `digits?`, `steps?` (`none\|student\|engineer`), `domain?`, `angle_unit?`, `session_id?` | `exact_code`, `exact_latex`, `decimal_guaranteed`, `error_bound`, `steps`, `backend_used` | **v0.1-alpha** |
| **2** | `mathrix_solve` | Equations, inequalities, systems, polynomials, linear systems, ODEs | `equations` (`string[]`), `vars?`, `method?` (`auto\|exact\|numeric`), `steps?`, `domain?`, `session_id?` | `solutions[]` (exact + decimal), `extraneous_rejected[]`, `steps`, `verification` | **v0.1** |
| **3** | `mathrix_verify` | Zero-hallucination verification (equality, diff/int, root substitution, inequalities; Lean 4 lines in v0.6+) | `kind` (`equals\|derivative\|integral\|root\|inequality\|lean`), `lhs`, `rhs`, `assumptions?`, `session_id?` | `zero_equiv` (`true\|false\|unknown`), `verification` (`proven\|disproven\|numerically_consistent\|unknown`), `counterexample?` | **v0.1-alpha** |
| **4** | `mathrix_decide` | Undergraduate structure & property decisions (`is_topology`, `is_sigma_algebra`, `is_compact`, `is_f_sigma`, `is_group`, `is_convergent`, `is_pdf`, `is_isometry`, `is_minimal_surface`, `is_convex`, `is_irreducible_poly`, `is_stochastic_matrix`, `is_mds_code`) | `predicate`, `target`, `extra?`, `session_id?` | `verdict` (`proven\|refuted\|unknown`), `certificate` (theorem + Mathlib ref), `counterexample?`, `partial_facts[]` | **v0.4** *(geo/crypto subset: v0.3)* |
| **5** | `mathrix_measure` | Real analysis measure & 1D topological set inspection (`m(A)`, Cantor & fat Cantor `m(C_α)=1-α`, interior, closure, boundary, accumulation points, sup/inf) | `set_expr`, `queries[]` (`lebesgue_measure\|interior\|closure\|boundary\|accumulation\|sup\|inf`), `session_id?` | `measure_exact`, `measure_decimal`, `sets{}`, `certificate` | **v0.4** |
| **6** | `mathrix_numeric` | Numerical analysis, crypto/ECC, coding theory, linear programming, finance, linear algebra, ODEs, Monte Carlo (with iteration/error/Simplex/amortization tables) | `task` (`root\|interp\|quad\|ode\|linalg\|crypto\|lp\|finance\|coding\|monte_carlo`), `spec` (JSON), `tol?`, `return_table?`, `seed?` | `value`, `error_bound`, `iterations_table[]`, `confidence_interval?`, `precision_tag`, `hardware_used` | **v0.2** *(crypto/root)* / **v0.3** *(ode/linalg/num)* / **v0.3.x** *(lp/finance/coding)* / **v0.4.x** *(monte_carlo)* |
| **7** | `mathrix_units` | Dimensional analysis, dimensional consistency checks, and exact/decimal unit conversion | `expr`, `target_unit?`, `check_dimension_of?` | `value_exact`, `value_decimal`, `dimension_vec`, `si_canonical`, `compatible` (`bool`) | **v0.3** |
| **8** | `mathrix_session` | Isolated multi-turn sessions backed by `SessionLog` (stateless by default when omitted) | `action` (`create\|define\|assume\|list\|reset\|close`), `session_id?`, `payload?` | `session_id`, `session_rev`, `definitions[]`, `assumptions[]` | **v0.1** |
| **9** | `mathrix_live_canvas` | Live interaction with an open MathRix GPUI window (`read_worksheet`, `append_cell` using canonical `.mathrix` `input_code`, `render_plot_scene` using `mathrix-proto::SceneKind`) | `action` (`read_worksheet\|append_cell\|render_plot_scene`), `input_code?` / `scene_kind?` + `scene_spec?`, `token?` | `applied` (`bool`), `cell_id?`, `scene_id?`, `permission_denied_reason?` | **v0.1** *(2D)* / **v0.3** *(3D/scenes)* |

> [!NOTE]
> **Inline export without tool bloat ([ADR-0013](../adr/ADR-0013.md)):** Result-returning tools accept an optional `export_format` parameter that returns rendered output inline (UTF-8 text or base64, capped at **8 MiB**). MCP adds **no 10th tool** and performs **zero filesystem writes**.

### Read-Only MCP Resources

- `mathrix://capabilities` — Installed backends (`flint3_loaded: bool`), engine version, available operations/courses, and passive hardware diagnostic summary.
- `mathrix://worksheet/current` — Read-only snapshot of the currently open worksheet (only served when Live IPC and the `read_worksheet` scope are enabled).

### Session Bounds

Each `session_id` maintains a lightweight `SessionLog` (definitions, assumptions, angle/domain mode — never heavy cached values). The MCP server caps concurrent sessions at `16` with a `30 minute` idle LRU eviction policy.

---

## 4. Live GPUI Window Bridge (Live IPC) and Security Model

When an external agent verifies a derivation or explores a dynamical system, it can push a live 2D/3D scene (e.g., an animated Frenet–Serret `(T, N, B)` frame, an ODE phase portrait, or a numerical iteration staircase) or append a new `[AI]`-badged worksheet cell directly into the user's open MathRix window — **strictly under explicit user consent**.

### 4.1 Local Transport and Discovery

- **Windows:** Named Pipe `\\.\pipe\mathrix-ipc-<user_sid>-<pid>` created with an explicit Windows DACL granting access **only to the current user SID** (zero network or cross-user access).
- **macOS / Linux:** Unix Domain Socket `$XDG_RUNTIME_DIR/mathrix-<pid>.sock` with mode `0600`.
- **Discovery file:** `%LOCALAPPDATA%\MathRix\ipc.json` (Windows) or `$XDG_RUNTIME_DIR/mathrix/ipc.json` (POSIX), mode `0600`. Contains only `pid`, `endpoint`, `protocol_version`, and a fresh **256-bit CSPRNG session token** generated when the GUI starts and deleted when it exits.

### 4.2 Opt-In Permission Model (OFF by Default)

- Live IPC starts **disabled**. There is no separate status bar; users opt in via **`Ctrl+K` → "Enable Live AI Connection"** or Settings. While active, a compact pill appears in the **42 px top bar** displaying a status indicator, connected client name, and a one-click disconnect control ([02-ui-and-2d-editor.md](02-ui-and-2d-editor.md)).
- **Three Granular Permission Scopes:**
  1. `read_worksheet` — Read-only inspection of worksheet cells and results (identical canonical model to `.mathrix`).
  2. `append_cell` — Accepts canonical `input_code` (identical to `.mathrix`) and appends a new cell at the end of the worksheet tagged with an **`AI`** badge; the new cell generates contextual chips like any user cell. **Deleting, editing, or overwriting existing user cells does not exist in the protocol.**
  3. `render_plot_scene` — Sends a typed scene to the right plot drawer using the shared **21-variant `mathrix-proto::SceneKind` (MIT)** enum: `Curve2D`, `Implicit2D`, `Surface3D`, `VectorField`, `PhasePortrait`, `Frenet3D`, `Isometry`, `SurfaceCurvature`, `ConicQuadric`, `DomainColoring`, `NumericIterPlot`, `RealLineSet`, `FiniteStructure`, `ModularEC`, `MarkovChain`, `RiemannSum`, `DistPlot`, `PdeGridAnim`, `LpPolytope`, `ConvexEpigraph`, `Polar2D`. Users can revert to the previous scene with one click.
- **Zero Filesystem and Zero Shell Surface:** Neither `mathrix-mcp` nor the Live IPC protocol exposes arbitrary file read/write, outbound networking, or shell command execution.

```mermaid
sequenceDiagram
    participant A as External AI Agent
    participant M as mathrix-mcp (stdio)
    participant W as mathrix worker
    participant G as GPUI Live IPC Gate
    participant U as Worksheet & Plot Drawer

    A->>M: mathrix_verify("diff(sin(x^2),x) == 2*x*cos(x^2)")
    M->>W: MXP1 VerifyRequest (rad, real, CPU only)
    W-->>M: zero_equiv=true, proven
    M-->>A: JSON 1.0 (proven)

    A->>M: mathrix_live_canvas(render_plot_scene + append_cell)
    M->>G: Live IPC + 256-bit session token
    alt Live AI Connection OFF or scope denied
        G-->>M: PermissionDenied
        M-->>A: JSON error (no user consent)
    else Live AI Connection ON and scope granted
        G->>U: Render live scene in plot drawer
        G->>U: Append [AI]-badged cell at end of worksheet
        G-->>M: Applied (cell_id, scene_id)
        M-->>A: JSON 1.0 (applied: true)
    end
```
