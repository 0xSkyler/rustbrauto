use super::*;
use crate::sessions::SessionConfig;
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Tabs {
    pages: Vec<(String, String)>,
    active: String,
}
pub(super) fn save_browser(
    config: &mut SessionConfig,
    browser: &Browser,
    protected: bool,
    db: &Database,
) -> Result<()> {
    let pages = browser
        .tabs
        .iter()
        .filter_map(|tab| {
            Some((
                tab.name.clone(),
                crate::browser::persisted_url(&tab.view.url().ok()?, protected)?,
            ))
        })
        .collect();
    let tabs = Tabs {
        pages,
        active: browser.current()?.name.clone(),
    };
    config.last_url = crate::browser::persisted_url(&browser.current_url()?, protected)
        .context("Invalid session URL")?;
    db.save("sessions", &config.id, &serde_json::to_value(&*config)?)?;
    db.save(
        "session_tabs",
        &format!("{}:{}", config.id, config.profile),
        &serde_json::to_value(tabs)?,
    )
}
pub(super) fn restore_browser(
    browser: &mut Browser,
    config: &SessionConfig,
    db: &Database,
) -> Result<()> {
    let saved = db
        .load("session_tabs", &format!("{}:{}", config.id, config.profile))?
        .map(serde_json::from_value::<Tabs>)
        .transpose()?;
    let tabs = saved.unwrap_or_else(|| Tabs {
        pages: vec![("main".into(), config.last_url.clone())],
        active: "main".into(),
    });
    anyhow::ensure!(
        !tabs.pages.is_empty() && tabs.pages.len() <= 16,
        "Invalid saved browser tabs"
    );
    let mut names = BTreeSet::new();
    for (index, (name, url)) in tabs.pages.iter().enumerate() {
        anyhow::ensure!(
            crate::workflow::valid_id(name) && names.insert(name.clone()),
            "Invalid saved tab name"
        );
        let url = crate::browser::safe_history_url(url).context("Invalid saved tab URL")?;
        if index == 0 && !browser.tabs.is_empty() {
            browser.tabs[0].name = name.clone();
            browser.active = 0;
            browser.navigate(&url)?;
        } else {
            browser.open(name, &url)?;
        }
    }
    browser.switch(&tabs.active)
}
pub(super) struct SessionRuntime {
    pub browser: Browser,
    pub runner: Runner,
}
impl App {
    pub(super) fn load_sessions(&mut self) -> Result<()> {
        self.session_limits = self
            .db
            .load("settings", "session_limits")?
            .map(serde_json::from_value)
            .transpose()?
            .unwrap_or_default();
        self.session_limits.validate()?;
        self.session_configs = self
            .db
            .list("sessions")?
            .into_iter()
            .map(|(_, v)| serde_json::from_value(v))
            .collect::<std::result::Result<_, _>>()?;
        let prior = self
            .db
            .load("settings", "fixture_origin")?
            .and_then(|v| v.as_str().map(str::to_owned));
        for config in &mut self.session_configs {
            if config.id == "main" {
                config.profile = self.profile.clone();
            }
            config.validate()?;
            if let Some(prior) = &prior
                && crate::browser::browser_url(&config.last_url)
                    .ok()
                    .map(|u| u.origin().ascii_serialization())
                    .as_ref()
                    == Some(prior)
            {
                config.last_url = self.site.url.clone();
            }
            let key = format!("{}:{}", config.id, config.profile);
            if let Some(value) = self.db.load("session_tabs", &key)? {
                let mut tabs: Tabs = serde_json::from_value(value)?;
                for (_, url) in &mut tabs.pages {
                    if crate::policy::canonical_origin(url).ok().as_ref() == prior.as_ref() {
                        *url = self.site.url.clone();
                    }
                }
                self.db
                    .save("session_tabs", &key, &serde_json::to_value(tabs)?)?;
            }
        }
        if !self.session_configs.iter().any(|s| s.id == "main") {
            self.session_configs.insert(
                0,
                SessionConfig {
                    id: "main".into(),
                    name: "Browser 1".into(),
                    profile: self.profile.clone(),
                    last_url: self.site.url.clone(),
                    enabled: true,
                },
            );
        }
        self.db
            .save("settings", "fixture_origin", &json!(self.site.url))?;
        self.configure_sessions()
    }
    pub(super) fn configure_sessions(&mut self) -> Result<()> {
        self.session_limits.validate()?;
        anyhow::ensure!(
            self.running_sessions() <= self.session_limits.concurrency,
            "Stop workflows before lowering concurrency below the number of active runs"
        );
        let busy = self
            .inactive_sessions
            .values()
            .filter(|r| r.runner.active())
            .count()
            + 1;
        anyhow::ensure!(
            busy <= self.session_limits.resident,
            "Stop workflows before lowering the resident browser limit"
        );
        while self.inactive_sessions.len() + 1 > self.session_limits.resident {
            let idle = self
                .inactive_sessions
                .iter()
                .find(|(_, r)| !r.runner.active())
                .map(|(id, _)| id.clone())
                .context("Resident browsers are busy")?;
            self.inactive_sessions.remove(&idle);
        }
        while self.session_configs.len() < self.session_limits.configured {
            let number = self.session_configs.len() + 1;
            self.session_configs.push(SessionConfig {
                id: format!("session-{number}"),
                name: format!("Browser {number}"),
                profile: format!("session-{number}"),
                last_url: self.site.url.clone(),
                enabled: true,
            });
        }
        for (index, config) in self.session_configs.iter_mut().enumerate() {
            config.enabled = index < self.session_limits.configured;
            self.db
                .save("sessions", &config.id, &serde_json::to_value(&config)?)?;
        }
        self.db.save(
            "settings",
            "session_limits",
            &serde_json::to_value(&self.session_limits)?,
        )?;
        Ok(())
    }
    pub(super) fn running_sessions(&self) -> usize {
        usize::from(self.runner.active())
            + self
                .inactive_sessions
                .values()
                .filter(|s| s.runner.active())
                .count()
    }
    fn snapshot_active_session(&mut self) -> Result<()> {
        if let Some(config) = self
            .session_configs
            .iter_mut()
            .find(|c| c.id == self.active_session)
        {
            save_browser(
                config,
                &self.browser,
                self.runner.protected_navigation,
                &self.db,
            )?;
        }
        Ok(())
    }
    pub(super) fn select_session(&mut self, id: &str) -> Result<()> {
        if id == self.active_session {
            self.section = Section::Browser;
            return Ok(());
        }
        let config = self
            .session_configs
            .iter()
            .find(|c| c.id == id && c.enabled)
            .context("Session is not enabled")?
            .clone();
        self.snapshot_active_session()?;
        let mut discard_old = false;
        let mut target = if let Some(runtime) = self.inactive_sessions.remove(id) {
            runtime
        } else {
            if self.inactive_sessions.len() + 1 >= self.session_limits.resident {
                let idle = self
                    .inactive_sessions
                    .iter()
                    .find(|(_, s)| !s.runner.active())
                    .map(|(id, _)| id.clone());
                if let Some(idle) = idle {
                    self.inactive_sessions.remove(&idle);
                } else {
                    anyhow::ensure!(
                        !self.runner.active(),
                        "All resident sessions are busy; increase the resident limit or stop one"
                    );
                    discard_old = true;
                }
            }
            anyhow::ensure!(
                self.ram / 1_048_576 < self.session_limits.memory_mib,
                "Browser memory budget reached"
            );
            let mut browser = self.browser.fork(&config.profile_path(&self.data_dir)?)?;
            restore_browser(&mut browser, &config, &self.db)?;
            SessionRuntime {
                browser,
                runner: Runner::for_session(&config.id),
            }
        };
        self.browser.set_recording(false);
        self.recorder.stop();
        self.browser.layout(None)?;
        std::mem::swap(&mut self.browser, &mut target.browser);
        std::mem::swap(&mut self.runner, &mut target.runner);
        let old = std::mem::replace(&mut self.active_session, id.into());
        if !discard_old {
            self.inactive_sessions.insert(old, target);
        }
        self.address = self
            .browser
            .current_url()
            .ok()
            .and_then(|url| crate::browser::persisted_url(&url, self.runner.protected_navigation))
            .unwrap_or_else(|| config.last_url.clone());
        self.section = Section::Browser;
        Ok(())
    }
    pub(super) fn tick_sessions(&mut self) {
        for runtime in self.inactive_sessions.values_mut() {
            for event in runtime.browser.drain() {
                if let Err(error) = runtime.runner.event(&event, &runtime.browser, &self.db) {
                    let _ = runtime.browser.unmask();
                    runtime.runner.engine.fail("session_callback_error");
                    self.status = error.to_string();
                    self.status_error = true;
                }
            }
            if let Some(vault) = self.vault.as_mut()
                && let Err(error) = runtime.runner.tick(&mut runtime.browser, &self.db, vault)
            {
                runtime.runner.engine.fail("session_adapter_error");
                self.status = error.to_string();
                self.status_error = true;
            }
            let result = if runtime.runner.active() {
                runtime.browser.layout_background()
            } else {
                runtime.browser.layout(None)
            };
            if let Err(error) = result {
                self.status = error.to_string();
                self.status_error = true;
            }
        }
        if self.ram / 1_048_576 > self.session_limits.memory_mib {
            if matches!(
                self.runner.engine.state(),
                EngineState::Running | EngineState::Waiting
            ) {
                self.runner.pause(&self.browser);
            }
            for runtime in self.inactive_sessions.values_mut() {
                if matches!(
                    runtime.runner.engine.state(),
                    EngineState::Running | EngineState::Waiting
                ) {
                    runtime.runner.pause(&runtime.browser);
                }
            }
            self.status = "Memory budget reached; workflows paused before their next action".into();
            self.status_error = true;
        }
    }
    pub(super) fn sessions_view(&mut self, ui: &mut egui::Ui) {
        ui.heading("Browser manager");
        ui.label("Each browser has an independent persistent WebView2 profile. Open a session to see its live browser and controls. Inactive running sessions continue concurrently.");
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::DragValue::new(&mut self.session_limits.configured)
                    .range(1..=100)
                    .prefix("Configured "),
            );
            ui.add(
                egui::DragValue::new(&mut self.session_limits.resident)
                    .range(1..=100)
                    .prefix("Resident "),
            );
            ui.add(
                egui::DragValue::new(&mut self.session_limits.concurrency)
                    .range(1..=100)
                    .prefix("Concurrent workflows "),
            );
            ui.add(
                egui::DragValue::new(&mut self.session_limits.memory_mib)
                    .range(256..=1_048_576)
                    .prefix("Memory MiB "),
            );
            if ui.button("Apply limits").clicked() {
                let result = self.configure_sessions();
                self.message(result);
            }
        });
        ui.label(format!(
            "{} resident browsers • {} active workflows • {} MiB measured",
            self.inactive_sessions.len() + 1,
            self.running_sessions(),
            self.ram / 1_048_576
        ));
        ui.separator();
        for config in self
            .session_configs
            .clone()
            .into_iter()
            .filter(|s| s.enabled)
        {
            let state = if config.id == self.active_session {
                format!("{:?}", self.runner.engine.state())
            } else if let Some(runtime) = self.inactive_sessions.get(&config.id) {
                format!("{:?}", runtime.runner.engine.state())
            } else {
                "Unloaded".into()
            };
            card(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(&config.name).strong());
                    ui.label(state);
                    if ui.button("Live preview and controls").clicked() {
                        let result = self.select_session(&config.id);
                        self.message(result);
                    }
                    if config.id != self.active_session
                        && ui.button("Suspend idle browser").clicked()
                    {
                        if self
                            .inactive_sessions
                            .get(&config.id)
                            .is_some_and(|runtime| runtime.runner.active())
                        {
                            self.message(Err(anyhow::anyhow!(
                                "Stop or finish this session's workflow before unloading"
                            )));
                        } else {
                            self.inactive_sessions.remove(&config.id);
                        }
                    }
                });
                ui.small(format!("Profile: {}", config.profile));
                ui.small(&config.last_url);
            });
        }
    }
}
