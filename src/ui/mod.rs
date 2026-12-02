mod builder;
mod code_editor;
mod data_view;
mod mailflows;
mod multi;
mod services;
mod smoke;
mod workspace;

use crate::{
    accounts::AccountStore,
    browser::{Browser, BrowserEvent},
    database::Database,
    engine::{EngineState, WorkflowRef},
    fixture::{TestSite, utc_ms},
    recorder::{Recorded, Recorder},
    runner::Runner,
    scheduler::Scheduler,
    vault::Vault,
    workflow::{
        Action, Limits, Permissions, Step, Target, ValidatedWorkflow, Workflow, parse_workflow,
    },
};
use anyhow::{Context, Result};
use eframe::egui::{self, Color32, RichText};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Dashboard,
    Browser,
    Builder,
    Recorder,
    Commands,
    Ai,
    Email,
    Vault,
    Accounts,
    Scheduler,
    History,
    Logs,
    Settings,
    Sessions,
    Data,
}
impl Section {
    fn name(self) -> &'static str {
        match self {
            Self::Dashboard => "Home",
            Self::Browser => "Browser",
            Self::Builder => "Workflows",
            Self::Recorder => "Record",
            Self::Commands => "Scripts",
            Self::Ai => "AI assistant",
            Self::Email => "Email",
            Self::Vault => "Passwords",
            Self::Accounts => "Accounts",
            Self::Scheduler => "Schedules",
            Self::History => "Results",
            Self::Logs => "Logs",
            Self::Settings => "Settings",
            Self::Sessions => "Browser sessions",
            Self::Data => "Data",
        }
    }
    const ALL: [Self; 15] = [
        Self::Dashboard,
        Self::Sessions,
        Self::Browser,
        Self::Builder,
        Self::Recorder,
        Self::Commands,
        Self::Ai,
        Self::Email,
        Self::Vault,
        Self::Accounts,
        Self::Scheduler,
        Self::Data,
        Self::History,
        Self::Logs,
        Self::Settings,
    ];
}

