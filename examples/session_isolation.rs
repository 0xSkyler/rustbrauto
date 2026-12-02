use anyhow::{Context, Result};
use eframe::egui;
use rustbrauto::{
    browser::{Browser, BrowserEvent},
    fixture::TestSite,
};
use serde_json::Value;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
struct Probe {
    a: Option<Browser>,
    b: Browser,
    site: TestSite,
    profile_a: PathBuf,
    stage: u8,
    started: Instant,
    closed_at: Option<Instant>,
    passed: Arc<AtomicBool>,
}
impl Probe {
    fn step(&mut self) -> Result<()> {
        let mut events = Vec::new();
        if let Some(a) = self.a.as_mut() {
            events.extend(a.drain());
        }
        events.extend(self.b.drain());
        for event in events {
            if let BrowserEvent::Evaluation {
                request, result, ..
            } = event
            {
                match request {
                    100 => {
                        anyhow::ensure!(
                            result == Value::String("savedA".into()),
                            "Profile A write failed"
                        );
                        self.b.evaluate(200,"JSON.stringify({storage:localStorage.getItem('rba-probe'),cookies:document.cookie})")?;
                        self.stage = 2;
                    }
                    200 => {
                        let value: Value = serde_json::from_str(
                            result.as_str().context("Invalid profile B result")?,
                        )?;
                        anyhow::ensure!(
                            value["storage"].is_null()
                                && !value["cookies"]
                                    .as_str()
                                    .unwrap_or("")
                                    .contains("rba-probe"),
                            "Cookies or local storage leaked between profiles"
                        );
                        self.b.evaluate(201,"localStorage.setItem('rba-probe','B');document.cookie='rba-probe=B;Path=/;Max-Age=3600';'savedB'")?;
                        self.stage = 3;
                    }
                    201 => {
                        self.a.as_ref().context("Profile A missing")?.evaluate(101,"JSON.stringify({storage:localStorage.getItem('rba-probe'),cookies:document.cookie})")?;
                        self.stage = 4;
                    }
                    101 => {
                        let value: Value = serde_json::from_str(
                            result.as_str().context("Invalid profile A result")?,
                        )?;
                        anyhow::ensure!(
                            value["storage"] == "A"
                                && value["cookies"]
                                    .as_str()
                                    .unwrap_or("")
                                    .contains("rba-probe=A"),
                            "Profile B changed profile A"
                        );
                        self.a.take();
                        self.closed_at = Some(Instant::now());
                        self.stage = 5;
                    }
                    102 => {
                        let value: Value = serde_json::from_str(
                            result.as_str().context("Invalid restored profile result")?,
                        )?;
                        anyhow::ensure!(
                            value["storage"] == "A"
                                && value["cookies"]
                                    .as_str()
                                    .unwrap_or("")
                                    .contains("rba-probe=A"),
                            "Profile did not persist across browser restoration"
                        );
                        self.passed.store(true, Ordering::SeqCst);
                        self.stage = 8;
                    }
                    _ => {}
                }
            }
        }
        if self.stage == 0
            && self
                .a
                .as_ref()
                .is_some_and(|a| a.current().is_ok_and(|t| !t.loading))
            && self.b.current().is_ok_and(|t| !t.loading)
        {
            self.a.as_ref().unwrap().evaluate(100,"localStorage.setItem('rba-probe','A');document.cookie='rba-probe=A;Path=/;Max-Age=3600';'savedA'")?;
            self.stage = 1;
        }
        if self.stage == 5
            && self
                .closed_at
                .is_some_and(|t| t.elapsed() > Duration::from_secs(2))
        {
            let mut restored = self.b.fork(&self.profile_a)?;
            restored.open("restored", &self.site.url)?;
            self.a = Some(restored);
            self.stage = 6;
        }
        if self.stage == 6
            && self
                .a
                .as_ref()
                .is_some_and(|a| a.current().is_ok_and(|t| !t.loading))
        {
            self.a.as_ref().unwrap().evaluate(102,"JSON.stringify({storage:localStorage.getItem('rba-probe'),cookies:document.cookie})")?;
            self.stage = 7;
        }
        anyhow::ensure!(
            self.started.elapsed() < Duration::from_secs(40),
            "Two-session isolation test timed out"
        );
        Ok(())
    }
}
impl eframe::App for Probe {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        egui::TopBottomPanel::top("probe-title").show(ctx, |ui| {
            ui.heading("RustBrAuto • Independent persistent browser sessions");
            ui.label(format!("Native isolation test stage {}", self.stage));
        });
        egui::CentralPanel::default().show(ctx, |ui| {
            let rect = ui.available_rect_before_wrap();
            let half = rect.width() / 2.;
            let left = egui::Rect::from_min_size(rect.min, egui::vec2(half - 4., rect.height()));
            let right = egui::Rect::from_min_size(
                rect.min + egui::vec2(half + 4., 0.),
                egui::vec2(half - 4., rect.height()),
            );
            if let Some(a) = &self.a {
                a.layout(Some(left)).expect("layout A");
            }
            self.b.layout(Some(right)).expect("layout B");
        });
        if let Err(error) = self.step() {
            eprintln!("Isolation test: {error}");
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if self.passed.load(Ordering::SeqCst) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        ctx.request_repaint_after(Duration::from_millis(100));
    }
}
fn main() -> Result<()> {
    let passed = Arc::new(AtomicBool::new(false));
    let checked = passed.clone();
    let root = std::env::temp_dir().join(format!(
        "RustBrAuto-isolation-{}-{}",
        std::process::id(),
        rustbrauto::fixture::utc_ms()
    ));
    std::fs::create_dir_all(&root)?;
    eframe::run_native(
        "RustBrAuto session isolation",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default().with_inner_size([1320., 800.]),
            ..rustbrauto::ui::native_options()
        },
        Box::new(move |cc| {
            let site = TestSite::start()?;
            let profile_a = root.join("A");
            let mut a = Browser::new(cc, &profile_a)?;
            a.open("A", &site.url)?;
            let mut b = a.fork(&root.join("B"))?;
            b.open("B", &site.url)?;
            Ok(Box::new(Probe {
                a: Some(a),
                b,
                site,
                profile_a,
                stage: 0,
                started: Instant::now(),
                closed_at: None,
                passed,
            }))
        }),
    )
    .map_err(|e| anyhow::anyhow!(e.to_string()))?;
    anyhow::ensure!(
        checked.load(Ordering::SeqCst),
        "Two independent persistent sessions did not pass"
    );
    println!(
        "PASS: two live native WebView2 profiles isolate cookies/local storage and restore persistent state"
    );
    Ok(())
}
