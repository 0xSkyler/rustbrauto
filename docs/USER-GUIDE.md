# User guide

## Your first workflow

1. Open **Browser** and navigate to the website you are authorized to automate. To practice locally, choose **Home → Try a safe example → Open practice website**.
2. Choose **Start recording**, use the website normally, then **Stop recording**. Choose **Continue recording** to add more actions without losing existing steps.
3. Choose **Edit recorded steps**. This opens a new workflow draft. Select each numbered step and supply its input values or protected credential references. Raw typed values are never recorded.
4. Give it a name and choose **Save workflow**. Your saved workflows appear on Home and under **Open saved**.
5. Choose **Review and run**. Review the exact websites, protected inputs, mailboxes and files requested. Watch it run in Browser; approve consequential interactions only after inspecting the live page. Use Pause/Resume for manual work.

## Build steps without recording

Open **Workflows** and choose **New workflow** to start another task. If your current draft has unsaved changes, save it or explicitly choose to continue without saving; Undo retains the previous draft while the app stays open. The default **Steps** view runs a numbered list from top to bottom. Choose **Add step**, or **Add the first website step**. Select a step to set its website address, target or text; **Up/Down** changes the order. **Choose element in browser** selects a target visually. Prefer a unique semantic label or role/name; ambiguous matches require repair.

When a website or file needs permission, its step offers an explicit **Add website to permission review** or **Add file permission request** button. These create requests only; the native run review and file dialogs still grant access. Imported requests never grant access by themselves. **Website and file permissions** lets advanced users edit the proposals directly.

Choose **Canvas** for drag-and-drop nodes, visual connections and the full action library. Switching between Steps and Canvas preserves the workflow and selection. Branches, loops and groups keep their child steps in the configuration panel. This remains an ordered structured editor, not an arbitrary graph interpreter.

**More workflow tools** contains templates, import/export, validation, undo/redo and layout controls. **Timing, retries and debugging** contains step timeouts, bounded retries and breakpoints. Earlier workflow revisions are under **Saved versions**. Browser's **Run details and debugging** contains the live log and single-step execution.

Missing/ambiguous targets and recognized security challenges pause before dispatch. Select the intended step and use the live picker while paused to repair only its target. Unknown outcomes, such as a crash during submission, require a separate outcome decision; they are never automatically repeated. Mark an interrupted action completed only after verifying the website result.

## Find the other tools

Home, Browser, Workflows, Record and Results are the main navigation. Expand **Accounts & email** for Accounts, Email and Passwords. Expand **More tools** for Browser sessions, Scripts, AI assistant, Schedules, Data and Logs. **Settings** stays outside these groups; use it to change the appearance. Browser's extra controls are under **Page tools**. **Resources** shows app/browser memory, CPU and process count.

For multiple browsers, open **More tools → Browser sessions**. Configure sessions, resident browser limit, concurrency and memory budget. Start small and watch resource use. Paused or approval-waiting runs still occupy concurrency slots. Every session's WebView2 profile has separate cookies, storage and cache.

## Controlled registration lab

Home → Try a safe example → Open practice website opens the loopback Rust test site. Workflows → More workflow tools → Templates contains an authorized registration and post-registration lab. It creates `test@fixture.test` inside this disposable local site. Supply a protected test password when prompted. At its verification step, the live monitor offers **Use the matching local lab email**; the hidden test code is consumed for that step. Continue through confirmation, login, profile update and screenshot. This button is available only on the app-owned fixture origin.

The CLI smoke test additionally exercises encrypted vault references, strict mailbox matching and independent concurrent browser sessions. The loopback server keeps disposable test registrations in memory and starts on a new port each launch. Saved lab tabs return to the fresh lab after restart.

## Recorder

In the live browser, select Start recording, perform authorized interactions, pause/resume capture as needed and stop. Edit recorded steps creates a new workflow draft. Continue recording preserves captured steps; starting a new recording requires confirming replacement. Navigation, trusted clicks and form changes are captured. Raw field values, passwords, tokens and codes are not recorded; form changes use protected manual input references. Set explicit waits/assertions and repair ambiguous targets before replay. Hover, scroll and double-click actions can be added manually; this release does not record every action type.

