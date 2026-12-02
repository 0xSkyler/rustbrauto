# Simple Workspace Implementation Plan

> **For agentic workers:** Execute inline with superpowers:executing-plans. Steps use checkbox tracking.

**Goal:** Make the existing application understandable to a first-time user without removing its automation capabilities.

**Architecture:** Retain Rust/egui/WebView2 and the current workflow, permission and persistence models. Group secondary navigation, replace the initial metrics dashboard with a task-oriented home, and default the workflow editor to a numbered list with the existing canvas available. Resume recording without clearing captured steps.

**Tech Stack:** Existing Rust, egui/eframe, wry/WebView2 and SQLite; no new dependencies.

**Spec:** Design section below. This follows the user's request to simplify the interface and their existing instruction to make ordinary engineering decisions without repeated approval.

## Design

- Keep the existing teal/navy identity and both themes, with larger text and stronger contrast.
- Five primary destinations: Home, Browser, Workflows, Record and Results. Accounts/email and advanced tools expand separately; Settings stays available.
- Home explains the real sequence: open a website, record or build steps, review and run. One primary recording action, a manual-building alternative and saved workflows.
- Numbered steps are the default editor. Add/select/reorder/configure steps with everyday labels; retain canvas, all 32 actions, import/export, revisions, debugging and permissions.
- Browser shows state-appropriate run controls, recording controls and contextual guidance. Page inspection/developer tools and detailed logs remain available behind disclosures.
- Recording continuation preserves previous steps and IDs. New recording requires an explicit replacement confirmation.
- Native execution/secret/verification approvals and emergency stop remain available. No new permission grants, plaintext secrets, implicit website submissions or changes to workflow definitions.

## Global Constraints

- First-party UI and application logic remain Rust; Windows x64 and WebView2 remain the release target.
- Preserve existing profiles, saved workflows, credentials, accounts and authorization boundaries.
- Every displayed action must work. No dependency additions or decorative controls.
- Preserve v0.1.0-alpha.1 artifacts; publish the tested UI update as v0.1.0-alpha.2.

## Review Focus

- Short windows and long workflow names must not hide Settings, approval controls or primary buttons: inspect native layouts at normal and maximized sizes.
- Changing editor views must retain the same workflow and selected step: exercise list/canvas switching after an edit.
- Continue recording must preserve earlier steps and unique IDs: add a recorder regression test before implementation.
- Beginning another recording must not silently discard captured steps: exercise cancel/confirm in the native test workspace.
- A collapsed technical section must not conceal a pending security decision: run the existing four-session integration regression and inspect permission review in the simplified UI.

## Tasks

### Task 1: Simplify navigation and Home

**Files:** `src/ui/mod.rs`, new `src/ui/workspace.rs`.

- [x] Replace flat navigation with primary destinations and expandable secondary tools.
- [x] Replace metric cards with guidance and working entry points; retain saved-workflow access and resource monitoring.
- [x] Increase type legibility, retain both themes and keep Stop all visible.
- [x] Check compilation and inspect the native Home/navigation at shipped sizes.

### Task 2: Make workflows, recording and browser controls approachable

**Files:** `src/ui/builder.rs`, `src/ui/mod.rs`, `src/ui/workspace.rs`, `src/recorder.rs`.

- [x] Add a test that captures steps, stops, resumes, and verifies prior steps and unique sequential IDs survive; observe the missing-method failure first.
- [x] Implement `Recorder::resume(&mut self)` without clearing steps or sequence.
- [x] Add a default numbered editor, reuse existing action/configuration logic, and retain canvas/import/export/debugging.
- [x] Collapse technical node settings; improve recorder instructions and explicit replacement confirmation.
- [x] Show relevant run controls and move page tools/log detail behind disclosures; keep interventions visible.
- [x] Verify the recorder regression, native record/edit/list/canvas/save/reopen/run interactions and existing automation tests.

### Task 3: Verify and deliver the UI update

**Files:** `Cargo.toml`, `Cargo.lock`, `packaging/windows.nsi`, `.github/workflows/ci.yml`, `docs/USER-GUIDE.md`, `docs/RELEASE-NOTES.md`, `PROGRESS.md`, `docs/CHECKPOINT.md`, release evidence.

- [x] Version the update as 0.1.0-alpha.2 and update the matching tag publication guard/installer metadata.
- [x] Run format, strict Clippy, all application and binding tests, audit, native compatibility/profile tests and optimized build.
- [x] Test the exact optimized binary, package startup/install/uninstall, checksums and native simplified flows.
- [x] Publish via the Windows release pipeline; download and verify its actual public assets.
- [x] Record measured results and limitations, commit changes and deliver links to the simpler application.

## Decisions and progress

- Baseline: commit 3b4ccf8, clean development branch. Actual v0.1.0-alpha.1 Home, builder and browser inspected in an isolated workspace; the flat 15-section navigation, 32-action initial library and always-visible technical controls confirm the user's complexity report.
- Work in the existing dedicated development checkout; no user changes are present. Existing repository and release authorization covers ordinary implementation, commits and publication.

- Review correction: restored explicit New workflow entry points with fresh IDs and save/discard handling. Recording resumes reconcile changed pages through the existing protected-URL sanitizer; no protected path material is retained. Permission hints compare policy-canonical origins to preserve valid trailing-slash/default-port requests. Three new regression tests passed and the follow-up read-only review found all four findings resolved.
- Delivered: a35451d / v0.1.0-alpha.2, successful branch/tag CI 46911450896/46911451043, five public asset digests verified, downloaded EXE four-session/160-step plus 60-second test and actual ZIP/install/uninstall checks passed. See docs/DELIVERY-v0.1.0-alpha.2.md and docs/evidence/alpha2-published-*.json. Source remains tagged at a35451d; later delivery documentation does not move it.
