# MathRix

**Local, deterministic, GPU-accelerated mathematics — built for humans, ready for AI agents.**

MathRix is an open-source, cross-platform (Windows · macOS · Linux) mathematics workstation written in Rust with a [GPUI](https://github.com/zed-industries/zed/tree/main/crates/gpui) interface. It carries the approachable spirit of Microsoft Mathematics 4.0 into a modern engine: exact symbolic results next to guaranteed-digit decimals, real step-by-step explanations, a worksheet that never freezes, and an honest verification core that says *"unknown"* instead of guessing.

> [!IMPORTANT]
> **Project status: pre-alpha.** The architecture is locked and Sprint 1 (headless core, isolated worker, CLI) is under construction. Nothing here is ready for end users yet. See [docs/ROADMAP.md](docs/ROADMAP.md).

---

## Why MathRix

| | |
| :--- | :--- |
| **Exact + guaranteed decimal** | `sqrt(8) + 2` → `2 + 2√2` and `≈ 4.8284271247461900976`. Every printed digit is proven correct by rigorous ball arithmetic. |
| **Honest step-by-step** | Steps come from a traceable rewrite engine. Where no real pedagogical step exists (Risch-style integration, huge factorizations), MathRix shows a *"verified"* badge instead of inventing one. |
| **Never freezes** | All symbolic work runs in an isolated worker process. Cancel really kills the computation; your worksheet survives even `2^(2^30)`. |
| **Very large numbers** | Arbitrary-precision integers, rationals, floats and balls; FLINT 3 (with Arb and Calcium) powers the heavy paths. |
| **Three-valued truth** | Every verification returns `proven`, `refuted` (with a concrete counterexample) or `unknown`. Numerical evidence never counts as proof. |
| **University curriculum** | Designed to cover the computational, verification and visualization needs of 34 undergraduate courses, from analysis and topology to cryptography and coding theory. |
| **Clean by design** | At most one primary and three secondary contextual chips per entry; everything else lives in `Ctrl+K` and a single *Courses* drawer. |
| **Zero embedded AI, AI-ready** | No LLM, no API keys, no cloud, no telemetry. External agents use MathRix as a deterministic verifier through the CLI, MCP, or an opt-in live IPC bridge. |
| **English + Turkish UI** | Localized through `locales/*.toml`; extensible to more languages. |

## Architecture at a glance

```mermaid
flowchart LR
    UI["mathrix-app (GPUI): editor, worksheet, plots"] -- "MXP1 IPC" --> W["mathrix worker (isolated process)"]
    CLI["mathrix CLI"] -- "MXP1 IPC" --> W
    MCP["mathrix mcp (JSON-RPC 2.0)"] -- "MXP1 IPC" --> W
    W --> CAS["Rust CAS: IR, rules, steps, simplify, calculus, structures"]
    W -. "runtime-loaded bridge" .-> FL["FLINT 3 + GMP + MPFR (LGPL-3.0+)"]
    UI --> PLOT["mathrix-plot + mathrix-gpu (wgpu)"]
```

- **Rust brain.** Representation, parsing, simplification, rules, steps, solvers and the operation registry are Rust.
- **FLINT 3 for number power.** Loaded at runtime into the worker only; `cargo build` never needs it.
- **One binary.** `mathrix` is the desktop app, the CLI, the MCP server and the worker.

Read [docs/architecture/00-overview.md](docs/architecture/00-overview.md) first.

## Licensing

MathRix uses a deliberate split license ([ADR-0002](docs/adr/ADR-0002.md)):

| Layer | Crates | License |
| :--- | :--- | :--- |
| Reusable infrastructure | `mathrix-num`, `-ir`, `-syntax`, `-proto`, `-eval-vm`, `-linalg`, `-ode`, `-units`, `-plot`, `-gpu`, `-mathlayout`, `-theme`, `-export`, `-geom`, `-lean` | **MIT OR Apache-2.0** |
| Application, CAS, structures/proof, worker, front ends | `mathrix-app`, `-editor`, `-scenes`, `-classify`, `-steps`, `-rules`, `-simplify`, `-calculus`, `-solve`, `-registry`, `-ops-*`, `-eval`, `-structures`, `-proof`, `-engine`, `-worker`, `-cli`, `-mcp`, `mathrix-flint-bridge` | **GPL-3.0-or-later** |

An MIT/Apache crate may never depend on a GPL crate; `cargo-deny` enforces this locally. FLINT, GMP and MPFR are LGPL-3.0-or-later and are loaded dynamically. See [LICENSE-GPL-3.0](LICENSE-GPL-3.0), [LICENSE-MIT](LICENSE-MIT) and [LICENSE-APACHE-2.0](LICENSE-APACHE-2.0).

## Building locally

MathRix is verified **locally only** — there is no hosted CI ([ADR-0012](docs/adr/ADR-0012.md)).

**Prerequisites**

- Rust stable (MSRV 1.86) via `rustup`, with `clippy` and `rustfmt`.
- Windows: Visual Studio Build Tools with the MSVC toolset and a Windows SDK.
- macOS: Xcode Command Line Tools. Linux: a C toolchain plus the GPUI system packages (listed in `docs/ROADMAP.md` when the GUI lands).
- `cargo-deny` (`cargo install --locked cargo-deny`).
- FLINT is **not** required for development builds; it becomes an optional runtime bridge in v0.2.

**Build and verify**

```powershell
# Windows (PowerShell 5.1+)
cargo build
.\tools\check_local.ps1
```

```sh
# macOS / Linux
cargo build
./tools/check_local.sh
```

The check script runs tests, `clippy -D warnings`, `rustfmt --check` and the per-crate license wall.

**Sprint 1 preview** (headless core):

```sh
mathrix eval "sqrt(8) + 2" --digits 20
mathrix verify "(x+1)^2" "x^2 + 2x + 1" --json
```

## Documentation

| Document | Contents |
| :--- | :--- |
| [00 · Overview](docs/architecture/00-overview.md) | Vision, pillars, crate and license map, reading guide |
| [01 · Brand & design system](docs/architecture/01-brand-and-design-system.md) | Icon, themes, typography, clean-UX rules |
| [02 · UI & 2D editor](docs/architecture/02-ui-and-2d-editor.md) | GPUI architecture, math layout engine, scenes, export |
| [03 · Core engine](docs/architecture/03-core-engine.md) | Representation, exact/decimal pipeline, steps, workers, GPU, structures |
| [04 · External AI, MCP & IPC](docs/architecture/04-external-ai-mcp-ipc.md) | CLI contract, MCP tools, live IPC security |
| [05 · Curriculum map](docs/architecture/05-curriculum-map.md) | 34 courses mapped to engine, verdicts, scenes and releases |
| [ADRs](docs/adr/README.md) | Architecture Decision Records |
| [Roadmap](docs/ROADMAP.md) · [TODO](docs/TODO.md) | Milestones and actionable tasks |

## Contributing

Contributions are welcome once the Sprint 1 foundation lands. Please read [CONTRIBUTING.md](CONTRIBUTING.md), follow the [Code of Conduct](CODE_OF_CONDUCT.md), and report vulnerabilities as described in [SECURITY.md](SECURITY.md).
