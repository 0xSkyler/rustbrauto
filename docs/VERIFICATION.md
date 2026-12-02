# Verification record

Evidence is recorded from actual commands and native runs on 2026-12-02. This file is updated after final packaging/CI; pending checks are not successes.

The fresh requested release check is recorded in [REVERIFICATION-2026-12-02.md](REVERIFICATION-2026-12-02.md): newly downloaded public artifacts, the complete local quality/build checks, profile and package checks, and a successful 300-second/four-session run of the exact public EXE. This supplements the earlier measurements below without replacing their tested-binary identities.

## Environment

Windows 10 Pro x64, build 19045; AMD Ryzen 5 5500U, 6 cores / 12 logical processors; 33,649,389,568 bytes visible RAM; WebView2 158.0.4370.45; Rust 1.100.1, MSVC x64, Windows SDK 10.0.22621.0. This matches the processor class requested by the user.

## Observed checks

- Format and strict workspace/all-target Clippy passed at the recorded checkpoint.
- Workspace tests: 79 passed after local-site HTTP hardening, Windows download-path validation, native editor completion/highlighting, safe script error locations and accessibility form-value redaction. The final refresh passed again with no ignored tests.
- Native eframe/WebView2 compatibility: real embedded Chromium, native DOM callback, resize and clean close passed.
- Two-profile native test: cookie/local-storage isolation and persistent restoration after closing/recreating a profile passed.
- Concurrent native run: two independent sessions completed 40 total steps in 5,009 ms with exactly two registration submissions, scoped registration email matching, origin-bound encrypted credentials, confirmation, login, profile update, masked screenshots and workflow/vault persistence checks.
- Resource samples for that short debug run: 819,105,792 bytes peak sampled app-plus-browser working set, 13 processes, 97.15% peak CPU in one-core units (approximately 8.10% of this 12-logical-processor machine). Only two samples were collected; these are startup/run observations, not a steady-state performance benchmark.
- Native UI interaction: accessible sidebar/controls, both themes, add node, undo/redo, save revision, embedded browsing, record a form edit and convert it to editable nodes, clean close.
- Native script self-check: valid JSON/regex script, line/column propagation for invalid source and rejection/termination of excessive allocation passed, with real Windows DPAPI and vault-origin checks.
- cargo audit: zero known vulnerabilities; seven informational unmaintained warnings recorded in SECURITY.md.
- License declarations/text collection: 366 Windows dependency packages checked.
- Optimized x86_64-pc-windows-msvc executable compilation succeeded with static CRT. The current executable passed the storage/vault/script self-check and refused to run smoke tests against a nonempty workspace without modifying its sentinel file.

## Expanded native controls

A subsequent two-session run completed 80 total steps in 7,066 ms, including XPath fallback, attached/hidden waits, real upload selection, double-click, hover, dropdown, checkbox, keyboard input, tab create/switch/close, opaque field masking, native screenshots and authorized downloads with verified content. The run found and fixed a Win32/verbatim path comparison mismatch in download validation; canonical file checks retain the exact selected destination requirement.

## Final release gates

- Refreshed fmt/Clippy/79 application tests, 23 binding tests and executable self-check passed.
- Final candidate's fifteen-minute/four-session run passed; exact hash/workload/resources are recorded below.
- Local ZIP/installer/checksum generation, extracted/installed startup and safe uninstall passed.
- Windows branch/tag CI, publication and actual downloaded asset verification passed; details below.

No live personal/provider sign-in, live Ollama model, 100-browser run, Windows 11 consumer-device test or external security audit is claimed.

## Direct3D compatibility correction

The first GitHub Windows run passed formatting, lint, unit/protocol tests and the security audit, then reported OpenGL 1.1 and failed the native UI gate. The UI renderer now uses eframe/wgpu with the explicitly enabled Direct3D 12 backend and low-power adapter preference. WebView2 integration and all Rust UI/modules are preserved. Native coexistence, isolated-profile persistence and the expanded 80-step/two-session control workflow passed on the development host with this renderer. The local two-session Direct3D test completed in 6,371 ms; peak sampled app-plus-browser working set was 1,421,606,912 bytes across 13 processes, from three startup/run samples. These are not steady-state benchmarks.

