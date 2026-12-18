---
name: rust-verify-gate
description: Enforces Rust compilation checks, clippy lints, and stage-by-stage verification before advancing to the next build stage. Use after editing Rust or frontend code and before declaring any stage complete.
---
# Rust & Stage Verification Gate

## Mandatory Checks After Every Stage
1. Run `cargo check --manifest-path src-tauri/Cargo.toml` and fix all compiler/COM type errors before responding.
2. Run `cargo clippy --manifest-path src-tauri/Cargo.toml -- -D warnings` on modified modules where practical.
3. Verify no forbidden patterns slipped in:
   - Zero React/Vue/heavy frontend frameworks.
   - Zero hardcoded Linux/CEF code paths.
   - Zero `unwrap()` calls inside WebView2 COM event callbacks (log and recover safely).
4. Summarize exact manual verification steps for the completed stage (e.g., DPI resize check, Gmail persistent login, OAuth popup test, `blob:` PDF export test) and stop for user confirmation before starting the next stage.
