# RustBrAuto implementation plan

Goal: implement the user's full master specification as a verified native Rust Windows application.
Architecture: docs/ARCHITECTURE.md. The user authorized autonomous engineering, commits and verified release publishing.

Global constraints: all application logic/native UI in Rust; Windows 10/11 x64; no developer tools or paid subscriptions at runtime; no website security bypass; no secret leakage; real functional controls; document limitations; verify release assets before claiming completion.

Review focus: origin changes before secret actions; crashes after submissions; sensitive recorder input; cyclic/oversized workflow graphs; malicious/ambiguous OAuth and verification content.

## 1 Compatibility and foundation
- [ ] Cargo.toml, src/main.rs, examples/compatibility.rs: native UI plus child WebView2 DOM callback, resize and shutdown proof on Windows.
- [ ] Commit reproducible lockfile and gate evidence before remaining modules.

## 2 Workflow and execution
- [ ] src/workflow.rs, policy.rs, engine.rs: typed actions/targets/graph, permissions, validation, variables, branches, bounded loops, subflows, timeouts, checkpoints, approval/pause/cancel/debug.
- [ ] src/scripting.rs: bounded Rhai action planning with no OS/files/network bindings.
- [ ] src/scheduler.rs: bounded priority queue, one-time/interval schedule, duplicate prevention and crash review.
- [ ] Tests for malformed/cyclic graphs, limits, denial, recovery, conditions and sandbox escape.

## 3 Storage, vault, accounts
- [ ] src/database.rs: numbered migrations, transactions, workflow revisions, execution records, schedules and settings.
- [ ] src/vault.rs: Windows protection, authenticated encryption, optional master password, generation, lock, origin binding, encrypted backup/restore and deletion.
- [ ] src/accounts.rs: account metadata and secure references.
- [ ] Tests for restart, migration, tampering, wrong password/origin, redaction and interrupted writes.

## 4 Browser and native UI
- [ ] src/browser.rs: tabs, profiles, navigation, downloads/uploads, find, zoom, screenshots, DOM/AX inspection, crash recovery and stable targeting.
- [ ] src/recorder.rs: safe record/edit/replay with sensitive inputs protected.
- [ ] src/ui.rs: graph nodes/connections, drag/drop, config, undo/redo/copy/paste, templates, validation, versions and live debug/run controls.
- [ ] src/fixture.rs: Rust loopback registration/mail verification/login/post-registration site.
- [ ] Real embedded-browser end-to-end tests and responsive native UI checks.

## 5 Email and optional AI
- [ ] src/email.rs, verification.rs: official OAuth PKCE/state, encrypted tokens, provider inbox/search/disconnect, authorized IMAP, strict verification correlation.
- [ ] src/ai.rs: optional local Ollama structured workflow planning, native approval and policy validation.
- [ ] Mock tests for expiration, state mismatch, ambiguous messages, wrong origins and hostile content.

## 6 Integration and delivery
- [ ] Wire all controls; bounded async work; light/dark, accessibility, emergency stop, history/logs/settings.
- [ ] cargo fmt --all -- --check; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace; cargo audit; license review; cargo build --release --target x86_64-pc-windows-msvc.
- [ ] Measure actual RAM/CPU and stability test duration; record evidence and limits.
- [ ] Windows CI, real portable ZIP/installer, runtime detection/install, startup smoke, SHA-256.
- [ ] Commit/push, run CI, publish accurately labeled verified assets and verify downloads.
- [ ] Audit every requirement and report incomplete capabilities; never claim full completion while gaps remain.
