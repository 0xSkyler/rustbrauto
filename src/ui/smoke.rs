use super::*;
use crate::{
    accounts::{Account, AccountEvent, AccountEventKind, RegistrationStatus},
    mailflow::MailOperation,
    workflow::{FilePurpose, ValueSource},
};
use secrecy::ExposeSecret;
use std::path::Path;

pub(super) struct Case {
    session: String,
    workflow: Workflow,
    revision: i64,
    credential: String,
    started: bool,
}

impl App {
    pub(super) fn setup_smoke(&mut self, count: usize) -> Result<()> {
        use base64::Engine as _;
        let png=base64::engine::general_purpose::STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jRZkAAAAASUVORK5CYII=")?;
        crate::files::atomic_write(&self.data_dir.join("fixture-upload.png"), &png)?;
        self.session_limits.configured = count;
        self.session_limits.resident = count;
        self.session_limits.concurrency = count;
        self.configure_sessions()?;
        let vault = self.vault.as_mut().context("Vault unavailable")?;
        vault.unlock(None)?;
        for (index, config) in self
            .session_configs
            .iter()
            .filter(|c| c.enabled)
            .enumerate()
        {
            let email = format!("test{}@fixture.test", index + 1);
            let credential = vault.save(
                &self.site.url,
                &format!("test{}", index + 1),
                &email,
                "Fixture-password-42!",
                None,
            )?;
            let mut workflow = fixture_workflow(&self.site.url, &config.id, &credential);
            workflow.name = format!("Native integration • {}", config.id);
            workflow.validate()?;
            let value = serde_json::to_value(&workflow)?;
            let revision = self.db.save_revision(&workflow.id, &value)?;
            self.db.save("workflows", &workflow.id, &value)?;
            self.accounts.save(&Account {
                id: format!("fixture-{}", config.id),
                website: self.site.url.clone(),
                credential_ref: credential.clone(),
                status: RegistrationStatus::Pending,
                created_at: utc_ms() as i64,
                history: vec![AccountEvent {
                    at: utc_ms() as i64,
                    kind: AccountEventKind::Created,
                }],
            })?;
            if config.id != self.active_session {
                let mut browser = self.browser.fork(&config.profile_path(&self.data_dir)?)?;
                browser.open("main", &self.site.url)?;
                self.inactive_sessions.insert(
                    config.id.clone(),
                    multi::SessionRuntime {
                        browser,
                        runner: Runner::for_session(&config.id),
                    },
                );
            } else {
                self.workflow = workflow.clone();
                self.revision = revision;
            }
            self.smoke_cases.push(Case {
                session: config.id.clone(),
                workflow,
                revision,
                credential,
                started: false,
            });
        }
        Ok(())
    }
    pub(super) fn smoke_tick(&mut self, ctx: &egui::Context) {
        if !self.smoke || self.smoke_finished {
            return;
        }
        let result = self.advance_smoke();
        let report = match result {
            Ok(None) => return,
            Ok(Some(report)) => report,
            Err(error) => {
                json!({"passed":false,"error":error.to_string(),"active_step":self.runner.current_step,"states":self.smoke_cases.iter().map(|c| {
                let runner=if c.session==self.active_session {&self.runner} else {&self.inactive_sessions[&c.session].runner};
                json!({"session":c.session,"state":format!("{:?}",runner.engine.state()),"step":runner.current_step,"error":runner.engine.last_error()})
            }).collect::<Vec<_>>()})
            }
        };
        if let Some(path) = &self.smoke_report
            && let Err(error) = crate::files::atomic_write(
                path,
                &serde_json::to_vec_pretty(&report).unwrap_or_default(),
            )
        {
            self.status = error.to_string();
            self.status_error = true;
        }
        self.smoke_finished = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
    fn advance_smoke(&mut self) -> Result<Option<Value>> {
        let mut complete = true;
        let mut completed_steps = 0;
        for case in &mut self.smoke_cases {
            let (runner, browser) = if case.session == self.active_session {
                (&mut self.runner, &mut self.browser)
            } else {
                let runtime = self
                    .inactive_sessions
                    .get_mut(&case.session)
                    .context("Smoke session missing")?;
                (&mut runtime.runner, &mut runtime.browser)
            };
            drive_case(
                case,
                runner,
                browser,
                &self.db,
                &self.site.url,
                &self.data_dir,
            )?;
            complete &= runner.engine.state() == EngineState::Succeeded;
            completed_steps += runner.completed;
        }
        anyhow::ensure!(
            self.smoke_started.elapsed() < Duration::from_secs(180 + self.soak_seconds),
            "Native integration timed out"
        );
        if !complete {
            return Ok(None);
        }
        if self.soak_seconds > 0 {
            let started = *self.soak_started.get_or_insert_with(Instant::now);
            if started.elapsed() < Duration::from_secs(self.soak_seconds) {
                // A navigation every five seconds exercises persistent sessions without a busy loop.
                let due = (started.elapsed().as_secs() / 5) as usize;
                if self.soak_navigations < due {
                    self.browser
                        .navigate(&format!("{}/dashboard", self.site.url))?;
                    for runtime in self.inactive_sessions.values_mut() {
                        runtime
                            .browser
                            .navigate(&format!("{}/dashboard", self.site.url))?;
                    }
                    self.soak_navigations += 1;
                }
                return Ok(None);
            }
        }
        anyhow::ensure!(
            self.site.submissions() == self.smoke_cases.len(),
            "Missing or duplicate registration submission"
        );
        let mut screenshot_bytes = 0;
        let mut restored = Vault::open(self.data_dir.join("vault.sqlite3"))?;
        restored.unlock(None)?;
        for case in &self.smoke_cases {
            let screenshot = crate::files::read_bounded(
                &self.data_dir.join(format!("smoke-{}.png", case.session)),
                8 * 1024 * 1024,
            )?;
            anyhow::ensure!(
                screenshot.starts_with(b"\x89PNG"),
                "Invalid native screenshot"
            );
            screenshot_bytes += screenshot.len();
            let download = crate::files::read_bounded(
                &self.data_dir.join(format!("download-{}.txt", case.session)),
                4096,
            )?;
            anyhow::ensure!(
                download == b"RustBrAuto controlled download\n",
                "Authorized download content changed"
            );
            let mut account = self
                .accounts
                .get(&format!("fixture-{}", case.session))?
                .context("Account was not stored")?;
            account.status = RegistrationStatus::Verified;
            account.history.push(AccountEvent {
                at: utc_ms() as i64,
                kind: AccountEventKind::EmailVerified,
            });
            account.history.push(AccountEvent {
                at: utc_ms() as i64,
                kind: AccountEventKind::LoginSucceeded,
            });
            self.accounts.save(&account)?;
            let credential = restored.reveal(&case.credential, &self.site.url)?;
            anyhow::ensure!(
                credential.password.expose_secret() == "Fixture-password-42!",
                "Persisted credential changed"
            );
            let workflow: Workflow = serde_json::from_value(
                self.db
                    .load("workflows", &case.workflow.id)?
                    .context("Workflow persistence failed")?,
            )?;
            workflow.validate()?;
        }
        self.resources();
        Ok(Some(
            json!({"passed":true,"elapsed_ms":self.smoke_started.elapsed().as_millis(),"sessions":self.smoke_cases.len(),"steps_completed":completed_steps,"registration_submissions":self.site.submissions(),"screenshot_bytes":screenshot_bytes,"credential_restart_check":true,"scoped_email_verification":true,"workflow_persistence":true,"app_and_browser_memory_bytes":self.ram,"peak_memory_bytes":self.smoke_peak_ram,"cpu_percent_one_core_units":self.cpu,"peak_cpu_percent_one_core_units":self.smoke_peak_cpu,"mean_cpu_percent_one_core_units":self.smoke_cpu_sum/self.smoke_sample_count.max(1) as f64,"resource_samples":self.smoke_sample_count,"process_count":self.process_count,"soak_seconds":self.soak_seconds,"soak_navigation_rounds":self.soak_navigations,"webview2":wry::webview_version().ok()}),
        ))
    }
}

fn drive_case(
    case: &mut Case,
    runner: &mut Runner,
    browser: &mut Browser,
    db: &Database,
    origin: &str,
    data: &Path,
) -> Result<()> {
    if !case.started && !browser.current()?.loading {
        let mut grants =
            crate::policy::GrantSet::new(format!("{}:{}", case.workflow.id, case.revision));
        grants.approve_secret_origin(origin)?;
        grants.approve_mailbox(&format!("fixture-{}", case.session))?;
        grants.approve_file(
            "screenshot",
            FilePurpose::Screenshot,
            data.join(format!("smoke-{}.png", case.session)),
        )?;
        grants.approve_file(
            "fixture-upload",
            FilePurpose::Upload,
            data.join("fixture-upload.png"),
        )?;
        grants.approve_file(
            "fixture-download",
            FilePurpose::Download,
            data.join(format!("download-{}.txt", case.session)),
        )?;
        runner.start(
            ValidatedWorkflow::new(case.workflow.clone())?,
            BTreeMap::new(),
            grants,
            browser,
            db,
        )?;
        browser.set_origins(Some(BTreeSet::from([origin.into()])))?;
        case.started = true;
    }
    if runner.approval_needed || runner.mail_review.is_some() {
        anyhow::ensure!(
            browser.current_origin()? == origin,
            "Smoke action escaped the controlled origin"
        );
        if runner.approval_needed {
            runner.approve(browser, true)?;
        }
        if runner.mail_review.is_some() {
            runner.review_mail(true, db)?;
        }
    }
    anyhow::ensure!(
        runner.manual_needed.is_none(),
        "Protected vault/mail action unexpectedly required a manual value"
    );
    anyhow::ensure!(
        !matches!(
            runner.engine.state(),
            EngineState::Failed | EngineState::RecoveryRequired | EngineState::Cancelled
        ),
        "Native integration failed in {}: {}",
        case.session,
        runner.engine.last_error().unwrap_or("adapter error")
    );
    Ok(())
}

fn fixture_workflow(origin: &str, session: &str, credential: &str) -> Workflow {
    let mut workflow = services::registration_fixture_workflow(origin);
    workflow.id = format!("native-fixture-{session}");
    workflow.permissions.files.extend([
        crate::workflow::FilePermissionRequest {
            id: "fixture-upload".into(),
            purpose: FilePurpose::Upload,
            suggested_name: "fixture-upload.png".into(),
        },
        crate::workflow::FilePermissionRequest {
            id: "fixture-download".into(),
            purpose: FilePurpose::Download,
            suggested_name: "fixture-result.txt".into(),
        },
    ]);
    let mut steps = Vec::new();
    for mut step in workflow.steps {
        if let Action::Fill {
            target: Target::Css { selector },
            value,
        } = &mut step.action
        {
            *value = match selector.as_str() {
                "#password" | "#login-password" => ValueSource::Secret {
                    vault_id: credential.into(),
                },
                "#verification-code" => ValueSource::Verification {
                    request_id: "registration".into(),
                },
                _ => ValueSource::Secret {
                    vault_id: format!("{credential}:email"),
                },
            };
        }
        if matches!(&step.action,Action::Click {target:Target::Css {selector}} if selector=="#register")
        {
            steps.push(Step::new(
                "begin-verification",
                Action::Email {
                    operation: MailOperation::Begin {
                        request_id: "registration".into(),
                        mailbox_id: format!("fixture-{session}"),
                        recipient_vault_id: credential.into(),
                        sender: "register@fixture.test".into(),
                        origin: origin.into(),
                        digits: Some(6),
                        confirmation_path: None,
                    },
                },
            ));
        }
        let wait = matches!(&step.action,Action::WaitElement {target:Target::Text {text,..},..} if text=="verification_sent");
        if matches!(&step.action,Action::Click {target:Target::Css {selector}} if selector=="#finish")
        {
            let css = |selector: &str| Target::Css {
                selector: selector.into(),
            };
            let assert = |id: &str, text: &str| Action::AssertText {
                target: css(id),
                text: text.into(),
                exact: true,
            };
            let controls = vec![
                Action::Upload {
                    target: css("#picture"),
                    file_request_id: "fixture-upload".into(),
                },
                assert("#upload-result", "File selected"),
                Action::WaitElement {
                    target: css("#hidden-probe"),
                    state: crate::workflow::ElementState::Attached {},
                },
                Action::WaitElement {
                    target: css("#hidden-probe"),
                    state: crate::workflow::ElementState::Hidden {},
                },
                Action::DoubleClick {
                    target: css("#double-control"),
                },
                assert("#double-result", "Double clicked"),
                Action::Hover {
                    target: css("#hover-control"),
                },
                assert("#hover-result", "Hovered"),
                Action::Select {
                    target: css("#choice"),
                    value: ValueSource::Literal {
                        value: "second".into(),
                    },
                },
                assert("#choice-result", "second"),
                Action::Check {
                    target: css("#accept"),
                    checked: true,
                },
                assert("#check-result", "Checked"),
                Action::Key {
                    target: Some(css("#key-probe")),
                    key: "Enter".into(),
                },
                assert("#key-result", "Enter received"),
                Action::NewTab {
                    name: "secondary".into(),
                    url: format!("{origin}/health"),
                },
                Action::AssertText {
                    target: css("body"),
                    text: "RustBrAuto test site".into(),
                    exact: true,
                },
                Action::SwitchTab {
                    name: "main".into(),
                },
                Action::SwitchTab {
                    name: "secondary".into(),
                },
                Action::CloseTab {},
            ];
            steps.extend(
                controls
                    .into_iter()
                    .enumerate()
                    .map(|(i, action)| Step::new(format!("native-control-{i}"), action)),
            );
        }
        if let Action::Fill { target, .. } = &mut step.action
            && matches!(target,Target::Css {selector} if selector=="#email")
        {
            *target = Target::Fallback {
                strategies: vec![
                    Target::Css {
                        selector: "#obsolete-email".into(),
                    },
                    Target::XPath {
                        expression: "//*[@id='email']".into(),
                    },
                ],
            };
        }
        steps.push(step);
        if wait {
            steps.push(Step::new(
                "wait-registration-email",
                Action::Email {
                    operation: MailOperation::Wait {
                        request_id: "registration".into(),
                    },
                },
            ));
            steps.push(Step::new(
                "retrieve-registration-code",
                Action::Email {
                    operation: MailOperation::RetrieveCode {
                        request_id: "registration".into(),
                    },
                },
            ));
        }
    }
    steps.push(Step::new(
        "download-result",
        Action::Download {
            url: format!("{origin}/download"),
            file_request_id: "fixture-download".into(),
        },
    ));
    workflow.steps = steps;
    workflow
}
