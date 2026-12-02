use super::*;
use crate::workflow::{
    Condition, ElementState, FilePermissionRequest, FilePurpose, OnError, ValueSource,
};

const ACTIONS: [&str; 32] = [
    "Navigate",
    "New tab",
    "Close tab",
    "Switch tab",
    "Click",
    "Double click",
    "Right click",
    "Hover",
    "Scroll",
    "Fill",
    "Select",
    "Check",
    "Key",
    "Wait element",
    "Wait navigation",
    "Assert text",
    "Extract",
    "Screenshot",
    "Set variable",
    "Branch",
    "Repeat",
    "Call workflow",
    "Pause",
    "Script",
    "Save result",
    "Upload",
    "Download",
    "Group",
    "Begin email verification",
    "Wait for email",
    "Retrieve verification code",
    "Handle confirmation link",
];
fn action_label(label: &str) -> &str {
    match label {
        "Navigate" => "Open a website",
        "Fill" => "Type text",
        "Select" => "Choose an option",
        "Check" => "Toggle a checkbox",
        "Key" => "Press a key",
        "Wait element" => "Wait for an element",
        "Assert text" => "Check page text",
        "Branch" => "If / else",
        "Repeat" => "Repeat steps",
        "Call workflow" => "Run another workflow",
        "Pause" => "Pause for me",
        label => label,
    }
}
fn has_origin_request(origins: &[String], url: &str) -> bool {
    let Ok(expected) = crate::policy::canonical_origin(url) else {
        return false;
    };
    origins
        .iter()
        .filter_map(|origin| crate::policy::canonical_origin(origin).ok())
        .any(|origin| origin == expected)
}
fn css() -> Target {
    Target::Css {
        selector: "#element".into(),
    }
}
fn literal() -> ValueSource {
    ValueSource::Literal {
        value: String::new(),
    }
}
fn new_action(index: usize) -> Action {
    match index {
        0 => Action::Navigate {
            url: "https://example.com".into(),
        },
        1 => Action::NewTab {
            name: "second".into(),
            url: "https://example.com".into(),
        },
        2 => Action::CloseTab {},
        3 => Action::SwitchTab {
            name: "main".into(),
        },
        4 => Action::Click { target: css() },
        5 => Action::DoubleClick { target: css() },
        6 => Action::RightClick { target: css() },
        7 => Action::Hover { target: css() },
        8 => Action::Scroll { x: 0, y: 500 },
        9 => Action::Fill {
            target: css(),
            value: literal(),
        },
        10 => Action::Select {
            target: css(),
            value: literal(),
        },
        11 => Action::Check {
            target: css(),
            checked: true,
        },
        12 => Action::Key {
            target: None,
            key: "Enter".into(),
        },
        13 => Action::WaitElement {
            target: css(),
            state: ElementState::Visible {},
        },
        14 => Action::WaitNavigation { expected_url: None },
        15 => Action::AssertText {
            target: css(),
            text: "Expected result".into(),
            exact: false,
        },
        16 => Action::Extract {
            target: css(),
            variable: "result".into(),
        },
        17 => Action::Screenshot {
            file_request_id: "screenshot".into(),
        },
        18 => Action::SetVariable {
            name: "variable".into(),
            value: Value::String(String::new()),
        },
        19 => Action::Branch {
            condition: Condition::VariableEquals {
                name: "variable".into(),
                value: true.into(),
            },
            then_steps: vec![],
            else_steps: vec![],
        },
        20 => Action::Repeat {
            count: 2,
            steps: vec![],
        },
        21 => Action::CallWorkflow {
            workflow_id: String::new(),
            revision_id: 1,
        },
        22 => Action::Pause {
            reason: "Review the live page, then resume".into(),
        },
        23 => Action::Script {
            source: "// emit a configured action with emit(JSON)".into(),
        },
        24 => Action::SaveResult {
            variable: "result".into(),
            file_request_id: "result".into(),
        },
        25 => Action::Upload {
            target: css(),
            file_request_id: "upload".into(),
        },
        26 => Action::Download {
            url: "https://example.com/file".into(),
            file_request_id: "download".into(),
        },
        28..=31 => {
            use crate::mailflow::MailOperation;
            Action::Email {
                operation: match index {
                    28 => MailOperation::Begin {
                        request_id: "registration".into(),
                        mailbox_id: String::new(),
                        recipient_vault_id: String::new(),
                        sender: "verify@example.com".into(),
                        origin: "https://example.com".into(),
                        digits: Some(6),
                        confirmation_path: None,
                    },
                    29 => MailOperation::Wait {
                        request_id: "registration".into(),
                    },
                    30 => MailOperation::RetrieveCode {
                        request_id: "registration".into(),
                    },
                    _ => MailOperation::ConfirmLink {
                        request_id: "registration".into(),
                    },
                },
            }
        }
        _ => Action::Repeat {
            count: 1,
            steps: vec![],
        },
    }
}
fn action_index(action: &Action) -> usize {
    ACTIONS
        .iter()
        .position(|label| *label == action.label())
        .unwrap_or(0)
}
pub(super) fn replace_target(action: &mut Action, target: Target) {
    match action {
        Action::Click { target: t }
        | Action::DoubleClick { target: t }
        | Action::RightClick { target: t }
        | Action::Hover { target: t }
        | Action::Fill { target: t, .. }
        | Action::Select { target: t, .. }
        | Action::Check { target: t, .. }
        | Action::WaitElement { target: t, .. }
        | Action::AssertText { target: t, .. }
        | Action::Extract { target: t, .. }
        | Action::Upload { target: t, .. } => *t = target,
        Action::Key { target: t, .. } => *t = Some(target),
        _ => {}
    }
}
fn refresh_ids(step: &mut Step) {
    step.id = unique_id("node");
    match &mut step.action {
        Action::Branch {
            then_steps,
            else_steps,
            ..
        } => {
            for child in then_steps.iter_mut().chain(else_steps.iter_mut()) {
                refresh_ids(child)
            }
        }
        Action::Repeat { steps, .. } => {
            for child in steps {
                refresh_ids(child)
            }
        }
        _ => {}
    }
}