pub struct LaunchOptions {
    pub data_dir: PathBuf,
    pub smoke: bool,
    pub report: Option<PathBuf>,
    pub soak_seconds: u64,
    pub smoke_sessions: usize,
}
pub fn native_options() -> eframe::NativeOptions {
    let mut options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    if let eframe::egui_wgpu::WgpuSetup::CreateNew(setup) = &mut options.wgpu_options.wgpu_setup {
        setup.instance_descriptor.backends = wgpu::Backends::DX12;
        setup.power_preference = wgpu::PowerPreference::LowPower;
    }
    options
}
pub struct App {
    browser: Browser,
    db: Database,
    vault: Option<Vault>,
    accounts: AccountStore,
    site: TestSite,
    section: Section,
    workflow: Workflow,
    workflows: Vec<Workflow>,
    revision: i64,
    selected: Option<usize>,
    undo: Vec<Workflow>,
    redo: Vec<Workflow>,
    node_json: String,
    library_filter: String,
    canvas_zoom: f32,
    canvas_editor: bool,
    confirm_new_recording: bool,
    confirm_new_workflow: bool,
    canvas_pan: egui::Vec2,
    dragged_action: Option<usize>,
    link_from: Option<usize>,
    paste_requested: bool,
    runner: Runner,
    recorder: Recorder,
    address: String,
    find: String,
    zoom: f64,
    inspect: String,
    status: String,
    status_error: bool,
    review_run: bool,
    grant_secrets: bool,
    dark: bool,
    data_dir: PathBuf,
    profile: String,
    new_profile: String,
    bookmarks: Vec<String>,
    history: Vec<String>,
    service: services::ServiceState,
    worker_sender: mpsc::SyncSender<services::WorkerReply>,
    worker_receiver: mpsc::Receiver<services::WorkerReply>,
    busy: Option<String>,
    worker_cancel: Arc<AtomicBool>,
    scheduler: Scheduler,
    schedule_interval: u64,
    schedule_delay: u64,
    schedule_priority: i16,
    schedule_specs: Vec<crate::scheduler::ScheduleSpec>,
    schedule_review: Option<crate::scheduler::ClaimedOccurrence>,
    running_occurrence: Option<crate::scheduler::OccurrenceKey>,
    system: sysinfo::System,
    last_resource: Instant,
    ram: u64,
    cpu: f32,
    process_count: usize,
    smoke: bool,
    smoke_started: Instant,
    smoke_report: Option<PathBuf>,
    smoke_finished: bool,
    smoke_cases: Vec<smoke::Case>,
    smoke_peak_ram: u64,
    smoke_peak_cpu: f32,
    smoke_sample_count: u64,
    smoke_cpu_sum: f64,
    soak_seconds: u64,
    soak_started: Option<Instant>,
    soak_navigations: usize,
    active_session: String,
    session_configs: Vec<crate::sessions::SessionConfig>,
    session_limits: crate::sessions::SessionLimits,
    inactive_sessions: BTreeMap<String, multi::SessionRuntime>,
    dataset: Option<crate::data::Dataset>,
    data_row: usize,
    restore_run_id: Option<String>,
    popup_urls: Vec<Zeroizing<String>>,
    pick_pending: bool,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, options: LaunchOptions) -> Result<Self> {
        std::fs::create_dir_all(&options.data_dir)?;
        let db = Database::open(options.data_dir.join("state.sqlite3"))?;
        let vault = Vault::open(options.data_dir.join("vault.sqlite3"))?;
        let accounts = AccountStore::open(options.data_dir.join("state.sqlite3"))?;
        let site = TestSite::start()?;
        let profile = db
            .load("settings", "profile")?
            .and_then(|x| x.as_str().map(str::to_owned))
            .filter(|s| valid_profile(s))
            .unwrap_or_else(|| "Default".into());
        let mut browser = Browser::new(cc, &options.data_dir.join("profiles").join(&profile))?;
        browser.open("main", &site.url)?;
        let workflows = db
            .list("workflows")?
            .into_iter()
            .filter_map(|(_, v)| serde_json::from_value::<Workflow>(v).ok())
            .collect::<Vec<_>>();
        let mut workflow = workflows.first().cloned().unwrap_or_else(|| Workflow {
            version: 1,
            id: unique_id("workflow"),
            name: "My first workflow".into(),
            steps: vec![],
            permissions: Permissions {
                origins: vec![site.url.clone()],
                files: vec![],
            },
        });
        if options.smoke {
            workflow = smoke_workflow(&site.url);
        }
        let bookmarks = db
            .list("bookmarks")?
            .into_iter()
            .filter_map(|(_, v)| v.as_str().map(str::to_owned))
            .collect();
        let history = db
            .list("browser_history")?
            .into_iter()
            .filter_map(|(_, v)| v.get("url").and_then(Value::as_str).map(str::to_owned))
            .collect();
        let scheduler = match db.load("scheduler", "snapshot")? {
            Some(value) => Scheduler::restore(serde_json::from_value(value)?)?,
            None => Scheduler::default(),
        };
        let schedule_specs = db
            .list("schedules")?
            .into_iter()
            .filter_map(|(_, v)| serde_json::from_value(v).ok())
            .collect();
        let dark = db
            .load("settings", "dark")?
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let canvas_editor = db
            .load("settings", "canvas_editor")?
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        theme(&cc.egui_ctx, dark);
        let mut fonts = egui::FontDefinitions::default();
        if let Some(root) = std::env::var_os("SystemRoot") {
            for (name, file, family) in [
                ("Segoe UI", "segoeui.ttf", egui::FontFamily::Proportional),
                ("Consolas", "consola.ttf", egui::FontFamily::Monospace),
            ] {
                if let Ok(bytes) = crate::files::read_bounded(
                    &PathBuf::from(&root).join("Fonts").join(file),
                    4 * 1024 * 1024,
                ) {
                    fonts
                        .font_data
                        .insert(name.into(), egui::FontData::from_owned(bytes).into());
                    fonts
                        .families
                        .entry(family)
                        .or_default()
                        .insert(0, name.into());
                }
            }
        }
        cc.egui_ctx.set_fonts(fonts);
        let (worker_sender, worker_receiver) = mpsc::sync_channel(4);
        let mut app = Self {
            browser,
            db,
            vault: Some(vault),
            accounts,
            site,
            section: if options.smoke {
                Section::Browser
            } else {
                Section::Dashboard
            },
            workflow,
            workflows,
            revision: 0,
            selected: None,
            undo: vec![],
            redo: vec![],
            node_json: String::new(),
            library_filter: String::new(),
            canvas_zoom: 1.,
            canvas_editor,
            confirm_new_recording: false,
            confirm_new_workflow: false,
            canvas_pan: egui::Vec2::ZERO,
            dragged_action: None,
            link_from: None,
            paste_requested: false,
            runner: Runner::default(),
            recorder: Recorder::default(),
            address: String::new(),
            find: String::new(),
            zoom: 1.,
            inspect: String::new(),
            status: "Local workspace ready".into(),
            status_error: false,
            review_run: false,
            grant_secrets: false,
            dark,
            data_dir: options.data_dir,
            profile,
            new_profile: String::new(),
            bookmarks,
            history,
            service: services::ServiceState::default(),
            worker_sender,
            worker_receiver,
            busy: None,
            worker_cancel: Arc::new(AtomicBool::new(false)),
            scheduler,
            schedule_interval: 60,
            schedule_delay: 60,
            schedule_priority: 0,
            schedule_specs,
            schedule_review: None,
            running_occurrence: None,
            system: sysinfo::System::new_all(),
            last_resource: Instant::now(),
            ram: 0,
            cpu: 0.,
            process_count: 0,
            smoke: options.smoke,
            smoke_started: Instant::now(),
            smoke_report: options.report,
            smoke_finished: false,
            smoke_cases: vec![],
            smoke_peak_ram: 0,
            smoke_peak_cpu: 0.,
            smoke_sample_count: 0,
            smoke_cpu_sum: 0.,
            soak_seconds: options.soak_seconds,
            soak_started: None,
            soak_navigations: 0,
            active_session: "main".into(),
            session_configs: vec![],
            session_limits: crate::sessions::SessionLimits::default(),
            inactive_sessions: BTreeMap::new(),
            dataset: None,
            data_row: 0,
            restore_run_id: None,
            popup_urls: vec![],
            pick_pending: false,
        };
        app.address = app.site.url.clone();
        app.load_sessions()?;
        if app.smoke {
            app.setup_smoke(options.smoke_sessions)?;
        } else if let Some(config) = app
            .session_configs
            .iter()
            .find(|c| c.id == app.active_session)
        {
            multi::restore_browser(&mut app.browser, config, &app.db)?;
        }
        for (id, run) in app.db.list("runs")? {
            if matches!(
                run.get("state").and_then(Value::as_str),
                Some("Running" | "Waiting" | "AwaitingApproval")
            ) {
                app.db.save("runs",&id,&json!({"state":"RecoveryRequired","updated_at":utc_ms(),"note":"Interrupted execution; do not replay uncertain submissions"}))?;
            }
        }
        Ok(app)
    }
    fn message(&mut self, result: Result<()>) {
        match result {
            Ok(()) => {}
            Err(e) => {
                self.status = e.to_string().chars().take(240).collect();
                self.status_error = true;
            }
        }
    }
    fn success(&mut self, message: &str) {
        self.status = message.into();
        self.status_error = false;
    }
    fn save_workflow(&mut self) -> Result<()> {
        self.workflow.validate()?;
        let value = serde_json::to_value(&self.workflow)?;
        self.revision = self.db.save_revision(&self.workflow.id, &value)?;
        self.db.save("workflows", &self.workflow.id, &value)?;
        self.workflows = self
            .db
            .list("workflows")?
            .into_iter()
            .filter_map(|(_, v)| serde_json::from_value(v).ok())
            .collect();
        self.success("Workflow saved. Earlier versions are available under Saved versions.");
        Ok(())
    }
    fn remember_edit(&mut self) {
        self.undo.push(self.workflow.clone());
        if self.undo.len() > 64 {
            self.undo.remove(0);
        }
        self.redo.clear();
    }
    fn select(&mut self, index: usize) {
        self.selected = Some(index);
        self.node_json = self
            .workflow
            .steps
            .get(index)
            .and_then(|s| serde_json::to_string_pretty(s).ok())
            .unwrap_or_default();
    }
    fn prepare_run(&mut self) -> Result<()> {
        anyhow::ensure!(
            !self.workflow.steps.is_empty(),
            "Add an action before running"
        );
        self.save_workflow()?;
        self.review_run = true;
        self.grant_secrets = false;
        Ok(())
    }
    fn start_reviewed_run(&mut self) -> Result<()> {
        anyhow::ensure!(
            self.running_sessions() < self.session_limits.concurrency,
            "Workflow concurrency limit reached"
        );
        let revision = format!("{}:{}", self.workflow.id, self.revision);
        let mut grants = crate::policy::GrantSet::new(revision);
        for mailbox in mailflows::requested_mailboxes(&self.workflow.steps) {
            anyhow::ensure!(
                self.db.load("mail_accounts", &mailbox)?.is_some(),
                "Requested mailbox is not connected"
            );
            grants.approve_mailbox(&mailbox)?;
        }
        let mut allowed = BTreeSet::new();
        for origin in &self.workflow.permissions.origins {
            grants.approve_origin(origin)?;
            allowed.insert(crate::policy::canonical_origin(origin)?);
            if self.grant_secrets {
                grants.approve_secret_origin(origin)?;
            }
        }
        for file in &self.workflow.permissions.files {
            let selected = match file.purpose {
                crate::workflow::FilePurpose::Upload => rfd::FileDialog::new()
                    .set_title("Approve workflow upload file")
                    .pick_file(),
                _ => rfd::FileDialog::new()
                    .set_title("Approve workflow output file")
                    .set_file_name(&file.suggested_name)
                    .save_file(),
            };
            grants.approve_file(
                &file.id,
                file.purpose,
                selected.context("File permission was not granted")?,
            )?;
        }
        let calls = self.resolve_calls()?;
        if let Some(run_id) = self.restore_run_id.take() {
            let checkpoint = self
                .db
                .load("checkpoints", &run_id)?
                .context("Checkpoint was not found")?;
            self.runner.restore_run(
                &run_id,
                serde_json::from_value(checkpoint)?,
                calls,
                grants,
                &self.db,
            )?;
        } else {
            self.runner.start(
                ValidatedWorkflow::new(self.workflow.clone())?,
                calls,
                grants,
                &self.browser,
                &self.db,
            )?;
        }
        self.browser.set_origins(Some(allowed))?;
        self.review_run = false;
        self.section = Section::Browser;
        Ok(())
    }
    fn resolve_calls(&self) -> Result<BTreeMap<WorkflowRef, ValidatedWorkflow>> {
        fn refs(steps: &[Step], out: &mut Vec<WorkflowRef>) {
            for step in steps {
                match &step.action {
                    Action::CallWorkflow {
                        workflow_id,
                        revision_id,
                    } => out.push(WorkflowRef {
                        id: workflow_id.clone(),
                        revision_id: *revision_id,
                    }),
                    Action::Branch {
                        then_steps,
                        else_steps,
                        ..
                    } => {
                        refs(then_steps, out);
                        refs(else_steps, out);
                    }
                    Action::Repeat { steps, .. } => refs(steps, out),
                    _ => {}
                }
            }
        }
        let mut pending = Vec::new();
        refs(&self.workflow.steps, &mut pending);
        let mut calls = BTreeMap::new();
        while let Some(reference) = pending.pop() {
            anyhow::ensure!(calls.len() < 128, "Too many sub-workflows");
            if calls.contains_key(&reference) {
                continue;
            }
            let value = self
                .db
                .revisions(&reference.id)?
                .into_iter()
                .find(|(id, _)| *id == reference.revision_id)
                .context("Pinned sub-workflow revision was not found")?
                .1;
            let workflow: Workflow = serde_json::from_value(value)?;
            refs(&workflow.steps, &mut pending);
            calls.insert(reference, ValidatedWorkflow::new(workflow)?);
        }
        Ok(calls)
    }
    fn browser_events(&mut self) -> Result<()> {
        for event in self.browser.drain() {
            if let Err(error) = self.runner.event(&event, &self.browser, &self.db) {
                self.runner.engine.fail("browser_callback_error");
                let _ = self.browser.unmask();
                return Err(error);
            }
            match event {
                BrowserEvent::Navigation {
                    tab,
                    url,
                    finished: true,
                    ..
                } => {
                    if self.browser.current().is_ok_and(|t| t.id == tab) {
                        self.address =
                            crate::browser::persisted_url(&url, self.runner.protected_navigation)
                                .unwrap_or_default();
                        if !self.runner.protected_navigation {
                            self.recorder.navigation(&url);
                        }
                    }
                    if let Some(url) =
                        crate::browser::persisted_url(&url, self.runner.protected_navigation)
                    {
                        self.db.save(
                            "browser_history",
                            &unique_id("visit"),
                            &json!({"url":url,"time":utc_ms()}),
                        )?;
                        self.history.push(url);
                        if self.history.len() > 500 {
                            self.history.remove(0);
                        }
                    }
                }
                BrowserEvent::Popup(url) => {
                    if self.popup_urls.len() < 16 {
                        self.popup_urls.push(Zeroizing::new(url));
                    }
                    self.success(
                        "Popup blocked. Open it from the Browser popup list after review.",
                    );
                }
                BrowserEvent::Crashed { .. } => {
                    self.status="Browser process stopped. Reload the tab to recover; review any interrupted action.".into();
                    self.status_error = true;
                }
                BrowserEvent::Blocked => {
                    self.status = "Navigation blocked by workflow origin permissions".into();
                    self.status_error = true;
                }
                BrowserEvent::Record { tab, origin, body } => {
                    if self.browser.current().is_ok_and(|t| t.id == tab)
                        && crate::browser::browser_url(&origin)
                            .ok()
                            .map(|u| u.origin())
                            == crate::browser::browser_url(&self.browser.current_url()?)
                                .ok()
                                .map(|u| u.origin())
                        && let Some(Recorded::Target(target)) = self.recorder.observe(&body)
                        && self.pick_pending
                    {
                        self.pick_pending = false;
                        self.browser
                            .set_recording(self.recorder.active && !self.recorder.paused);
                        if self.runner.engine.state() == EngineState::Paused {
                            let result = self.runner.repair_target(target.clone(), &self.db);
                            self.message(result);
                        }
                        self.remember_edit();
                        if let Some(index) = self.selected {
                            if let Some(step) = self.workflow.steps.get_mut(index) {
                                builder::replace_target(&mut step.action, target);
                            }
                            self.select(index);
                        }
                        self.success("Selected element applied to the draft node");
                    }
                }
                BrowserEvent::Evaluation {
                    request: 8_000_000,
                    result,
                    ..
                } => {
                    if result.get("ok").and_then(Value::as_bool) == Some(true) {
                        self.browser.protocol(
                            8_000_001,
                            "Page.captureScreenshot",
                            json!({"format":"png","captureBeyondViewport":false}),
                        )?;
                    }
                }
                BrowserEvent::Protocol {
                    request: 8_000_001,
                    result,
                    ..
                } => {
                    self.browser.unmask()?;
                    let result = result.map_err(anyhow::Error::msg)?;
                    if let Some(path) = self.service.screenshot_path.take() {
                        use base64::Engine as _;
                        let png = base64::engine::general_purpose::STANDARD.decode(
                            result["data"]
                                .as_str()
                                .context("Screenshot bytes missing")?,
                        )?;
                        anyhow::ensure!(png.starts_with(b"\x89PNG"), "Invalid screenshot");
                        crate::files::atomic_write(&path, &png)?;
                        self.success("Screenshot saved with form fields masked");
                    }
                }
                BrowserEvent::Evaluation {
                    request: 0, result, ..
                }
                | BrowserEvent::Protocol {
                    request: 0,
                    result: Ok(result),
                    ..
                } => {
                    self.inspect = serde_json::to_string_pretty(
                        &crate::browser::inspection_without_form_values(result),
                    )?
                    .chars()
                    .take(100_000)
                    .collect();
                }
                BrowserEvent::Download { success, .. } => {
                    self.success(if success {
                        "Download completed"
                    } else {
                        "Download cancelled or failed"
                    });
                }
                _ => {}
            }
        }
        Ok(())
    }
    fn resources(&mut self) {
        if self.last_resource.elapsed() < Duration::from_secs(2) {
            return;
        }
        self.last_resource = Instant::now();
        self.system
            .refresh_processes(sysinfo::ProcessesToUpdate::All, true);
        let own = sysinfo::Pid::from_u32(std::process::id());
        let mut ids = BTreeSet::from([own]);
        for _ in 0..8 {
            let old = ids.len();
            for (id, p) in self.system.processes() {
                if p.parent().is_some_and(|parent| ids.contains(&parent)) {
                    ids.insert(*id);
                }
            }
            if ids.len() == old {
                break;
            }
        }
        self.ram = 0;
        self.cpu = 0.;
        self.process_count = 0;
        for id in ids {
            if let Some(process) = self.system.process(id) {
                self.ram += process.memory();
                self.cpu += process.cpu_usage();
                self.process_count += 1;
            }
        }
        if self.smoke {
            self.smoke_peak_ram = self.smoke_peak_ram.max(self.ram);
            self.smoke_peak_cpu = self.smoke_peak_cpu.max(self.cpu);
            self.smoke_sample_count += 1;
            self.smoke_cpu_sum += f64::from(self.cpu);
        }
    }
    fn browser_view(&mut self, ctx: &egui::Context) -> Option<egui::Rect> {
        egui::SidePanel::right("execution-monitor")
            .default_width(310.)
            .min_width(230.)
            .resizable(true)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("execution-panel")
                    .show(ui, |ui| {
                        ui.heading("Your workflow");
                        ui.label(RichText::new(&self.workflow.name).strong());
                        ui.label(workspace::state_label(self.runner.engine.state()));
                        if self.runner.active() || self.runner.completed > 0 {
                            ui.label(format!("{} steps completed", self.runner.completed));
                        }
                        self.run_intervention_controls(ui);
                        ui.separator();
                        ui.horizontal_wrapped(|ui| {
                            if !self.runner.active()
                                && ui
                                    .add_enabled(
                                        !self.workflow.steps.is_empty(),
                                        egui::Button::new("Review and run"),
                                    )
                                    .clicked()
                            {
                                let result = self.prepare_run();
                                self.message(result);
                            }
                            if matches!(
                                self.runner.engine.state(),
                                EngineState::Running | EngineState::Waiting
                            ) && ui.button("Pause").clicked()
                            {
                                self.runner.pause(&self.browser);
                            }
                            if self.runner.engine.state() == EngineState::Paused
                                && ui.button("Resume").clicked()
                            {
                                let result = self.runner.resume(&self.browser);
                                self.message(result);
                            }
                            if self.runner.active() && ui.button("Stop workflow").clicked() {
                                self.runner.cancel(&self.browser);
                            }
                        });
                        if ui.button("Choose or edit workflow").clicked() {
                            self.section = Section::Builder;
                        }
                        ui.add_space(12.);
                        ui.label(if self.recorder.active {
                            if self.recorder.paused {
                                "Recorder paused"
                            } else {
                                "Recording browser actions"
                            }
                        } else {
                            "Recorder stopped"
                        });
                        ui.horizontal(|ui| {
                            if ui
                                .button(if self.recorder.active {
                                    "Stop recording"
                                } else if !self.recorder.steps.is_empty() {
                                    "Continue recording"
                                } else {
                                    "Start recording"
                                })
                                .clicked()
                            {
                                if self.recorder.active {
                                    self.stop_recording();
                                } else {
                                    self.continue_recording();
                                }
                                self.browser.set_recording(self.recorder.active);
                            }
                            if self.recorder.active
                                && ui
                                    .button(if self.recorder.paused {
                                        "Resume capture"
                                    } else {
                                        "Pause capture"
                                    })
                                    .clicked()
                            {
                                self.recorder.paused = !self.recorder.paused;
                                self.browser.set_recording(!self.recorder.paused);
                            }
                        });
                        if !self.recorder.steps.is_empty()
                            && ui
                                .button(format!(
                                    "Edit recorded steps ({})",
                                    self.recorder.steps.len()
                                ))
                                .clicked()
                        {
                            self.edit_recording();
                        }
                        ui.separator();
                        ui.collapsing("Run details and debugging", |ui| {
                            if self.runner.active() && ui.button("Run one step").clicked() {
                                let result = self.runner.step_once(&self.browser);
                                self.message(result);
                            }
                            egui::ScrollArea::vertical()
                                .id_salt("browser-log")
                                .max_height(240.)
                                .stick_to_bottom(true)
                                .show(ui, |ui| {
                                    for log in self.runner.logs.iter().rev().take(40).rev() {
                                        ui.colored_label(
                                            if log.error {
                                                Color32::from_rgb(245, 130, 120)
                                            } else {
                                                ui.visuals().text_color()
                                            },
                                            format!("{}  {}", log.step, log.message),
                                        );
                                    }
                                });
                        });
                        ui.separator();
                        ui.collapsing("Page inspection", |ui| {
                            ui.horizontal(|ui| {
                                if ui.button("DOM").clicked() {
                                    let result = self.browser.dom(0, json!({"op":"inspect"}));
                                    self.message(result);
                                }
                                if ui.button("Accessibility").clicked() {
                                    let result = self.browser.protocol(
                                        0,
                                        "Accessibility.getFullAXTree",
                                        json!({}),
                                    );
                                    self.message(result);
                                }
                            });
                            egui::ScrollArea::vertical()
                                .max_height(180.)
                                .show(ui, |ui| {
                                    ui.monospace(&self.inspect);
                                });
                        });
                    });
            });
        let mut rect = None;
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.horizontal(|ui| {
                for index in 0..self.browser.tabs.len() {
                    let title = self.browser.tabs[index].title.clone();
                    if ui
                        .selectable_label(self.browser.active == index, title)
                        .clicked()
                    {
                        self.browser.active = index;
                        self.address = self.browser.current_url().unwrap_or_default();
                    }
                }
                if ui.small_button("+").on_hover_text("Open tab").clicked() {
                    let result = self
                        .browser
                        .open(&format!("tab-{}", utc_ms()), &self.site.url);
                    self.message(result);
                }
                if ui.small_button("Close tab").clicked() {
                    let result = self.browser.close();
                    self.message(result);
                }
            });
            ui.horizontal_wrapped(|ui| {
                for (label, op) in [("Back", 0), ("Forward", 1), ("Reload", 2), ("Stop", 3)] {
                    if ui.small_button(label).clicked() {
                        let result = match op {
                            0 => self.browser.back(),
                            1 => self.browser.forward(),
                            2 => self.browser.reload(),
                            _ => self.browser.stop(),
                        };
                        self.message(result);
                    }
                }
                let address = ui.add(
                    egui::TextEdit::singleline(&mut self.address)
                        .desired_width((ui.available_width() - 155.).max(80.))
                        .hint_text("Enter an HTTPS address"),
                );
                if ui.button("Go").clicked()
                    || (address.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                {
                    let result = self.browser.navigate(&self.address);
                    self.message(result);
                }
                if ui
                    .small_button("Bookmark")
                    .on_hover_text("Bookmark current page")
                    .clicked()
                    && let Ok(url) = self.browser.current_url().and_then(|url| {
                        crate::browser::persisted_url(&url, self.runner.protected_navigation)
                            .context("Invalid bookmark")
                    })
                {
                    let result = self
                        .db
                        .save("bookmarks", &unique_id("bookmark"), &json!(url));
                    self.message(result);
                    self.bookmarks.push(url);
                }
            });
            ui.collapsing("Page tools", |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui.small_button("Developer tools").clicked() {
                        let result = self.browser.devtools();
                        self.message(result);
                    }
                    if ui.small_button("Screenshot").clicked() {
                        self.service.screenshot_path = rfd::FileDialog::new()
                            .set_file_name("RustBrAuto-page.png")
                            .save_file();
                        if self.service.screenshot_path.is_some() {
                            let result = self.browser.dom(8_000_000, json!({"op":"mask"}));
                            self.message(result);
                        }
                    }
                    ui.label("Zoom");
                    if ui
                        .add(
                            egui::DragValue::new(&mut self.zoom)
                                .speed(0.05)
                                .range(0.25..=3.),
                        )
                        .changed()
                    {
                        let result = self.browser.zoom(self.zoom);
                        self.message(result);
                    }
                    ui.add(
                        egui::TextEdit::singleline(&mut self.find)
                            .hint_text("Find in page")
                            .desired_width(130.),
                    );
                    if ui.small_button("Find").clicked() {
                        let result = self.browser.find(&self.find);
                        self.message(result);
                    }
                    ui.menu_button("Bookmarks", |ui| {
                        for url in self.bookmarks.clone() {
                            if ui.button(&url).clicked() {
                                let result = self.browser.navigate(&url);
                                self.message(result);
                                ui.close();
                            }
                        }
                    });
                    ui.menu_button(format!("Popups ({})", self.popup_urls.len()), |ui| {
                        let mut open = None;
                        for (index, url) in self.popup_urls.iter().enumerate() {
                            let title = crate::browser::browser_url(url)
                                .map(|u| u.origin().ascii_serialization())
                                .unwrap_or_else(|_| "Blocked address".into());
                            if ui.button(format!("Open {title}")).clicked() {
                                open = Some(index);
                            }
                        }
                        if let Some(index) = open {
                            let url = self.popup_urls.remove(index);
                            let result = self.browser.open(&unique_id("popup"), &url);
                            self.message(result);
                            ui.close();
                        }
                    });
                    ui.menu_button("History", |ui| {
                        for url in self
                            .history
                            .iter()
                            .rev()
                            .take(20)
                            .cloned()
                            .collect::<Vec<_>>()
                        {
                            if ui.button(&url).clicked() {
                                let result = self.browser.navigate(&url);
                                self.message(result);
                                ui.close();
                            }
                        }
                    });
                });
            });
            ui.separator();
            let available = ui.available_rect_before_wrap().intersect(ui.clip_rect());
            if available.width() > 20. && available.height() > 20. {
                rect = Some(available);
            }
        });
        rect
    }
    fn logs(&self, ui: &mut egui::Ui) {
        ui.heading("Execution log");
        ui.label("Action identifiers and status only. Form values, tokens, email contents and verification data are excluded.");
        ui.separator();
        for entry in &self.runner.logs {
            ui.horizontal_wrapped(|ui| {
                ui.monospace(format_time(entry.time));
                ui.label(&entry.step);
                ui.colored_label(
                    if entry.error {
                        Color32::LIGHT_RED
                    } else {
                        ui.visuals().text_color()
                    },
                    &entry.message,
                );
            });
        }
    }
    fn history_view(&mut self, ui: &mut egui::Ui) {
        ui.heading("Execution history");
        if let Ok(runs) = self.db.list("runs") {
            for (id, value) in runs.into_iter().rev() {
                card(ui, |ui| {
                    ui.label(RichText::new(&id).strong());
                    ui.label(format!(
                        "{} • {} completed steps",
                        value["state"].as_str().unwrap_or("Unknown"),
                        value["completed"].as_u64().unwrap_or(0)
                    ));
                    if ui.button("Inspect journal").clicked() {
                        self.inspect = self
                            .db
                            .journal(&id)
                            .ok()
                            .and_then(|x| serde_json::to_string_pretty(&x).ok())
                            .unwrap_or_default();
                    }
                    if value["state"].as_str() == Some("RecoveryRequired") {
                        ui.colored_label(Color32::LIGHT_RED,"An action may have completed before interruption. Inspect the website before starting another run.");
                        if ui.button("Review saved checkpoint").clicked() {
                            let result = (|| -> Result<()> {
                                anyhow::ensure!(!self.runner.active(), "Stop the active run first");
                                anyhow::ensure!(
                                    !self
                                        .inactive_sessions
                                        .values()
                                        .any(|s| s.runner.run_id == id),
                                    "Open the browser session that owns this run"
                                );
                                let checkpoint = self
                                    .db
                                    .load("checkpoints", &id)?
                                    .context("Checkpoint missing")?;
                                let workflow: Workflow =
                                    serde_json::from_value(checkpoint["workflow"].clone())?;
                                workflow.validate()?;
                                self.workflow = workflow;
                                self.restore_run_id = Some(id.clone());
                                self.prepare_run()
                            })();
                            self.message(result);
                        }
                    }
                });
            }
        }
        ui.monospace(&self.inspect);
    }
    fn settings(&mut self, ui: &mut egui::Ui) {
        ui.heading("Workspace settings");
        if ui.checkbox(&mut self.dark, "Dark appearance").changed() {
            theme(ui.ctx(), self.dark);
            let result = self.db.save("settings", "dark", &json!(self.dark));
            self.message(result);
        }
        ui.separator();
        ui.label(format!("Application data: {}", self.data_dir.display()));
        ui.label(format!(
            "WebView2 runtime: {}",
            wry::webview_version().unwrap_or_else(|_| "Not installed".into())
        ));
        ui.label(format!("Active browser profile: {}", self.profile));
        ui.horizontal(|ui| {
            ui.label("New profile");
            ui.text_edit_singleline(&mut self.new_profile);
            if ui.button("Use after restart").clicked() {
                if valid_profile(&self.new_profile) {
                    let result = self
                        .db
                        .save("settings", "profile", &json!(self.new_profile));
                    self.message(result);
                    self.success("Browser profile selected. Restart RustBrAuto to use it.");
                } else {
                    self.message(Err(anyhow::anyhow!(
                        "Use 1–48 letters, digits, spaces, underscores or hyphens"
                    )));
                }
            }
        });
        if ui.button("Clear cookies for current profile").clicked() {
            self.service.confirm_clear_cookies = true;
        }
        ui.separator();
        ui.label("Security: standard WebView2 sandbox and TLS checks; default-deny automation origins; no page-to-native privileged commands; no telemetry.");
        ui.label("Core workflows work without AI or subscriptions. Email providers require a user-registered OAuth public client and consent.");
        ui.label("This development build is unsigned. Extended continuous-operation and live provider certification remain release gates.");
        if ui.button("Open installation documentation").clicked() {
            let result = webbrowser::open("https://github.com/0xSkyler/rustbrauto")
                .map(|_| ())
                .map_err(anyhow::Error::from);
            self.message(result);
        }
    }
    fn dialogs(&mut self, ctx: &egui::Context) {
        if self.confirm_new_workflow {
            let mut save = false;
            let mut create = false;
            let mut cancel = false;
            egui::Window::new("Save your current draft?")
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.set_max_width(520.);
                    ui.label("Your current workflow has unsaved changes. Save it before starting another workflow, or create a new draft without saving. Undo can restore the previous draft while the app stays open.");
                    ui.horizontal_wrapped(|ui| {
                        cancel = ui.button("Keep editing").clicked();
                        save = ui.button("Save and create new").clicked();
                        create = ui.button("Create without saving").clicked();
                    });
                });
            if cancel {
                self.confirm_new_workflow = false;
            } else if save {
                let result = self.save_workflow();
                if result.is_ok() {
                    self.create_empty_workflow();
                }
                self.message(result);
            } else if create {
                self.create_empty_workflow();
            }
        }
        if self.confirm_new_recording {
            let mut replace = false;
            let mut cancel = false;
            egui::Window::new("Replace this recording?")
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.set_max_width(480.);
                    ui.label(format!("This clears {} captured steps. Save them as a workflow first if you want to keep them.", self.recorder.steps.len()));
                    ui.horizontal(|ui| {
                        cancel = ui.button("Keep these steps").clicked();
                        replace = ui.button("Start new recording").clicked();
                    });
                });
            if replace {
                self.recorder.start();
                self.confirm_new_recording = false;
                self.continue_recording();
            } else if cancel {
                self.confirm_new_recording = false;
            }
        }
        if self.review_run {
            let mut start = false;
            let mut cancel = false;
            egui::Window::new("Review workflow permissions").collapsible(false).resizable(true).show(ctx,|ui|{
            ui.label(RichText::new(&self.workflow.name).strong());ui.label(format!("{} configured steps. Imported permissions require this native review.",self.workflow.steps.len()));ui.separator();for origin in &self.workflow.permissions.origins{ui.monospace(origin);}for mailbox in mailflows::requested_mailboxes(&self.workflow.steps){ui.label(format!("Read registration verification from mailbox: {mailbox}"));}for file in &self.workflow.permissions.files{ui.label(format!("{:?}: {}",file.purpose,file.suggested_name));}ui.checkbox(&mut self.grant_secrets,"Allow protected input on these exact origins");ui.label("Consequential and uncertain interactions also pause for action approval. File access is granted through native file dialogs.");ui.horizontal(|ui|{start=ui.button("Approve and run").clicked();cancel=ui.button("Cancel").clicked();});});
            if start {
                let result = self.start_reviewed_run();
                self.message(result);
            }
            if cancel {
                self.review_run = false;
            }
        }
        if self.runner.approval_needed && self.section != Section::Browser {
            let mut yes = false;
            let mut no = false;
            egui::Window::new("Approve pending website interaction").collapsible(false).show(ctx,|ui|{ui.label(format!("Step: {}",self.runner.current_step));ui.label(self.browser.current_origin().unwrap_or_default());ui.label("This interaction may submit information, change an account, publish content or perform another website action. Inspect the live page before approving.");ui.horizontal(|ui|{yes=ui.button("Approve this action").clicked();no=ui.button("Reject").clicked();});});
            if yes || no {
                let result = self.runner.approve(&self.browser, yes);
                self.message(result);
            }
        }
        if let Some(input) = self.runner.manual_needed.clone()
            && self.section != Section::Browser
        {
            let mut submit = false;
            egui::Window::new("Protected workflow input").collapsible(false).show(ctx,|ui|{ui.label(input);ui.label("This value stays temporary and is excluded from workflow exports, logs and AI.");ui.add(egui::TextEdit::singleline(&mut *self.runner.manual_value).id(egui::Id::new(("protected-input",&self.active_session,&self.runner.run_id,&self.runner.current_step))).password(true));submit=ui.button("Use once for this step").clicked();});
            if submit {
                self.runner.supply_manual();
            }
        }
        self.service_dialogs(ctx);
        self.verification_action_dialog(ctx);
    }
}

