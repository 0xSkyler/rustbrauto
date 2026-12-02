# Verification record

Evidence is recorded from actual commands and native runs on 2026-12-02. This file is updated after final packaging/CI; pending checks are not successes.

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

## Final gates in progress

- Refreshed fmt/Clippy/79 tests and executable self-check passed. Final artifact native stability run remains pending.
- Fifteen-minute, four-session navigation/stability run. Report must state the exact tested binary/hash and workload; it does not certify continuous production operation.
- ZIP/installer/checksum generation, extracted/installed executable startup, safe uninstall and verified asset download.
- GitHub Windows CI and verified GitHub Release publication.

No live personal/provider sign-in, live Ollama model, 100-browser run, Windows 11 consumer-device test or external security audit is claimed.

## Direct3D compatibility correction

The first GitHub Windows run passed formatting, lint, unit/protocol tests and the security audit, then reported OpenGL 1.1 and failed the native UI gate. The UI renderer now uses eframe/wgpu with the explicitly enabled Direct3D 12 backend and low-power adapter preference. WebView2 integration and all Rust UI/modules are preserved. Native coexistence, isolated-profile persistence and the expanded 80-step/two-session control workflow passed on the development host with this renderer. The local two-session Direct3D test completed in 6,371 ms; peak sampled app-plus-browser working set was 1,421,606,912 bytes across 13 processes, from three startup/run samples. These are not steady-state benchmarks.

[Windows CI run 46804900003](https://github.com/0xSkyler/rustbrauto/actions/runs/46804900003) passed all Windows gates at commit 72835d7: formatting, strict Clippy, 75 then-current tests, audit, native compatibility/profile/concurrent workflow tests, optimized executable startup, package generation and ZIP/installed startup/safe uninstall. The publish job was correctly skipped because the push had no version tag. The subsequent editor/security changes require their own CI verification before publication.

The native timing test also found a read-only DOM callback arriving during navigation. Stale observations are discarded and re-observed under the current native context with the original timeout. Writes still require uncertain-outcome review. A separate failing regression test proved action IDs could reset across runs; process-wide monotonic IDs now prevent an old callback from completing a new run and reserve low IDs for UI observations.

The fifteen-minute development soak above used the earlier renderer/build. Its report is retained as development evidence, not represented as a soak of the final distributable. Final release-binary resources are measured separately.

The new editor's completion, Unicode cursor replacement, source-preserving highlighting and size limit have automated coverage. Native UI testing on the final candidate verified typing, Ctrl+Space suggestions, completion insertion, plan generation through the separate worker, invalidation after source edits, safe line/column errors and clean close. The test found and corrected keyboard-focus retention by a child WebView2 and stale script plans after edits. The compatibility example now verifies return of Win32 keyboard focus to the Rust host. See evidence/native-editor-verification.json for the tested executable hash.

## Optimized controller-creation regression

The first current four-session optimized run stopped advancing before its timed soak. A private diagnostic snapshot placed its main thread in Browser::open -> webview2_com::wait_with_pump -> user32!GetMessageA, during WebView2 controller creation. It was stopped after capture and is explicitly recorded as a failed observation in evidence/release-stall-observation.json. It is not a successful soak. This was beyond the earlier debug-only concurrent CI gate.

The binding's patched COM-aware, finite wait passed 23 library tests, including timeout/disconnection and cross-thread results, and strict library Clippy. Tabs reuse their own profile's environment; SmartScreen-disabling wry default arguments are overridden. The actual four native browser process command lines were checked: each used an isolated test profile and none contained that disabling flag. CI now runs the optimized four-session test with an independent deadline in addition to the debug gates.

The corrected optimized binary (SHA256 4624ed77f95818ba141a8b4c59957b617382be2df1ec24f4d98289bd43921497) completed 160 steps/four submissions, followed by 900 seconds and 179 navigation rounds. Total elapsed: 909,520 ms; 398 resource samples; peak app-plus-browser working set: 2,260,430,848 bytes (2.11 GiB), 25 processes; mean CPU: 8.28% in one-core units (about 0.69% of this 12-logical-processor machine), including startup. This is a controlled local navigation workload, not a general or continuous-operation benchmark. The final UI-only corrections are undergoing their own exact-binary run, recorded separately before publication.