## Credentials and accounts

Unlock Passwords with Windows protection. Set an optional master password for additional protection; after setting one, Windows protection alone cannot unlock the vault. Generate a password with the requested constraints or enter authorized credentials and save them against the exact website origin. The reference button copies only an opaque credential ID.

A protected workflow Fill source can use `credential-id` for the password, `credential-id:username` or `credential-id:email`. Only grant protected input on the exact intended website. Passwords and verification material cannot be ordinary variables, exports or AI prompt data. Lock manually when finished; idle locking also clears mailbox/UI secret state.

Add an account record using its website and credential ID, then choose category/status and link the intended persistent browser session. Opening the account restores that browser session and navigates to the site; login actions are configured in the same generic workflow builder. Account status is managed explicitly; the application does not assume that a successful click proves registration.

Use encrypted vault backup with a strong backup passphrase to move credentials to another Windows account or machine. DPAPI workspace files alone are not a portable credential backup. Test backup restoration before relying on it.

## Mailboxes and verification

Gmail/Outlook need a user-registered public OAuth desktop client ID and provider consent. Authentication opens the system browser, with PKCE/state and a loopback redirect. No desktop client secret is embedded. IMAP uses TLS certificate/hostname verification and read-only mailbox operations. Yahoo normally requires an authorized app password; configure its IMAP host and your authorized identity. Provider-specific registration, consent and app-password availability are external prerequisites.

Mailbox credentials/tokens are stored as encrypted internal vault entries. Only mailbox references are saved in ordinary metadata. Restore or switch a saved connection after unlocking. Gmail supports provider revocation; Outlook local disconnection removes the stored authorization, while provider-wide revocation must be done in Microsoft account permissions.

For a registration workflow, add Begin email verification **before** submitting registration. Configure request ID, approved mailbox ID, recipient credential ID, exact sender, exact website origin, numeric code length or exact confirmation path. Add Wait for email, then Retrieve verification code, followed by a protected Fill using Verification source and the same request ID. A confirmation-link flow uses Handle confirmation link instead.

Messages must match the mailbox, sender, recipient, request time and approved destination. Unrelated login/reset/MFA/payment subjects, ambiguous codes/messages and unexpected destinations are rejected. Matching sender headers are not proof of sender authentication, so native review remains required. Codes/links stay transient, expire and are consumed once for that session and run. CAPTCHA and additional identity checks require manual intervention.

## Commands, AI, scheduling and data

Scripts plans restricted Rhai scripts. `emit` accepts a serialized Step; `variables` holds public inputs, `parse_json`, map `.to_json()` and `regex_matches` support transformations. The native editor highlights syntax. Use Ctrl+Space or Autocomplete to complete built-in functions and local declarations at the caret. Validation errors report a safe line/column and corrective guidance without copying script contents into logs. Validate a plan, append it to a workflow and use ordinary permissions/step debugging. Scripts have no shell/file/network/credential bindings and cannot import modules. A dedicated script variable debugger is not yet provided.

AI assistant connects to an explicitly enabled local Ollama endpoint/model. Enter your own task, review the proposed structured workflow and its permissions, then execute through the deterministic engine. Install/configure Ollama separately. No webpage/email content or vault secrets are sent to the model. This release does not provide autonomous AI replanning from live page observations.

Scheduler pins a saved revision and queues due one-time or recurring occurrences while RustBrAuto is open. Approve the queued task in the native UI. Interrupted occurrences require review, and missed intervals coalesce rather than creating a burst of duplicate tasks. Windows background-service execution is not included.

Data imports bounded CSV/JSON datasets into encrypted vault-backed storage. Select a row to supply public workflow variables. Sensitive column names are excluded from ordinary row export; CSV values that could become spreadsheet formulas are neutralized. Do not put credentials into ordinary workflow literals or variable fields.

Results, Logs and the live monitor show sanitized step status and aggregate resource use. Stop all cancels every resident session and requests worker cancellation. A dispatched write can already have reached a website; verify its outcome before starting another run.