impl eframe::App for App {
    fn on_exit(&mut self) {
        self.worker_cancel.store(true, Ordering::SeqCst);
        let result = (|| -> Result<()> {
            if let Some(config) = self
                .session_configs
                .iter_mut()
                .find(|c| c.id == self.active_session)
            {
                multi::save_browser(
                    config,
                    &self.browser,
                    self.runner.protected_navigation,
                    &self.db,
                )?;
            }
            self.runner.shutdown(&self.browser, &self.db)?;
            for (id, runtime) in &mut self.inactive_sessions {
                if let Some(config) = self.session_configs.iter_mut().find(|c| c.id == *id) {
                    multi::save_browser(
                        config,
                        &runtime.browser,
                        runtime.runner.protected_navigation,
                        &self.db,
                    )?;
                }
                runtime.runner.shutdown(&runtime.browser, &self.db)?;
            }
            Ok(())
        })();
        if result.is_err() {
            tracing::error!("Shutdown checkpoint could not be saved");
        }
        if let Some(vault) = self.vault.as_mut() {
            vault.lock();
        }
    }
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_workers();
        let result = self.browser_events();
        self.message(result);
        if let Some(vault) = self.vault.as_mut() {
            let unlocked = vault.is_unlocked();
            if !unlocked {
                self.service.mail_client = None;
                self.service.mail_body = None;
            }
            let result = self.runner.tick(&mut self.browser, &self.db, vault);
            if let Err(e) = result {
                self.runner.engine.fail("native_adapter_error");
                self.message(Err(e));
            }
        }
        self.resources();
        self.tick_sessions();
        self.poll_mail_jobs();
        self.scheduler_tick();
        egui::TopBottomPanel::top("workspace-header")
            .exact_height(60.)
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.add_space(12.);
                    ui.label(
                        RichText::new("R")
                            .size(27.)
                            .strong()
                            .color(Color32::from_rgb(74, 211, 180)),
                    );
                    ui.label(RichText::new("RustBrAuto").size(21.).strong());
                    ui.add_space(24.);
                    ui.label(self.section.name());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(RichText::new("Stop all").color(Color32::WHITE))
                                    .fill(Color32::from_rgb(136, 47, 48)),
                            )
                            .on_hover_text("Emergency stop all workflows and background requests")
                            .clicked()
                        {
                            self.runner.cancel(&self.browser);
                            for runtime in self.inactive_sessions.values_mut() {
                                runtime.runner.cancel(&runtime.browser);
                            }
                            self.worker_cancel.store(true, Ordering::SeqCst);
                            self.stop_recording();
                            self.success("Stop requested for all workflows, recording and background requests.");
                        }
                        ui.label(workspace::state_label(self.runner.engine.state()));
                    });
                });
            });
        egui::TopBottomPanel::bottom("workspace-status")
            .min_height(32.)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.colored_label(
                        if self.status_error {
                            Color32::LIGHT_RED
                        } else {
                            ui.visuals().weak_text_color()
                        },
                        &self.status,
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.menu_button("Resources", |ui| {
                            ui.label(format!("Memory: {} MiB", self.ram / 1_048_576));
                            let processors =
                                std::thread::available_parallelism().map_or(1, |n| n.get());
                            ui.label(format!("CPU: {:.1}%", self.cpu / processors as f32));
                            ui.label(format!("Processes: {}", self.process_count));
                        });
                    });
                });
            });
        self.navigation(ctx);
        let browser_rect = if self.section == Section::Browser {
            self.browser_view(ctx)
        } else {
            egui::CentralPanel::default().show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt(self.section.name())
                    .show(ui, |ui| {
                        ui.add_space(16.);
                        match self.section {
                            Section::Dashboard => self.dashboard(ui),
                            Section::Builder => self.builder(ui),
                            Section::Recorder => self.recorder_view(ui),
                            Section::Commands => self.commands(ui),
                            Section::Ai => self.ai_view(ui),
                            Section::Email => self.email_view(ui),
                            Section::Vault => self.vault_view(ui),
                            Section::Accounts => self.accounts_view(ui),
                            Section::Scheduler => self.scheduler_view(ui),
                            Section::History => self.history_view(ui),
                            Section::Logs => self.logs(ui),
                            Section::Settings => self.settings(ui),
                            Section::Sessions => self.sessions_view(ui),
                            Section::Data => self.data_view(ui),
                            Section::Browser => {}
                        }
                    });
            });
            None
        };
        let obscured = self.review_run
            || self.confirm_new_workflow
            || self.confirm_new_recording
            || egui::Popup::is_any_open(ctx)
            || (self.section != Section::Browser
                && (self.runner.approval_needed
                    || self.runner.manual_needed.is_some()
                    || self.runner.mail_review.is_some()))
            || self.service.modal_open();
        let result = if (obscured || browser_rect.is_none()) && self.runner.active() {
            self.browser.layout_background()
        } else {
            self.browser
                .layout(if obscured { None } else { browser_rect })
        };
        self.message(result);
        if ctx.input(|input| {
            input.pointer.any_pressed()
                && input.pointer.interact_pos().is_some_and(|position| {
                    obscured || browser_rect.is_none_or(|rect| !rect.contains(position))
                })
        }) {
            // A hidden child WebView2 can retain Win32 keyboard focus after a native UI click.
            let result = self.browser.focus_host();
            self.message(result);
        }
        self.dialogs(ctx);
        self.smoke_tick(ctx);
        ctx.request_repaint_after(Duration::from_millis(
            if self.runner.active() || self.busy.is_some() {
                100
            } else {
                1000
            },
        ));
    }
}

