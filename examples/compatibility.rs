use eframe::egui;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};
use wry::{
    WebView, WebViewBuilder,
    dpi::{LogicalPosition, LogicalSize},
};

struct Compatibility {
    webview: WebView,
    ready: Arc<AtomicBool>,
    passed: Arc<AtomicBool>,
    started: Instant,
    evaluated: bool,
    resized: bool,
}

impl eframe::App for Compatibility {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        egui::TopBottomPanel::top("native-controls").show(ctx, |ui| {
            ui.heading("RustBrAuto • Native integration verification");
            ui.label("eframe + wry + WebView2; DOM callback and child resizing");
        });
        egui::CentralPanel::default().show(ctx, |ui| {
            let rect = ui.available_rect_before_wrap();
            let bounds = wry::Rect {
                position: LogicalPosition::new(rect.min.x as f64, rect.min.y as f64).into(),
                size: LogicalSize::new(rect.width() as f64, rect.height() as f64).into(),
            };
            self.webview
                .set_bounds(bounds)
                .expect("resize embedded browser");
        });
        if self.ready.load(Ordering::SeqCst) && !self.evaluated {
            self.evaluated = true;
            let passed = self.passed.clone();
            let repaint = ctx.clone();
            self.webview.evaluate_script_with_callback(
                "document.getElementById('probe').textContent + ':' + (window.innerWidth > 100)",
                move |result| {
                    passed.store(result == "\"compatible:true\"", Ordering::SeqCst);
                    repaint.request_repaint();
                },
            ).expect("evaluate browser DOM");
        }
        if self.passed.load(Ordering::SeqCst) && !self.resized {
            self.resized = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1050.0, 720.0)));
        }
        if self.resized && self.started.elapsed() > Duration::from_secs(3) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if self.started.elapsed() > Duration::from_secs(30) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        ctx.request_repaint_after(Duration::from_millis(100));
    }
}

fn main() -> anyhow::Result<()> {
    let passed = Arc::new(AtomicBool::new(false));
    let result = passed.clone();
    let ready = Arc::new(AtomicBool::new(false));
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([960.0, 640.0]),
        ..rustbrauto::ui::native_options()
    };
    eframe::run_native("RustBrAuto compatibility", options, Box::new(move |cc| {
        let on_load = ready.clone();
        let repaint = cc.egui_ctx.clone();
        let webview = WebViewBuilder::new()
            .with_html("<!doctype html><meta charset=utf-8><title>RustBrAuto gate</title><body style='background:#15222d;color:#e6f5f4;font:24px Segoe UI;padding:40px'><h1 id=probe>compatible</h1><p>Native Rust controls host this Chromium page.</p><input aria-label='Input test' placeholder='Browser keyboard input'></body>")
            .with_bounds(wry::Rect { position: LogicalPosition::new(0., 80.).into(), size: LogicalSize::new(900., 500.).into() })
            .with_on_page_load_handler(move |event, _| {
                if matches!(event, wry::PageLoadEvent::Finished) {
                    on_load.store(true, Ordering::SeqCst);
                    repaint.request_repaint();
                }
            })
            .build_as_child(cc)?;
        Ok(Box::new(Compatibility { webview, ready, passed, started: Instant::now(), evaluated:false, resized:false }))
    })).map_err(|e| anyhow::anyhow!(e.to_string()))?;
    anyhow::ensure!(
        result.load(Ordering::SeqCst),
        "native/WebView2 DOM callback did not pass"
    );
    println!("PASS: native eframe + embedded WebView2, native DOM callback, resize, shutdown");
    Ok(())
}
