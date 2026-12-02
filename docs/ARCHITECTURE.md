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

## 2026-12-02 scope extension (preserves existing implementation)

- Configurable 1–100 independently persisted browser sessions; independent cookies/cache/local storage, live preview/controls, sequential and concurrent execution subject to native resource budgets.
- Generic configurable registration discovery for inputs, selects, checkboxes, buttons, multistep navigation and validation; challenges pause for manual intervention.
- Multiple Gmail, Outlook, Yahoo and compatible OAuth/IMAP accounts; verification bound to exact session and registration request.
- Account website/category/status organization, secure identities/passwords/session references, authorized login/session restoration.
- New visual actions for waiting for mail, retrieving protected verification material and approved confirmation links. Existing post-registration actions remain reusable, nested and conditional.
- Configurable workflow node/execution budgets rather than an accidental small product ceiling. Physical memory and bounded execution still apply; no claim of literally infinite steps.
- Central browser/account/email/vault/workflow/recorder/scheduler/data dashboard, live statistics and resource monitoring.
- CSV and JSON data import/export with bounded parsing and spreadsheet-formula protection. Secrets excluded from ordinary exports.
- Long-running/crash/network recovery with verified checkpoints, concurrency limits, duplicate prevention and explicit uncertain-outcome review.
- Extend controlled end-to-end tests to cover isolated browser sessions, concurrency, account storage and post-registration stages. Windows release remains gated on actual checks and verified artifacts.

## Validated implementation details (2026-12-02)

The native coexistence gate passed on Windows 10 with WebView2 158.0.4370.45. Browser callbacks and view ownership remain on the native UI thread. eframe uses wgpu's Direct3D 12 backend after the hosted runner exposed an incompatible OpenGL version.

Each session owns a dedicated WebContext/profile and Runner. Selected browser tabs use the resizable live panel; running background sessions keep bounded 1024×768 off-screen viewports so Chromium can lay out targets, deliver input and capture screenshots. Idle sessions are hidden/unloaded under explicit budgets. This retains browser security settings. The two-session native registration test verified this behavior after finding zero-sized background viewports and hidden-surface capture failures.

Tabs in one session reuse its native WebView2 environment. RustBrAuto overrides wry's additional-browser-argument defaults so SmartScreen remains at the runtime's security default. A captured optimized four-session stall showed an unbounded controller-creation wait inside webview2-com::wait_with_pump. The small vendored binding patch uses CoWaitForMultipleHandles to dispatch STA COM calls/window messages and bounds a missing completion callback to 30 seconds. Runtime ownership remains on the UI thread. The native release test has an independent process deadline so a UI-thread failure cannot silently hang CI.

Workflow mail actions use session/run/request scopes and transient one-use verification leases. The native worker routes results only to the matching attempt and persists refreshed OAuth tokens through the corresponding encrypted vault record. Internal mailbox/data vault origins are separate from ordinary autofill entries. Confirmation paths are excluded from saved history/bookmarks/session snapshots.

Rhai runs in another instance of the Rust executable over bounded anonymous-pipe IPC. Windows Jobs constrain memory and active process count; the host enforces a deadline including input delivery. Rhai exposes only public variables, transformations and typed action emission. The Job is not an AppContainer and must not be described as an OS network sandbox.

Safe browser tab snapshots persist names/URLs/active tab by session and profile. Shutdown signals workers, preserves interrupted-run checkpoints and locks the vault. Loopback test requests have explicit size/deadline/origin limits and can be interrupted on shutdown. These controls do not change visited websites' authentication or security challenges.

The hosted Windows runner exposed only OpenGL 1.1. Following that observed limitation, the same native eframe UI now uses wgpu's Direct3D 12 backend with a low-power adapter preference, explicitly enabled through wgpu 27.0.1. No Electron/JavaScript frontend or browser-engine replacement is introduced. The updated native compatibility/profile gates passed locally and in Windows CI run 46804900003. Windows' software Direct3D adapter can support systems without a hardware adapter; the hosted native tests verify the actual execution path. Official references: https://docs.rs/eframe/0.33.3/eframe/enum.Renderer.html and https://learn.microsoft.com/en-us/windows/win32/direct3darticles/directx-warp .

The command and workflow script panels share a native Rust syntax highlighter and bounded symbol completion. Completion preserves UTF-8 cursor positions and replaces the whole identifier. The separate worker returns a bounded error code and line/column rather than echoing script contents into logs. Accessibility inspection removes form-value properties before display; protected input widgets use run/session-specific identities.

New child views start without taking keyboard focus. Clicking native controls outside the live page returns Win32 focus to the Rust host. Script edits invalidate prior proposals, and source controls are disabled while validation is running so an older worker reply cannot be appended as a plan for revised text. These paths have native UI verification in addition to unit/protocol tests.

## Simplified native workspace (alpha.2)

The UI workspace module groups primary navigation and secondary tools without changing service capabilities. The workflow editor defaults to a numbered step list and shares the existing action configuration with the optional canvas. Editor preference is a SQLite setting; workflow format and database schemas remain unchanged. Recording continuation preserves the captured sequence, and editing a capture constructs a separate validated draft with explicit origin permission requests. Native run review remains the capability boundary. Browser rectangles are clipped to the native content region, and Rust popups hide the child WebView2 while open.