[Windows CI run 46804900003](https://github.com/0xSkyler/rustbrauto/actions/runs/46804900003) passed all Windows gates at commit 72835d7: formatting, strict Clippy, 75 then-current tests, audit, native compatibility/profile/concurrent workflow tests, optimized executable startup, package generation and ZIP/installed startup/safe uninstall. The publish job was correctly skipped because the push had no version tag. The subsequent editor/security changes passed their own branch and tagged CI verification before publication, recorded below.

The native timing test also found a read-only DOM callback arriving during navigation. Stale observations are discarded and re-observed under the current native context with the original timeout. Writes still require uncertain-outcome review. A separate failing regression test proved action IDs could reset across runs; process-wide monotonic IDs now prevent an old callback from completing a new run and reserve low IDs for UI observations.

The fifteen-minute development soak above used the earlier renderer/build. Its report is retained as development evidence, not represented as a soak of the final distributable. Final release-binary resources are measured separately.

The new editor's completion, Unicode cursor replacement, source-preserving highlighting and size limit have automated coverage. Native UI testing on the final candidate verified typing, Ctrl+Space suggestions, completion insertion, plan generation through the separate worker, invalidation after source edits, safe line/column errors and clean close. The test found and corrected keyboard-focus retention by a child WebView2 and stale script plans after edits. The compatibility example now verifies return of Win32 keyboard focus to the Rust host. See evidence/native-editor-verification.json for the tested executable hash.

## Optimized controller-creation regression

The first current four-session optimized run stopped advancing before its timed soak. A private diagnostic snapshot placed its main thread in Browser::open -> webview2_com::wait_with_pump -> user32!GetMessageA, during WebView2 controller creation. It was stopped after capture and is explicitly recorded as a failed observation in evidence/release-stall-observation.json. It is not a successful soak. This was beyond the earlier debug-only concurrent CI gate.

The binding's patched COM-aware, finite wait passed 23 library tests, including timeout/disconnection and cross-thread results, and strict library Clippy. Tabs reuse their own profile's environment; SmartScreen-disabling wry default arguments are overridden. The actual four native browser process command lines were checked: each used an isolated test profile and none contained that disabling flag. CI now runs the optimized four-session test with an independent deadline in addition to the debug gates.

The corrected optimized binary (SHA256 4624ed77f95818ba141a8b4c59957b617382be2df1ec24f4d98289bd43921497) completed 160 steps/four submissions, followed by 900 seconds and 179 navigation rounds. Total elapsed: 909,520 ms; 398 resource samples; peak app-plus-browser working set: 2,260,430,848 bytes (2.11 GiB), 25 processes; mean CPU: 8.28% in one-core units (about 0.69% of this 12-logical-processor machine), including startup. This is a controlled local navigation workload, not a general or continuous-operation benchmark. Subsequent final-candidate verification is recorded below.

## Final local candidate

SHA256 0340c984771b801957586423483b127927db8ad9ff3fd16c6a012c6855d28363, matching the tested source in release commit a096b0f. The final executable passed its real Windows storage/vault/script self-check, native editor verification, 160 workflow steps/four submissions and a 900-second/179-navigation-round run. Total elapsed: 911,021 ms; 401 samples; peak app-plus-browser working set: 2,246,529,024 bytes (2.09 GiB), 25 processes. Mean sampled CPU was 24.64% in one-core units, about 2.05% of this 12-logical-processor machine. Startup and overlapping development activity were included; this is a measured controlled workload, not a general performance guarantee. Reports and tested hash are in evidence/final-candidate-soak.*.

The final native process argument check found four independent browser processes and zero SmartScreen/TLS/web-security disabling arguments. The local final EXE/ZIP/NSIS package passed all three SHA checks, x64 PE validation, portable startup, installation, installed startup, registration cleanup and uninstall preservation of user-created files. Its application signature is NotSigned. License collection verified 366 Windows packages, including SDK notices. See evidence/local-final-package-test.json.

[Windows branch CI 46813937891](https://github.com/0xSkyler/rustbrauto/actions/runs/46813937891) passed all gates at a096b0f, including the added binding tests, native focus return and optimized four-session regression. Tag v0.1.0-alpha.1 points to that exact commit. [Tagged release CI 46815521679](https://github.com/0xSkyler/rustbrauto/actions/runs/46815521679) passed its Windows and publication jobs.

## Actual published artifacts

[Release v0.1.0-alpha.1](https://github.com/0xSkyler/rustbrauto/releases/tag/v0.1.0-alpha.1) is public, marked prerelease and contains all required assets. All five files were downloaded and matched GitHub's reported sizes/SHA-256 digests. All three payloads matched the published SHA256SUMS manifest. Metadata and verification are retained in evidence/published-*.

The published EXE SHA256 is 6f33d39fd2814efcea3c2d5f296872c1d615600e6dc3e97bd3f92bd01498c4ac. That actual downloaded binary completed 160 steps across four isolated sessions, with four registration submissions, scoped mock-email verification, encrypted credentials, login, post-registration browser actions, screenshots/downloads and persistence. Elapsed: 9,146 ms. Four short-run samples observed peak app/browser working set 2,249,162,752 bytes and 25 processes; these startup/run samples are not steady-state benchmarks. The longer stability result above refers to the local candidate from the same source, with its own explicitly recorded hash.

The actual downloaded ZIP and installer passed x64 PE/hash validation, portable startup, installation, installed startup/script/vault self-check, registration cleanup and safe uninstall. An unknown user-created file survived uninstall. The extracted portable EXE matched the standalone EXE byte for byte. EXE/installer are NotSigned; no application signature is claimed. See DELIVERY-v0.1.0-alpha.1.md for inventory, asset links, measurements and remaining product gaps.

## Simplified workspace candidate — alpha.2

The final local UI update (SHA256 3739a243cfc114215c5022717fde405ada88acc684a36f85dbc2b35ec9946f47) passed 84 application tests, 23 binding tests, format/strict Clippy, the refreshed audit (zero known vulnerabilities, seven maintenance advisories), optimized Windows build and real protected-storage/script startup checks. Four isolated sessions completed 160 steps/four submissions plus 60 seconds and 11 navigation rounds in 69,384 ms. Peak sampled app/browser working set was 2,174,681,088 bytes (2.03 GiB), 25 processes, 29 samples; mean CPU 15.64% in one-core units. These controlled startup/navigation observations include concurrent package work and are not continuous-operation certification.

Native UI checks in the optimized EXE confirmed the smaller normal window/light theme, new workflow creation, cancel/save/discard prompts, Undo recovery, explicit website permission requests, native execution review, successful manual UI run, recording into a separate draft, retained step/canvas editing and preservation of three saved workflows. The browser remained inside its panel. The ZIP/installer/startup/uninstall/checksum and 366-package notices gates passed. All application/installer files remain unsigned. Machine-readable proof is in evidence/alpha2-local-*.json. Public alpha.2 verification was then performed separately, recorded below.

## Actual published simpler workspace — alpha.2

[Branch CI 46911450896](https://github.com/0xSkyler/rustbrauto/actions/runs/46911450896) and [tagged CI 46911451043](https://github.com/0xSkyler/rustbrauto/actions/runs/46911451043) completed successfully at a35451df6f9233a6f3d2be17f2d4077a2dd90b82. The publication job succeeded. [Release v0.1.0-alpha.2](https://github.com/0xSkyler/rustbrauto/releases/tag/v0.1.0-alpha.2) is public and marked prerelease. The annotated tag resolves to that exact source commit; alpha.1 remains unchanged.

All five actual public assets were downloaded and matched GitHub's sizes/SHA-256 digests. The three payloads matched the manifest. The public EXE hash is **7a620a422fabee7726841935b24b42df430c065a91adec39d236895859521eef**. This actual downloaded executable passed four isolated sessions, 160 steps, four submissions, scoped mock-email verification, vault credentials, login/post-registration actions, uploads/downloads/screenshots and restart persistence, then 60 seconds/11 navigation rounds. Total elapsed: **68,624 ms**. Peak sampled app/browser working set: **2,131,697,664 bytes (1.99 GiB)**, 25 processes, 28 samples. Mean CPU: **12.91% in one-core units**, about **1.08% of the 12-logical-processor host**, including startup. Host: Windows 10 Pro 10.0.19045, Ryzen 5 5500U, approximately 31.34 GiB visible RAM; WebView2 158.0.4370.45. This is a short controlled workload, not continuous-operation or 100-browser certification.

The actual downloaded ZIP/installer passed x64 PE, checksum, portable startup, installation, installed script/vault startup, registration cleanup and safe-uninstall checks. An unknown file survived uninstall. Portable and standalone EXEs match byte for byte. App/installer signatures are NotSigned; Microsoft's included runtime bootstrapper has a Valid Microsoft signature. A local wrapper initially treated unset LASTEXITCODE after the successful PowerShell package script as failure; generated reports, both startup checks and direct filesystem/hash/signature assertions subsequently confirmed success. The wrapper error is retained in the machine-readable evidence.

See DELIVERY-v0.1.0-alpha.2.md for actual download links, UI changes, feature inventory, security findings and open product limits; evidence/alpha2-published-*.json contains the exact downloaded-binary/package/source/CI results. No new design rule suppression was introduced. The previously reviewed file-scoped fixture typography false-positive exception remains; wider accessibility certification is still open.
