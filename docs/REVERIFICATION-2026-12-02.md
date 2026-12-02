# RustBrAuto release reverification — 2026-12-02

Verified on the recorded Windows 10 x64 development host on 2026-12-02 (Asia/Dhaka). The published Windows alpha passed fresh download, source, build, test, native browser and packaging checks. Full production requirements remain incomplete; the open gates below still apply.

Release: [v0.1.0-alpha.1](https://github.com/0xSkyler/rustbrauto/releases/tag/v0.1.0-alpha.1). The public tag still points to `a096b0f64c7e9116d9973bc44a1de80815e9c45c`. The [tagged Windows/publication CI](https://github.com/0xSkyler/rustbrauto/actions/runs/46815521679) uses that same commit and both jobs report success. Subsequent repository changes contain documentation, evidence and detector configuration; application sources are unchanged.

| Fresh check | Result |
| --- | --- |
| All five public release assets downloaded again | Sizes and SHA-256 digests match GitHub metadata |
| EXE, portable ZIP and installer | All three match the published SHA256SUMS manifest |
| `cargo fmt --all -- --check` | Passed |
| `cargo clippy --workspace --all-targets -- -D warnings` | Passed |
| `cargo test --workspace` | 79 passed, zero failed or ignored |
| Vendored WebView2 binding library tests | 23 passed, zero failed or ignored |
| `cargo audit` with refreshed advisory database | Zero known vulnerabilities; seven unmaintained-dependency advisories |
| Optimized static-CRT Windows x64 build | Passed for `x86_64-pc-windows-msvc` |
| Native Rust UI and embedded WebView2 compatibility | DOM callback, keyboard-focus return, resize and shutdown passed |
| Two live persistent browser profiles | Cookie/local-storage isolation and restoration passed |
| Downloaded portable edition | Startup, protected vault/script self-check and byte identity with standalone EXE passed |
| Downloaded installer | Install, installed self-check and safe uninstall passed; unknown user-created file preserved and installation registration removed |
| Application / installer signing | Both unsigned; included WebView2 bootstrapper has a valid Microsoft signature |

The exact downloaded EXE, SHA256 `6f33d39fd2814efcea3c2d5f296872c1d615600e6dc3e97bd3f92bd01498c4ac`, passed 160 steps across four isolated sessions with exactly four registration submissions. Controlled local-site checks cover scoped mock-email verification, encrypted credentials, login, post-registration actions, uploads/downloads, screenshots, workflow persistence and reopening the vault. The same run continued for 300 seconds and 59 navigation rounds, then exited successfully. Total elapsed time was 310,484 ms. This test used a separate data directory.

The run collected 141 resource samples: peak app/browser working set 2,251,034,624 bytes (2.10 GiB), 25 processes, mean CPU 8.31% in one-core units (approximately 0.69% of the 12-logical-processor host). Startup and overlapping build/package checks are included. These are controlled observations, not a steady-state or continuous-operation guarantee. A live argument check found four isolated WebView2 browser processes and zero SmartScreen-, TLS- or web-security-disabling arguments.

The audit's seven maintenance advisories and `imap-proto` future-compiler warning remain visible. No known vulnerability finding was suppressed. The existing [security findings](https://github.com/0xSkyler/rustbrauto/blob/develop/native-platform/docs/SECURITY.md) remain applicable.

Unverified environments include live Gmail/Outlook/Yahoo/IMAP sign-ins, a live Ollama model, Windows 11 consumer devices, clean-machine runtime installation, 100 concurrently rendered browsers and sustained production/24-hour operation. Remaining product gaps include configurable larger workflow budgets, broader recording/iframe support, script variable debugging, autonomous AI replanning, broader browser-process recovery and background execution while the application is closed. See the [complete limitations](https://github.com/0xSkyler/rustbrauto/blob/develop/native-platform/docs/LIMITATIONS.md).

Machine-readable results accompany this report as `reverification-2026-12-02.json` in repository evidence and `Reverification-2026-12-02.json` in the delivered outputs. No application source, release tag or release artifact was changed during this verification.
