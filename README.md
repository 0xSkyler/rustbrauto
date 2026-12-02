# RustBrAuto

RustBrAuto is a native Rust browser automation workspace for Windows 10/11 x64. Its egui desktop UI embeds Chromium through Microsoft WebView2. No Rust toolchain, Node.js, Python, Electron, paid API or JavaScript frontend is required to run the packaged application.

**Status: 0.1.0-alpha.2 development release. The complete production specification is still in progress.** Read [current limitations](docs/LIMITATIONS.md) and [verification evidence](docs/VERIFICATION.md) before using it with real accounts. This application and its installer are unsigned.

[Releases](https://github.com/0xSkyler/rustbrauto/releases) · [User guide](docs/USER-GUIDE.md) · [Architecture](docs/ARCHITECTURE.md) · [Progress tracker](PROGRESS.md) · [Security](docs/SECURITY.md)

[Download the verified simpler workspace](https://github.com/0xSkyler/rustbrauto/releases/tag/v0.1.0-alpha.2) · [Alpha.2 verification and measured results](docs/DELIVERY-v0.1.0-alpha.2.md) · [Earlier alpha.1 report](docs/DELIVERY-v0.1.0-alpha.1.md)

## Getting started

The simplified workspace starts with Home, Browser, Workflows, Record and Results. Open your website in Browser, record a task, edit its numbered steps and save it. Choose Review and run when ready. The full canvas and advanced tools remain available. See the [quick-start guide](docs/USER-GUIDE.md).

## Run on Windows

Download the installer or portable ZIP from Releases and verify it against SHA256SUMS.txt with PowerShell `Get-FileHash -Algorithm SHA256`. The installer installs for the current Windows user. Extract the portable ZIP into a writable private directory and run RustBrAuto.exe; portable data stays in its adjacent `data` directory. A standalone EXE uses `%LOCALAPPDATA%\RustBrAuto`.

Microsoft WebView2 Evergreen Runtime is required. The packages include Microsoft's signed bootstrapper; the installer detects the runtime and offers installation when it is missing. Runtime installation requires Internet access. The standalone EXE opens Microsoft's official installation page when necessary. RustBrAuto retains WebView2 security protections and does not use profiles from other applications.

Unsigned application files may trigger Windows reputation warnings. No code-signing certificate or valid application signature is claimed. The included WebView2 bootstrapper is independently Microsoft-signed and verified during packaging.

## Implemented capabilities

- Native light/dark desktop UI with accessible controls, resizable live browser and execution monitor.
- Tabs, address/history/bookmarks, navigation, uploads/downloads, zoom/find, developer tools, masked screenshots, DOM/accessibility inspection, popup review and separate persistent profiles.
- 1–100 configurable session records, lazy browser creation, independent per-session runners, resident/concurrency/memory budgets and selectable live previews. Four simultaneous sessions are the current local integration-test scale; 100 live browsers have not been tested.
- Typed versioned workflows, editable node canvas, searchable action library, structured branches/groups/loops, reusable pinned sub-workflows, variables, assertions, retry/pause behavior, breakpoints, step execution, import/export and saved revisions.
- CSS/XPath/text/role/label targets and bounded ordered fallbacks. Missing, ambiguous or obscured targets and recognized browser challenges pause for manual repair. Cross-origin frames and closed shadow DOM are not supported.
- Recorder for navigation, clicks and form changes. Raw form values never cross its bridge. Recordings become editable nodes with protected manual input references.
- Rhai planning scripts with native syntax highlighting, symbol autocomplete, safe line/column errors, JSON/regex support, functions and exceptions; typed output, restricted APIs, operation/allocation limits, a separate Rust worker, Windows memory/process limits and a host deadline.
- Local-first authenticated-encryption vault, DPAPI protection, optional Argon2 master password, origin-bound credentials, secure generation, automatic locking and encrypted backup/restore.
- Account records with encrypted identity references, website/category/status filters, history and persistent session links.
- Multiple authorized Gmail/Outlook OAuth mailboxes and compatible TLS IMAP accounts, including Yahoo app-password configurations; inbox/search/plain-text previews and encrypted token renewal.
- Workflow email steps: begin request, wait for matching message, retrieve protected code, and follow an approved confirmation link. Material is tied to session/run/request, exact mailbox/recipient/sender/time/origin, expires and is consumed once. Unverified sender identity requires native review.
- Optional local Ollama structured workflow proposals, reviewed and executed through the same policy. Deterministic workflows operate without AI.
- One-time/interval scheduling while the app is open, bounded priority queue, deduplication, native execution review, durable history/checkpoints and emergency stop.
- Encrypted CSV/JSON datasets, selected-row variables, ordinary export secret filtering and CSV formula protection. Resource monitoring includes the app and child browser processes.

Registration is a configurable stage of a general workflow. No website-specific account-creation engine, challenge bypass, fingerprint spoofing or mass-account automation is included.

## Build and verify

Install Rust 1.100.1 with the x86_64-pc-windows-msvc target, Visual Studio C++ Build Tools and a Windows SDK. NSIS 3.13 is needed only for the installer.

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo test --manifest-path vendor/webview2-com-0.39.1/Cargo.toml --target-dir target --lib --locked
cargo audit
cargo run --example compatibility
cargo run --example session_isolation
cargo run -- --smoke-test --smoke-sessions 2 --report native-smoke.json
$env:RUSTFLAGS='-C target-feature=+crt-static'
cargo build --locked --release --target x86_64-pc-windows-msvc
./scripts/Test-Native.ps1 -Executable target/x86_64-pc-windows-msvc/release/rustbrauto.exe -Report release-native.json
```

`--self-check --report path.json` tests SQLite, real Windows credential protection and the script worker. `--smoke-test --smoke-sessions 1..4 --soak-seconds 900 --report path.json` uses isolated temporary data and the loopback-only test website/mailbox. Its automatic action approvals are restricted to that owned fixture origin; normal operation requires native permission review. `--data-dir path` selects a private workspace. `--check-runtime` exits 0 when WebView2 is available, 2 otherwise.

Use `scripts/Package-Windows.ps1` and `scripts/Test-Package.ps1` to build and test distributable ZIP/NSIS assets, including checksums, startup and safe uninstall. See the Windows workflow for exact invocation. No secret or signing key belongs in the repository.

Licensed under MIT OR Apache-2.0. Third-party notices and source-availability links are included in the packages.
