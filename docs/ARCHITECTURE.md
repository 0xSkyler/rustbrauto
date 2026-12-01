# RustBrAuto architecture

Status: implementation in progress. The supplied 24-section master specification is the product contract. Release readiness requires evidence in PROGRESS.md.

Use eframe/egui for the native Rust UI and wry/WebView2 for a child browser window, sharing raw-window-handle 0.6. Browser ownership stays on the UI thread. The browser occupies a resizable rectangle; only the active tab is visible. WebView2 retains its sandbox, TLS checks and website security, and uses a dedicated app profile.

Compatibility gate: launch a real eframe window, embed WebView2, evaluate a DOM operation using native callbacks, resize the browser and close cleanly before implementing remaining modules.

Alternatives: Slint needs additional window ownership integration; separate browser windows fail integrated split view; direct Win32 adds UI/accessibility maintenance. eframe with wry is the selected engineering choice, subject to runtime proof.

Official references checked: https://docs.rs/eframe/0.33.3/eframe/ ; https://docs.rs/wry/latest/wry/ ; https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/security . Resolved dependency versions belong in Cargo.lock.

## Module boundaries

- workflow: typed versioned JSON graph, recursive validation, explicit origin/file capabilities. Imported permissions are proposals and require native approval.
- engine: bounded state machine, branches, loops, manual repair, approval, checkpoints and conservative crash recovery. Workers handle network/crypto; UI thread owns browser calls.
- browser: child WebView2 tabs, navigation and DOM adapters. Native evaluation callbacks return automation results. Web messages can report observations but cannot invoke privileged actions, secrets or filesystem access.
- recorder: bounded non-sensitive interaction metadata. Sensitive or unknown editable values become manual inputs or vault references.
- scripting: Rhai with strict operation, allocation, depth and time limits, producing typed actions under the same policy; no arbitrary shell, files or network bindings.
- database: SQLite migrations, transactions, workflow revisions, journal, schedules and account metadata. Interrupted consequential actions require review before replay.
- vault: Windows protection plus authenticated encryption, zeroized secret buffers, origin-bound use, lock timeout, CSPRNG generation and encrypted backup.
- email/verification: official OAuth PKCE/state through system browser, encrypted tokens, provider inbox adapters. Correlate sender, recipient, request time and exact confirmation origin. Codes/tokens are temporary and never exported/logged/sent to AI.
- ai: optional Ollama-compatible structured planning, policy validation and explicit native approval. No raw page/mail content or secrets in prompts.
- scheduler: bounded priority queue, one-time/interval scheduling, duplicate prevention and explicit review for interrupted writes.
- ui: accessible compact native sidebar, graph canvas, browser/workflow split, real configuration and execution controls.
- fixture: loopback-only Rust HTTP test site and mailbox for controlled registration, confirmation, login and post-registration tests.

## Security and delivery

Default-deny automated origins and file paths. Strict URL parsing rejects credentials and unsafe schemes. Validate the current browser origin at the operation boundary. Files require explicit native grants. Financial, destructive, public-post and uncertain submissions require confirmation. Page content cannot grant permissions. Desktop OAuth client IDs are user/provider configuration; do not embed a public-client secret.

All application logic is Rust. Only DOM adapters and controlled test HTML run browser-side JavaScript. No telemetry. No production/stability/signing claims without actual evidence. Unsupported features remain tracked and block a full production release.
