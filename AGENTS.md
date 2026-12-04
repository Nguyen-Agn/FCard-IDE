# FCard agent rules

Rust/GPUI editor in `app/`. Design: `docs/editor-architecture.md`. Old JS extension at repo root stays outside the Rust gate.

## Architecture (section 4)
- Dependency direction: `fcard-app` -> `fcard-extra-*` -> `fcard-core` -> `fcard-io` -> `fcard-logic`.
- `fcard-logic` is pure: no GPUI, no I/O, no threads. `fcard-io` has no GPUI. `fcard-core` is generic: it must not mention java/jdtls/maven.
- Extras never depend on each other; need something from another extra? Go through a core contract.
- No I/O on the main thread; do it via `fcard-io` on the background executor.
- Every position change goes through `fcard_logic::pos`.
- No tokio, reqwest, openssl, native-tls.

## Code rules
- No `unwrap`/`expect`/`panic`/indexing/byte slicing; if unavoidable use `#[expect(lint, reason = "...")]`, never `#[allow]`.
- Functions that parse input need a fuzz target or proptest.
- Do not add crates without asking.

## Gate
- Run `make check` before reporting done. Never use `--no-verify`.
- Do not edit guardrail files: lints in `app/Cargo.toml`, any `clippy.toml`, `app/deny.toml`, `rust-toolchain.toml`, `Makefile`, `.githooks/`, `.claude/`, `.github/`, `AGENTS.md`.
