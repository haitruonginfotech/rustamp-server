# Contributing

Thanks for helping. RUSTAMP is a Rust workspace plus a Tauri desktop app with a plain ES-module UI.

## Layout

| Path | What it is |
| --- | --- |
| `crates/core` | Shared types, config, control API level |
| `crates/gateway` | HTTPS/HTTP gateway and routing |
| `crates/daemon` | `rustampd`: sites, PHP, databases, mail, cron, MCP backend |
| `crates/cli` | `rustamp` command line and the MCP stdio server |
| `apps/desktop/src-tauri` | Tauri 2 shell and Windows installer hooks (own `Cargo.lock`) |
| `apps/desktop/ui` | The UI: vanilla ES modules, no bundler |
| `docs` | `STATUS.md`, `MCP.md`, assets |

## Build and test

```
cargo test --workspace            # unit and end-to-end tests
cargo build --release --workspace
for f in apps/desktop/ui/*.js; do node --check "$f"; done   # UI syntax
```

Desktop app: `cd apps/desktop && cargo tauri dev` (needs the Tauri 2 CLI). Real-PHP and real-stack tests skip themselves when the runtime is not installed.

## Rules for a change

1. Keep it small and focused; one topic per pull request.
2. Add or update a test when behaviour changes (`crates/*/tests` or a `#[cfg(test)]` module).
3. User-visible text goes through `t()` in the UI, with the Vietnamese string added in `apps/desktop/ui/i18n.js`.
4. Errors say **what went wrong, why, and what to do** (problem / cause / fix), not just "failed".
5. Update `CHANGELOG.md` and, when features move, `docs/STATUS.md`.
6. Local-first: no telemetry, no uploads, nothing exposed beyond loopback by default.

## Releases

Maintainers bump the version (workspace `Cargo.toml`, `apps/desktop/src-tauri/Cargo.toml`, `tauri.conf.json`, lockfiles, README, CHANGELOG), then push a `v*` tag. CI builds the Windows installer and creates a **draft** release that a maintainer publishes.
