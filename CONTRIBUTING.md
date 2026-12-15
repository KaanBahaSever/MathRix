# Contributing to MathRix

Thank you for helping build MathRix. This guide explains how we work. It is short on purpose; the architecture documents in [`docs/`](docs/) hold the details.

## Ground rules

1. **English everywhere in the repository.** Code, comments, docs, commit messages and identifiers are English. User-facing strings live in `locales/en.toml` and `locales/tr.toml`; every new UI or step string must be added to **both** files.
2. **Honesty over coverage.** MathRix never fabricates a step, a digit or a proof. If an algorithm cannot decide, it returns `Unknown` / `BackendUnavailable`; if no real pedagogical step exists, it emits a *verified* result without steps ([ADR-0005](docs/adr/ADR-0005.md)).
3. **Determinism.** The same input must produce the same output on every platform. Never order or hash observable output by pointer, `ExprId` value or a randomly seeded hasher; never call platform `libm` transcendental functions in exact or verification paths.
4. **The license wall is sacred.** A crate licensed `MIT OR Apache-2.0` must never depend, directly or transitively, on a `GPL-3.0-or-later` crate or on any copyleft or source-available third-party crate ([ADR-0002](docs/adr/ADR-0002.md)).

## Local-only verification (no CI)

MathRix has **no hosted CI and never will add GitHub Actions or other workflow files** ([ADR-0012](docs/adr/ADR-0012.md)). Before every commit or pull request, run the full local check:

```powershell
.\tools\check_local.ps1      # Windows PowerShell 5.1+
```

```sh
./tools/check_local.sh       # macOS / Linux
```

The script must pass cleanly. It runs:

- `cargo fmt --all -- --check`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo test --workspace`
- `cargo deny` license checks, including a separate check for every MIT/Apache crate

Mention in your pull request that you ran it, and on which OS.

## Code standards

- **Toolchain:** stable Rust, edition 2024, MSRV 1.86. `Cargo.lock` is committed.
- **Unsafe code:** `#![forbid(unsafe_code)]` in every crate except `mathrix-worker`, where `unsafe` is allowed only inside `worker::os` and every block carries a `// SAFETY:` comment explaining the invariant.
- **Errors:** library crates return typed errors (`thiserror`); they never `panic!` on user input. The parser must never panic and must always return a tree.
- **Public API:** documented with `///` comments; MIT/Apache crates are written as if published to crates.io.
- **Dependencies:** a new third-party dependency needs a short justification in the PR and must pass `cargo deny`. Prefer small, well-maintained, permissively licensed crates.
- **Cancellation and budgets:** long-running loops call the cooperative cancellation/budget check (`RewriteCtx::tick` or equivalent). Never add an unbounded loop to the engine.

## Tests

| Kind | Required for |
| :--- | :--- |
| Property tests (`proptest`) | Invariants: total order laws, normal-form invariants, simplify idempotence and value preservation, parse/print round trip, ball enclosure |
| Golden tests | Every operation (`OpSpec`) example doubles as a golden test |
| Verification tests | Every integral is checked by differentiation; every root by substitution |
| Worker tests | Cancellation latency, memory-limit exit, protocol handshake |
| Differential tests (optional) | `tools/diff_fuzz_sympy.py` compares random expressions with SymPy at development time only |

A bug fix comes with a regression test.

## Adding an operation

1. Declare an `OpSpec` in the right `mathrix-ops-*` crate (names, signature, domain, attributes, evaluators, derivative, steps, chips, course tags, examples).
2. Add the step template keys to `locales/en.toml` and `locales/tr.toml`.
3. Provide at least two examples; they become golden tests.
4. If the operation needs FLINT, mark `backend: Flint` and make sure the pure-Rust build returns `BackendUnavailable` instead of a wrong answer.

## Commits and pull requests

- **Conventional Commits:** `feat(ir): add structural total order`, `fix(syntax): never panic on empty call`, `docs(adr): add ADR-0013`.
- **Developer Certificate of Origin:** every commit must be signed off (`git commit -s`), certifying the [DCO 1.1](https://developercertificate.org/).
- Keep pull requests focused; one logical change per PR.
- Architecture-level changes need a new ADR in `docs/adr/` (copy the structure of an existing one).

## Contribution licensing

- Contributions to **MIT OR Apache-2.0** crates are licensed under both licenses (inbound = outbound, Apache-2.0 §5).
- Contributions to **GPL-3.0-or-later** crates are licensed under GPL-3.0-or-later. By contributing, you also agree that the maintainers may attach additional permissions under GPL-3.0 §7 (for example an app-store distribution exception) to the GPL components. This clause keeps that option open; it never removes any freedom granted by the GPL.

## Getting help

Open a discussion or issue describing what you want to build before starting large work, so it can be aligned with the [roadmap](docs/ROADMAP.md).
