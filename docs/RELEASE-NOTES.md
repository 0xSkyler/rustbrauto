# RustBrAuto v0.1.0-alpha.1

Native Rust Windows browser automation development release. **Unsigned. The full production specification remains in progress.** Read the included USER-GUIDE.md, LIMITATIONS.md and SECURITY.md.

This release provides the integrated WebView2 browser, isolated persistent session manager, typed workflow engine/editor, protected recorder, restricted scripting worker, encrypted vault and account records, authorized OAuth/TLS IMAP mailbox integrations, scoped email verification actions, local Ollama planning, scheduler, encrypted CSV/JSON data manager, execution history and resource monitoring.

Controlled native integration tests exercise concurrent registration, email verification, vault credentials, login, post-registration actions, screenshots and persistence. Automated tests cover permission enforcement, ambiguous/malicious inputs, OAuth callback validation, protocol handling, vault tampering, migrations, recovery and deduplication. See the repository verification report and CI run for exact final results.

Assets:

- RustBrAuto.exe — standalone Windows x64 application; data in LocalAppData.
- RustBrAuto-Windows-x64-Portable.zip — extract and run; adjacent private data directory, documentation, dependency notices and Microsoft-signed WebView2 bootstrapper.
- RustBrAuto-Windows-x64-Setup.exe — per-user NSIS installer; detects WebView2 and offers supported installation.
- SHA256SUMS.txt — SHA-256 checksums for the three assets.
- package-test.json — recorded package verification result.

Windows 10/11 x64 and WebView2 Evergreen Runtime are required. No developer tools or paid subscription is required to run the application. Runtime installation needs Internet access. RustBrAuto EXE and installer are unsigned; no application code signing is claimed.

Limits include bounded workflow sizes/execution time, top-document/open-shadow-root automation, incomplete recorder action coverage, no unattended consequential writes or Windows service, unverified live provider/AI setups, and no 100-live-browser or continuous-operation certification. The optional AI feature is reviewed structured planning, not autonomous live-page replanning. This prerelease must not be represented as the completed production platform.
