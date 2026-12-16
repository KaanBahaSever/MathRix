# Architecture Decision Records (ADRs)

This directory records the locked architectural decisions for **MathRix**. Each ADR captures the context, the chosen design, the honest trade-offs and the rejected alternatives so future contributors understand *why* the codebase is shaped the way it is.

## Index

| ADR | Title | Status | Date |
| :--- | :--- | :---: | :--- |
| [ADR-0001](ADR-0001.md) | Rust Core Brain with an Isolated, Runtime-Loaded FLINT 3 Bridge | Accepted | 2026-12-16 |
| [ADR-0002](ADR-0002.md) | Split Licensing — GPL-3.0-or-later Application/CAS, MIT OR Apache-2.0 Reusable Crates | Accepted | 2026-12-16 |
| [ADR-0003](ADR-0003.md) | Four-Layer Mathematical Representation and Per-Job Hash-Consed Arena DAG (`CoreIR`) | Accepted | 2026-12-16 |
| [ADR-0004](ADR-0004.md) | Exact + Guaranteed-Digit Ball Arithmetic and Three-Valued Zero Equivalence | Accepted | 2026-12-16 |
| [ADR-0005](ADR-0005.md) | Honest Step-by-Step Policy (Real Steps, Oracle + Verification, Verified Badge) | Accepted | 2026-12-16 |
| [ADR-0006](ADR-0006.md) | Isolated Subprocess Workers, Hard-Kill Cancellation, `SessionLog` and Three-Layer Memory Guard | Accepted | 2026-12-16 |
| [ADR-0007](ADR-0007.md) | Silent Hardware Dispatch (CPU SIMD + `wgpu` Compute) | Accepted | 2026-12-16 |
| [ADR-0008](ADR-0008.md) | Default Domain (`ℝ`), TI-Nspire-Consistent Degree Mode and User-Selectable Decimal Separator | Accepted | 2026-12-16 |
| [ADR-0009](ADR-0009.md) | Non-Reactive Worksheet with Stale Badges and Progressive-Disclosure Clean UI | Accepted | 2026-12-16 |
| [ADR-0010](ADR-0010.md) | External AI Integration (Zero Embedded AI, 9 Orthogonal MCP Tools, Opt-In Live IPC) | Accepted | 2026-12-16 |
| [ADR-0011](ADR-0011.md) | Undergraduate Curriculum Structures and Certificate Engine (`Proven / Refuted / Unknown`) | Accepted | 2026-12-16 |
| [ADR-0012](ADR-0012.md) | Local-Only Verification Workflow and English Codebase with `en`/`tr` Localization | Accepted | 2026-12-16 |
| [ADR-0013](ADR-0013.md) | `.mathrix` Worksheet Persistence, App-Local SQLite State and Multi-Format Export | Accepted | 2026-12-16 |

## Adding a new ADR

1. Pick the next sequential number (`ADR-0013.md`).
2. Follow the template: Status, Date, Deciders, **Context**, **Decision**, **Consequences** (Positive / Negative and costs), **Alternatives considered**, **References**.
3. Update the index table above in the same pull request.
4. Never edit an accepted ADR to hide a reversal — supersede it with a new ADR and mark the old one `Superseded by ADR-XXXX`.