fn theme(ctx: &egui::Context, dark: bool) {
    ctx.set_theme(if dark {
        egui::ThemePreference::Dark
    } else {
        egui::ThemePreference::Light
    });
    let mut visuals = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    if dark {
        visuals.panel_fill = Color32::from_rgb(16, 25, 34);
        visuals.window_fill = Color32::from_rgb(23, 36, 47);
        visuals.extreme_bg_color = Color32::from_rgb(10, 18, 25);
        visuals.widgets.noninteractive.bg_fill = Color32::from_rgb(23, 36, 47);
        visuals.widgets.inactive.bg_fill = Color32::from_rgb(30, 46, 59);
        visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(30, 46, 59);
        visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(43, 66, 80);
    }
    let foreground = if dark {
        Color32::from_rgb(230, 237, 243)
    } else {
        Color32::from_rgb(28, 43, 53)
    };
    visuals.override_text_color = None;
    visuals.widgets.noninteractive.fg_stroke.color = foreground;
    visuals.widgets.inactive.fg_stroke.color = foreground;
    visuals.widgets.hovered.fg_stroke.color = foreground;
    visuals.widgets.active.fg_stroke.color = foreground;
    visuals.widgets.open.fg_stroke.color = foreground;
    visuals.selection.bg_fill = Color32::from_rgb(19, 106, 94);
    visuals.selection.stroke.color = Color32::WHITE;
    ctx.set_visuals(visuals);
    ctx.style_mut(|style| {
        style.spacing.item_spacing = egui::vec2(9., 9.);
        style.spacing.button_padding = egui::vec2(12., 7.);
        style
            .text_styles
            .insert(egui::TextStyle::Body, egui::FontId::proportional(16.));
        style
            .text_styles
            .insert(egui::TextStyle::Button, egui::FontId::proportional(15.));
        style
            .text_styles
            .insert(egui::TextStyle::Small, egui::FontId::proportional(12.));
        style
            .text_styles
            .insert(egui::TextStyle::Heading, egui::FontId::proportional(26.));
    });
}
fn card(ui: &mut egui::Ui, content: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::group(ui.style())
        .inner_margin(18.)
        .corner_radius(8.)
        .show(ui, content);
}
fn valid_profile(name: &str) -> bool {
    crate::sessions::valid_profile_component(name) && name.len() <= 48
}
fn unique_id(prefix: &str) -> String {
    let mut bytes = [0u8; 8];
    if getrandom::fill(&mut bytes).is_ok() {
        format!("{prefix}-{:016x}", u64::from_le_bytes(bytes))
    } else {
        format!("{prefix}-{}", utc_ms())
    }
}
fn format_time(ms: u64) -> String {
    let secs = ms / 1000;
    format!(
        "{:02}:{:02}:{:02} UTC",
        secs / 3600 % 24,
        secs / 60 % 60,
        secs % 60
    )
}
fn smoke_workflow(url: &str) -> Workflow {
    services::registration_fixture_workflow(url)
}
impl App {
    fn run_intervention_controls(&mut self, ui: &mut egui::Ui) {
        if self.runner.engine.state() == EngineState::RecoveryRequired {
            ui.colored_label(
                Color32::LIGHT_RED,
                "Interrupted action: inspect the website before deciding its outcome.",
            );
            if ui.button("I verified this action completed").clicked() {
                let result = self.runner.resolve_recovery(true, &self.db);
                self.message(result);
            }
            if ui.button("Cancel uncertain execution").clicked() {
                let result = self.runner.resolve_recovery(false, &self.db);
                self.message(result);
            }
        }
        if self.runner.approval_needed {
            ui.separator();
            ui.label(format!("Approve step: {}", self.runner.current_step));
            ui.label(self.browser.current_origin().unwrap_or_default());
            ui.label(
                "Inspect the live page. This interaction can submit data or change website state.",
            );
            ui.horizontal(|ui| {
                if ui.button("Approve action").clicked() {
                    let result = self.runner.approve(&self.browser, true);
                    self.message(result);
                }
                if ui.button("Reject").clicked() {
                    let result = self.runner.approve(&self.browser, false);
                    self.message(result);
                }
            });
        }
        if let Some(input) = self.runner.manual_needed.clone() {
            ui.separator();
            ui.label(format!("Protected input: {input}"));
            ui.add(
                egui::TextEdit::singleline(&mut *self.runner.manual_value)
                    .id(egui::Id::new((
                        "protected-input",
                        &self.active_session,
                        &self.runner.run_id,
                        &self.runner.current_step,
                        &input,
                    )))
                    .password(true),
            );
            if ui.button("Use once for this step").clicked() {
                self.runner.supply_manual();
            }
            if input == "verification"
                && self
                    .browser
                    .current_origin()
                    .is_ok_and(|o| o == self.site.url)
                && ui.button("Use the matching local lab email").clicked()
            {
                let result = (|| -> Result<()> {
                    self.runner.manual_value = self.site.verification_code("test@fixture.test")?;
                    self.runner.supply_manual();
                    Ok(())
                })();
                self.message(result);
            }
        }
        if let Some(request) = self.runner.mail_review.clone() {
            ui.separator();
            ui.label(format!("Registration email: {request}"));
            ui.label("Sender authentication is unverified. Approve only the registration message you requested for this session.");
            ui.horizontal(|ui| {
                if ui.button("Approve matching email").clicked() {
                    let result = self.runner.review_mail(true, &self.db);
                    self.message(result);
                }
                if ui.button("Reject email").clicked() {
                    let result = self.runner.review_mail(false, &self.db);
                    self.message(result);
                }
            });
        }
        if let Some(label) = self.busy.clone() {
            ui.separator();
            ui.spinner();
            ui.label(label);
            if ui.button("Cancel background request").clicked() {
                self.worker_cancel.store(true, Ordering::SeqCst);
            }
        }
    }
}
