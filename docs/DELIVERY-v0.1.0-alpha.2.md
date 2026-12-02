# RustBrAuto v0.1.0-alpha.2 — simpler interface

Published and independently downloaded/verified on **2026-12-02 (Asia/Dhaka)**. The UI simplification is delivered as an **unsigned Windows development prerelease**. The broader production specification remains in progress.

[Repository](https://github.com/0xSkyler/rustbrauto) · [Actual release](https://github.com/0xSkyler/rustbrauto/releases/tag/v0.1.0-alpha.2) · [Tagged source](https://github.com/0xSkyler/rustbrauto/tree/v0.1.0-alpha.2) · [Successful release pipeline](https://github.com/0xSkyler/rustbrauto/actions/runs/46911451043)

Released source: `a35451df6f9233a6f3d2be17f2d4077a2dd90b82`. The previous alpha.1 tag/assets are preserved. First-party application logic and native UI remain Rust/egui, with Chromium supplied by WebView2. No new dependency or workflow/database schema change was introduced for this UI update.

## What is easier

- **Five main destinations:** Home, Browser, Workflows, Record and Results. Accounts/email and advanced tools expand when needed; Settings and emergency stop stay available.
- **Guided Home:** open a website, record or build steps, save, then review and run. The local practice website remains available.
- **Numbered steps by default:** everyday action names and common actions first. Canvas, all 32 actions, templates, import/export, revisions and debugging remain available.
- **Safer task changes:** New workflow creates a fresh draft, prompts about unsaved work and retains Undo recovery while the app stays open. Editing a recording creates a separate workflow. Continue recording preserves existing steps and reconciles navigation.
- **Readable controls:** larger text, a smaller initial window, clearer theme contrast and fewer simultaneously visible technical controls. Embedded page content stays inside its panel and cannot cover native run controls or popups.
- **Clear permission requests:** website/file hints propose exact requests; native review and file dialogs still grant access. Protected verification URLs remain excluded from recordings/history.

Close the old application before opening this version. Existing saved workflows use the same format. For a first task, open Browser, record a few actions, choose Edit recorded steps, configure inputs, save, then Review and run. See the [user guide](USER-GUIDE.md).

## Verified downloads

| Download | Bytes | SHA-256 |
| --- | ---: | --- |
| [RustBrAuto.exe](https://github.com/0xSkyler/rustbrauto/releases/download/v0.1.0-alpha.2/RustBrAuto.exe) | 24,801,792 | `7a620a422fabee7726841935b24b42df430c065a91adec39d236895859521eef` |
| [Portable ZIP](https://github.com/0xSkyler/rustbrauto/releases/download/v0.1.0-alpha.2/RustBrAuto-Windows-x64-Portable.zip) | 12,393,388 | `2ab63b468113130d7ba9bc70ba702c47ecd9f1c6dade937409d0894e0b491661` |
| [Windows x64 installer](https://github.com/0xSkyler/rustbrauto/releases/download/v0.1.0-alpha.2/RustBrAuto-Windows-x64-Setup.exe) | 9,269,358 | `5203be1605ebb46869187d9eef885807fad8dcabeb602f80e9007fd3855e60f9` |

[SHA256SUMS.txt](https://github.com/0xSkyler/rustbrauto/releases/download/v0.1.0-alpha.2/SHA256SUMS.txt) and [CI package verification](https://github.com/0xSkyler/rustbrauto/releases/download/v0.1.0-alpha.2/package-test.json) are also published. All five downloaded files matched GitHub's sizes/digests; the three payloads matched the manifest. The extracted portable EXE equals the standalone EXE byte for byte.

The installer installs for the current Windows user. Extract the portable ZIP into a private writable directory; its data stays beside the application. The standalone EXE uses LocalAppData. Microsoft WebView2 Evergreen Runtime is required; ZIP/installer include Microsoft's validly signed bootstrapper and supported runtime installation requires Internet access. Rust/developer tools and paid APIs are not required to run the app. RustBrAuto and its installer are **NotSigned**; Microsoft's signature applies only to its runtime bootstrapper.

## Retained functionality

| Area | Implemented scope |
| --- | --- |
| Browser/session manager | Embedded tabs, navigation/history/bookmarks, uploads/downloads, popups, zoom/find/devtools, protected screenshots and DOM/accessibility inspection; 1–100 configurable persistent session records with independent profiles and concurrency/resource limits. Actual concurrent verification covers four live sessions. |
| Workflows and recorder | Versioned typed definitions, variables, branches, bounded loops, pinned sub-workflows, timeouts/retries/assertions, pause/resume, breakpoints, target repair and checkpoints; editable steps/canvas/history; recording of navigation, clicks and form changes without raw field values. |
| Custom commands | Restricted Rhai planning with native highlighting/autocomplete and safe errors, JSON/regex/functions, typed output and a separate Rust worker with Windows resource limits/deadline. |
| Email and verification | Real Gmail/Outlook OAuth and compatible TLS IMAP/Yahoo configuration, multiple encrypted mailbox connections, inbox/search and renewal; session/run/request-scoped one-use protected codes/confirmation links and native review. Live provider setups remain unverified. |
| Passwords and accounts | DPAPI plus authenticated encryption, optional master password, generation, origin-bound use, automatic lock and encrypted backups; encrypted identity references, website/category/status filters and session/history links. |
| Other tools | Optional reviewed local Ollama planning, app-open scheduling/queue and deduplication, encrypted CSV/JSON datasets, execution history, sanitized logs, resource monitoring and all-session stop. |

Registration remains one configurable stage of a general workflow. Native authorization, challenge/manual intervention and uncertain-submission review remain enforced.

## Verification results

| Check | Observed result |
| --- | --- |
| Rust quality | Formatting, strict all-target workspace Clippy and **84 application tests** passed. |
| Native binding | **23 library tests** passed, including bounded COM waits and callback delivery. Total automated tests: **107**. |
| Compatibility and profiles | Native eframe/WebView2 coexistence, focus return, independent cookies/local storage and persistent profile restoration passed. |
| Native simplified UI | The exact optimized local candidate passed new/unsaved/save/discard/Undo flows, recording into a separate draft, step/canvas switching, explicit permission review and a successful manually started browser workflow. Three saved workflows remained available; the page did not cover run controls. |
| Actual downloaded EXE | **Four isolated sessions, 160 steps and exactly four submissions**, scoped mock email verification, encrypted credentials, login, post-registration actions/files/screenshots and restart persistence passed, followed by **60 seconds/11 navigation rounds**. Total elapsed **68,624 ms**. |
| Actual downloaded packages | SHA/x64 PE checks, portable/installed startup and script/vault checks, real install and safe uninstall passed. An unknown user-created file survived; installation registration was removed. |
| CI/CD | Branch run **46911450896** and tagged run **46911451043** succeeded at the released commit. The publication job succeeded, and actual public assets were independently downloaded and tested. |
| Security/licenses | Refreshed audit: **zero known vulnerability findings**, **seven maintenance advisories**. License/notices collection checked **366 Windows packages**. No advisory was suppressed. |

The native visual-interaction checks used local candidate SHA256 `3739a243cfc114215c5022717fde405ada88acc684a36f85dbc2b35ec9946f47` from the released source. The CI-built public executable has the separate hash listed above and passed its own downloaded-binary integration/package checks. Bit-identical builds across machines are not claimed.

Measured public-binary workload on Windows 10 Pro 10.0.19045, Ryzen 5 5500U, 12 logical processors and approximately 31.34 GiB visible RAM, with WebView2 158.0.4370.45: peak sampled application-plus-browser working set **2,131,697,664 bytes (1.99 GiB)**, 25 processes, 28 samples. Mean sampled CPU was **12.91% in one-core units**, approximately **1.08% of the host's logical CPU capacity**. Startup is included. This short controlled workload is not a general performance guarantee or continuous-operation certification.

The local package script completed successfully. A verification wrapper initially compared an unset PowerShell LASTEXITCODE and reported a false failure; the generated package report, both startup reports, hashes, signatures and uninstall results were then asserted directly. The application/package checks passed; no warning or application failure was suppressed.

Design review: the native application type hierarchy/readability and control density were improved. No new design suppression was added. The existing narrow `flat-type-hierarchy` exception for `src/fixture_dashboard.html` remains: that controlled fixture uses browser-default h1/h2 sizes above its 16px body, while the detector misreported all three as 16px. Wider accessibility certification remains open.

## Remaining limits

This UI update does not complete the original production specification. Current workflow limits include 1 MiB imports, 1,000 nodes, depth 16, 100,000 transitions and one hour per run; these budgets are not configurable. The canvas edits structured ordered workflows. Broader recorder events/iframes/closed shadow roots/custom widgets, script variable debugging, broader automatic browser-process recovery, autonomous AI observation/replanning and Windows service/background execution remain open. Consequential actions still require review.

Live Gmail/Microsoft/Yahoo/other IMAP sign-ins, a live Ollama model, Windows 11 consumer devices, clean-machine runtime installation, 100 simultaneously live browsers, long-duration production workloads and external security certification were not checked. Seven dependency maintenance advisories remain documented. Application/installer files are unsigned.

[Machine-readable publication evidence](evidence/alpha2-published-verification.json) · [Detailed verification](VERIFICATION.md) · [Progress](../PROGRESS.md) · [Security](SECURITY.md) · [Limitations](LIMITATIONS.md)
