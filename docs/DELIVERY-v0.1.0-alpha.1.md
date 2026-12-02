# RustBrAuto v0.1.0-alpha.1 delivery

Published and independently downloaded/verified on 2026-12-02 (Asia/Dhaka). This is an **unsigned development prerelease**. The full requested production specification remains in progress; this delivery does not claim otherwise.

[Repository](https://github.com/0xSkyler/rustbrauto) · [Actual release](https://github.com/0xSkyler/rustbrauto/releases/tag/v0.1.0-alpha.1) · [Tagged source](https://github.com/0xSkyler/rustbrauto/tree/v0.1.0-alpha.1) · [Successful release pipeline](https://github.com/0xSkyler/rustbrauto/actions/runs/46815521679)

Release source commit: `a096b0f64c7e9116d9973bc44a1de80815e9c45c`. All first-party application/UI logic remains Rust, with embedded Chromium through WebView2. DOM adapters and the controlled test site use permitted browser-side code. No developer tools or paid API subscription is required to run the packages. WebView2 Evergreen Runtime is required; the ZIP/installer include Microsoft's signature-verified bootstrapper.

| Download | Bytes | SHA-256 |
| --- | ---: | --- |
| [RustBrAuto.exe](https://github.com/0xSkyler/rustbrauto/releases/download/v0.1.0-alpha.1/RustBrAuto.exe) | 24,611,328 | `6f33d39fd2814efcea3c2d5f296872c1d615600e6dc3e97bd3f92bd01498c4ac` |
| [Portable ZIP](https://github.com/0xSkyler/rustbrauto/releases/download/v0.1.0-alpha.1/RustBrAuto-Windows-x64-Portable.zip) | 12,330,850 | `cb746b9bacea114c8b9d09209c9d5ed18f84ee4280b55a3353659f5bcda4fe54` |
| [Windows x64 installer](https://github.com/0xSkyler/rustbrauto/releases/download/v0.1.0-alpha.1/RustBrAuto-Windows-x64-Setup.exe) | 9,238,972 | `e1ba9102c630f438f94da63231f855f7ba7d2106fd7792da89444c350e84f27c` |

[SHA256SUMS.txt](https://github.com/0xSkyler/rustbrauto/releases/download/v0.1.0-alpha.1/SHA256SUMS.txt) and [CI package verification](https://github.com/0xSkyler/rustbrauto/releases/download/v0.1.0-alpha.1/package-test.json) are also published. All five asset sizes/digests matched GitHub metadata after download. The three payload hashes matched the checksum manifest. The portable EXE matched the standalone EXE byte for byte.

The installer installs per user. The portable edition stores data next to the EXE; extract it into a private directory writable by the application. The standalone EXE uses LocalAppData. Installation, vault portability and first workflow instructions are in the included USER-GUIDE.md and [repository user guide](https://github.com/0xSkyler/rustbrauto/blob/develop/native-platform/docs/USER-GUIDE.md).

| Implemented area | Current functionality |
| --- | --- |
| Native workspace | Fifteen sections, light/dark modes, resizable browser/monitor panels, keyboard focus handoff, status/history/logs and emergency stop. |
| Browser and sessions | WebView2 tabs, navigation, bookmarks/history, uploads/downloads, popup review, zoom/find/devtools, masked screenshots, DOM/accessibility inspection; 1–100 configurable isolated persistent session records, resource/concurrency limits and selectable live previews. Actual concurrent testing covers four sessions. |
| Universal workflows | Versioned typed definitions, variables, branches, bounded loops, pinned nested workflows, timeouts, error handling, assertions, pause/resume/cancel, breakpoints, step execution, selector repair and durable checkpoints. Registration is one configurable stage followed by ordinary post-registration actions. |
| Visual builder | Editable structured node canvas, drag/configuration/connections, groups, searchable actions, undo/redo, duplication/copy/paste, zoom, validation, import/export and revision history. |
| Element targeting | CSS, XPath, visible text, roles, labels and ordered fallbacks; missing/ambiguous/obscured targets pause. |
| Recorder | Navigation, clicks and form changes become editable workflow nodes. Raw field values are excluded; protected input references are used. |
| Restricted commands | Rhai functions/expressions/JSON/regex/bounded loops, native syntax highlighting and autocomplete, safe line/column errors, typed plans, stale-plan invalidation, separate Rust worker, Windows process/memory limits and deadline. |
| Email and verification | Multiple Gmail/Outlook OAuth and compatible TLS IMAP connections, Yahoo configuration, inbox/search/previews, encrypted token renewal; scoped request/message matching and one-use protected codes/links with native review. Real adapters and controlled protocol tests are implemented; live provider sign-ins were not certified. |
| Vault and accounts | DPAPI plus authenticated encryption, optional master password, strong generation, origin-bound use, automatic lock, encrypted backup/restore; encrypted identity references, website/category/status filters, account history and session links. |
| Scheduler and data | App-open one-time/interval queue, priorities, pinned revisions, deduplication/interrupted review; encrypted CSV/JSON datasets, public row variables and safe CSV export. |
| Optional AI | Explicitly enabled local Ollama planning, structured validation and native review through the deterministic engine; optional provider abstraction. No vault/email secrets enter prompts. |

| Verification | Observed result |
| --- | --- |
| Rust quality | Formatting, strict workspace/all-target Clippy and 79 application tests passed. |
| Binding patch | 23 library tests and strict library Clippy passed, including COM wait deadlines, disconnected channels and cross-thread delivery. |
| Native integration | eframe/WebView2 coexistence, keyboard focus return, independent cookie/local-storage profiles and persistent restoration passed. |
| Native editor | Typing, Ctrl+Space, completion insertion, syntax highlighting, worker validation, clearing old plans on edits, safe errors and clean close passed. |
| Controlled registration | Registration, scoped mock-email verification, encrypted credentials, login, profile/upload, selectors/controls/tabs, screenshots/downloads and persistence passed. |
| Downloaded release EXE | The actual published EXE completed 160 steps in four sessions with exactly four submissions in 9,146 ms. This is a short controlled run, not a steady-state benchmark. |
| Downloaded packages | ZIP/installed startup and script/vault self-checks, real installation, registration cleanup and safe uninstall passed; a user-created file survived uninstall. |
| Security/dependencies | Fresh cargo audit: zero known vulnerability findings, seven informational maintenance advisories. Notices/license texts cover 366 Windows packages. |
| CI/CD | Windows branch run 46813937891 and tagged release run 46815521679 passed. The publication job succeeded, and the actual uploaded bytes were downloaded and checked. |

Measured stability workload: the final local candidate from the same release source (`0340c984771b801957586423483b127927db8ad9ff3fd16c6a012c6855d28363`) completed 160 steps/four submissions, then 900 seconds and 179 navigation rounds. Across 401 samples, peak app-plus-browser working set was **2,246,529,024 bytes (2.09 GiB)** across 25 processes. Mean sampled CPU was 24.64% in one-core units, approximately **2.05% of the 12-logical-processor Ryzen 5 5500U host**. Total elapsed was 911,021 ms. The Windows 10 host had approximately 31.34 GiB visible RAM and WebView2 158.0.4370.45. Startup and overlapping development activity were included. The published CI build has its own hash above and passed the separate downloaded-binary test; no bit-identical cross-machine build or continuous-operation certification is claimed.

Internal review resolved an unbounded WebView2 controller wait, wry SmartScreen-disabling default arguments, stale callback generations, native keyboard focus retention, stale script plans, download path canonicalization and incomplete local-test HTTP requests. No advisory is suppressed. Remaining maintenance advisories concern chrono, fxhash, smartstring, ttf-parser and three locked Linux-only dependencies. The application/installer are **NotSigned**; only the included Microsoft runtime bootstrapper has a verified Microsoft signature. This is an internal engineering review, not an external security certificate.

The full production specification remains incomplete. Current limits include 1 MiB workflow imports, 1,000 configured/generated nodes, nesting depth 16, 100,000 transitions and one hour per run; these budgets are not yet configurable. The editor uses structured ordered workflows rather than arbitrary cyclic graphs. Broader recorder events, cross-origin iframes/closed shadow roots/custom widgets, script variable debugging, automatic browser-process recreation, autonomous AI observation/replanning, background-service scheduling and unattended consequential writes remain open. Live Gmail/Microsoft/Yahoo/other IMAP setups, a live Ollama model, Windows 11 consumer devices, clean-machine runtime installation and 100-live-browser scale were not checked. Fifteen-minute controlled testing is not 24/7 certification.

[Progress tracker](https://github.com/0xSkyler/rustbrauto/blob/develop/native-platform/PROGRESS.md) · [Detailed verification](https://github.com/0xSkyler/rustbrauto/blob/develop/native-platform/docs/VERIFICATION.md) · [Security findings](https://github.com/0xSkyler/rustbrauto/blob/develop/native-platform/docs/SECURITY.md) · [Remaining limitations](https://github.com/0xSkyler/rustbrauto/blob/develop/native-platform/docs/LIMITATIONS.md)