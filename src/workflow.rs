use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Workflow {
    pub version: u16,
    pub id: String,
    pub name: String,
    pub steps: Vec<Step>,
    pub permissions: Permissions,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub id: String,
    pub name: String,
    pub action: Action,
    pub timeout_ms: u32,
    pub on_error: OnError,
    pub breakpoint: bool,
    pub position: [f32; 2],
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Permissions {
    pub origins: Vec<String>,
    pub files: Vec<FilePermissionRequest>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FilePermissionRequest {
    pub id: String,
    pub purpose: FilePurpose,
    pub suggested_name: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilePurpose {
    Upload,
    Download,
    Screenshot,
    SaveResult,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum OnError {
    Stop {},
    Pause {},
    Retry { max_retries: u8, delay_ms: u32 },
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ValueSource {
    Verification { request_id: String },
    Literal { value: String },
    Variable { name: String },
    Secret { vault_id: String },
    Manual { input_id: String, sensitive: bool },
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Target {
    Fallback { strategies: Vec<Target> },
    Css { selector: String },
    XPath { expression: String },
    Text { text: String, exact: bool },
    Role { role: String, name: String },
    Label { text: String },
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Condition {
    VariableEquals {
        name: String,
        value: serde_json::Value,
    },
    VariableContains {
        name: String,
        text: String,
    },
    RegexMatches {
        name: String,
        pattern: String,
    },
    ElementExists {
        target: Target,
    },
    TextContains {
        target: Target,
        text: String,
    },
}
#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ElementState {
    Attached {},
    Visible {},
    Hidden {},
    Absent {},
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Email {
        operation: crate::mailflow::MailOperation,
    },
    Navigate {
        url: String,
    },
    NewTab {
        name: String,
        url: String,
    },
    CloseTab {},
    SwitchTab {
        name: String,
    },
    Click {
        target: Target,
    },
    DoubleClick {
        target: Target,
    },
    RightClick {
        target: Target,
    },
    Hover {
        target: Target,
    },
    Scroll {
        x: i32,
        y: i32,
    },
    Fill {
        target: Target,
        value: ValueSource,
    },
    Select {
        target: Target,
        value: ValueSource,
    },
    Check {
        target: Target,
        checked: bool,
    },
    Key {
        target: Option<Target>,
        key: String,
    },
    WaitElement {
        target: Target,
        state: ElementState,
    },
    WaitNavigation {
        expected_url: Option<String>,
    },
    AssertText {
        target: Target,
        text: String,
        exact: bool,
    },
    Extract {
        target: Target,
        variable: String,
    },
    Screenshot {
        file_request_id: String,
    },
    SetVariable {
        name: String,
        value: serde_json::Value,
    },
    Branch {
        condition: Condition,
        then_steps: Vec<Step>,
        else_steps: Vec<Step>,
    },
    Repeat {
        count: u32,
        steps: Vec<Step>,
    },
    CallWorkflow {
        workflow_id: String,
        revision_id: i64,
    },
    Pause {
        reason: String,
    },
    Script {
        source: String,
    },
    SaveResult {
        variable: String,
        file_request_id: String,
    },
    Upload {
        target: Target,
        file_request_id: String,
    },
    Download {
        url: String,
        file_request_id: String,
    },
}
impl Default for Workflow {
    fn default() -> Self {
        Self {
            version: 1,
            id: "workflow".into(),
            name: "New workflow".into(),
            steps: vec![],
            permissions: Permissions::default(),
        }
    }
}
impl Step {
    pub fn new(id: impl Into<String>, action: Action) -> Self {
        let id = id.into();
        Self {
            name: id.clone(),
            id,
            action,
            timeout_ms: 30_000,
            on_error: OnError::Stop {},
            breakpoint: false,
            position: [0.0, 0.0],
        }
    }
}
impl Action {
    pub fn is_read_only(&self) -> bool {
        if let Self::Email { operation } = self {
            return !matches!(
                operation,
                crate::mailflow::MailOperation::ConfirmLink { .. }
            );
        }
        matches!(
            self,
            Self::WaitElement { .. }
                | Self::WaitNavigation { .. }
                | Self::AssertText { .. }
                | Self::Extract { .. }
                | Self::Branch { .. }
                | Self::Script { .. }
        )
    }
    pub fn label(&self) -> &'static str {
        match self {
            Self::Email { operation } => operation.label(),
            Self::Navigate { .. } => "Navigate",
            Self::NewTab { .. } => "New tab",
            Self::CloseTab { .. } => "Close tab",
            Self::SwitchTab { .. } => "Switch tab",
            Self::Click { .. } => "Click",
            Self::DoubleClick { .. } => "Double click",
            Self::RightClick { .. } => "Right click",
            Self::Hover { .. } => "Hover",
            Self::Scroll { .. } => "Scroll",
            Self::Fill { .. } => "Fill",
            Self::Select { .. } => "Select",
            Self::Check { .. } => "Check",
            Self::Key { .. } => "Key",
            Self::WaitElement { .. } => "Wait element",
            Self::WaitNavigation { .. } => "Wait navigation",
            Self::AssertText { .. } => "Assert text",
            Self::Extract { .. } => "Extract",
            Self::Screenshot { .. } => "Screenshot",
            Self::SetVariable { .. } => "Set variable",
            Self::Branch { .. } => "Branch",
            Self::Repeat { .. } => "Repeat",
            Self::CallWorkflow { .. } => "Call workflow",
            Self::Pause { .. } => "Pause",
            Self::Script { .. } => "Script",
            Self::SaveResult { .. } => "Save result",
            Self::Upload { .. } => "Upload",
            Self::Download { .. } => "Download",
        }
    }
}
#[derive(Clone)]
pub struct ValidatedWorkflow {
    workflow: Workflow,
}
impl ValidatedWorkflow {
    pub fn workflow(&self) -> &Workflow {
        &self.workflow
    }
    pub fn into_workflow(self) -> Workflow {
        self.workflow
    }
    pub fn new(workflow: Workflow) -> Result<Self, WorkflowError> {
        validate_workflow(workflow, &Limits::default()).map_err(|_| WorkflowError::Validation)
    }
}
impl Workflow {
    pub fn validate(&self) -> Result<(), WorkflowError> {
        ValidatedWorkflow::new(self.clone()).map(|_| ())
    }
}
#[derive(Clone, Copy)]
pub struct Limits {
    pub import_bytes: usize,
    pub nodes: usize,
    pub depth: usize,
    pub transitions: u64,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            import_bytes: 1_048_576,
            nodes: 1000,
            depth: 16,
            transitions: 100_000,
        }
    }
}
#[derive(Debug, thiserror::Error)]
pub enum WorkflowError {
    #[error("workflow exceeds import limit")]
    Oversized,
    #[error("invalid workflow JSON")]
    Json,
    #[error("workflow validation failed")]
    Validation,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidationError {
    pub code: &'static str,
    pub step_id: Option<String>,
}
pub fn parse_workflow(bytes: &[u8], limits: &Limits) -> Result<Workflow, WorkflowError> {
    if bytes.len() > limits.import_bytes.min(1_048_576) {
        return Err(WorkflowError::Oversized);
    }
    serde_json::from_slice(bytes).map_err(|_| WorkflowError::Json)
}
pub fn validate_workflow(
    workflow: Workflow,
    limits: &Limits,
) -> Result<ValidatedWorkflow, Vec<ValidationError>> {
    let mut check = Validator {
        limits: *limits,
        ids: BTreeSet::new(),
        variables: BTreeSet::new(),
        references: BTreeSet::new(),
        files: &workflow.permissions.files,
        errors: vec![],
    };
    if workflow.version != 1 {
        check.error("unsupported_version", None);
    }
    if !valid_id(&workflow.id) || workflow.name.is_empty() || workflow.name.len() > 256 {
        check.error("invalid_workflow_identity", None);
    }
    if workflow.permissions.origins.len() > 128 || workflow.permissions.files.len() > 128 {
        check.error("permission_limit", None);
    }
    let mut origins = BTreeSet::new();
    for origin in &workflow.permissions.origins {
        match safe_url(origin) {
            Ok(url)
                if url.path() == "/"
                    && url.query().is_none()
                    && url.fragment().is_none()
                    && origins.insert(url.origin().ascii_serialization()) => {}
            _ => check.error("invalid_origin_request", None),
        }
    }
    let mut files = BTreeSet::new();
    for file in &workflow.permissions.files {
        let stem = file
            .suggested_name
            .split('.')
            .next()
            .unwrap_or_default()
            .to_ascii_uppercase();
        let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || (stem.len() == 4
                && (stem.starts_with("COM") || stem.starts_with("LPT"))
                && stem.as_bytes()[3].is_ascii_digit());
        if !valid_id(&file.id)
            || !files.insert(file.id.clone())
            || file.suggested_name.is_empty()
            || file.suggested_name.len() > 255
            || file.suggested_name.contains(['/', '\\', ':'])
            || file.suggested_name.chars().any(char::is_control)
            || file.suggested_name.ends_with(['.', ' '])
            || reserved
        {
            check.error("invalid_file_request", None);
        }
    }
    check.steps(&workflow.steps, 0);
    if check
        .references
        .iter()
        .any(|name| !check.variables.contains(name))
    {
        check.error("unknown_variable", None);
    }
    if serde_json::to_vec(&workflow).map_or(true, |bytes| {
        bytes.len() > limits.import_bytes.min(1_048_576)
    }) {
        check.error("workflow_size_limit", None);
    }
    if check.errors.is_empty() {
        Ok(ValidatedWorkflow { workflow })
    } else {
        Err(check.errors)
    }
}
struct Validator<'a> {
    limits: Limits,
    ids: BTreeSet<String>,
    variables: BTreeSet<String>,
    references: BTreeSet<String>,
    files: &'a [FilePermissionRequest],
    errors: Vec<ValidationError>,
}
impl Validator<'_> {
    fn error(&mut self, code: &'static str, step: Option<&str>) {
        if self.errors.len() < 128 {
            self.errors.push(ValidationError {
                code,
                step_id: step.filter(|id| valid_id(id)).map(str::to_owned),
            });
        }
    }
    fn text(&mut self, value: &str, max: usize, id: &str) {
        if value.is_empty() || value.len() > max {
            self.error("text_size_limit", Some(id));
        }
    }
    fn variable(&mut self, name: &str, define: bool, id: &str) {
        if !valid_id(name) {
            self.error("invalid_variable", Some(id));
        } else if define {
            self.variables.insert(name.to_owned());
        } else {
            self.references.insert(name.to_owned());
        }
    }
    fn target(&mut self, target: &Target, id: &str) {
        match target {
            Target::Fallback { strategies } => {
                if strategies.is_empty()
                    || strategies.len() > 8
                    || strategies
                        .iter()
                        .any(|t| matches!(t, Target::Fallback { .. }))
                {
                    self.error("invalid_target_fallback", Some(id));
                } else {
                    for strategy in strategies {
                        self.target(strategy, id);
                    }
                }
            }
            Target::Css { selector } => {
                self.text(selector, 2048, id);
                if scraper::Selector::parse(selector).is_err() {
                    self.error("invalid_css_selector", Some(id));
                }
            }
            Target::XPath { expression } => self.text(expression, 2048, id),
            Target::Text { text, .. } | Target::Label { text } => self.text(text, 2048, id),
            Target::Role { role, name } => {
                self.text(role, 64, id);
                self.text(name, 2048, id);
            }
        }
    }
    fn value(&mut self, value: &ValueSource, id: &str) {
        match value {
            ValueSource::Verification { request_id } => {
                if !valid_id(request_id) {
                    self.error("invalid_verification_reference", Some(id));
                }
            }
            ValueSource::Literal { value } => {
                if value.len() > 16_384 {
                    self.error("input_size_limit", Some(id));
                }
            }
            ValueSource::Variable { name } => self.variable(name, false, id),
            ValueSource::Secret { vault_id } => {
                if !valid_id(vault_id) {
                    self.error("invalid_secret_reference", Some(id));
                }
            }
            ValueSource::Manual { input_id, .. } => {
                if !valid_id(input_id) {
                    self.error("invalid_manual_input", Some(id));
                }
            }
        }
    }
    fn condition(&mut self, condition: &Condition, id: &str) {
        match condition {
            Condition::VariableEquals { name, value } => {
                self.variable(name, false, id);
                if value_size(value) > 65_536 {
                    self.error("value_size_limit", Some(id));
                }
            }
            Condition::VariableContains { name, text } => {
                self.variable(name, false, id);
                self.text(text, 16_384, id);
            }
            Condition::RegexMatches { name, pattern } => {
                self.variable(name, false, id);
                if bounded_regex(pattern).is_err() {
                    self.error("invalid_regex", Some(id));
                }
            }
            Condition::ElementExists { target } => self.target(target, id),
            Condition::TextContains { target, text } => {
                self.target(target, id);
                self.text(text, 16_384, id);
            }
        }
    }
    fn file(&mut self, request: &str, purpose: FilePurpose, id: &str) {
        if !self
            .files
            .iter()
            .any(|file| file.id == request && file.purpose == purpose)
        {
            self.error("missing_file_request", Some(id));
        }
    }
    fn steps(&mut self, steps: &[Step], depth: usize) {
        if depth >= self.limits.depth.min(16) {
            self.error("nesting_limit", None);
            return;
        }
        for step in steps {
            if self.ids.len() >= self.limits.nodes.min(1000) {
                self.error("node_limit", None);
                return;
            }
            let id = step.id.as_str();
            if !valid_id(id) || !self.ids.insert(step.id.clone()) {
                self.error("duplicate_or_invalid_step_id", Some(id));
            }
            if step.name.len() > 256
                || !(1..=120_000).contains(&step.timeout_ms)
                || step.position.iter().any(|n| !n.is_finite())
            {
                self.error("invalid_step_configuration", Some(id));
            }
            if let OnError::Retry {
                max_retries,
                delay_ms,
            } = step.on_error
                && (max_retries > 3 || delay_ms > 30_000)
            {
                self.error("invalid_retry_limit", Some(id));
            }
            match &step.action {
                Action::Email { operation } => {
                    if operation.validate().is_err() {
                        self.error("invalid_mail_action", Some(id));
                    }
                }
                Action::Navigate { url }
                | Action::Download { url, .. }
                | Action::NewTab { url, .. }
                    if safe_url(url).is_err() =>
                {
                    self.error("unsafe_url", Some(id));
                }
                _ => (),
            }
            match &step.action {
                Action::NewTab { name, .. } | Action::SwitchTab { name } => {
                    if !valid_id(name) {
                        self.error("invalid_tab_name", Some(id));
                    }
                }
                Action::Click { target }
                | Action::DoubleClick { target }
                | Action::RightClick { target }
                | Action::Hover { target }
                | Action::Check { target, .. }
                | Action::WaitElement { target, .. } => self.target(target, id),
                Action::Fill { target, value } | Action::Select { target, value } => {
                    self.target(target, id);
                    self.value(value, id);
                }
                Action::Scroll { x, y } => {
                    if x.unsigned_abs() > 100_000 || y.unsigned_abs() > 100_000 {
                        self.error("scroll_limit", Some(id));
                    }
                }
                Action::Key { target, key } => {
                    if let Some(target) = target {
                        self.target(target, id);
                    }
                    if !valid_key(key) {
                        self.error("invalid_key", Some(id));
                    }
                }
                Action::WaitNavigation {
                    expected_url: Some(url),
                } => {
                    if safe_url(url).is_err() {
                        self.error("unsafe_url", Some(id));
                    }
                }
                Action::AssertText { target, text, .. } => {
                    self.target(target, id);
                    self.text(text, 16_384, id);
                }
                Action::Extract { target, variable } => {
                    self.target(target, id);
                    self.variable(variable, true, id);
                }
                Action::Screenshot { file_request_id } => {
                    self.file(file_request_id, FilePurpose::Screenshot, id)
                }
                Action::SetVariable { name, value } => {
                    self.variable(name, true, id);
                    if value_size(value) > 65_536 {
                        self.error("value_size_limit", Some(id));
                    }
                }
                Action::Branch {
                    condition,
                    then_steps,
                    else_steps,
                } => {
                    self.condition(condition, id);
                    self.steps(then_steps, depth + 1);
                    self.steps(else_steps, depth + 1);
                }
                Action::Repeat { count, steps } => {
                    if !(1..=10_000).contains(count) {
                        self.error("loop_limit", Some(id));
                    }
                    self.steps(steps, depth + 1);
                }
                Action::CallWorkflow {
                    workflow_id,
                    revision_id,
                } => {
                    if !valid_id(workflow_id) || *revision_id <= 0 {
                        self.error("invalid_workflow_reference", Some(id));
                    }
                }
                Action::Pause { reason } => {
                    if reason.len() > 512 {
                        self.error("reason_size_limit", Some(id));
                    }
                }
                Action::Script { source } => self.text(source, 32_768, id),
                Action::SaveResult {
                    variable,
                    file_request_id,
                } => {
                    self.variable(variable, false, id);
                    self.file(file_request_id, FilePurpose::SaveResult, id);
                }
                Action::Upload {
                    target,
                    file_request_id,
                } => {
                    self.target(target, id);
                    self.file(file_request_id, FilePurpose::Upload, id);
                }
                Action::Download {
                    file_request_id, ..
                } => self.file(file_request_id, FilePurpose::Download, id),
                _ => (),
            }
        }
    }
}
pub fn valid_key(key: &str) -> bool {
    if key.len() > 64 {
        return false;
    }
    let parts: Vec<_> = key.split('+').collect();
    let Some(last) = parts.last() else {
        return false;
    };
    let mut modifiers = BTreeSet::new();
    for modifier in &parts[..parts.len() - 1] {
        let normalized = match *modifier {
            "Ctrl" | "Control" => "Control",
            "Alt" => "Alt",
            "Shift" => "Shift",
            _ => return false,
        };
        if !modifiers.insert(normalized) {
            return false;
        }
    }
    (last.len() == 1 && last.as_bytes()[0].is_ascii_graphic())
        || matches!(
            *last,
            "Enter"
                | "Tab"
                | "Escape"
                | "Backspace"
                | "Delete"
                | "ArrowUp"
                | "ArrowDown"
                | "ArrowLeft"
                | "ArrowRight"
                | "Home"
                | "End"
                | "PageUp"
                | "PageDown"
                | "Space"
        )
}
pub fn bounded_regex(pattern: &str) -> Result<Regex, &'static str> {
    if pattern.len() > 2048 {
        return Err("regex_pattern_limit");
    }
    RegexBuilder::new(pattern)
        .size_limit(1_048_576)
        .dfa_size_limit(1_048_576)
        .nest_limit(32)
        .build()
        .map_err(|_| "invalid_regex")
}
pub fn safe_url(value: &str) -> Result<url::Url, &'static str> {
    let parsed = url::Url::parse(value).map_err(|_| "invalid_url")?;
    let local = parsed.host_str().is_some_and(|host| {
        host == "localhost" || host == "127.0.0.1" || host == "[::1]" || host == "::1"
    });
    if !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.host_str().is_none()
        || !(parsed.scheme() == "https" || parsed.scheme() == "http" && local)
    {
        return Err("unsafe_url");
    }
    Ok(parsed)
}
pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && !id.chars().any(char::is_control)
}
pub fn value_size(value: &serde_json::Value) -> usize {
    serde_json::to_vec(value).map_or(usize::MAX, |bytes| bytes.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selector_fallbacks_are_bounded_and_cannot_nest() {
        let valid = Target::Fallback {
            strategies: vec![
                Target::Css {
                    selector: "#missing".into(),
                },
                Target::Label {
                    text: "Email".into(),
                },
            ],
        };
        let mut flow = Workflow {
            steps: vec![Step::new(
                "click",
                Action::Click {
                    target: valid.clone(),
                },
            )],
            ..Workflow::default()
        };
        flow.validate().unwrap();
        flow.steps[0].action = Action::Click {
            target: Target::Fallback {
                strategies: vec![valid],
            },
        };
        assert!(flow.validate().is_err());
    }
    #[test]
    fn keyboard_validation_matches_the_native_adapter() {
        assert!(valid_key("Ctrl+A"));
        assert!(valid_key("Shift+Tab"));
        assert!(!valid_key("Meta+L"));
        assert!(!valid_key("é"));
        assert!(!valid_key("Ctrl+Ctrl+A"));
    }
    #[test]
    fn duplicate_nested_step_ids_are_rejected() {
        let workflow = Workflow {
            steps: vec![Step::new(
                "same",
                Action::Repeat {
                    count: 2,
                    steps: vec![Step::new(
                        "same",
                        Action::Pause {
                            reason: "test".into(),
                        },
                    )],
                },
            )],
            ..Workflow::default()
        };
        assert!(validate_workflow(workflow, &Limits::default()).is_err());
    }
    #[test]
    fn unbounded_loops_and_unsafe_urls_are_rejected() {
        for action in [
            Action::Repeat {
                count: u32::MAX,
                steps: vec![],
            },
            Action::Navigate {
                url: "javascript:alert(1)".into(),
            },
        ] {
            let mut workflow = Workflow::default();
            workflow.steps.push(Step::new("step", action));
            assert!(workflow.validate().is_err());
        }
    }
    #[test]
    fn import_rejects_unknown_fields_without_echoing_content() {
        let mut value = serde_json::to_value(Workflow::default()).unwrap();
        value["grant_all"] = true.into();
        assert!(parse_workflow(&serde_json::to_vec(&value).unwrap(), &Limits::default()).is_err());
    }
    #[test]
    fn safe_workflow_and_https_url_validate() {
        let mut workflow = Workflow::default();
        workflow.steps.push(Step::new(
            "go",
            Action::Navigate {
                url: "https://example.com".into(),
            },
        ));
        assert!(workflow.validate().is_ok());
        assert!(safe_url("https://example.com").is_ok());
    }
}
