use crate::{
    browser::{persisted_url, safe_history_url},
    workflow::{Action, Permissions, Step, Target, ValueSource, Workflow},
};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum Observation {
    Click { target: Target },
    Input { target: Target, sensitive: bool },
    Pick { target: Target },
}

pub enum Recorded {
    Step(Step),
    Target(Target),
}

#[derive(Default)]
pub struct Recorder {
    pub active: bool,
    pub paused: bool,
    pub steps: Vec<Step>,
    sequence: u64,
}
impl Recorder {
    pub fn start(&mut self) {
        self.active = true;
        self.paused = false;
        self.steps.clear();
        self.sequence = 0;
    }
    pub fn stop(&mut self) {
        self.active = false;
        self.paused = false;
    }
    pub fn resume(&mut self) {
        self.active = true;
        self.paused = false;
    }
    pub fn resume_at(&mut self, url: &str, protected_navigation: bool) -> anyhow::Result<()> {
        let safe = persisted_url(url, protected_navigation)
            .and_then(|url| safe_history_url(&url))
            .ok_or_else(|| {
                anyhow::anyhow!("Open an HTTPS website or the local practice site before recording")
            })?;
        let previous = self.steps.iter().rev().find_map(|step| {
            if let Action::Navigate { url } = &step.action {
                Some(url.as_str())
            } else {
                None
            }
        });
        let changed = previous != Some(safe.as_str());
        self.resume();
        if changed {
            self.navigation(&safe);
        }
        Ok(())
    }
    pub fn to_workflow(&self, id: String, current_url: &str) -> anyhow::Result<Workflow> {
        anyhow::ensure!(
            !self.steps.is_empty(),
            "Record a step before editing the workflow"
        );
        let mut origins = std::collections::BTreeSet::new();
        for url in std::iter::once(current_url).chain(self.steps.iter().filter_map(|step| {
            if let Action::Navigate { url } = &step.action {
                Some(url.as_str())
            } else {
                None
            }
        })) {
            origins.insert(
                crate::browser::browser_url(url)?
                    .origin()
                    .ascii_serialization(),
            );
        }
        let workflow = Workflow {
            version: 1,
            id,
            name: "Recorded workflow".into(),
            steps: self.steps.clone(),
            permissions: Permissions {
                origins: origins.into_iter().collect(),
                files: vec![],
            },
        };
        workflow.validate()?;
        Ok(workflow)
    }
    fn step(&mut self, action: Action) -> Step {
        self.sequence += 1;
        let mut step = Step::new(format!("recorded-{}", self.sequence), action);
        step.name = step.action.label().to_owned();
        step.position = [70., 45. + self.steps.len() as f32 * 110.];
        step
    }
    pub fn navigation(&mut self, url: &str) {
        if !self.active || self.paused {
            return;
        }
        if let Some(url) = safe_history_url(url) {
            if matches!(self.steps.last().map(|s|&s.action),Some(Action::Navigate{url:previous}) if previous==&url)
            {
                return;
            }
            let step = self.step(Action::Navigate { url });
            self.steps.push(step);
        }
    }
    pub fn observe(&mut self, body: &str) -> Option<Recorded> {
        if body.len() > 4096 {
            return None;
        }
        let event: Observation = serde_json::from_str(body).ok()?;
        if let Observation::Pick { target } = event {
            return Some(Recorded::Target(target));
        }
        if !self.active || self.paused || self.steps.len() >= 1000 {
            return None;
        }
        let action = match event {
            Observation::Click { target } => Action::Click { target },
            Observation::Input { target, sensitive } => {
                let _ = sensitive;
                Action::Fill {
                    target,
                    value: ValueSource::Manual {
                        input_id: format!("recorded-input-{}", self.sequence + 1),
                        sensitive: true,
                    },
                }
            }
            Observation::Pick { .. } => return None,
        };
        let step = self.step(action);
        self.steps.push(step.clone());
        Some(Recorded::Step(step))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resuming_on_another_page_records_navigation_without_reloading_the_same_page() {
        let mut recorder = Recorder::default();
        recorder.resume_at("https://example.com/a", false).unwrap();
        recorder.observe(r##"{"type":"click","target":{"type":"css","selector":"#one"}}"##);
        recorder.stop();
        recorder.resume_at("https://example.com/a", false).unwrap();
        assert_eq!(recorder.steps.len(), 2);
        recorder.stop();
        recorder.resume_at("https://example.com/b", false).unwrap();
        assert_eq!(recorder.steps.len(), 3);
        assert!(
            matches!(&recorder.steps[2].action, Action::Navigate { url } if url == "https://example.com/b")
        );
        assert_eq!(recorder.steps[2].id, "recorded-3");
    }
    #[test]
    fn resuming_on_protected_navigation_never_records_confirmation_path_material() {
        let mut recorder = Recorder::default();
        recorder
            .resume_at(
                "https://example.com/confirm/private-verification-token?code=also-private",
                true,
            )
            .unwrap();
        let text = serde_json::to_string(&recorder.steps).unwrap();
        assert!(!text.contains("private"));
        assert!(!text.contains("confirm"));
        assert!(
            matches!(&recorder.steps[0].action, Action::Navigate { url } if url == "https://example.com/")
        );
    }
    #[test]
    fn editing_a_recording_creates_a_separate_draft_with_all_visited_origins() {
        let mut recorder = Recorder::default();
        assert!(
            recorder
                .to_workflow("empty".into(), "https://first.example")
                .is_err()
        );
        recorder.start();
        recorder.navigation("https://first.example/start?token=private");
        recorder.navigation("https://second.example/next");
        let workflow = recorder
            .to_workflow("new-draft".into(), "https://second.example")
            .unwrap();
        assert_eq!(workflow.id, "new-draft");
        assert_eq!(workflow.steps.len(), 2);
        assert_eq!(recorder.steps.len(), 2);
        assert!(
            workflow
                .permissions
                .origins
                .iter()
                .any(|o| o == "https://first.example")
        );
        assert!(
            workflow
                .permissions
                .origins
                .iter()
                .any(|o| o == "https://second.example")
        );
        assert_eq!(workflow.permissions.origins.len(), 2);
        assert!(
            !serde_json::to_string(&workflow)
                .unwrap()
                .contains("private")
        );
        assert!(workflow.validate().is_ok());
    }
    #[test]
    fn resuming_keeps_previous_steps_and_unique_ids() {
        let mut recorder = Recorder::default();
        recorder.start();
        recorder.navigation("https://example.com/start");
        recorder.stop();
        recorder.resume();
        recorder.observe(r##"{"type":"click","target":{"type":"css","selector":"#continue"}}"##);
        assert_eq!(recorder.steps.len(), 2);
        assert!(
            matches!(&recorder.steps[0].action, Action::Navigate { url } if url == "https://example.com/start")
        );
        assert_eq!(recorder.steps[0].id, "recorded-1");
        assert_eq!(recorder.steps[1].id, "recorded-2");
        assert!(recorder.active);
        assert!(!recorder.paused);
    }
    #[test]
    fn raw_values_are_never_accepted_or_exported() {
        let mut recorder = Recorder::default();
        recorder.start();
        assert!(recorder.observe(r##"{"type":"input","target":{"type":"css","selector":"#password"},"sensitive":true,"value":"supersecret"}"##).is_none());
        assert!(recorder.observe(r##"{"type":"input","target":{"type":"css","selector":"#password"},"sensitive":true}"##).is_some());
        let exported = serde_json::to_string(&recorder.steps).unwrap();
        assert!(!exported.contains("supersecret"));
        assert!(exported.contains("manual"));
    }
    #[test]
    fn navigation_removes_tokens_and_pause_blocks_observations() {
        let mut recorder = Recorder::default();
        recorder.start();
        recorder.navigation("https://example.com/path?token=secret#code");
        let text = serde_json::to_string(&recorder.steps).unwrap();
        assert!(!text.contains("secret"));
        recorder.paused = true;
        recorder.navigation("https://other.test/");
        assert_eq!(recorder.steps.len(), 1);
    }
}
