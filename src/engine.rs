use crate::workflow::{
    Action, Condition, Limits, OnError, Step, ValidatedWorkflow, Workflow, bounded_regex,
    value_size,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};
// UI requests use the low range; action callbacks remain unique across runs and sessions.
static NEXT_ATTEMPT: AtomicU64 = AtomicU64::new(1 << 32);

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowRef {
    pub id: String,
    pub revision_id: i64,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActionRequest {
    pub attempt_id: u64,
    pub step_id: String,
    pub action: Action,
    pub timeout_ms: u32,
}
#[derive(Clone)]
pub enum ActionResult {
    Done,
    Value(serde_json::Value),
    Predicate(bool),
    Planned(Vec<Step>),
    Artifact(String),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EffectOutcome {
    NotStarted,
    Completed,
    Unknown,
}
#[derive(Clone, Debug)]
pub struct ActionFailure {
    pub code: String,
    pub outcome: EffectOutcome,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EngineState {
    Idle,
    Running,
    Waiting,
    Paused,
    AwaitingApproval,
    RecoveryRequired,
    Succeeded,
    Failed,
    Cancelled,
}
#[derive(Debug, thiserror::Error)]
#[error("{code}")]
pub struct EngineError {
    pub code: &'static str,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Frame {
    steps: Vec<Step>,
    index: usize,
    repeats_left: u32,
    call: Option<WorkflowRef>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pending {
    request: ActionRequest,
    step: Step,
    retries: u8,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ResolvedCall {
    reference: WorkflowRef,
    workflow: Workflow,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EngineCheckpoint {
    version: u16,
    workflow: Option<Workflow>,
    calls: Vec<ResolvedCall>,
    frames: Vec<Frame>,
    variables: BTreeMap<String, serde_json::Value>,
    state: EngineState,
    pending: Option<Pending>,
    next_attempt: u64,
    transitions: u64,
    generated_steps: usize,
    elapsed_ms: u64,
    breakpoint_skip: Option<String>,
}
pub struct Engine {
    data: EngineCheckpoint,
    started: Instant,
    pending_deadline: Option<Instant>,
    retry: Option<(Step, u8, Instant)>,
    pause_requested: bool,
    last_error: Option<String>,
    regexes: BTreeMap<String, regex::Regex>,
}
impl Default for Engine {
    fn default() -> Self {
        Self {
            data: EngineCheckpoint {
                version: 1,
                workflow: None,
                calls: vec![],
                frames: vec![],
                variables: BTreeMap::new(),
                state: EngineState::Idle,
                pending: None,
                next_attempt: 1,
                transitions: 0,
                generated_steps: 0,
                elapsed_ms: 0,
                breakpoint_skip: None,
            },
            started: Instant::now(),
            pending_deadline: None,
            retry: None,
            pause_requested: false,
            last_error: None,
            regexes: BTreeMap::new(),
        }
    }
}
impl Engine {
    pub fn start(
        &mut self,
        workflow: ValidatedWorkflow,
        calls: BTreeMap<WorkflowRef, ValidatedWorkflow>,
    ) -> Result<(), EngineError> {
        if matches!(
            self.state(),
            EngineState::Running
                | EngineState::Waiting
                | EngineState::AwaitingApproval
                | EngineState::Paused
                | EngineState::RecoveryRequired
        ) {
            return Err(EngineError {
                code: "run_already_active",
            });
        }
        if calls.len() > 128 {
            return Err(EngineError { code: "call_limit" });
        }
        let workflow = workflow.into_workflow();
        let calls: Vec<ResolvedCall> = calls
            .into_iter()
            .map(|(reference, workflow)| ResolvedCall {
                reference,
                workflow: workflow.into_workflow(),
            })
            .collect();
        validate_calls(&workflow, &calls)?;
        let total_bytes = std::iter::once(&workflow)
            .chain(calls.iter().map(|call| &call.workflow))
            .try_fold(0usize, |total, flow| {
                total
                    .checked_add(
                        serde_json::to_vec(flow)
                            .map_err(|_| EngineError {
                                code: "invalid_workflow",
                            })?
                            .len(),
                    )
                    .ok_or(EngineError {
                        code: "workflow_size_limit",
                    })
            })?;
        if total_bytes > 4_194_304 {
            return Err(EngineError {
                code: "workflow_size_limit",
            });
        }
        *self = Self::default();
        self.data.frames.push(Frame {
            steps: workflow.steps.clone(),
            index: 0,
            repeats_left: 1,
            call: None,
        });
        self.data.generated_steps = count_steps(&workflow.steps)
            + calls
                .iter()
                .map(|call| count_steps(&call.workflow.steps))
                .sum::<usize>();
        if self.data.generated_steps > 1000 {
            return Err(EngineError { code: "node_limit" });
        }
        self.data.workflow = Some(workflow);
        self.data.calls = calls;
        self.data.state = EngineState::Running;
        Ok(())
    }
    pub fn next_action(&mut self, now: Instant) -> Result<Option<ActionRequest>, EngineError> {
        if matches!(
            self.state(),
            EngineState::Idle
                | EngineState::Succeeded
                | EngineState::Failed
                | EngineState::Cancelled
                | EngineState::RecoveryRequired
        ) {
            return Ok(None);
        }
        if now.saturating_duration_since(self.started) + Duration::from_millis(self.data.elapsed_ms)
            > Duration::from_secs(3600)
        {
            self.cancel();
            return Err(EngineError {
                code: "run_timeout",
            });
        }
        if self
            .pending_deadline
            .is_some_and(|deadline| now >= deadline)
        {
            let id = self
                .data
                .pending
                .as_ref()
                .ok_or(EngineError {
                    code: "invalid_pending_state",
                })?
                .request
                .attempt_id;
            self.complete_action(
                id,
                Err(ActionFailure {
                    code: "action_timeout".into(),
                    outcome: EffectOutcome::Unknown,
                }),
            )?;
            return Err(EngineError {
                code: "action_timeout",
            });
        }
        if self.state() != EngineState::Running {
            return Ok(None);
        }
        if let Some((step, retries, at)) = self.retry.take() {
            if now < at {
                self.retry = Some((step, retries, at));
                return Ok(None);
            }
            return self.issue(step, retries, now).map(Some);
        }
        for _ in 0..64 {
            self.data.transitions = self.data.transitions.checked_add(1).ok_or(EngineError {
                code: "transition_limit",
            })?;
            if self.data.transitions > Limits::default().transitions {
                self.fail("transition_limit");
                return Err(EngineError {
                    code: "transition_limit",
                });
            }
            let Some(frame) = self.data.frames.last_mut() else {
                self.data.state = EngineState::Succeeded;
                return Ok(None);
            };
            if frame.index >= frame.steps.len() {
                if frame.repeats_left > 1 {
                    frame.repeats_left -= 1;
                    frame.index = 0;
                } else {
                    self.data.frames.pop();
                }
                continue;
            }
            let step = frame.steps[frame.index].clone();
            if step.breakpoint && self.data.breakpoint_skip.as_deref() != Some(&step.id) {
                self.data.breakpoint_skip = Some(step.id);
                self.data.state = EngineState::Paused;
                return Ok(None);
            }
            self.data.breakpoint_skip = None;
            frame.index += 1;
            match &step.action {
                Action::SetVariable { name, value } => {
                    if let Err(error) = self.store_variable(name, value.clone()) {
                        self.fail(error.code);
                        return Err(error);
                    }
                }
                Action::Repeat { count, steps } => self.push_frame(steps.clone(), *count, None)?,
                Action::CallWorkflow {
                    workflow_id,
                    revision_id,
                } => {
                    let reference = WorkflowRef {
                        id: workflow_id.clone(),
                        revision_id: *revision_id,
                    };
                    let child = self
                        .data
                        .calls
                        .iter()
                        .find(|call| call.reference == reference)
                        .ok_or(EngineError {
                            code: "missing_called_revision",
                        })?
                        .workflow
                        .steps
                        .clone();
                    self.push_frame(child, 1, Some(reference))?;
                }
                Action::Branch {
                    condition,
                    then_steps,
                    else_steps,
                } => match self.condition(condition) {
                    Ok(Some(matches)) => self.push_frame(
                        if matches {
                            then_steps.clone()
                        } else {
                            else_steps.clone()
                        },
                        1,
                        None,
                    )?,
                    Ok(None) => return self.issue(step, 0, now).map(Some),
                    Err(error) => {
                        self.fail(error.code);
                        return Err(error);
                    }
                },
                Action::Pause { .. } => {
                    self.data.state = EngineState::Paused;
                    return Ok(None);
                }
                _ => return self.issue(step, 0, now).map(Some),
            }
        }
        Ok(None)
    }
    fn issue(
        &mut self,
        step: Step,
        retries: u8,
        now: Instant,
    ) -> Result<ActionRequest, EngineError> {
        let floor = self.data.next_attempt;
        let previous = NEXT_ATTEMPT
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |next| {
                next.max(floor).checked_add(1)
            })
            .map_err(|_| EngineError {
                code: "attempt_limit",
            })?;
        let attempt_id = previous.max(floor);
        self.data.next_attempt = attempt_id.checked_add(1).ok_or(EngineError {
            code: "attempt_limit",
        })?;
        let request = ActionRequest {
            attempt_id,
            step_id: step.id.clone(),
            action: step.action.clone(),
            timeout_ms: step.timeout_ms,
        };
        self.pending_deadline = now.checked_add(Duration::from_millis(u64::from(step.timeout_ms)));
        self.data.pending = Some(Pending {
            request: request.clone(),
            step,
            retries,
        });
        self.data.state = EngineState::Waiting;
        Ok(request)
    }
    fn push_frame(
        &mut self,
        steps: Vec<Step>,
        repeats_left: u32,
        call: Option<WorkflowRef>,
    ) -> Result<(), EngineError> {
        if self.data.frames.len() >= 16 || !(1..=10_000).contains(&repeats_left) {
            self.fail("frame_limit");
            return Err(EngineError {
                code: "frame_limit",
            });
        }
        self.data.frames.push(Frame {
            steps,
            index: 0,
            repeats_left,
            call,
        });
        Ok(())
    }
    fn condition(&mut self, condition: &Condition) -> Result<Option<bool>, EngineError> {
        let get = |name: &str| {
            self.data.variables.get(name).ok_or(EngineError {
                code: "variable_missing",
            })
        };
        Ok(match condition {
            Condition::VariableEquals { name, value } => Some(get(name)? == value),
            Condition::VariableContains { name, text } => Some(
                get(name)?
                    .as_str()
                    .ok_or(EngineError {
                        code: "variable_not_text",
                    })?
                    .contains(text),
            ),
            Condition::RegexMatches { name, pattern } => {
                let text = get(name)?.as_str().ok_or(EngineError {
                    code: "variable_not_text",
                })?;
                if text.len() > 65_536 {
                    return Err(EngineError {
                        code: "regex_input_limit",
                    });
                }
                if !self.regexes.contains_key(pattern) {
                    if self.regexes.len() >= 32 {
                        self.regexes.pop_first();
                    }
                    self.regexes.insert(
                        pattern.clone(),
                        bounded_regex(pattern).map_err(|_| EngineError {
                            code: "invalid_regex",
                        })?,
                    );
                }
                Some(self.regexes[pattern].is_match(text))
            }
            _ => None,
        })
    }
    fn store_variable(&mut self, name: &str, value: serde_json::Value) -> Result<(), EngineError> {
        let bytes = value_size(&value);
        let total: usize = self
            .data
            .variables
            .iter()
            .filter(|(key, _)| key.as_str() != name)
            .map(|(key, value)| key.len() + value_size(value))
            .sum();
        if !crate::workflow::valid_id(name)
            || bytes > 65_536
            || total.saturating_add(name.len()).saturating_add(bytes) > 1_048_576
            || (!self.data.variables.contains_key(name) && self.data.variables.len() >= 64)
        {
            return Err(EngineError {
                code: "variable_limit",
            });
        }
        self.data.variables.insert(name.to_owned(), value);
        Ok(())
    }
    pub fn complete_action(
        &mut self,
        attempt_id: u64,
        result: Result<ActionResult, ActionFailure>,
    ) -> Result<(), EngineError> {
        if self.state() != EngineState::Waiting
            || self
                .data
                .pending
                .as_ref()
                .is_none_or(|pending| pending.request.attempt_id != attempt_id)
        {
            return Err(EngineError {
                code: "stale_attempt",
            });
        }
        let pending = self.data.pending.take().ok_or(EngineError {
            code: "missing_pending",
        })?;
        self.pending_deadline = None;
        if let Err(failure) = result {
            self.last_error = Some(
                failure
                    .code
                    .chars()
                    .filter(|ch| ch.is_ascii_alphanumeric() || *ch == '_')
                    .take(128)
                    .collect(),
            );
            if failure.outcome == EffectOutcome::Unknown
                || (failure.outcome == EffectOutcome::Completed
                    && !pending.step.action.is_read_only())
            {
                self.data.pending = Some(pending);
                self.data.state = EngineState::RecoveryRequired;
                return Ok(());
            }
            if matches!(
                failure.code.as_str(),
                "target_missing" | "ambiguous_target" | "element_obscured" | "security_challenge"
            ) {
                self.retry = Some((pending.step, pending.retries, Instant::now()));
                self.data.state = EngineState::Paused;
                return Ok(());
            }
            match pending.step.on_error {
                OnError::Retry {
                    max_retries,
                    delay_ms,
                } if pending.retries < max_retries.min(3) => {
                    self.retry = Some((
                        pending.step,
                        pending.retries + 1,
                        Instant::now() + Duration::from_millis(u64::from(delay_ms.min(30_000))),
                    ));
                    self.data.state = EngineState::Running;
                }
                OnError::Pause {} => {
                    self.retry = Some((pending.step, pending.retries, Instant::now()));
                    self.data.state = EngineState::Paused;
                }
                _ => self.data.state = EngineState::Failed,
            }
            return Ok(());
        }
        let result = result.map_err(|_| EngineError {
            code: "invalid_result",
        })?;
        self.data.state = EngineState::Running;
        let applied = match (&pending.step.action, result) {
            (Action::Extract { variable, .. }, ActionResult::Value(value)) => {
                self.store_variable(variable, value)
            }
            (
                Action::Branch {
                    then_steps,
                    else_steps,
                    ..
                },
                ActionResult::Predicate(matches),
            ) => self.push_frame(
                if matches {
                    then_steps.clone()
                } else {
                    else_steps.clone()
                },
                1,
                None,
            ),
            (Action::Script { .. }, ActionResult::Planned(steps)) => self.apply_plan(steps),
            (Action::Extract { .. } | Action::Branch { .. } | Action::Script { .. }, _) => {
                Err(EngineError {
                    code: "result_type_mismatch",
                })
            }
            (_, ActionResult::Done) => Ok(()),
            (
                Action::Screenshot { .. } | Action::Download { .. } | Action::SaveResult { .. },
                ActionResult::Artifact(reference),
            ) if reference.len() <= 2048 => Ok(()),
            _ => Err(EngineError {
                code: "result_type_mismatch",
            }),
        };
        if let Err(error) = applied {
            self.fail(error.code);
            return Err(error);
        }
        if self.pause_requested {
            self.pause_requested = false;
            self.data.state = EngineState::Paused;
        }
        Ok(())
    }
    fn apply_plan(&mut self, steps: Vec<Step>) -> Result<(), EngineError> {
        let count = count_steps(&steps);
        if count > 128
            || self.data.generated_steps.saturating_add(count) > 1000
            || contains_script(&steps)
        {
            return Err(EngineError {
                code: "script_plan_limit",
            });
        }
        let workflow = self.data.workflow.as_ref().ok_or(EngineError {
            code: "missing_workflow",
        })?;
        let mut check = workflow.clone();
        check.steps = steps.clone();
        for (index, name) in self.data.variables.keys().enumerate() {
            check.steps.insert(
                0,
                Step::new(
                    format!("_input_{index}"),
                    Action::SetVariable {
                        name: name.clone(),
                        value: serde_json::Value::Null,
                    },
                ),
            );
        }
        if ValidatedWorkflow::new(check).is_err() {
            return Err(EngineError {
                code: "invalid_script_plan",
            });
        }
        self.data.generated_steps += count;
        self.push_frame(steps, 1, None)
    }
    pub fn fail(&mut self, code: &str) {
        self.last_error = Some(
            code.chars()
                .filter(|ch| ch.is_ascii_alphanumeric() || *ch == '_')
                .take(128)
                .collect(),
        );
        self.data.state = if self.data.pending.is_some() {
            EngineState::RecoveryRequired
        } else {
            EngineState::Failed
        };
    }
    pub fn pause(&mut self) {
        if self.state() == EngineState::Running {
            self.data.state = EngineState::Paused;
        } else if self.state() == EngineState::Waiting {
            self.pause_requested = true;
        }
    }
    pub fn resume(&mut self) -> Result<(), EngineError> {
        if self.state() != EngineState::Paused {
            return Err(EngineError { code: "not_paused" });
        }
        self.data.state = EngineState::Running;
        Ok(())
    }
    pub fn repair_target(&mut self, target: crate::workflow::Target) -> Result<(), EngineError> {
        let check = Workflow {
            steps: vec![Step::new(
                "repair",
                Action::Click {
                    target: target.clone(),
                },
            )],
            ..Workflow::default()
        };
        if check.validate().is_err() || self.state() != EngineState::Paused {
            return Err(EngineError {
                code: "target_repair_denied",
            });
        }
        let (step, _, _) = self.retry.as_mut().ok_or(EngineError {
            code: "no_retry_target",
        })?;
        let existing = match &mut step.action {
            Action::Click { target }
            | Action::DoubleClick { target }
            | Action::RightClick { target }
            | Action::Hover { target }
            | Action::Fill { target, .. }
            | Action::Select { target, .. }
            | Action::Check { target, .. }
            | Action::WaitElement { target, .. }
            | Action::AssertText { target, .. }
            | Action::Extract { target, .. }
            | Action::Upload { target, .. } => target,
            Action::Key {
                target: Some(target),
                ..
            } => target,
            _ => {
                return Err(EngineError {
                    code: "action_has_no_target",
                });
            }
        };
        *existing = target;
        Ok(())
    }
    pub fn cancel(&mut self) {
        if matches!(
            self.state(),
            EngineState::Succeeded
                | EngineState::Failed
                | EngineState::Cancelled
                | EngineState::Idle
        ) {
            return;
        }
        self.data.state = if self.data.pending.is_some() {
            EngineState::RecoveryRequired
        } else {
            EngineState::Cancelled
        };
        self.retry = None;
    }
    pub fn state(&self) -> EngineState {
        self.data.state
    }
    pub fn variables(&self) -> &BTreeMap<String, serde_json::Value> {
        &self.data.variables
    }
    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }
    pub fn pending_action(&self) -> Option<&ActionRequest> {
        self.data.pending.as_ref().map(|pending| &pending.request)
    }
    pub fn checkpoint(&self) -> EngineCheckpoint {
        let mut data = self.data.clone();
        data.elapsed_ms = data
            .elapsed_ms
            .saturating_add(self.started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64);
        if let Some((step, retries, _)) = &self.retry {
            data.pending = Some(Pending {
                request: ActionRequest {
                    attempt_id: data.next_attempt,
                    step_id: step.id.clone(),
                    action: step.action.clone(),
                    timeout_ms: step.timeout_ms,
                },
                step: step.clone(),
                retries: *retries,
            });
            data.state = EngineState::RecoveryRequired;
        }
        data
    }
    pub fn restore(
        checkpoint: EngineCheckpoint,
        calls: BTreeMap<WorkflowRef, ValidatedWorkflow>,
    ) -> Result<Self, EngineError> {
        if checkpoint.version != 1
            || checkpoint.frames.len() > 16
            || checkpoint.variables.len() > 64
            || checkpoint.transitions > 100_000
            || checkpoint.generated_steps > 1000
            || checkpoint.next_attempt == 0
            || checkpoint.next_attempt > u64::MAX - 100_001
            || checkpoint.elapsed_ms > 3_600_000
            || serde_json::to_vec(&checkpoint).map_or(true, |bytes| bytes.len() > 33_554_432)
        {
            return Err(EngineError {
                code: "invalid_checkpoint",
            });
        }
        let workflow = checkpoint.workflow.as_ref().ok_or(EngineError {
            code: "missing_checkpoint_workflow",
        })?;
        if workflow.validate().is_err() {
            return Err(EngineError {
                code: "invalid_checkpoint_workflow",
            });
        }
        validate_calls(workflow, &checkpoint.calls)?;
        for call in &checkpoint.calls {
            if call.workflow.validate().is_err() {
                return Err(EngineError {
                    code: "invalid_checkpoint_call",
                });
            }
            if let Some(current) = calls.get(&call.reference)
                && serde_json::to_vec(current.workflow()).ok()
                    != serde_json::to_vec(&call.workflow).ok()
            {
                return Err(EngineError {
                    code: "called_revision_changed",
                });
            }
        }
        for frame in &checkpoint.frames {
            if frame.index > frame.steps.len()
                || !(1..=10_000).contains(&frame.repeats_left)
                || count_steps(&frame.steps) > 1000
            {
                return Err(EngineError {
                    code: "invalid_checkpoint_cursor",
                });
            }
            let mut check = workflow.clone();
            check.steps = frame.steps.clone();
            for (index, name) in checkpoint.variables.keys().enumerate() {
                check.steps.insert(
                    0,
                    Step::new(
                        format!("_restore_{index}"),
                        Action::SetVariable {
                            name: name.clone(),
                            value: serde_json::Value::Null,
                        },
                    ),
                );
            }
            if check.validate().is_err() {
                return Err(EngineError {
                    code: "invalid_checkpoint_frame",
                });
            }
        }
        let mut engine = Self {
            data: checkpoint,
            ..Self::default()
        };
        let variables = std::mem::take(&mut engine.data.variables);
        for (name, value) in variables {
            engine.store_variable(&name, value)?;
        }
        if engine.data.pending.is_some()
            || matches!(
                engine.state(),
                EngineState::Waiting | EngineState::AwaitingApproval
            )
        {
            engine.data.state = EngineState::RecoveryRequired;
        } else if engine.state() == EngineState::Running {
            engine.data.state = EngineState::Paused;
        }
        Ok(engine)
    }
    /// Called only after native review of the interrupted website action.
    pub fn recover_pending(&mut self, completed: bool) -> Result<(), EngineError> {
        if self.state() != EngineState::RecoveryRequired {
            return Err(EngineError {
                code: "recovery_not_required",
            });
        }
        if !completed {
            self.data.pending = None;
            self.data.state = EngineState::Cancelled;
            return Ok(());
        }
        let pending = self.data.pending.as_ref().ok_or(EngineError {
            code: "pending_outcome_missing",
        })?;
        if matches!(
            pending.step.action,
            Action::Extract { .. } | Action::Branch { .. } | Action::Script { .. }
        ) {
            return Err(EngineError {
                code: "observation_result_required",
            });
        }
        let attempt_id = pending.request.attempt_id;
        self.data.state = EngineState::Waiting;
        self.complete_action(attempt_id, Ok(ActionResult::Done))
    }
    pub fn await_approval(&mut self, attempt_id: u64) -> Result<(), EngineError> {
        if self.state() != EngineState::Waiting
            || self
                .data
                .pending
                .as_ref()
                .is_none_or(|p| p.request.attempt_id != attempt_id)
        {
            return Err(EngineError {
                code: "stale_attempt",
            });
        }
        self.data.state = EngineState::AwaitingApproval;
        self.pending_deadline = None;
        Ok(())
    }
    pub fn approval_resolved(
        &mut self,
        attempt_id: u64,
        approved: bool,
    ) -> Result<(), EngineError> {
        if self.state() != EngineState::AwaitingApproval
            || self
                .data
                .pending
                .as_ref()
                .is_none_or(|p| p.request.attempt_id != attempt_id)
        {
            return Err(EngineError {
                code: "stale_approval",
            });
        }
        if approved {
            self.data.state = EngineState::Waiting;
            self.pending_deadline = Some(
                Instant::now()
                    + Duration::from_millis(u64::from(
                        self.data
                            .pending
                            .as_ref()
                            .ok_or(EngineError {
                                code: "missing_pending",
                            })?
                            .request
                            .timeout_ms,
                    )),
            );
        } else {
            self.data.pending = None;
            self.fail("approval_rejected");
        }
        Ok(())
    }
}
fn count_steps(steps: &[Step]) -> usize {
    steps
        .iter()
        .map(|step| {
            1 + match &step.action {
                Action::Branch {
                    then_steps,
                    else_steps,
                    ..
                } => count_steps(then_steps) + count_steps(else_steps),
                Action::Repeat { steps, .. } => count_steps(steps),
                _ => 0,
            }
        })
        .sum()
}
fn contains_script(steps: &[Step]) -> bool {
    steps.iter().any(|step| match &step.action {
        Action::Script { .. } => true,
        Action::Branch {
            then_steps,
            else_steps,
            ..
        } => contains_script(then_steps) || contains_script(else_steps),
        Action::Repeat { steps, .. } => contains_script(steps),
        _ => false,
    })
}
fn references(steps: &[Step], found: &mut Vec<WorkflowRef>) {
    for step in steps {
        match &step.action {
            Action::CallWorkflow {
                workflow_id,
                revision_id,
            } => found.push(WorkflowRef {
                id: workflow_id.clone(),
                revision_id: *revision_id,
            }),
            Action::Branch {
                then_steps,
                else_steps,
                ..
            } => {
                references(then_steps, found);
                references(else_steps, found);
            }
            Action::Repeat { steps, .. } => references(steps, found),
            _ => (),
        }
    }
}
fn validate_calls(workflow: &Workflow, calls: &[ResolvedCall]) -> Result<(), EngineError> {
    fn visit(
        workflow: &Workflow,
        calls: &[ResolvedCall],
        stack: &mut Vec<String>,
        done: &mut std::collections::BTreeSet<WorkflowRef>,
        depth: usize,
    ) -> Result<(), EngineError> {
        if depth >= 16 || stack.contains(&workflow.id) {
            return Err(EngineError {
                code: "recursive_workflow",
            });
        }
        stack.push(workflow.id.clone());
        let mut found = vec![];
        references(&workflow.steps, &mut found);
        for reference in found {
            if done.contains(&reference) {
                continue;
            }
            let call = calls
                .iter()
                .find(|call| call.reference == reference)
                .ok_or(EngineError {
                    code: "missing_called_revision",
                })?;
            if call.workflow.id != reference.id || reference.revision_id <= 0 {
                return Err(EngineError {
                    code: "called_revision_mismatch",
                });
            }
            visit(&call.workflow, calls, stack, done, depth + 1)?;
            done.insert(reference);
        }
        stack.pop();
        Ok(())
    }
    if calls.len() > 128
        || count_steps(&workflow.steps)
            + calls
                .iter()
                .map(|call| count_steps(&call.workflow.steps))
                .sum::<usize>()
            > 1000
    {
        return Err(EngineError { code: "call_limit" });
    }
    let mut unique = std::collections::BTreeSet::new();
    for call in calls {
        if !unique.insert(&call.reference) || call.workflow.validate().is_err() {
            return Err(EngineError {
                code: "invalid_called_revision",
            });
        }
    }
    visit(
        workflow,
        calls,
        &mut vec![],
        &mut std::collections::BTreeSet::new(),
        0,
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::workflow::Target;
    fn engine(steps: Vec<Step>) -> Engine {
        let workflow = Workflow {
            steps,
            ..Workflow::default()
        };
        let mut engine = Engine::default();
        engine
            .start(ValidatedWorkflow::new(workflow).unwrap(), BTreeMap::new())
            .unwrap();
        engine
    }
    #[test]
    fn a_callback_from_a_previous_run_cannot_complete_a_new_run() {
        let flow = Workflow {
            steps: vec![Step::new(
                "read",
                Action::WaitNavigation { expected_url: None },
            )],
            ..Workflow::default()
        };
        let mut run = Engine::default();
        run.start(
            ValidatedWorkflow::new(flow.clone()).unwrap(),
            BTreeMap::new(),
        )
        .unwrap();
        let old = run.next_action(Instant::now()).unwrap().unwrap();
        run.complete_action(old.attempt_id, Ok(ActionResult::Done))
            .unwrap();
        assert!(run.next_action(Instant::now()).unwrap().is_none());
        run.start(ValidatedWorkflow::new(flow).unwrap(), BTreeMap::new())
            .unwrap();
        let new = run.next_action(Instant::now()).unwrap().unwrap();
        assert_ne!(old.attempt_id, new.attempt_id);
        assert!(
            run.complete_action(old.attempt_id, Ok(ActionResult::Done))
                .is_err()
        );
        assert_eq!(run.state(), EngineState::Waiting);
    }
    #[test]
    fn missing_target_pauses_and_only_the_target_can_be_repaired() {
        let mut run = engine(vec![Step::new(
            "click",
            Action::Click {
                target: Target::Css {
                    selector: "#old".into(),
                },
            },
        )]);
        let request = run.next_action(Instant::now()).unwrap().unwrap();
        run.complete_action(
            request.attempt_id,
            Err(ActionFailure {
                code: "target_missing".into(),
                outcome: EffectOutcome::NotStarted,
            }),
        )
        .unwrap();
        assert_eq!(run.state(), EngineState::Paused);
        run.repair_target(Target::Label {
            text: "Create account".into(),
        })
        .unwrap();
        run.resume().unwrap();
        let retry = run.next_action(Instant::now()).unwrap().unwrap();
        assert!(retry.attempt_id > request.attempt_id);
        assert!(matches!(
            retry.action,
            Action::Click {
                target: Target::Label { .. }
            }
        ));
        run.complete_action(
            retry.attempt_id,
            Err(ActionFailure {
                code: "browser_crash".into(),
                outcome: EffectOutcome::Unknown,
            }),
        )
        .unwrap();
        assert!(
            run.repair_target(Target::Css {
                selector: "button".into()
            })
            .is_err()
        );
    }
    #[test]
    fn recovery_requires_a_native_outcome_decision() {
        let mut engine = engine(vec![Step::new(
            "submit",
            Action::Click {
                target: Target::Css {
                    selector: "button".into(),
                },
            },
        )]);
        let request = engine.next_action(Instant::now()).unwrap().unwrap();
        engine
            .complete_action(
                request.attempt_id,
                Err(ActionFailure {
                    code: "crash".into(),
                    outcome: EffectOutcome::Unknown,
                }),
            )
            .unwrap();
        assert!(engine.resume().is_err());
        engine.recover_pending(true).unwrap();
        assert!(engine.next_action(Instant::now()).unwrap().is_none());
        assert_eq!(engine.state(), EngineState::Succeeded);
    }
    #[test]
    fn branches_and_repeats_execute_only_selected_steps() {
        let mut engine = engine(vec![
            Step::new(
                "set",
                Action::SetVariable {
                    name: "yes".into(),
                    value: true.into(),
                },
            ),
            Step::new(
                "branch",
                Action::Branch {
                    condition: Condition::VariableEquals {
                        name: "yes".into(),
                        value: true.into(),
                    },
                    then_steps: vec![Step::new(
                        "repeat",
                        Action::Repeat {
                            count: 2,
                            steps: vec![Step::new(
                                "observe",
                                Action::Extract {
                                    target: Target::Css {
                                        selector: "body".into(),
                                    },
                                    variable: "result".into(),
                                },
                            )],
                        },
                    )],
                    else_steps: vec![Step::new(
                        "wrong",
                        Action::Pause {
                            reason: "wrong".into(),
                        },
                    )],
                },
            ),
        ]);
        for _ in 0..2 {
            let request = engine.next_action(Instant::now()).unwrap().unwrap();
            assert_eq!(request.step_id, "observe");
            engine
                .complete_action(request.attempt_id, Ok(ActionResult::Value("ok".into())))
                .unwrap();
        }
        assert!(engine.next_action(Instant::now()).unwrap().is_none());
        assert_eq!(engine.state(), EngineState::Succeeded);
        assert_eq!(engine.variables()["result"], "ok");
    }
    #[test]
    fn pending_effect_survives_restart_as_uncertain() {
        let mut engine = engine(vec![Step::new(
            "submit",
            Action::Click {
                target: Target::Css {
                    selector: "button".into(),
                },
            },
        )]);
        let request = engine.next_action(Instant::now()).unwrap().unwrap();
        assert!(engine.next_action(Instant::now()).unwrap().is_none());
        let bytes = serde_json::to_vec(&engine.checkpoint()).unwrap();
        let restored =
            Engine::restore(serde_json::from_slice(&bytes).unwrap(), BTreeMap::new()).unwrap();
        assert_eq!(restored.state(), EngineState::RecoveryRequired);
        assert!(
            engine
                .complete_action(request.attempt_id + 1, Ok(ActionResult::Done))
                .is_err()
        );
        assert_eq!(engine.state(), EngineState::Waiting);
    }
    #[test]
    fn unknown_outcomes_never_retry() {
        let mut step = Step::new(
            "submit",
            Action::Click {
                target: Target::Css {
                    selector: "button".into(),
                },
            },
        );
        step.on_error = OnError::Retry {
            max_retries: 3,
            delay_ms: 1,
        };
        let mut engine = engine(vec![step]);
        let request = engine.next_action(Instant::now()).unwrap().unwrap();
        engine
            .complete_action(
                request.attempt_id,
                Err(ActionFailure {
                    code: "timeout".into(),
                    outcome: EffectOutcome::Unknown,
                }),
            )
            .unwrap();
        assert_eq!(engine.state(), EngineState::RecoveryRequired);
        assert!(engine.next_action(Instant::now()).unwrap().is_none());
    }
}
