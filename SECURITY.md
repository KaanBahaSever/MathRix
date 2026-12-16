# Security Policy

## Supported versions

MathRix is pre-alpha. Only the latest commit on `main` receives security fixes. A supported-versions table will be added with the first tagged release.

## Reporting a vulnerability

**Please do not open a public issue for security problems.**

- Once the repository is public, use GitHub's private vulnerability reporting ("Report a vulnerability" on the Security tab).
- Until then, contact the maintainer privately through the email address on their GitHub profile.

Include a description, affected component, reproduction steps or a proof of concept, and your assessment of impact. We aim to acknowledge reports within 7 days and to agree on a disclosure timeline with you.

## Security model

MathRix is a **local** application. It has no accounts, no cloud services, no telemetry and no embedded AI. The design goal is that opening a worksheet or answering an AI agent can never give anyone more than *mathematics*.

### What MathRix never does

- It never opens a network listener by default.
- Neither the MCP server nor the live IPC bridge exposes file-system access, shell execution or arbitrary network requests. These capabilities do not exist in the protocols (MCP `export_format` returns inline text or base64 capped at 8 MiB with zero filesystem writes).
- A `.mathrix` worksheet is data only (canonical math input, settings and an optional untrusted result cache). Opening a worksheet never executes code and never triggers automatic evaluation (DoS-by-document defense). Opt-in `*.mathrixz` ZIP bundles (v0.3+) enforce strict zip-slip and zip-bomb caps ([ADR-0013](docs/adr/ADR-0013.md)).

### Worker isolation: robustness, not a sandbox

All symbolic and FFI computation runs in a separate `mathrix worker` process with memory limits (Windows Job Object, Linux `RLIMIT_AS`, a cross-platform allocation counter and an RSS watchdog) and hard-kill cancellation.

> [!WARNING]
> The worker runs with **the same user privileges** as the application. Its isolation protects the UI from crashes, hangs and out-of-memory conditions; it is **not** a security sandbox against malicious native code.

### External AI interfaces

| Interface | Default | Protection |
| :--- | :--- | :--- |
| `mathrix mcp` over **stdio** | Used by agents that spawn MathRix as a child process | No network surface |
| `mathrix mcp --transport http` | **Off**; must be started explicitly | Binds to `127.0.0.1` only (`0.0.0.0` is refused); every request requires a bearer token and an `Origin` check (DNS-rebinding protection) |
| **Live IPC** to the open window | **Off**; enabled by the user per session | Windows named pipe with a DACL restricted to the current user SID, or a Unix domain socket with mode `0600`; 256-bit session token generated with a CSPRNG on each launch; three scopes: `read_worksheet`, `append_cell` (adds an `[AI]`-badged cell, can never modify or delete user cells), `render_plot_scene`. One click disconnects. |

The discovery file (`ipc.json`) is written with user-only permissions and deleted when the app exits.

### Resource exhaustion

Every CLI/MCP request carries a timeout (default 15 s, maximum 120 s) and a memory budget. Inputs such as `2^(2^30)` are size-estimated before evaluation; oversized results are reported symbolically instead of materialized.

### Native libraries (v0.2+)

FLINT, GMP and MPFR are loaded at runtime through `mathrix_flint_bridge`.

- The bridge is loaded **by absolute path** from the application directory, never via the default DLL search path. On Windows this uses `LoadLibraryExW` with restricted search flags, to prevent DLL search-order hijacking.
- The bridge exposes a versioned C ABI (`mx_bridge_abi_version()`); a mismatch is refused.

### Cryptography features are educational

The cryptography and coding-theory features (RSA, Diffie-Hellman, ElGamal, ECC, AES over GF(2^8), LFSR, codes) exist for **teaching and verification**. They are not constant-time, not hardened and must not be used to protect real data.

### Supply chain

- `Cargo.lock` is committed; dependency updates are deliberate.
- `cargo deny` checks licenses and RustSec advisories locally before every commit.
- There is no hosted CI with access to secrets.
