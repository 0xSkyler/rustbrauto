use crate::{
    browser::{Browser, BrowserEvent},
    database::Database,
    engine::{
        ActionFailure, ActionRequest, ActionResult, EffectOutcome, Engine, EngineState, WorkflowRef,
    },
    files::atomic_write,
    policy::{self, ApprovalToken, BrowserContext, Decision, GrantSet},
    vault::Vault,
    workflow::{Action, Condition, ElementState, FilePurpose, ValidatedWorkflow, ValueSource},
};
use anyhow::{Context, Result};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use secrecy::ExposeSecret;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

#[derive(Clone)]
pub struct LogEntry {
    pub time: u64,
    pub message: String,
    pub step: String,
    pub error: bool,
}
#[derive(Clone)]
enum Phase {
    Dom,
    Locate,
    MouseDown {
        point: [f64; 2],
        button: String,
        count: u32,
    },
    MouseUp,
    FirstClickUp {
        point: [f64; 2],
        button: String,
    },
    Protocol,
    Navigation {
        before: u64,
    },
    Wait {
        next: Instant,
    },
    Mask,
    Capture,
    UploadObject,
    UploadSet,
    Download,
    Mail,
}
struct Pending {
    request: ActionRequest,
    tab: u64,
    epoch: u64,
    phase: Phase,
    started: Instant,
}
type ScriptReply = (u64, std::result::Result<Vec<crate::workflow::Step>, String>);
pub struct Runner {
    pub engine: Engine,
    pub logs: VecDeque<LogEntry>,
    pub approval_needed: bool,
    pub manual_needed: Option<String>,
    pub manual_value: Zeroizing<String>,
    pub run_id: String,
    pub current_step: String,
    pub completed: usize,
    pending: Option<Pending>,
    grants: Option<GrantSet>,
    approval: Option<ApprovalToken>,
    script_sender: mpsc::SyncSender<ScriptReply>,
    script_receiver: mpsc::Receiver<ScriptReply>,
    cancel: Arc<AtomicBool>,
    pub last_state: EngineState,
    pub session_id: String,
    pub mail_job: Option<crate::mailflow::MailJob>,
    pub mail_review: Option<String>,
    mail_flows: crate::mailflow::MailFlows,
    pub protected_navigation: bool,
    single_step: bool,
}
impl Default for Runner {
    fn default() -> Self {
        let (script_sender, script_receiver) = mpsc::sync_channel(1);
        Self {
            engine: Engine::default(),
            logs: VecDeque::new(),
            approval_needed: false,
            manual_needed: None,
            manual_value: Zeroizing::new(String::new()),
            run_id: String::new(),
            current_step: String::new(),
            completed: 0,
            pending: None,
            grants: None,
            approval: None,
            script_sender,
            script_receiver,
            cancel: Arc::new(AtomicBool::new(false)),
            last_state: EngineState::Idle,
            session_id: "main".into(),
            mail_job: None,
            mail_review: None,
            mail_flows: crate::mailflow::MailFlows::default(),
            protected_navigation: false,
            single_step: false,
        }
    }
}
impl Runner {
    pub fn restore_run(
        &mut self,
        run_id: &str,
        checkpoint: crate::engine::EngineCheckpoint,
        calls: BTreeMap<WorkflowRef, ValidatedWorkflow>,
        grants: GrantSet,
        db: &Database,
    ) -> Result<()> {
        anyhow::ensure!(
            !self.active(),
            "Stop the current run before restoring a checkpoint"
        );
        self.engine = Engine::restore(checkpoint, calls)?;
        self.run_id = run_id.into();
        self.grants = Some(grants);
        self.pending = None;
        self.approval = None;
        self.approval_needed = false;
        self.manual_needed = None;
        self.manual_value.clear();
        self.mail_flows = crate::mailflow::MailFlows::default();
        self.mail_job = None;
        self.mail_review = None;
        self.completed = db
            .load("runs", run_id)?
            .and_then(|v| v["completed"].as_u64())
            .unwrap_or(0) as usize;
        self.current_step = self
            .engine
            .pending_action()
            .map(|a| a.step_id.clone())
            .unwrap_or_default();
        self.cancel = Arc::new(AtomicBool::new(false));
        self.log("Checkpoint restored; native grants re-reviewed and temporary secrets must be reacquired",false);
        self.persist(db)
    }
    pub fn resolve_recovery(&mut self, completed: bool, db: &Database) -> Result<()> {
        self.engine.recover_pending(completed)?;
        self.pending = None;
        self.approval = None;
        self.persist(db)
    }
    pub fn for_session(session_id: &str) -> Self {
        Self {
            session_id: session_id.into(),
            ..Self::default()
        }
    }
    fn mail_scope(&self, id: &str) -> crate::mailflow::RegistrationScope {
        crate::mailflow::RegistrationScope {
            session_id: self.session_id.clone(),
            run_id: self.run_id.clone(),
            request_id: id.into(),
        }
    }
    pub fn accept_mail(
        &mut self,
        job: crate::mailflow::MailJob,
        result: Result<crate::verification::VerificationDecision, String>,
        db: &Database,
    ) -> Result<()> {
        anyhow::ensure!(
            job.scope.run_id == self.run_id
                && job.scope.session_id == self.session_id
                && self
                    .pending
                    .as_ref()
                    .is_some_and(|p| p.request.attempt_id == job.attempt_id),
            "Stale mailbox reply discarded"
        );
        match result {
            Err(_) => self.fail_pending("mailbox_request_failed", EffectOutcome::NotStarted, db),
            Ok(decision) => match self.mail_flows.accept(&job, decision)? {
                None => {
                    self.pending.as_mut().unwrap().phase = Phase::Wait {
                        next: Instant::now() + Duration::from_secs(2),
                    };
                    Ok(())
                }
                Some(true) => self.finish(Ok(ActionResult::Done), db),
                Some(false) => {
                    self.engine.await_approval(job.attempt_id)?;
                    self.mail_review = Some(job.scope.request_id);
                    Ok(())
                }
            },
        }
    }
    pub fn review_mail(&mut self, approved: bool, db: &Database) -> Result<()> {
        let request_id = self
            .mail_review
            .take()
            .context("No mailbox verification awaiting review")?;
        let id = self
            .pending
            .as_ref()
            .context("No pending verification")?
            .request
            .attempt_id;
        if approved {
            let scope = self.mail_scope(&request_id);
            self.mail_flows.approve(&scope)?;
            self.engine.approval_resolved(id, true)?;
            self.finish(Ok(ActionResult::Done), db)
        } else {
            self.engine.approval_resolved(id, false)?;
            self.pending = None;
            self.mail_flows = crate::mailflow::MailFlows::default();
            self.persist(db)
        }
    }
    pub fn log(&mut self, message: &str, error: bool) {
        self.logs.push_back(LogEntry {
            time: crate::fixture::utc_ms(),
            message: message.chars().take(256).collect(),
            step: self.current_step.clone(),
            error,
        });
        while self.logs.len() > 1000 {
            self.logs.pop_front();
        }
    }
    pub fn active(&self) -> bool {
        matches!(
            self.engine.state(),
            EngineState::Running
                | EngineState::Waiting
                | EngineState::Paused
                | EngineState::AwaitingApproval
        )
    }
    pub fn start(
        &mut self,
        workflow: ValidatedWorkflow,
        calls: BTreeMap<WorkflowRef, ValidatedWorkflow>,
        grants: GrantSet,
        browser: &Browser,
        db: &Database,
    ) -> Result<()> {
        anyhow::ensure!(
            !self.active(),
            "Pause or cancel the current execution first"
        );
        self.engine.start(workflow, calls)?;
        self.mail_job = None;
        self.mail_review = None;
        self.mail_flows = crate::mailflow::MailFlows::default();
        self.protected_navigation = false;
        self.grants = Some(grants);
        self.pending = None;
        self.approval = None;
        self.approval_needed = false;
        self.manual_needed = None;
        self.manual_value.clear();
        self.completed = 0;
        self.cancel = Arc::new(AtomicBool::new(false));
        let mut nonce = [0u8; 8];
        getrandom::fill(&mut nonce).map_err(|_| anyhow::anyhow!("OS randomness unavailable"))?;
        self.run_id = format!(
            "run-{}-{}",
            crate::fixture::utc_ms(),
            u64::from_le_bytes(nonce)
        );
        self.log("Execution started", false);
        self.persist(db)?;
        let origins = self.grants.as_ref().context("Run permission missing")?;
        let _ = origins;
        let _ = browser;
        Ok(())
    }
    fn persist(&self, db: &Database) -> Result<()> {
        if self.run_id.is_empty() {
            return Ok(());
        }
        db.save(
            "checkpoints",
            &self.run_id,
            &serde_json::to_value(self.engine.checkpoint())?,
        )?;
        db.save("runs",&self.run_id,&json!({"state":format!("{:?}",self.engine.state()),"updated_at":crate::fixture::utc_ms(),"completed":self.completed,"step":self.current_step}))?;
        Ok(())
    }
    fn context(&self, browser: &Browser) -> Result<BrowserContext> {
        let tab = browser.current()?;
        Ok(BrowserContext::top_level(
            tab.id,
            tab.epoch.load(Ordering::SeqCst),
            &browser.current_url()?,
            self.grants
                .as_ref()
                .context("Missing permission grants")?
                .revision(),
        )?)
    }
    pub fn approve(&mut self, browser: &Browser, approved: bool) -> Result<()> {
        let pending = self.pending.as_ref().context("No pending action")?;
        if !approved {
            self.engine
                .approval_resolved(pending.request.attempt_id, false)?;
            self.pending = None;
            self.approval_needed = false;
            return Ok(());
        }
        browser.check_context(pending.tab, pending.epoch)?;
        self.approval = Some(ApprovalToken::issue(
            &pending.request.action,
            &self.context(browser)?,
        )?);
        self.engine
            .approval_resolved(pending.request.attempt_id, true)?;
        if let Some(pending) = self.pending.as_mut() {
            pending.started = Instant::now();
        }
        self.approval_needed = false;
        Ok(())
    }
    pub fn supply_manual(&mut self) {
        self.manual_needed = None;
        if let Some(p) = self.pending.as_mut() {
            p.phase = Phase::Wait {
                next: Instant::now(),
            };
            p.started = Instant::now();
        }
    }
    pub fn pause(&mut self, browser: &Browser) {
        self.engine.pause();
        let _ = browser.set_origins(None);
        self.log(
            "Pause requested; a dispatched action may still finish",
            false,
        );
    }
    pub fn resume(&mut self, browser: &Browser) -> Result<()> {
        self.engine.resume()?;
        browser.set_origins(Some(
            self.grants
                .as_ref()
                .context("Run permissions are missing")?
                .origins(),
        ))?;
        self.log("Execution resumed", false);
        Ok(())
    }
    pub fn repair_target(&mut self, target: crate::workflow::Target, db: &Database) -> Result<()> {
        self.engine.repair_target(target)?;
        self.log("Paused action target repaired through native review", false);
        self.persist(db)
    }
    pub fn step_once(&mut self, browser: &Browser) -> Result<()> {
        if self.engine.state() == EngineState::Paused {
            self.resume(browser)?;
        }
        anyhow::ensure!(self.active(), "Start a workflow before stepping");
        self.single_step = true;
        Ok(())
    }
    pub fn cancel(&mut self, browser: &Browser) {
        self.cancel.store(true, Ordering::SeqCst);
        self.mail_job = None;
        self.mail_review = None;
        self.mail_flows = crate::mailflow::MailFlows::default();
        self.engine.cancel();
        self.pending = None;
        self.manual_value.clear();
        self.manual_needed = None;
        self.approval_needed = false;
        let _ = browser.stop();
        let _ = browser.unmask();
        browser.revoke_download();
        let _ = browser.set_origins(None);
        self.log(
            "Execution cancelled; interrupted writes require review",
            false,
        );
    }
    pub fn shutdown(&mut self, browser: &Browser, db: &Database) -> Result<()> {
        if self.active() {
            self.cancel(browser);
        }
        self.persist(db)
    }
    fn finish(
        &mut self,
        result: std::result::Result<ActionResult, ActionFailure>,
        db: &Database,
    ) -> Result<()> {
        let pending = self
            .pending
            .take()
            .context("No pending action completion")?;
        let success = result.is_ok();
        let code = result.as_ref().err().map(|e| e.code.clone());
        self.engine
            .complete_action(pending.request.attempt_id, result)?;
        if self.single_step && self.engine.state() == EngineState::Running {
            self.engine.pause();
            self.single_step = false;
        }
        self.approval = None;
        self.approval_needed = false;
        self.manual_value.clear();
        self.manual_needed = None;
        if success {
            self.completed += 1;
            self.log("Step completed", false);
        } else {
            self.log(code.as_deref().unwrap_or("action_failed"), true);
        }
        db.append_journal(&self.run_id,&json!({"attempt":pending.request.attempt_id,"step":pending.request.step_id,"success":success,"code":code,"time":crate::fixture::utc_ms()}))?;
        self.persist(db)
    }
    fn fail_pending(&mut self, code: &str, outcome: EffectOutcome, db: &Database) -> Result<()> {
        self.finish(
            Err(ActionFailure {
                code: code.to_owned(),
                outcome,
            }),
            db,
        )
    }
    pub fn tick(&mut self, browser: &mut Browser, db: &Database, vault: &mut Vault) -> Result<()> {
        if let Ok((id, result)) = self.script_receiver.try_recv()
            && self
                .pending
                .as_ref()
                .is_some_and(|p| p.request.attempt_id == id)
        {
            match result {
                Ok(steps) => self.finish(Ok(ActionResult::Planned(steps)), db)?,
                Err(_) => self.fail_pending("script_failed", EffectOutcome::NotStarted, db)?,
            }
        }
        if self.active()
            && let Some(pending) = &self.pending
        {
            if pending.started.elapsed()
                > Duration::from_millis(u64::from(pending.request.timeout_ms))
                && !self.approval_needed
                && self.manual_needed.is_none()
                && self.mail_review.is_none()
            {
                if matches!(pending.request.action, Action::Screenshot { .. }) {
                    let _ = browser.stop();
                    let _ = browser.unmask();
                }
                let outcome = if pending.request.action.is_read_only() {
                    EffectOutcome::NotStarted
                } else {
                    EffectOutcome::Unknown
                };
                self.fail_pending("action_timeout", outcome, db)?;
                return Ok(());
            }
            if let Phase::Wait { next } = pending.phase
                && Instant::now() >= next
            {
                self.dispatch(browser, db, vault)?;
            } else if self.engine.state() == EngineState::Waiting
                && !self.approval_needed
                && self.manual_needed.is_none()
                && self.approval.is_some()
            {
                self.dispatch(browser, db, vault)?;
            }
        }
        if self.pending.is_none() && self.engine.state() == EngineState::Running {
            if let Some(request) = self.engine.next_action(Instant::now())? {
                self.current_step = request.step_id.clone();
                let tab = browser.current()?;
                self.pending = Some(Pending {
                    request,
                    tab: tab.id,
                    epoch: tab.epoch.load(Ordering::SeqCst),
                    phase: Phase::Dom,
                    started: Instant::now(),
                });
                self.persist(db)?;
                self.dispatch(browser, db, vault)?;
            } else {
                self.persist(db)?;
            }
        }
        if self.engine.state() != self.last_state {
            self.last_state = self.engine.state();
            self.persist(db)?;
            if matches!(
                self.last_state,
                EngineState::Succeeded
                    | EngineState::Failed
                    | EngineState::Cancelled
                    | EngineState::RecoveryRequired
            ) {
                browser.set_origins(None)?;
                self.log(
                    &format!("Execution {:?}", self.last_state),
                    self.last_state != EngineState::Succeeded,
                );
            }
        }
        Ok(())
    }
    fn value(
        &mut self,
        source: &ValueSource,
        browser: &Browser,
        vault: &mut Vault,
    ) -> Result<Option<(Zeroizing<String>, bool)>> {
        Ok(match source {
            ValueSource::Verification { request_id } => {
                let scope = self.mail_scope(request_id);
                Some((
                    self.mail_flows
                        .consume(&scope, &browser.current_url()?, false)?,
                    true,
                ))
            }
            ValueSource::Literal { value } => Some((Zeroizing::new(value.clone()), false)),
            ValueSource::Variable { name } => {
                let value = self
                    .engine
                    .variables()
                    .get(name)
                    .context("Workflow variable missing")?;
                Some((
                    Zeroizing::new(
                        value
                            .as_str()
                            .map(str::to_owned)
                            .unwrap_or_else(|| value.to_string()),
                    ),
                    false,
                ))
            }
            ValueSource::Secret { vault_id } => {
                let (id, field) = vault_id.split_once(':').unwrap_or((vault_id, "password"));
                let generation = vault.generation();
                let tab = browser.current()?.id;
                let epoch = browser.current()?.epoch.load(Ordering::SeqCst);
                let credentials = vault.reveal(id, &browser.current_origin()?)?;
                browser.check_context(tab, epoch)?;
                anyhow::ensure!(generation == vault.generation(), "Vault lock state changed");
                let secret = match field {
                    "password" => &credentials.password,
                    "username" => &credentials.username,
                    "email" => &credentials.email,
                    _ => anyhow::bail!("Unsupported credential field"),
                };
                Some((Zeroizing::new(secret.expose_secret().to_owned()), true))
            }
            ValueSource::Manual {
                input_id,
                sensitive,
            } => {
                if self.manual_value.is_empty() {
                    self.manual_needed = Some(input_id.clone());
                    None
                } else {
                    Some((Zeroizing::new(self.manual_value.to_string()), *sensitive))
                }
            }
        })
    }
    fn dispatch(&mut self, browser: &mut Browser, db: &Database, vault: &mut Vault) -> Result<()> {
        let request = self
            .pending
            .as_ref()
            .context("Pending action missing")?
            .request
            .clone();
        if let Action::Fill {
            value: ValueSource::Manual { input_id, .. },
            ..
        }
        | Action::Select {
            value: ValueSource::Manual { input_id, .. },
            ..
        } = &request.action
            && self.manual_value.is_empty()
        {
            self.manual_needed = Some(input_id.clone());
            return Ok(());
        }
        let context = self.context(browser)?;
        let grants = self.grants.as_ref().context("Permission grants missing")?;
        match policy::authorize(&request.action, &context, grants, self.approval.as_ref()) {
            Decision::Denied { reason } => {
                self.fail_pending(reason, EffectOutcome::NotStarted, db)?;
                return Ok(());
            }
            Decision::NeedsApproval { .. } => {
                self.engine.await_approval(request.attempt_id)?;
                self.approval_needed = true;
                return Ok(());
            }
            Decision::Allowed => {}
        }
        self.approval = None;
        let origin = browser.current_origin()?;
        let mut arg = json!({"origin":origin});
        let mut phase = Phase::Dom;
        match &request.action {
            Action::Email { operation } => {
                use crate::mailflow::MailOperation;
                match operation {
                    MailOperation::Begin {
                        request_id,
                        recipient_vault_id,
                        ..
                    } => {
                        let credentials = vault.reveal(recipient_vault_id, &origin)?;
                        let scope = self.mail_scope(request_id);
                        self.mail_flows.begin(
                            scope,
                            operation,
                            credentials.email.expose_secret(),
                            crate::fixture::utc_ms(),
                        )?;
                        self.finish(Ok(ActionResult::Done), db)?;
                        return Ok(());
                    }
                    MailOperation::Wait { request_id } => {
                        let scope = self.mail_scope(request_id);
                        self.mail_job = Some(self.mail_flows.job(&scope, request.attempt_id)?);
                        phase = Phase::Mail;
                    }
                    MailOperation::RetrieveCode { request_id } => {
                        self.mail_flows.ready_code(&self.mail_scope(request_id))?;
                        self.finish(Ok(ActionResult::Done), db)?;
                        return Ok(());
                    }
                    MailOperation::ConfirmLink { request_id } => {
                        let scope = self.mail_scope(request_id);
                        let link =
                            self.mail_flows
                                .consume(&scope, &browser.current_url()?, true)?;
                        let before = browser.current()?.epoch.load(Ordering::SeqCst);
                        self.protected_navigation = true;
                        browser.navigate(&link)?;
                        phase = Phase::Navigation { before };
                    }
                }
            }
            Action::Navigate { url } => {
                self.protected_navigation = false;
                let before = browser.current()?.epoch.load(Ordering::SeqCst);
                browser.navigate(url)?;
                phase = Phase::Navigation { before };
            }
            Action::NewTab { name, url } => {
                browser.open(name, url)?;
                let pending = self.pending.as_mut().unwrap();
                pending.tab = browser.current()?.id;
                pending.epoch = browser.current()?.epoch.load(Ordering::SeqCst);
                phase = Phase::Navigation { before: 0 };
            }
            Action::CloseTab {} => {
                browser.close()?;
                self.finish(Ok(ActionResult::Done), db)?;
                return Ok(());
            }
            Action::SwitchTab { name } => {
                browser.switch(name)?;
                self.finish(Ok(ActionResult::Done), db)?;
                return Ok(());
            }
            Action::Click { target }
            | Action::DoubleClick { target }
            | Action::RightClick { target }
            | Action::Hover { target } => {
                arg["op"] = "locate".into();
                arg["target"] = serde_json::to_value(target)?;
                browser.dom(request.attempt_id, arg)?;
                phase = Phase::Locate;
            }
            Action::Scroll { x, y } => {
                arg["op"] = "scroll".into();
                arg["x"] = (*x).into();
                arg["y"] = (*y).into();
                browser.dom(request.attempt_id, arg)?;
            }
            Action::Fill { target, value } | Action::Select { target, value } => {
                let Some((text, protected)) = self.value(value, browser, vault)? else {
                    return Ok(());
                };
                arg["op"] = if matches!(request.action, Action::Fill { .. }) {
                    "fill"
                } else {
                    "select"
                }
                .into();
                arg["target"] = serde_json::to_value(target)?;
                arg["value"] = text.to_string().into();
                arg["protected"] = protected.into();
                browser.dom(request.attempt_id, arg)?;
            }
            Action::Check { target, checked } => {
                arg["op"] = "check".into();
                arg["target"] = serde_json::to_value(target)?;
                arg["checked"] = (*checked).into();
                browser.dom(request.attempt_id, arg)?;
            }
            Action::Key { target, key } => {
                if let Some(target) = target {
                    arg["op"] = "focus".into();
                    arg["target"] = serde_json::to_value(target)?;
                    browser.dom(request.attempt_id, arg)?;
                    phase = Phase::Locate;
                } else {
                    browser.protocol(
                        request.attempt_id,
                        "Input.dispatchKeyEvent",
                        key_event(key, "keyDown")?,
                    )?;
                    phase = Phase::MouseUp;
                }
            }
            Action::WaitElement { target, state } => {
                arg["op"] = "wait".into();
                arg["target"] = serde_json::to_value(target)?;
                arg["state"] = match state {
                    ElementState::Attached {} => "attached",
                    ElementState::Visible {} => "visible",
                    ElementState::Hidden {} => "hidden",
                    ElementState::Absent {} => "absent",
                }
                .into();
                browser.dom(request.attempt_id, arg)?;
            }
            Action::WaitNavigation { expected_url } => {
                arg["op"] = "ready".into();
                if let Some(url) = expected_url {
                    arg["expected_url"] = url.clone().into();
                }
                browser.dom(request.attempt_id, arg)?;
            }
            Action::AssertText {
                target,
                text,
                exact,
            } => {
                arg["op"] = "assert".into();
                arg["target"] = serde_json::to_value(target)?;
                arg["text"] = text.clone().into();
                arg["exact"] = (*exact).into();
                browser.dom(request.attempt_id, arg)?;
            }
            Action::Extract { target, .. } => {
                arg["op"] = "extract".into();
                arg["target"] = serde_json::to_value(target)?;
                browser.dom(request.attempt_id, arg)?;
            }
            Action::Branch { condition, .. } => {
                match condition {
                    Condition::ElementExists { target } => {
                        arg["op"] = "exists".into();
                        arg["target"] = serde_json::to_value(target)?;
                    }
                    Condition::TextContains { target, text } => {
                        arg["op"] = "contains".into();
                        arg["target"] = serde_json::to_value(target)?;
                        arg["text"] = text.clone().into();
                    }
                    _ => anyhow::bail!("Engine emitted a non-DOM branch"),
                };
                browser.dom(request.attempt_id, arg)?;
            }
            Action::Screenshot { .. } => {
                arg["op"] = "mask".into();
                browser.dom(request.attempt_id, arg)?;
                phase = Phase::Mask;
            }
            Action::SaveResult {
                variable,
                file_request_id,
            } => {
                let path = self
                    .grants
                    .as_ref()
                    .and_then(|g| g.file(file_request_id, FilePurpose::SaveResult))
                    .context("Output file was not granted")?;
                atomic_write(
                    path,
                    &serde_json::to_vec_pretty(
                        self.engine
                            .variables()
                            .get(variable)
                            .context("Result variable missing")?,
                    )?,
                )?;
                self.finish(Ok(ActionResult::Artifact(file_request_id.clone())), db)?;
                return Ok(());
            }
            Action::Upload {
                target,
                file_request_id,
            } => {
                let _ = self
                    .grants
                    .as_ref()
                    .and_then(|g| g.file(file_request_id, FilePurpose::Upload))
                    .context("Upload file was not granted")?;
                arg["op"] = "upload-object".into();
                arg["target"] = serde_json::to_value(target)?;
                let expression = format!(
                    "({})({})",
                    include_str!("dom_adapter.js"),
                    serde_json::to_string(&arg)?
                );
                browser.protocol(request.attempt_id,"Runtime.evaluate",json!({"expression":expression,"returnByValue":false,"objectGroup":"rustbrauto-upload"}))?;
                phase = Phase::UploadObject;
            }
            Action::Download {
                url,
                file_request_id,
            } => {
                let path = self
                    .grants
                    .as_ref()
                    .and_then(|g| g.file(file_request_id, FilePurpose::Download))
                    .context("Download file was not granted")?;
                browser.grant_download(path.to_path_buf(), url)?;
                browser.navigate(url)?;
                phase = Phase::Download;
            }
            Action::Script { source } => {
                let source = source.clone();
                let variables = self.engine.variables().clone();
                let sender = self.script_sender.clone();
                let cancel = self.cancel.clone();
                let id = request.attempt_id;
                std::thread::spawn(move || {
                    let result = crate::scripting::plan(&source, &variables, cancel)
                        .map_err(|_| "script_failed".to_owned());
                    let _ = sender.send((id, result));
                });
                phase = Phase::Protocol;
            }
            _ => anyhow::bail!("Engine emitted an internal action"),
        }
        self.approval = None;
        if let Some(pending) = self.pending.as_mut() {
            pending.phase = phase;
        }
        Ok(())
    }
    pub fn event(&mut self, event: &BrowserEvent, browser: &Browser, db: &Database) -> Result<()> {
        if self.pending.is_none() {
            return Ok(());
        }
        if matches!(event, BrowserEvent::Overflow | BrowserEvent::Crashed { .. }) {
            self.fail_pending("browser_interrupted", EffectOutcome::Unknown, db)?;
            return Ok(());
        }
        if matches!(event, BrowserEvent::Blocked) {
            self.fail_pending("unexpected_navigation_blocked", EffectOutcome::Unknown, db)?;
            return Ok(());
        }
        let pending = self.pending.as_ref().unwrap();
        let request = pending.request.clone();
        let phase = pending.phase.clone();
        match event {
            BrowserEvent::Navigation {
                tab,
                epoch,
                finished: true,
                ..
            } if *tab == pending.tab => {
                if matches!(phase,Phase::Navigation{before} if *epoch>=before) {
                    self.finish(Ok(ActionResult::Done), db)?;
                }
            }
            BrowserEvent::Download {
                tab,
                url,
                path,
                success,
            } if matches!(phase, Phase::Download)
                && *tab == pending.tab
                && matches!(&request.action,Action::Download{url:expected,..} if crate::browser::browser_url(expected).ok()==crate::browser::browser_url(url).ok()) =>
            {
                if *success {
                    let file_request_id = match &request.action {
                        Action::Download {
                            file_request_id, ..
                        } => file_request_id,
                        _ => unreachable!(),
                    };
                    let expected = self
                        .grants
                        .as_ref()
                        .and_then(|g| g.file(file_request_id, FilePurpose::Download))
                        .context("Download grant missing")?;
                    anyhow::ensure!(
                        path.as_deref()
                            .is_some_and(|actual| policy::same_selected_file(actual, expected)),
                        "Download completed at an unexpected path"
                    );
                    self.finish(Ok(ActionResult::Done), db)?;
                } else {
                    self.fail_pending("download_failed", EffectOutcome::Completed, db)?;
                }
            }
            BrowserEvent::Evaluation {
                tab,
                epoch,
                request: id,
                result,
            } if *tab == pending.tab && *id == request.attempt_id => {
                if *epoch != pending.epoch || browser.check_context(*tab, *epoch).is_err() {
                    if request.action.is_read_only()
                        && browser.current().is_ok_and(|t| t.id == pending.tab)
                    {
                        let epoch = browser.current()?.epoch.load(Ordering::SeqCst);
                        let pending = self.pending.as_mut().unwrap();
                        pending.epoch = epoch;
                        pending.phase = Phase::Wait {
                            next: Instant::now() + Duration::from_millis(150),
                        };
                        return Ok(());
                    }
                    self.fail_pending(
                        "document_changed_during_action",
                        EffectOutcome::Unknown,
                        db,
                    )?;
                    return Ok(());
                }
                let ok = result.get("ok").and_then(Value::as_bool) == Some(true);
                if !ok {
                    if matches!(
                        request.action,
                        Action::WaitElement { .. } | Action::WaitNavigation { .. }
                    ) && result.get("error").is_none()
                    {
                        self.pending.as_mut().unwrap().phase = Phase::Wait {
                            next: Instant::now() + Duration::from_millis(150),
                        };
                        return Ok(());
                    }
                    let code = result
                        .get("error")
                        .and_then(Value::as_str)
                        .unwrap_or("dom_action_failed");
                    let before_effect = matches!(
                        code,
                        "target_missing"
                            | "ambiguous_target"
                            | "secure_input_required"
                            | "element_disabled"
                            | "unsupported_input"
                            | "origin_changed"
                            | "not_select"
                            | "option_missing"
                            | "not_checkbox"
                            | "element_obscured"
                            | "security_challenge"
                    );
                    let outcome = if before_effect || request.action.is_read_only() {
                        EffectOutcome::NotStarted
                    } else {
                        EffectOutcome::Unknown
                    };
                    self.fail_pending(code, outcome, db)?;
                    return Ok(());
                }
                match phase {
                    Phase::Locate => {
                        browser.check_context(pending.tab, pending.epoch)?;
                        if let Action::Key { key, .. } = &request.action {
                            browser.protocol(
                                request.attempt_id,
                                "Input.dispatchKeyEvent",
                                key_event(key, "keyDown")?,
                            )?;
                            self.pending.as_mut().unwrap().phase = Phase::MouseUp;
                        } else {
                            let x = result
                                .get("x")
                                .and_then(Value::as_f64)
                                .context("Target has no location")?;
                            let y = result
                                .get("y")
                                .and_then(Value::as_f64)
                                .context("Target has no location")?;
                            let hover = matches!(request.action, Action::Hover { .. });
                            let button = if matches!(request.action, Action::RightClick { .. }) {
                                "right"
                            } else {
                                "left"
                            };
                            let count = 1;
                            browser.protocol(request.attempt_id,"Input.dispatchMouseEvent",json!({"type":if hover{"mouseMoved"}else{"mousePressed"},"x":x,"y":y,"button":if hover{"none"}else{button},"clickCount":if hover{0}else{count}}))?;
                            self.pending.as_mut().unwrap().phase = if hover {
                                Phase::Protocol
                            } else {
                                Phase::MouseDown {
                                    point: [x, y],
                                    button: button.to_owned(),
                                    count,
                                }
                            };
                        }
                    }
                    Phase::Mask => {
                        browser.protocol(
                            request.attempt_id,
                            "Page.captureScreenshot",
                            json!({"format":"png","captureBeyondViewport":false,"fromSurface":true}),
                        )?;
                        self.pending.as_mut().unwrap().phase = Phase::Capture;
                    }
                    _ => {
                        if let Action::WaitNavigation {
                            expected_url: Some(expected),
                        } = &request.action
                            && result.get("url").and_then(Value::as_str) != Some(expected.as_str())
                        {
                            self.pending.as_mut().unwrap().phase = Phase::Wait {
                                next: Instant::now() + Duration::from_millis(150),
                            };
                            return Ok(());
                        }
                        let result = if matches!(request.action, Action::Extract { .. }) {
                            ActionResult::Value(result.get("value").cloned().unwrap_or(Value::Null))
                        } else if matches!(request.action, Action::Branch { .. }) {
                            ActionResult::Predicate(
                                result
                                    .get("predicate")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(false),
                            )
                        } else {
                            ActionResult::Done
                        };
                        self.finish(Ok(result), db)?;
                    }
                }
            }
            BrowserEvent::Protocol {
                tab,
                request: id,
                result,
                ..
            } if *tab == pending.tab && *id == request.attempt_id => {
                let result = match result {
                    Ok(result) => result,
                    Err(_) => {
                        if matches!(request.action, Action::Screenshot { .. }) {
                            let _ = browser.unmask();
                        }
                        self.fail_pending("browser_protocol_failed", EffectOutcome::Unknown, db)?;
                        return Ok(());
                    }
                };
                match phase {
                    Phase::MouseDown {
                        point,
                        button,
                        count,
                    } => {
                        browser.protocol(request.attempt_id,"Input.dispatchMouseEvent",json!({"type":"mouseReleased","x":point[0],"y":point[1],"button":button,"clickCount":count}))?;
                        self.pending.as_mut().unwrap().phase =
                            if count == 1 && matches!(request.action, Action::DoubleClick { .. }) {
                                Phase::FirstClickUp { point, button }
                            } else {
                                Phase::MouseUp
                            };
                    }
                    Phase::FirstClickUp { point, button } => {
                        browser.check_context(pending.tab, pending.epoch)?;
                        browser.protocol(request.attempt_id,"Input.dispatchMouseEvent",json!({"type":"mousePressed","x":point[0],"y":point[1],"button":button,"clickCount":2}))?;
                        self.pending.as_mut().unwrap().phase = Phase::MouseDown {
                            point,
                            button,
                            count: 2,
                        };
                    }
                    Phase::MouseUp => {
                        if let Action::Key { key, .. } = &request.action {
                            browser.protocol(
                                request.attempt_id,
                                "Input.dispatchKeyEvent",
                                key_event(key, "keyUp")?,
                            )?;
                            self.pending.as_mut().unwrap().phase = Phase::Protocol;
                        } else {
                            self.finish(Ok(ActionResult::Done), db)?;
                        }
                    }
                    Phase::Capture => {
                        browser.unmask()?;
                        let file_request_id = match &request.action {
                            Action::Screenshot { file_request_id } => file_request_id,
                            _ => anyhow::bail!("Screenshot request mismatch"),
                        };
                        let path = self
                            .grants
                            .as_ref()
                            .and_then(|g| g.file(file_request_id, FilePurpose::Screenshot))
                            .context("Screenshot path was not granted")?;
                        let png = STANDARD.decode(
                            result
                                .get("data")
                                .and_then(Value::as_str)
                                .context("Screenshot missing")?,
                        )?;
                        anyhow::ensure!(
                            png.starts_with(b"\x89PNG\r\n\x1a\n"),
                            "Invalid screenshot bytes"
                        );
                        atomic_write(path, &png)?;
                        self.finish(Ok(ActionResult::Artifact(file_request_id.clone())), db)?;
                    }
                    Phase::UploadObject => {
                        browser.check_context(pending.tab, pending.epoch)?;
                        let object = result
                            .pointer("/result/objectId")
                            .and_then(Value::as_str)
                            .context("File input was not found")?;
                        let file_request_id = match &request.action {
                            Action::Upload {
                                file_request_id, ..
                            } => file_request_id,
                            _ => anyhow::bail!("Upload request mismatch"),
                        };
                        let path = self
                            .grants
                            .as_ref()
                            .and_then(|g| g.file(file_request_id, FilePurpose::Upload))
                            .context("Upload file not granted")?;
                        browser.protocol(
                            request.attempt_id,
                            "DOM.setFileInputFiles",
                            json!({"objectId":object,"files":[path.to_string_lossy()]}),
                        )?;
                        self.pending.as_mut().unwrap().phase = Phase::UploadSet;
                    }
                    Phase::UploadSet => {
                        browser.protocol(
                            0,
                            "Runtime.releaseObjectGroup",
                            json!({"objectGroup":"rustbrauto-upload"}),
                        )?;
                        self.finish(Ok(ActionResult::Done), db)?;
                    }
                    _ => {
                        self.finish(Ok(ActionResult::Done), db)?;
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
}

fn key_event(key: &str, kind: &str) -> Result<Value> {
    let parts: Vec<_> = key.split('+').collect();
    let last = *parts.last().context("Keyboard key missing")?;
    let mut modifiers = 0;
    for part in &parts[..parts.len() - 1] {
        modifiers |= match *part {
            "Alt" => 1,
            "Ctrl" | "Control" => 2,
            "Shift" => 8,
            _ => anyhow::bail!("Unsupported key modifier"),
        };
    }
    let code = match last {
        "Enter" => 13,
        "Tab" => 9,
        "Escape" => 27,
        "Backspace" => 8,
        "Delete" => 46,
        "ArrowLeft" => 37,
        "ArrowUp" => 38,
        "ArrowRight" => 39,
        "ArrowDown" => 40,
        "Home" => 36,
        "End" => 35,
        "PageUp" => 33,
        "PageDown" => 34,
        "Space" => 32,
        _ if last.len() == 1 => last.as_bytes()[0].to_ascii_uppercase() as u32,
        _ => anyhow::bail!("Unsupported keyboard key"),
    };
    Ok(
        json!({"type":kind,"key":if last=="Space"{" "}else{last},"windowsVirtualKeyCode":code,"nativeVirtualKeyCode":code,"modifiers":modifiers}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keyboard_shortcuts_use_explicit_supported_modifiers() {
        assert_eq!(key_event("Ctrl+A", "keyDown").unwrap()["modifiers"], 2);
        assert!(key_event("Meta+L", "keyDown").is_err());
        assert!(key_event("Unknown", "keyDown").is_err());
    }
}
