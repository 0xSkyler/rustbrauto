# Security and dependency review

Reviewed 2026-12-02. This is an internal engineering review, not an external penetration-test certificate. Full production readiness is not claimed.

## Trust boundaries

- The native Rust UI owns permission grants, file selection, vault access, mailbox consent and consequential-action decisions. Workflow JSON, scripts, AI output, webpage DOM and email content are untrusted.
- Automated navigation is restricted to exact granted origins. Password/verification fills require separately granted protected input origins and recheck native tab/document context. Page-to-native IPC carries only bounded recorder observations; it cannot invoke files, credentials, workflow completion or arbitrary Rust commands. Host objects are disabled. WebView2 sandbox, TLS and website access controls stay enabled.
- Native browser result callbacks are separated from page messages. Missing/ambiguous/obscured targets pause; stale document results and uncertain write outcomes require recovery review. Download grants bind exact URL, tab and a selected output path. Unsolicited workflow downloads are denied.
- RustBrAuto explicitly supplies empty additional browser arguments because wry's defaults include a SmartScreen-disabling flag. Tabs within a session reuse its WebView2 environment; environments are never shared across independent profiles.
- Native write-ahead checkpoints are committed before dispatch. Recovery never assumes that a timed-out submission failed. Marking an interrupted action complete is a user decision after inspecting the site; observation-dependent steps cannot be silently skipped without their results.
- Recorder messages never include form values. All recorded form inputs use protected references. Verification values stay outside ordinary variables, checkpoints, exports, logs and AI prompts. Saved confirmation navigation uses only an origin; other history URLs drop queries/fragments.

## Credential and mailbox protection

Credentials and identity fields are encrypted with XChaCha20-Poly1305, origin-bound authenticated data and random nonces. Windows DPAPI protects the local key. An optional Argon2 master-password layer cannot be bypassed using DPAPI alone. Automatic locking, key generations and secret buffers reduce accidental reuse/exposure. Backups use independent authenticated passphrase encryption; failed restore is atomic. DPAPI data is Windows-user/machine bound. Memory protection is best-effort; website/browser buffers necessarily contain a filled secret while in use.

OAuth uses official provider endpoints, public-client PKCE, unpredictable state, constant-time comparison, strict loopback callback routing, bounded responses and encrypted refresh tokens. No tokens are extracted from other applications. IMAP verifies TLS certificates/hostnames, requires TLS 1.2 or newer, uses read-only EXAMINE/UID/BODY.PEEK operations and enforces response/socket budgets. New mailbox/data records use internal `.rustbrauto.invalid` vault origins, separate from ordinary website autofill entries. Existing encrypted references remain readable.

Verification matches exact account, sender, recipient, request time and approved destination. Multiple candidate messages/codes are rejected; unrelated login/reset/MFA/payment subjects are ignored. Sender headers are never treated as independently authenticated. Native review is required for a matching candidate. Leases expire, bind to session/run/request/origin and are consumed once. Confirmation paths and origins are exact; unexpected destinations fail. Challenges remain manual.

## Scripts, AI, files and the local lab

Rhai has no shell, filesystem, general network, import, evaluation or credential bindings. It emits validated typed steps. It runs in a separate Rust process with anonymous pipes, a cleared environment, bounded IPC, a 128 MiB Windows process-memory limit, one-process Job limit and a two-second host deadline. Script counters impose further limits. Windows Jobs are resource containment, not AppContainer/network isolation. A native self-check verifies excessive allocation cannot hang the host.

AI receives explicit user intent and public workflow configuration through a local endpoint chosen by the user; raw webpage/email content and vault secrets are not prompt input. Output requests no authority until native validation/review. Local provider network behavior is bounded and redirects are disabled.

Files require native path grants, bounded reads and atomic replacement. SQLite uses migrations, foreign keys, full synchronization, safe transactions and recovery snapshots. Plaintext credential fields are rejected in imported account metadata. CSV export neutralizes formula prefixes; datasets remain encrypted at rest.

The local test site is restricted to loopback. Its HTTP subset accepts bounded GET/POST Content-Length requests, enforces header/body deadlines, checks Host/Origin, caps test accounts/sessions and can interrupt incomplete requests during shutdown. It does not provide a general-purpose HTTP server or expose mailbox codes over HTTP. Codes are available only through the native fixture controller.

## Dependency findings

The recorded cargo-audit run reports **zero known vulnerability findings** and seven informational unmaintained advisories:

| Crate | Advisory | Review |
| --- | --- | --- |
| chrono | RUSTSEC-2026-0543 | Email date handling; migration remains open. |
| fxhash | RUSTSEC-2025-0057 | Transitive selector parser dependency. |
| smartstring | RUSTSEC-2026-0249 | Rhai transitive string storage. |
| ttf-parser | RUSTSEC-2026-0192 | Native font parsing dependency. |
| zbus_names | RUSTSEC-2026-0371 | Locked Linux dependency, not Windows reachable. |
| zvariant | RUSTSEC-2026-0370 | Locked Linux dependency, not Windows reachable. |
| zvariant_derive | RUSTSEC-2026-0372 | Locked Linux dependency, not Windows reachable. |

The Windows dependency inventory and license texts cover 366 resolved packages. License declarations are checked for missing or incompatible declarations during packaging. MPL-covered dependencies include upstream source-archive links. The WebView2 static loader was hash-matched to Microsoft.Web.WebView2 SDK 1.0.3800.47; its Microsoft license and third-party notices accompany the Rust binding notices. This is a documented license review rather than a legal certification. Recheck the graph on every release.

Legacy imap 2.4.1 is vendored with nom's unused lexical floating-point feature disabled. That removes lexical-core 0.7.6 and RUSTSEC-2023-0086. imap-proto already disables that feature and remains an upstream dependency. Its future-compiler warning remains visible. No security advisory is ignored or suppressed. Replace the legacy IMAP adapter after a maintained alternative passes equivalent protocol/TLS tests.

webview2-com 0.39.1 is vendored with a documented compatibility patch after an optimized four-profile test stalled inside its unbounded GetMessage wait. Its replacement dispatches STA COM calls/window messages and enforces a 30-second callback deadline. The patch's 23 library tests include missing-callback timeout, disconnected channels and cross-thread delivery. Native optimized browser execution is checked separately with an external process deadline. See the vendored PATCH.md and verification evidence; this is an observed compatibility defect rather than an invented vulnerability advisory.

## Distribution

Actions are pinned to immutable commits. CI uses read-only repository permissions; only the tag publication job receives contents-write permission. PR metadata is not interpolated into shell code, checkout does not persist credentials, and release assets are checksummed and package-tested before publication. CODEOWNERS expresses review ownership; actual repository branch protections have not been certified or changed by this review.

RustBrAuto EXE/installer assets are **unsigned**. The WebView2 Evergreen bootstrapper must have a valid Microsoft Authenticode signature before packaging. Static CRT linking avoids a developer-tool prerequisite. There is no application telemetry. The separately serviced Microsoft runtime and visited websites have their own network/privacy behavior.

For a suspected vulnerability, avoid posting credentials, mailbox content, verification codes or vault backups in a public issue. Use the repository's private vulnerability reporting facility if enabled; no private disclosure endpoint is invented here.

Official API references: [WebView2 security](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/security), [runtime distribution](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/distribution), [Windows Jobs](https://learn.microsoft.com/en-us/windows/win32/procthread/job-objects), [Rhai safety limits](https://rhai.rs/book/safety/).
