use super::*;

const PRIMARY: [Section; 5] = [
    Section::Dashboard,
    Section::Browser,
    Section::Builder,
    Section::Recorder,
    Section::History,
];
const ACCOUNTS: [Section; 3] = [Section::Accounts, Section::Email, Section::Vault];

pub(super) fn state_label(state: EngineState) -> &'static str {
    match state {
        EngineState::Idle => "Ready",
        EngineState::Running => "Running",
        EngineState::Waiting => "Waiting for the website",
        EngineState::Paused => "Paused",
        EngineState::AwaitingApproval => "Your approval is needed",
        EngineState::RecoveryRequired => "Interrupted — review needed",
        EngineState::Succeeded => "Completed",
        EngineState::Failed => "Failed — check run details",
        EngineState::Cancelled => "Stopped",
    }
}

impl App {
    fn navigation_button(&mut self, ui: &mut egui::Ui, section: Section) {
        if ui
            .add_sized(
                [ui.available_width(), 36.],
                egui::Button::selectable(self.section == section, section.name()),
            )
            .clicked()
        {
            self.section = section;
        }
    }

    pub(super) fn navigation(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("navigation")
            .exact_width(190.)
            .resizable(false)
            .show(ctx, |ui| {
                ui.add_space(12.);
                egui::ScrollArea::vertical()
                    .id_salt("navigation-sections")
                    .max_height((ui.available_height() - 92.).max(100.))
                    .show(ui, |ui| {
                        for section in PRIMARY {
                            self.navigation_button(ui, section);
                        }
                        ui.add_space(18.);
                        egui::CollapsingHeader::new("Accounts & email")
                            .default_open(ACCOUNTS.contains(&self.section))
                            .show(ui, |ui| {
                                for section in ACCOUNTS {
                                    self.navigation_button(ui, section);
                                }
                            });
                        egui::CollapsingHeader::new("More tools")
                            .default_open(
                                !PRIMARY.contains(&self.section)
                                    && !ACCOUNTS.contains(&self.section)
                                    && self.section != Section::Settings,
                            )
                            .show(ui, |ui| {
                                for section in Section::ALL {
                                    if !PRIMARY.contains(&section)
                                        && !ACCOUNTS.contains(&section)
                                        && section != Section::Settings
                                    {
                                        self.navigation_button(ui, section);
                                    }
                                }
                            });
                    });
                ui.separator();
                self.navigation_button(ui, Section::Settings);
                ui.small(format!("v{} · Windows", env!("CARGO_PKG_VERSION")));
            });
    }

    pub(super) fn continue_recording(&mut self) {
        let result = self.browser.current_url().and_then(|url| {
            self.recorder
                .resume_at(&url, self.runner.protected_navigation)
        });
        if result.is_err() {
            self.message(result);
            return;
        }
        self.browser.set_recording(true);
        self.section = Section::Browser;
        self.success("Recording. Use the website, then choose Stop recording and edit steps.");
    }

    pub(super) fn stop_recording(&mut self) {
        self.recorder.stop();
        self.browser.set_recording(false);
        self.success("Recording stopped. Choose Edit recorded steps to save your workflow.");
    }

    pub(super) fn edit_recording(&mut self) {
        let result = (|| -> Result<()> {
            let workflow = self
                .recorder
                .to_workflow(unique_id("recorded-workflow"), &self.browser.current_url()?)?;
            self.stop_recording();
            self.remember_edit();
            self.workflow = workflow;
            self.selected = None;
            self.section = Section::Builder;
            self.success("Recorded workflow opened as a new draft. Edit its inputs, then save.");
            Ok(())
        })();
        self.message(result);
    }

    pub(super) fn create_empty_workflow(&mut self) {
        self.stop_recording();
        self.remember_edit();
        self.workflow = Workflow {
            version: 1,
            id: unique_id("workflow"),
            name: "New workflow".into(),
            steps: vec![],
            permissions: Permissions::default(),
        };
        self.selected = None;
        self.link_from = None;
        self.dragged_action = None;
        self.revision = 0;
        self.canvas_editor = false;
        self.confirm_new_workflow = false;
        self.section = Section::Builder;
        self.success("New workflow ready. Add its first step, then save.");
    }

    pub(super) fn request_new_workflow(&mut self) {
        let result = (|| -> Result<()> {
            let saved = self.db.load("workflows", &self.workflow.id)?;
            if !self.workflow.steps.is_empty()
                && saved != Some(serde_json::to_value(&self.workflow)?)
            {
                self.confirm_new_workflow = true;
            } else {
                self.create_empty_workflow();
            }
            Ok(())
        })();
        self.message(result);
    }

    pub(super) fn dashboard(&mut self, ui: &mut egui::Ui) {
        ui.set_max_width(900.);
        ui.heading("Automate a task, one step at a time");
        ui.label("A workflow is a saved list of browser actions. Record what you do, or add the steps yourself.");
        ui.add_space(22.);
        ui.horizontal_wrapped(|ui| {
            let label = if self.recorder.steps.is_empty() {
                "Record a workflow"
            } else {
                "Continue recording"
            };
            if ui
                .add(
                    egui::Button::new(RichText::new(label).color(Color32::WHITE))
                        .fill(ui.visuals().selection.bg_fill),
                )
                .clicked()
            {
                self.continue_recording();
            }
            if ui.button("Build step by step").clicked() {
                self.request_new_workflow();
            }
        });
        ui.add_space(26.);
        for (title, description) in [
            (
                "1. Open your website",
                "Use Browser to open the website you have permission to automate.",
            ),
            (
                "2. Record or add steps",
                "Capture clicks and form actions, then adjust the steps in Workflows.",
            ),
            (
                "3. Review and run",
                "Save your workflow, review its permissions and watch it run in Browser.",
            ),
        ] {
            ui.label(RichText::new(title).strong().size(18.));
            ui.label(description);
            ui.add_space(14.);
        }
        ui.horizontal_wrapped(|ui| {
            if ui.button("Open browser").clicked() {
                self.section = Section::Browser;
            }
            ui.collapsing("Try a safe example", |ui| {
                ui.label("Practice on the built-in local website before using your own.");
                if ui.button("Open practice website").clicked() {
                    let result = self.browser.navigate(&self.site.url);
                    self.message(result);
                    self.section = Section::Browser;
                }
            });
        });
        ui.add_space(24.);
        ui.separator();
        ui.heading("Your workflows");
        if !self.workflow.steps.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("Current draft: {}", self.workflow.name));
                if ui.button("Continue editing").clicked() {
                    self.section = Section::Builder;
                }
            });
        }
        if self.workflows.is_empty() {
            ui.label("Saved workflows will appear here. Start by recording a task or building its steps.");
        }
        for workflow in self.workflows.clone() {
            ui.horizontal_wrapped(|ui| {
                if ui.button(&workflow.name).clicked() {
                    self.remember_edit();
                    self.workflow = workflow;
                    self.selected = None;
                    self.section = Section::Builder;
                } else {
                    ui.weak(format!("{} steps", workflow.steps.len()));
                }
            });
        }
        ui.add_space(20.);
        ui.collapsing("Workspace details", |ui| {
            ui.label(format!(
                "{} saved workflows · {} browser tabs",
                self.workflows.len(),
                self.browser.tabs.len()
            ));
            ui.label(format!(
                "Current workflow: {}",
                state_label(self.runner.engine.state())
            ));
            ui.label(format!(
                "App and browser memory: {} MiB · {} processes",
                self.ram / 1_048_576,
                self.process_count
            ));
            ui.label(
                "Manage extra browser sessions, schedules, scripts and data under More tools.",
            );
        });
    }
}