impl App {
    fn add_action(&mut self, index: usize, position: Option<[f32; 2]>) {
        self.remember_edit();
        let mut step = Step::new(unique_id("node"), new_action(index));
        if let Action::Navigate { url } = &mut step.action
            && let Some(current) = self.browser.current_url().ok().and_then(|url| {
                crate::browser::persisted_url(&url, self.runner.protected_navigation)
            })
        {
            *url = current;
        }
        step.name = action_label(step.action.label()).into();
        step.position = position.unwrap_or([
            45. + (self.workflow.steps.len() % 3) as f32 * 250.,
            45. + (self.workflow.steps.len() / 3) as f32 * 125.,
        ]);
        self.workflow.steps.push(step);
        self.select(self.workflow.steps.len() - 1);
    }
    pub(super) fn builder(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading("Workflow");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add(
                        egui::Button::new(RichText::new("Review and run").color(Color32::WHITE))
                            .fill(ui.visuals().selection.bg_fill),
                    )
                    .clicked()
                {
                    let result = self.prepare_run();
                    self.message(result);
                }
                if ui.button("Save workflow").clicked() {
                    let result = self.save_workflow();
                    self.message(result);
                }
                if ui.button("New workflow").clicked() {
                    self.request_new_workflow();
                }
            });
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("Workflow name");
            ui.add(egui::TextEdit::singleline(&mut self.workflow.name).desired_width(240.));
            ui.menu_button("Open saved", |ui| {
                if self.workflows.is_empty() {
                    ui.label("Save a workflow to find it here.");
                }
                for workflow in self.workflows.clone() {
                    if ui.button(&workflow.name).clicked() {
                        self.remember_edit();
                        self.workflow = workflow;
                        self.selected = None;
                        ui.close();
                    }
                }
            });
            let previous = self.canvas_editor;
            ui.selectable_value(&mut self.canvas_editor, false, "Steps");
            ui.selectable_value(&mut self.canvas_editor, true, "Canvas");
            if previous != self.canvas_editor {
                let result = self
                    .db
                    .save("settings", "canvas_editor", &json!(self.canvas_editor));
                self.message(result);
            }
        });
        ui.collapsing("More workflow tools", |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui.button("Check workflow").clicked() {
                    let result = self.workflow.validate().map_err(anyhow::Error::from);
                    if result.is_ok() {
                        self.success("Workflow is valid");
                    }
                    self.message(result);
                }
                ui.menu_button("Templates", |ui| {
                    if ui.button("Visit and inspect").clicked() {
                        self.remember_edit();
                        self.workflow = Workflow {
                            version: 1,
                            id: unique_id("workflow"),
                            name: "Visit and inspect".into(),
                            permissions: Permissions {
                                origins: vec!["https://example.com".into()],
                                files: vec![],
                            },
                            steps: vec![
                                Step::new(
                                    unique_id("node"),
                                    Action::Navigate {
                                        url: "https://example.com".into(),
                                    },
                                ),
                                Step::new(
                                    unique_id("node"),
                                    Action::Extract {
                                        target: Target::Css {
                                            selector: "h1".into(),
                                        },
                                        variable: "heading".into(),
                                    },
                                ),
                            ],
                        };
                        self.auto_layout();
                        ui.close();
                    }
                    if ui.button("Registration lab").clicked() {
                        self.remember_edit();
                        self.workflow =
                            super::services::registration_fixture_workflow(&self.site.url);
                        self.auto_layout();
                        ui.close();
                    }
                });
                if ui.button("Import").clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .add_filter("Workflow JSON", &["json"])
                        .pick_file()
                {
                    let result = (|| -> Result<()> {
                        let bytes = crate::files::read_bounded(&path, 1_048_576)?;
                        let mut workflow = parse_workflow(&bytes, &Limits::default())?;
                        workflow.validate()?;
                        workflow.id = unique_id("imported");
                        self.remember_edit();
                        self.workflow = workflow;
                        self.selected = None;
                        self.success("Imported as an unapproved draft");
                        Ok(())
                    })();
                    self.message(result);
                }
                if ui.button("Export").clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .set_file_name("workflow.rustbrauto.json")
                        .save_file()
                {
                    let result = (|| -> Result<()> {
                        self.workflow.validate()?;
                        crate::files::atomic_write(
                            &path,
                            &serde_json::to_vec_pretty(&self.workflow)?,
                        )
                    })();
                    self.message(result);
                }
                if ui
                    .add_enabled(!self.undo.is_empty(), egui::Button::new("Undo"))
                    .clicked()
                    && let Some(previous) = self.undo.pop()
                {
                    self.redo.push(self.workflow.clone());
                    self.workflow = previous;
                    self.selected = None;
                }
                if ui
                    .add_enabled(!self.redo.is_empty(), egui::Button::new("Redo"))
                    .clicked()
                    && let Some(next) = self.redo.pop()
                {
                    self.undo.push(self.workflow.clone());
                    self.workflow = next;
                    self.selected = None;
                }
                if ui.button("Auto layout").clicked() {
                    self.remember_edit();
                    self.auto_layout();
                }
                ui.label("Zoom");
                ui.add(
                    egui::Slider::new(&mut self.canvas_zoom, 0.4..=1.5)
                        .show_value(false)
                        .max_decimals(2),
                );
            });
        });
        ui.collapsing("Website and file permissions", |ui| {
            ui.label("Only the exact origins reviewed at execution receive automation permission.");
            let mut remove = None;
            for (index, origin) in self.workflow.permissions.origins.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    ui.text_edit_singleline(origin);
                    if ui.small_button("Remove").clicked() {
                        remove = Some(index);
                    }
                });
            }
            if let Some(index) = remove {
                self.workflow.permissions.origins.remove(index);
            }
            if ui.button("Add origin").clicked() {
                self.workflow
                    .permissions
                    .origins
                    .push("https://example.com".into());
            }
            for file in &mut self.workflow.permissions.files {
                ui.horizontal(|ui| {
                    ui.label(format!("{:?}", file.purpose));
                    ui.text_edit_singleline(&mut file.id);
                    ui.text_edit_singleline(&mut file.suggested_name);
                });
            }
            ui.horizontal_wrapped(|ui| {
                for (purpose, name) in [
                    (FilePurpose::Screenshot, "screenshot.png"),
                    (FilePurpose::Upload, "upload"),
                    (FilePurpose::Download, "download.bin"),
                    (FilePurpose::SaveResult, "result.json"),
                ] {
                    if ui.small_button(format!("Add {purpose:?} grant")).clicked() {
                        self.workflow.permissions.files.push(FilePermissionRequest {
                            id: format!("{purpose:?}").to_lowercase(),
                            purpose,
                            suggested_name: name.into(),
                        });
                    }
                }
            });
        });
        ui.separator();
        if self.canvas_editor {
            let total = ui.available_width();
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(
                    egui::vec2(155., 620.),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.label(RichText::new("Add an action").strong());
                        ui.add(
                            egui::TextEdit::singleline(&mut self.library_filter)
                                .hint_text("Search actions")
                                .desired_width(145.),
                        );
                        egui::ScrollArea::vertical()
                            .id_salt("action-library")
                            .max_height(560.)
                            .show(ui, |ui| {
                                for (index, label) in ACTIONS.iter().enumerate() {
                                    if !label
                                        .to_lowercase()
                                        .contains(&self.library_filter.to_lowercase())
                                    {
                                        continue;
                                    }
                                    let response = ui.add_sized(
                                        [145., 29.],
                                        egui::Button::new(action_label(label))
                                            .sense(egui::Sense::click_and_drag()),
                                    );
                                    if response.clicked() {
                                        self.add_action(index, None);
                                    }
                                    if response.drag_started() {
                                        self.dragged_action = Some(index);
                                    }
                                }
                            });
                    },
                );
                ui.separator();
                self.canvas(ui, (total - 470.).max(240.));
                ui.separator();
                ui.allocate_ui_with_layout(
                    egui::vec2(270., 620.),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        self.node_panel(ui);
                    },
                );
            });
        } else {
            self.step_editor(ui);
        }
        ui.collapsing("Saved versions", |ui| {
            if let Ok(revisions) = self.db.revisions(&self.workflow.id) {
                for (id, value) in revisions.into_iter().rev().take(20) {
                    ui.horizontal(|ui| {
                        ui.label(format!("Revision {id}"));
                        if ui.small_button("Restore as draft").clicked()
                            && let Ok(workflow) = serde_json::from_value::<Workflow>(value)
                        {
                            self.remember_edit();
                            self.workflow = workflow;
                            self.selected = None;
                        }
                    });
                }
            }
        });
        let paste = ui.input(|input| {
            input.events.iter().find_map(|event| {
                if let egui::Event::Paste(text) = event {
                    Some(text.clone())
                } else {
                    None
                }
            })
        });
        if self.paste_requested
            && let Some(text) = paste
        {
            self.paste_requested = false;
            if text.len() <= 256_000 {
                match serde_json::from_str::<Step>(&text) {
                    Ok(mut step) => {
                        refresh_ids(&mut step);
                        self.remember_edit();
                        self.workflow.steps.push(step);
                        self.select(self.workflow.steps.len() - 1);
                    }
                    Err(_) => self.message(Err(anyhow::anyhow!(
                        "Clipboard does not contain a workflow node"
                    ))),
                }
            }
        }
    }
    fn step_editor(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.menu_button("Add step", |ui| {
                ui.label("Choose what the browser should do.");
                ui.add(
                    egui::TextEdit::singleline(&mut self.library_filter)
                        .hint_text("Search all actions"),
                );
                let common = [0, 4, 9, 10, 13, 15, 17, 22];
                for index in common {
                    if action_label(ACTIONS[index])
                        .to_lowercase()
                        .contains(&self.library_filter.to_lowercase())
                        && ui.button(action_label(ACTIONS[index])).clicked()
                    {
                        self.add_action(index, None);
                        ui.close();
                    }
                }
                egui::CollapsingHeader::new("All actions")
                    .open((!self.library_filter.is_empty()).then_some(true))
                    .show(ui, |ui| {
                        egui::ScrollArea::vertical()
                            .max_height(320.)
                            .show(ui, |ui| {
                                for (index, label) in ACTIONS.iter().enumerate() {
                                    if !common.contains(&index)
                                        && action_label(label)
                                            .to_lowercase()
                                            .contains(&self.library_filter.to_lowercase())
                                        && ui.button(action_label(label)).clicked()
                                    {
                                        self.add_action(index, None);
                                        ui.close();
                                    }
                                }
                            });
                    });
            });
            if ui.button("Record steps instead").clicked() {
                self.section = Section::Recorder;
            }
            ui.weak(format!("{} steps", self.workflow.steps.len()));
        });
        ui.add_space(12.);
        if self.workflow.steps.is_empty() {
            ui.heading("What should the browser do first?");
            ui.label("Add “Open a website” to begin. Select each step to set its website, target or text.");
            if ui.button("Add the first website step").clicked() {
                self.add_action(0, None);
            }
            return;
        }
        if ui.available_width() >= 760. {
            ui.columns(2, |columns| {
                self.step_rows(&mut columns[0]);
                self.node_panel(&mut columns[1]);
            });
        } else {
            self.step_rows(ui);
            ui.separator();
            self.node_panel(ui);
        }
    }

    fn step_rows(&mut self, ui: &mut egui::Ui) {
        ui.label("Steps run from top to bottom. Select a step to edit it.");
        egui::ScrollArea::vertical()
            .id_salt("workflow-step-list")
            .max_height(380.)
            .show(ui, |ui| {
                for index in 0..self.workflow.steps.len() {
                    let step = &self.workflow.steps[index];
                    let name = if step.name.is_empty() || step.name == step.action.label() {
                        action_label(step.action.label())
                    } else {
                        &step.name
                    };
                    let label = format!("{}. {}", index + 1, name);
                    ui.horizontal(|ui| {
                        if ui
                            .add_sized(
                                [(ui.available_width() - 142.).max(80.), 42.],
                                egui::Button::selectable(self.selected == Some(index), &label),
                            )
                            .on_hover_text(&label)
                            .clicked()
                        {
                            self.select(index);
                        }
                        if ui
                            .add_enabled(index > 0, egui::Button::new("Up"))
                            .on_hover_text("Move this step earlier")
                            .clicked()
                        {
                            self.remember_edit();
                            self.workflow.steps.swap(index, index - 1);
                            self.select(index - 1);
                        }
                        if ui
                            .add_enabled(
                                index + 1 < self.workflow.steps.len(),
                                egui::Button::new("Down"),
                            )
                            .on_hover_text("Move this step later")
                            .clicked()
                        {
                            self.remember_edit();
                            self.workflow.steps.swap(index, index + 1);
                            self.select(index + 1);
                        }
                    });
                }
            });
    }

    fn auto_layout(&mut self) {
        for (index, step) in self.workflow.steps.iter_mut().enumerate() {
            step.position = [
                40. + (index % 3) as f32 * 250.,
                40. + (index / 3) as f32 * 125.,
            ];
        }
    }
    fn canvas(&mut self, ui: &mut egui::Ui, width: f32) {
        let (rect, response) =
            ui.allocate_exact_size(egui::vec2(width, 610.), egui::Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        painter.rect_filled(
            rect,
            8.,
            if self.dark {
                Color32::from_rgb(10, 19, 27)
            } else {
                Color32::from_rgb(237, 243, 242)
            },
        );
        for x in (0..width as i32).step_by(24) {
            for y in (0..610).step_by(24) {
                painter.circle_filled(
                    rect.min + egui::vec2(x as f32, y as f32),
                    0.8,
                    Color32::from_gray(if self.dark { 43 } else { 204 }),
                );
            }
        }
        if response.dragged_by(egui::PointerButton::Middle) {
            self.canvas_pan += response.drag_delta();
        }
        let size = egui::vec2(210., 80.) * self.canvas_zoom;
        let positions: Vec<_> = self
            .workflow
            .steps
            .iter()
            .map(|s| {
                rect.min
                    + egui::vec2(s.position[0], s.position[1]) * self.canvas_zoom
                    + self.canvas_pan
            })
            .collect();
        for pair in positions.windows(2) {
            let start = pair[0] + egui::vec2(size.x, size.y / 2.);
            let end = pair[1] + egui::vec2(0., size.y / 2.);
            painter.line_segment(
                [start, end],
                egui::Stroke::new(1.6_f32, Color32::from_rgb(63, 143, 131)),
            );
            let arrow = end - egui::vec2(7., 0.);
            painter.line_segment(
                [end, arrow + egui::vec2(0., -4.)],
                egui::Stroke::new(1.5_f32, Color32::from_rgb(63, 143, 131)),
            );
            painter.line_segment(
                [end, arrow + egui::vec2(0., 4.)],
                egui::Stroke::new(1.5_f32, Color32::from_rgb(63, 143, 131)),
            );
        }
        let mut select = None;
        let mut motion = None;
        let mut connect = None;
        let mut start_drag = false;
        for (index, step) in self.workflow.steps.iter().enumerate() {
            let node = egui::Rect::from_min_size(positions[index], size);
            if !node.intersects(rect) {
                continue;
            }
            let response = ui.interact(
                node,
                ui.id().with((&step.id, "node")),
                egui::Sense::click_and_drag(),
            );
            response.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::WidgetType::Button,
                    true,
                    format!("Step {}: {}", index + 1, step.name),
                )
            });
            let active = self.runner.current_step == step.id && self.runner.active();
            let selected = self.selected == Some(index);
            painter.rect_filled(
                node,
                7.,
                if active {
                    Color32::from_rgb(21, 89, 76)
                } else if self.dark {
                    Color32::from_rgb(24, 40, 52)
                } else {
                    Color32::WHITE
                },
            );
            painter.rect_stroke(
                node,
                7.,
                egui::Stroke::new(
                    if selected { 2. } else { 1_f32 },
                    if selected {
                        Color32::from_rgb(74, 211, 180)
                    } else {
                        Color32::from_rgb(53, 78, 90)
                    },
                ),
                egui::StrokeKind::Inside,
            );
            painter.text(
                node.min + egui::vec2(12., 15.) * self.canvas_zoom,
                egui::Align2::LEFT_TOP,
                format!("{:02}  {}", index + 1, step.name),
                egui::FontId::proportional(13. * self.canvas_zoom),
                if self.dark {
                    Color32::from_rgb(231, 241, 241)
                } else {
                    Color32::from_rgb(20, 40, 45)
                },
            );
            painter.text(
                node.min + egui::vec2(12., 45.) * self.canvas_zoom,
                egui::Align2::LEFT_TOP,
                format!(
                    "{}{}",
                    step.action.label(),
                    if step.breakpoint {
                        "  • breakpoint"
                    } else {
                        ""
                    }
                ),
                egui::FontId::proportional(11. * self.canvas_zoom),
                Color32::from_rgb(126, 161, 166),
            );
            if response.clicked() {
                select = Some(index);
            }
            if response.drag_started() {
                start_drag = true;
            }
            if response.dragged() {
                motion = Some((index, response.drag_delta() / self.canvas_zoom));
            }
            let output = egui::Rect::from_center_size(node.right_center(), egui::vec2(15., 15.));
            let input = egui::Rect::from_center_size(node.left_center(), egui::vec2(15., 15.));
            painter.circle_filled(output.center(), 4., Color32::from_rgb(74, 211, 180));
            painter.circle_filled(input.center(), 4., Color32::from_rgb(74, 211, 180));
            if ui
                .interact(
                    output,
                    ui.id().with((&step.id, "out")),
                    egui::Sense::click(),
                )
                .clicked()
            {
                self.link_from = Some(index);
            }
            if ui
                .interact(input, ui.id().with((&step.id, "in")), egui::Sense::click())
                .clicked()
                && let Some(from) = self.link_from.take()
            {
                connect = Some((from, index));
            }
        }
        if start_drag {
            self.remember_edit();
        }
        if let Some(index) = select {
            self.select(index);
        }
        if let Some((index, delta)) = motion {
            self.workflow.steps[index].position[0] += delta.x;
            self.workflow.steps[index].position[1] += delta.y;
        }
        if let Some((from, to)) = connect
            && from != to
        {
            self.remember_edit();
            let step = self.workflow.steps.remove(to);
            let after = if to < from { from - 1 } else { from };
            self.workflow.steps.insert(after + 1, step);
            self.success("Connection updated execution order");
        }
        if ui.input(|i| i.pointer.any_released())
            && let Some(index) = self.dragged_action.take()
            && let Some(pointer) = ui
                .input(|i| i.pointer.interact_pos())
                .filter(|p| rect.contains(*p))
        {
            let pos = (pointer - rect.min - self.canvas_pan) / self.canvas_zoom;
            self.add_action(index, Some([pos.x, pos.y]));
        }
        if self.workflow.steps.is_empty() {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "Drag an action here\nor choose one from the library",
                egui::FontId::proportional(16.),
                Color32::from_rgb(127, 159, 166),
            );
        }
    }
    fn step_permission_hints(&mut self, ui: &mut egui::Ui, index: usize) {
        let action = &self.workflow.steps[index].action;
        let origin = match action {
            Action::Navigate { url } | Action::NewTab { url, .. } => {
                crate::browser::browser_url(url)
                    .ok()
                    .map(|url| url.origin().ascii_serialization())
            }
            _ => None,
        };
        let file = match action {
            Action::Screenshot { file_request_id } => Some((
                file_request_id.clone(),
                FilePurpose::Screenshot,
                "screenshot.png",
            )),
            Action::Upload {
                file_request_id, ..
            } => Some((file_request_id.clone(), FilePurpose::Upload, "upload")),
            Action::Download {
                file_request_id, ..
            } => Some((
                file_request_id.clone(),
                FilePurpose::Download,
                "download.bin",
            )),
            Action::SaveResult {
                file_request_id, ..
            } => Some((
                file_request_id.clone(),
                FilePurpose::SaveResult,
                "result.json",
            )),
            _ => None,
        };
        if let Some(origin) = origin
            && !has_origin_request(&self.workflow.permissions.origins, &origin)
        {
            ui.label("This website needs to be included in your permission review:");
            ui.label(&origin);
            if ui.button("Add website to permission review").clicked() {
                self.remember_edit();
                self.workflow.permissions.origins.push(origin);
                self.success(
                    "Website added to the review. You approve access when starting the workflow.",
                );
            }
        }
        if let Some((id, purpose, name)) = file
            && !self
                .workflow
                .permissions
                .files
                .iter()
                .any(|request| request.id == id)
        {
            ui.label("Choose the actual file when you run this workflow.");
            if ui.button("Add file permission request").clicked() {
                self.remember_edit();
                self.workflow.permissions.files.push(FilePermissionRequest {
                    id,
                    purpose,
                    suggested_name: name.into(),
                });
                self.success("File request added. A native file dialog will ask you to choose the file at run time.");
            }
        }
    }

    fn node_panel(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Step details").strong().size(18.));
        let Some(index) = self.selected.filter(|i| *i < self.workflow.steps.len()) else {
            ui.label("Select a step to change what it does.");
            return;
        };
        ui.horizontal_wrapped(|ui| {
            if ui.small_button("Duplicate").clicked() {
                self.remember_edit();
                let mut step = self.workflow.steps[index].clone();
                refresh_ids(&mut step);
                step.position[0] += 30.;
                step.position[1] += 30.;
                self.workflow.steps.insert(index + 1, step);
                self.select(index + 1);
            }
            if ui.small_button("Copy").clicked()
                && let Ok(text) = serde_json::to_string_pretty(&self.workflow.steps[index])
            {
                ui.ctx().copy_text(text);
            }
            if ui.small_button("Paste").clicked() {
                self.paste_requested = true;
                ui.ctx()
                    .send_viewport_cmd(egui::ViewportCommand::RequestPaste);
            }
            if ui.small_button("Delete").clicked() {
                self.remember_edit();
                self.workflow.steps.remove(index);
                self.selected = None;
            }
        });
        if self.selected != Some(index) || index >= self.workflow.steps.len() {
            return;
        }
        let before = serde_json::to_vec(&self.workflow.steps[index]).unwrap_or_default();
        let before_workflow = self.workflow.clone();
        egui::ScrollArea::vertical()
            .id_salt("node-config")
            .max_height(520.)
            .show(ui, |ui| {
                let step = &mut self.workflow.steps[index];
                ui.label("Step name");
                ui.text_edit_singleline(&mut step.name);
                ui.separator();
                edit_action(ui, &mut step.action, 0);
                ui.collapsing("Timing, retries and debugging", |ui| {
                    ui.checkbox(&mut step.breakpoint, "Breakpoint before execution");
                    ui.horizontal(|ui| {
                        ui.label("Timeout (ms)");
                        ui.add(egui::DragValue::new(&mut step.timeout_ms).range(1..=120_000));
                    });
                    let mut on_error = match step.on_error {
                        OnError::Stop {} => 0,
                        OnError::Pause {} => 1,
                        OnError::Retry { .. } => 2,
                    };
                    egui::ComboBox::from_id_salt("error-mode")
                        .selected_text(
                            ["Stop on failure", "Pause on failure", "Bounded safe retry"][on_error],
                        )
                        .show_ui(ui, |ui| {
                            for (index, label) in
                                ["Stop on failure", "Pause on failure", "Bounded safe retry"]
                                    .iter()
                                    .enumerate()
                            {
                                ui.selectable_value(&mut on_error, index, *label);
                            }
                        });
                    if on_error
                        != match step.on_error {
                            OnError::Stop {} => 0,
                            OnError::Pause {} => 1,
                            OnError::Retry { .. } => 2,
                        }
                    {
                        step.on_error = match on_error {
                            1 => OnError::Pause {},
                            2 => OnError::Retry {
                                max_retries: 2,
                                delay_ms: 500,
                            },
                            _ => OnError::Stop {},
                        };
                    }
                    if let OnError::Retry {
                        max_retries,
                        delay_ms,
                    } = &mut step.on_error
                    {
                        ui.add(
                            egui::DragValue::new(max_retries)
                                .range(1..=3)
                                .prefix("Retries "),
                        );
                        ui.add(
                            egui::DragValue::new(delay_ms)
                                .range(1..=30_000)
                                .prefix("Delay ms "),
                        );
                    }
                });
            });
        if before != serde_json::to_vec(&self.workflow.steps[index]).unwrap_or_default() {
            self.undo.push(before_workflow);
            if self.undo.len() > 64 {
                self.undo.remove(0);
            }
            self.redo.clear();
            self.node_json =
                serde_json::to_string_pretty(&self.workflow.steps[index]).unwrap_or_default();
        }
        self.step_permission_hints(ui, index);
        let has_target = matches!(
            self.workflow.steps[index].action,
            Action::Click { .. }
                | Action::DoubleClick { .. }
                | Action::RightClick { .. }
                | Action::Hover { .. }
                | Action::Fill { .. }
                | Action::Select { .. }
                | Action::Check { .. }
                | Action::WaitElement { .. }
                | Action::AssertText { .. }
                | Action::Extract { .. }
                | Action::Upload { .. }
                | Action::Key { .. }
        );
        if has_target && ui.button("Choose element in browser").clicked() {
            self.pick_pending = true;
            self.browser.set_recording(true);
            let result = self.browser.dom(0, json!({"op":"pick"}));
            self.message(result);
            self.section = Section::Browser;
        }
        ui.collapsing("Advanced step JSON", |ui| {
            ui.add(
                egui::TextEdit::multiline(&mut self.node_json)
                    .code_editor()
                    .desired_rows(8)
                    .desired_width(250.),
            );
            if ui.button("Apply node JSON").clicked() {
                let result = (|| -> Result<()> {
                    let mut step: Step = serde_json::from_str(&self.node_json)?;
                    step.id = self.workflow.steps[index].id.clone();
                    let mut candidate = self.workflow.clone();
                    candidate.steps[index] = step;
                    candidate.validate()?;
                    self.remember_edit();
                    self.workflow = candidate;
                    Ok(())
                })();
                self.message(result);
            }
        });
    }
    pub(super) fn recorder_view(&mut self, ui: &mut egui::Ui) {
        ui.heading("Turn browser actions into a workflow");
        ui.label(
            "Start recording, use the website as usual, then stop and edit the captured steps.",
        );
        ui.add_space(12.);
        ui.label("1. Open the website in Browser.");
        ui.label("2. Record the clicks and form actions you want to repeat.");
        ui.label("3. Choose Edit recorded steps, add input values and save your workflow.");
        ui.add_space(14.);
        ui.horizontal_wrapped(|ui| {
            if ui
                .button(if self.recorder.steps.is_empty() {
                    "Start recording"
                } else {
                    "Continue recording"
                })
                .clicked()
            {
                self.continue_recording();
            }
            if ui
                .add_enabled(
                    self.recorder.active,
                    egui::Button::new(if self.recorder.paused {
                        "Resume"
                    } else {
                        "Pause"
                    }),
                )
                .clicked()
            {
                self.recorder.paused = !self.recorder.paused;
                self.browser
                    .set_recording(self.recorder.active && !self.recorder.paused);
            }
            if ui
                .add_enabled(self.recorder.active, egui::Button::new("Stop recording"))
                .clicked()
            {
                self.stop_recording();
            }
            if ui
                .add_enabled(
                    !self.recorder.steps.is_empty(),
                    egui::Button::new("Edit recorded steps"),
                )
                .clicked()
            {
                self.edit_recording();
            }
        });
        ui.label("Typed values are not recorded. Passwords and other inputs are added securely when you edit or run the workflow.");
        if !self.recorder.steps.is_empty() {
            ui.collapsing("Recording options", |ui| {
                if ui.button("Start a new recording").clicked() {
                    self.confirm_new_recording = true;
                }
            });
        }
        ui.separator();
        for (index, step) in self.recorder.steps.iter().enumerate() {
            ui.label(format!(
                "{}. {}",
                index + 1,
                action_label(step.action.label())
            ));
        }
    }
}
fn text_field(ui: &mut egui::Ui, label: &str, value: &mut String) {
    ui.label(label);
    ui.add(egui::TextEdit::singleline(value).desired_width(250.));
}
fn edit_target(ui: &mut egui::Ui, target: &mut Target) {
    let mut mode = match target {
        Target::Css { .. } => 0,
        Target::XPath { .. } => 1,
        Target::Text { .. } => 2,
        Target::Role { .. } => 3,
        Target::Label { .. } => 4,
        Target::Fallback { .. } => 5,
    };
    let old = mode;
    egui::ComboBox::from_id_salt(ui.id().with("target-mode"))
        .selected_text(
            [
                "CSS selector",
                "XPath",
                "Visible text",
                "Role and accessible name",
                "Semantic label",
                "Ordered fallback strategies",
            ][mode],
        )
        .show_ui(ui, |ui| {
            for (index, label) in [
                "CSS selector",
                "XPath",
                "Visible text",
                "Role and accessible name",
                "Semantic label",
                "Ordered fallback strategies",
            ]
            .iter()
            .enumerate()
            {
                ui.selectable_value(&mut mode, index, *label);
            }
        });
    if old != mode {
        *target = match mode {
            1 => Target::XPath {
                expression: "//button".into(),
            },
            2 => Target::Text {
                text: String::new(),
                exact: true,
            },
            3 => Target::Role {
                role: "button".into(),
                name: String::new(),
            },
            4 => Target::Label {
                text: String::new(),
            },
            5 => Target::Fallback {
                strategies: vec![css()],
            },
            _ => css(),
        };
    }
    match target {
        Target::Fallback { strategies } => {
            let mut remove = None;
            for (index, strategy) in strategies.iter_mut().enumerate() {
                ui.push_id(index, |ui| {
                    ui.collapsing(format!("Strategy {}", index + 1), |ui| {
                        if matches!(strategy, Target::Fallback { .. }) {
                            *strategy = css();
                        }
                        edit_target(ui, strategy);
                        if ui.small_button("Remove strategy").clicked() {
                            remove = Some(index);
                        }
                    });
                });
            }
            if let Some(index) = remove {
                strategies.remove(index);
            }
            if strategies.len() < 8 && ui.small_button("Add fallback").clicked() {
                strategies.push(css());
            }
            ui.small("Fallbacks are tried only when no match exists. Ambiguity always pauses for repair.");
        }
        Target::Css { selector } => text_field(ui, "Selector", selector),
        Target::XPath { expression } => text_field(ui, "Expression", expression),
        Target::Text { text, exact } => {
            text_field(ui, "Text", text);
            ui.checkbox(exact, "Exact text");
        }
        Target::Role { role, name } => {
            text_field(ui, "Role", role);
            text_field(ui, "Accessible name", name);
        }
        Target::Label { text } => text_field(ui, "Label", text),
    };
}
fn edit_value(ui: &mut egui::Ui, value: &mut ValueSource) {
    let mut mode = match value {
        ValueSource::Literal { .. } => 0,
        ValueSource::Variable { .. } => 1,
        ValueSource::Secret { .. } => 2,
        ValueSource::Manual { .. } => 3,
        ValueSource::Verification { .. } => 4,
    };
    let old = mode;
    egui::ComboBox::from_id_salt(ui.id().with("value-mode"))
        .selected_text(
            [
                "Non-sensitive text",
                "Workflow variable",
                "Vault password reference",
                "Protected manual input",
                "Protected verification code",
            ][mode],
        )
        .show_ui(ui, |ui| {
            for (index, label) in [
                "Non-sensitive text",
                "Workflow variable",
                "Vault password reference",
                "Protected manual input",
                "Protected verification code",
            ]
            .iter()
            .enumerate()
            {
                ui.selectable_value(&mut mode, index, *label);
            }
        });
    if old != mode {
        *value = match mode {
            1 => ValueSource::Variable {
                name: "variable".into(),
            },
            2 => ValueSource::Secret {
                vault_id: String::new(),
            },
            3 => ValueSource::Manual {
                input_id: "protected-input".into(),
                sensitive: true,
            },
            4 => ValueSource::Verification {
                request_id: "registration".into(),
            },
            _ => literal(),
        };
    }
    match value {
        ValueSource::Verification { request_id } => {
            text_field(ui, "Registration request ID", request_id)
        }
        ValueSource::Literal { value } => {
            text_field(ui, "Text (use a secure source for secrets)", value)
        }
        ValueSource::Variable { name } => text_field(ui, "Variable name", name),
        ValueSource::Secret { vault_id } => text_field(ui, "Credential ID", vault_id),
        ValueSource::Manual {
            input_id,
            sensitive,
        } => {
            text_field(ui, "Input label", input_id);
            *sensitive = true;
        }
    }
}
fn edit_children(ui: &mut egui::Ui, steps: &mut Vec<Step>, depth: usize) {
    let mut remove = None;
    for (index, step) in steps.iter_mut().enumerate() {
        ui.push_id(&step.id, |ui| {
            ui.collapsing(format!("{}  {}", index + 1, step.name), |ui| {
                text_field(ui, "Name", &mut step.name);
                edit_action(ui, &mut step.action, depth + 1);
                if ui.small_button("Remove child").clicked() {
                    remove = Some(index);
                }
            });
        });
    }
    if let Some(index) = remove {
        steps.remove(index);
    }
    let mut kind = 4;
    egui::ComboBox::from_id_salt(ui.id().with("child-kind"))
        .selected_text("Add child action")
        .show_ui(ui, |ui| {
            for (index, label) in ACTIONS.iter().enumerate() {
                if ui.selectable_value(&mut kind, index, *label).clicked() {
                    let mut step = Step::new(unique_id("node"), new_action(index));
                    step.name = step.action.label().into();
                    steps.push(step);
                }
            }
        });
}
fn edit_action(ui: &mut egui::Ui, action: &mut Action, depth: usize) {
    if depth >= 16 {
        ui.label("Maximum group depth reached");
        return;
    }
    let old = action_index(action);
    let mut kind = old;
    egui::ComboBox::from_id_salt(ui.id().with("action-kind"))
        .selected_text(action_label(action.label()))
        .show_ui(ui, |ui| {
            for (index, label) in ACTIONS.iter().enumerate() {
                ui.selectable_value(&mut kind, index, action_label(label));
            }
        });
    if kind != old {
        *action = new_action(kind);
    }
    match action {
        Action::Email { operation } => edit_mail_operation(ui, operation),
        Action::Navigate { url } => text_field(ui, "Website address", url),
        Action::NewTab { name, url } => {
            text_field(ui, "Tab alias", name);
            text_field(ui, "URL", url);
        }
        Action::SwitchTab { name } => text_field(ui, "Tab alias", name),
        Action::CloseTab {} => {
            ui.label("Closes the active tab; one tab remains open.");
        }
        Action::Click { target }
        | Action::DoubleClick { target }
        | Action::RightClick { target }
        | Action::Hover { target } => edit_target(ui, target),
        Action::Fill { target, value } | Action::Select { target, value } => {
            edit_target(ui, target);
            ui.separator();
            edit_value(ui, value);
        }
        Action::Scroll { x, y } => {
            ui.add(egui::DragValue::new(x).prefix("Horizontal "));
            ui.add(egui::DragValue::new(y).prefix("Vertical "));
        }
        Action::Check { target, checked } => {
            edit_target(ui, target);
            ui.checkbox(checked, "Checked");
        }
        Action::Key { target, key } => {
            text_field(ui, "Key, for example Enter or Ctrl+A", key);
            let mut targeted = target.is_some();
            if ui.checkbox(&mut targeted, "Focus a target first").changed() {
                *target = if targeted { Some(css()) } else { None };
            }
            if let Some(target) = target {
                edit_target(ui, target);
            }
        }
        Action::WaitElement { target, state } => {
            edit_target(ui, target);
            let mut value = match state {
                ElementState::Attached {} => 0,
                ElementState::Visible {} => 1,
                ElementState::Hidden {} => 2,
                ElementState::Absent {} => 3,
            };
            egui::ComboBox::from_id_salt(ui.id().with("element-state"))
                .selected_text(["Attached", "Visible", "Hidden", "Absent"][value])
                .show_ui(ui, |ui| {
                    for (index, label) in ["Attached", "Visible", "Hidden", "Absent"]
                        .iter()
                        .enumerate()
                    {
                        ui.selectable_value(&mut value, index, *label);
                    }
                });
            *state = match value {
                0 => ElementState::Attached {},
                2 => ElementState::Hidden {},
                3 => ElementState::Absent {},
                _ => ElementState::Visible {},
            };
        }
        Action::WaitNavigation { expected_url } => {
            let mut exact = expected_url.is_some();
            if ui.checkbox(&mut exact, "Require exact URL").changed() {
                *expected_url = if exact { Some(String::new()) } else { None };
            }
            if let Some(url) = expected_url {
                text_field(ui, "Expected URL", url);
            }
        }
        Action::AssertText {
            target,
            text,
            exact,
        } => {
            edit_target(ui, target);
            text_field(ui, "Expected text", text);
            ui.checkbox(exact, "Exact match");
        }
        Action::Extract { target, variable } => {
            edit_target(ui, target);
            text_field(ui, "Output variable", variable);
        }
        Action::Screenshot { file_request_id } => {
            text_field(ui, "Screenshot permission ID", file_request_id)
        }
        Action::SetVariable { name, value } => {
            text_field(ui, "Variable name", name);
            let mut text = value
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| value.to_string());
            if ui.text_edit_singleline(&mut text).changed() {
                *value = serde_json::from_str(&text).unwrap_or(Value::String(text));
            }
        }
        Action::Branch {
            condition,
            then_steps,
            else_steps,
        } => {
            edit_condition(ui, condition);
            ui.collapsing("If true", |ui| edit_children(ui, then_steps, depth));
            ui.collapsing("If false", |ui| edit_children(ui, else_steps, depth));
        }
        Action::Repeat { count, steps } => {
            ui.add(
                egui::DragValue::new(count)
                    .range(1..=10_000)
                    .prefix("Iterations "),
            );
            ui.collapsing("Grouped actions", |ui| edit_children(ui, steps, depth));
        }
        Action::CallWorkflow {
            workflow_id,
            revision_id,
        } => {
            text_field(ui, "Workflow ID", workflow_id);
            ui.add(
                egui::DragValue::new(revision_id)
                    .range(1..=i64::MAX)
                    .prefix("Pinned revision "),
            );
        }
        Action::Pause { reason } => text_field(ui, "Instruction for manual intervention", reason),
        Action::Script { source } => {
            super::code_editor::show(ui, source, 10);
        }
        Action::SaveResult {
            variable,
            file_request_id,
        } => {
            text_field(ui, "Variable", variable);
            text_field(ui, "Output permission ID", file_request_id);
        }
        Action::Upload {
            target,
            file_request_id,
        } => {
            edit_target(ui, target);
            text_field(ui, "Upload permission ID", file_request_id);
        }
        Action::Download {
            url,
            file_request_id,
        } => {
            text_field(ui, "Authorized download URL", url);
            text_field(ui, "Download permission ID", file_request_id);
        }
    }
}
fn edit_condition(ui: &mut egui::Ui, condition: &mut Condition) {
    let mut kind = match condition {
        Condition::VariableEquals { .. } => 0,
        Condition::VariableContains { .. } => 1,
        Condition::RegexMatches { .. } => 2,
        Condition::ElementExists { .. } => 3,
        Condition::TextContains { .. } => 4,
    };
    let old = kind;
    egui::ComboBox::from_id_salt(ui.id().with("condition-kind"))
        .selected_text(
            [
                "Variable equals",
                "Variable contains",
                "Regex matches",
                "Element exists",
                "Element contains text",
            ][kind],
        )
        .show_ui(ui, |ui| {
            for (index, label) in [
                "Variable equals",
                "Variable contains",
                "Regex matches",
                "Element exists",
                "Element contains text",
            ]
            .iter()
            .enumerate()
            {
                ui.selectable_value(&mut kind, index, *label);
            }
        });
    if kind != old {
        *condition = match kind {
            1 => Condition::VariableContains {
                name: "variable".into(),
                text: String::new(),
            },
            2 => Condition::RegexMatches {
                name: "variable".into(),
                pattern: String::new(),
            },
            3 => Condition::ElementExists { target: css() },
            4 => Condition::TextContains {
                target: css(),
                text: String::new(),
            },
            _ => Condition::VariableEquals {
                name: "variable".into(),
                value: true.into(),
            },
        };
    }
    match condition {
        Condition::VariableEquals { name, value } => {
            text_field(ui, "Variable", name);
            let mut text = value.to_string();
            if ui.text_edit_singleline(&mut text).changed()
                && let Ok(parsed) = serde_json::from_str(&text)
            {
                *value = parsed;
            }
        }
        Condition::VariableContains { name, text } => {
            text_field(ui, "Variable", name);
            text_field(ui, "Contains", text);
        }
        Condition::RegexMatches { name, pattern } => {
            text_field(ui, "Variable", name);
            text_field(ui, "Regular expression", pattern);
        }
        Condition::ElementExists { target } => edit_target(ui, target),
        Condition::TextContains { target, text } => {
            edit_target(ui, target);
            text_field(ui, "Text", text);
        }
    }
}
fn edit_mail_operation(ui: &mut egui::Ui, operation: &mut crate::mailflow::MailOperation) {
    use crate::mailflow::MailOperation;
    match operation {
        MailOperation::Begin {
            request_id,
            mailbox_id,
            recipient_vault_id,
            sender,
            origin,
            digits,
            confirmation_path,
        } => {
            text_field(ui, "Registration request ID", request_id);
            text_field(ui, "Authorized mailbox ID", mailbox_id);
            text_field(
                ui,
                "Recipient credential ID (encrypted email field)",
                recipient_vault_id,
            );
            text_field(ui, "Exact expected sender", sender);
            text_field(ui, "Approved website origin", origin);
            let mut code = digits.is_some();
            if ui.checkbox(&mut code, "Verification code").changed() {
                *digits = if code { Some(6) } else { None };
                *confirmation_path = if code { None } else { Some("/confirm".into()) };
            }
            if let Some(digits) = digits {
                ui.add(egui::DragValue::new(digits).range(4..=10).prefix("Digits "));
            }
            if let Some(path) = confirmation_path {
                text_field(ui, "Exact confirmation URL path", path);
            }
            ui.label("Place this action before submitting registration. Recipient, request time, session and run are bound automatically.");
        }
        MailOperation::Wait { request_id }
        | MailOperation::RetrieveCode { request_id }
        | MailOperation::ConfirmLink { request_id } => {
            text_field(ui, "Registration request ID", request_id);
            ui.label("Only the matching request in this browser session and run can supply verification data.");
        }
    }
}

#[cfg(test)]
mod usability_tests {
    use super::*;

    #[test]
    fn existing_origin_requests_match_trailing_slashes_and_default_ports() {
        let origins = vec![
            "https://example.com/".into(),
            "https://other.example:443".into(),
        ];
        assert!(has_origin_request(&origins, "https://example.com"));
        assert!(has_origin_request(&origins, "https://other.example"));
        assert!(!has_origin_request(&origins, "https://example.com.evil"));
        assert!(!has_origin_request(&origins, "https://third.example"));
    }
}
