use crate::workflow::{Step, ValidatedWorkflow, Workflow};
use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

#[derive(Debug)]
pub struct ScriptError {
    pub code: &'static str,
    pub line: Option<usize>,
    pub column: Option<usize>,
}
impl ScriptError {
    pub const fn new(code: &'static str) -> Self {
        Self {
            code,
            line: None,
            column: None,
        }
    }
}
impl std::fmt::Display for ScriptError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.code)?;
        if let Some(line) = self.line {
            write!(f, " at line {line}")?;
        }
        if let Some(column) = self.column {
            write!(f, ", column {column}")?;
        }
        write!(f, ". Check syntax, execution limits and emitted Step JSON.")
    }
}
impl std::error::Error for ScriptError {}
pub fn plan(
    source: &str,
    variables: &BTreeMap<String, serde_json::Value>,
    cancel: Arc<AtomicBool>,
) -> Result<Vec<Step>, ScriptError> {
    #[cfg(test)]
    {
        plan_in_process(source, variables, cancel)
    }
    #[cfg(not(test))]
    {
        crate::script_worker::plan(source, variables, cancel)
    }
}
pub(crate) fn plan_in_process(
    source: &str,
    variables: &BTreeMap<String, serde_json::Value>,
    cancel: Arc<AtomicBool>,
) -> Result<Vec<Step>, ScriptError> {
    if source.len() > 32_768
        || variables.len() > 64
        || serde_json::to_vec(variables).map_or(true, |bytes| bytes.len() > 1_048_576)
    {
        return Err(ScriptError::new("script_input_limit"));
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(ScriptError::new("script_cancelled"));
    }
    let output = std::rc::Rc::new(std::cell::RefCell::new((Vec::<Step>::new(), 0usize)));
    let emitted = output.clone();
    let mut engine = rhai::Engine::new();
    engine
        .set_max_operations(100_000)
        .set_max_call_levels(16)
        .set_max_expr_depths(32, 16)
        .set_max_variables(64)
        .set_max_functions(32)
        .set_max_string_size(16_384)
        .set_max_array_size(256)
        .set_max_map_size(64)
        .set_max_strings_interned(256);
    engine
        .disable_symbol("eval")
        .set_optimization_level(rhai::OptimizationLevel::None)
        .set_strict_variables(true);
    engine.on_print(|_| {});
    engine.on_debug(|_, _, _| {});
    engine.register_fn(
        "regex_matches",
        |pattern: &str, text: &str| -> Result<bool, Box<rhai::EvalAltResult>> {
            if text.len() > 65_536 {
                return Err("regex_input_limit".into());
            }
            let regex = crate::workflow::bounded_regex(pattern)
                .map_err(Box::<rhai::EvalAltResult>::from)?;
            Ok(regex.is_match(text))
        },
    );
    let started = Instant::now();
    engine.on_progress(move |_| {
        if cancel.load(Ordering::Relaxed) || started.elapsed() > Duration::from_secs(1) {
            Some(rhai::Dynamic::UNIT)
        } else {
            None
        }
    });
    engine.register_fn(
        "emit",
        move |json: rhai::ImmutableString| -> Result<(), Box<rhai::EvalAltResult>> {
            let mut data = emitted.borrow_mut();
            if json.len() > 65_536
                || data.0.len() >= 128
                || data.1.saturating_add(json.len()) > 262_144
            {
                return Err("script_output_limit".into());
            }
            let step: Step = serde_json::from_str(&json)
                .map_err(|_| Box::<rhai::EvalAltResult>::from("invalid_emitted_step"))?;
            fn node_count(steps: &[Step]) -> usize {
                steps.iter().fold(0usize, |count, step| {
                    count.saturating_add(1).saturating_add(match &step.action {
                        crate::workflow::Action::Branch {
                            then_steps,
                            else_steps,
                            ..
                        } => node_count(then_steps).saturating_add(node_count(else_steps)),
                        crate::workflow::Action::Repeat { steps, .. } => node_count(steps),
                        _ => 0,
                    })
                })
            }
            if node_count(&data.0).saturating_add(node_count(std::slice::from_ref(&step))) > 128 {
                return Err("script_output_limit".into());
            }
            data.1 += json.len();
            data.0.push(step);
            Ok(())
        },
    );
    let mut scope = rhai::Scope::new();
    let values = rhai::serde::to_dynamic(variables)
        .map_err(|_| ScriptError::new("invalid_script_variables"))?;
    scope.push_constant("variables", values);
    let _ = engine
        .eval_with_scope::<rhai::Dynamic>(&mut scope, source)
        .map_err(|error| ScriptError {
            code: "script_rejected",
            line: error.position().line(),
            column: error.position().position(),
        })?;
    let steps = output.borrow().0.clone();
    fn nested_script(steps: &[Step]) -> bool {
        steps.iter().any(|step| match &step.action {
            crate::workflow::Action::Script { .. } => true,
            crate::workflow::Action::Branch {
                then_steps,
                else_steps,
                ..
            } => nested_script(then_steps) || nested_script(else_steps),
            crate::workflow::Action::Repeat { steps, .. } => nested_script(steps),
            _ => false,
        })
    }
    if nested_script(&steps) {
        return Err(ScriptError::new("nested_script_denied"));
    }
    let mut workflow = Workflow {
        steps: steps.clone(),
        ..Workflow::default()
    };
    for (index, name) in variables.keys().enumerate() {
        workflow.steps.insert(
            0,
            Step::new(
                format!("_script_input_{index}"),
                crate::workflow::Action::SetVariable {
                    name: name.clone(),
                    value: serde_json::Value::Null,
                },
            ),
        );
    }
    ValidatedWorkflow::new(workflow).map_err(|_| ScriptError::new("invalid_script_plan"))?;
    Ok(steps)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn syntax_errors_report_a_location_without_echoing_source() {
        let error = plan(
            "\nlet private_value = ;",
            &BTreeMap::new(),
            Arc::new(AtomicBool::new(false)),
        )
        .err()
        .unwrap();
        assert_eq!(error.line, Some(2));
        assert!(!error.to_string().contains("private_value"));
    }
    #[test]
    fn bounded_regex_and_json_transformations_are_available() {
        plan(
            "let data = parse_json(`{\"name\":\"Alice\"}`); if !regex_matches(\"^Ali\", data.name) { throw \"bad match\"; } let encoded = data.to_json();",
            &BTreeMap::new(),
            Arc::new(AtomicBool::new(false)),
        )
        .unwrap();
    }
    #[test]
    fn nested_output_counts_toward_the_action_limit() {
        use crate::workflow::{Action, Step};
        let body = |prefix: &str, count: usize| {
            (0..count)
                .map(|i| {
                    Step::new(
                        format!("{prefix}{i}"),
                        Action::Pause {
                            reason: String::new(),
                        },
                    )
                })
                .collect()
        };
        let first = Step::new(
            "first",
            Action::Repeat {
                count: 1,
                steps: body("a", 70),
            },
        );
        let second = Step::new(
            "second",
            Action::Repeat {
                count: 1,
                steps: body("b", 60),
            },
        );
        let source = format!(
            "emit(`{}`); emit(`{}`);",
            serde_json::to_string(&first).unwrap(),
            serde_json::to_string(&second).unwrap()
        );
        assert!(source.len() < 32_768);
        assert!(plan(&source, &BTreeMap::new(), Arc::new(AtomicBool::new(false))).is_err());
    }
    #[test]
    fn scripts_only_emit_validated_actions() {
        let steps = plan("emit(`{\"id\":\"pause\",\"name\":\"Pause\",\"action\":{\"type\":\"pause\",\"reason\":\"review\"},\"timeout_ms\":1000,\"on_error\":{\"type\":\"stop\"},\"breakpoint\":false,\"position\":[0,0]}`);", &BTreeMap::new(), Arc::new(AtomicBool::new(false))).unwrap();
        assert_eq!(steps.len(), 1);
        assert_eq!(steps[0].id, "pause");
    }
    #[test]
    fn scripts_cannot_import_eval_or_run_forever() {
        for source in [
            "import \"private\" as data;",
            "eval(\"40 + 2\");",
            "loop { }",
        ] {
            assert!(plan(source, &BTreeMap::new(), Arc::new(AtomicBool::new(false))).is_err());
        }
    }
    #[test]
    fn cancellation_and_allocation_limits_are_enforced() {
        assert!(plan("40 + 2", &BTreeMap::new(), Arc::new(AtomicBool::new(true))).is_err());
        assert!(
            plan(
                "let a = []; for x in 0..10000 { a.push(x); }",
                &BTreeMap::new(),
                Arc::new(AtomicBool::new(false))
            )
            .is_err()
        );
    }
}
