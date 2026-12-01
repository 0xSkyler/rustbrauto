use crate::{
    browser::safe_history_url,
    workflow::{Action, Step, Target, ValueSource},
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
