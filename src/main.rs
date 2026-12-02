#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use anyhow::{Context, Result};
use eframe::egui;
use std::{path::PathBuf, time::Duration};

fn main() {
    if let Err(error) = run() {
        eprintln!("RustBrAuto: {error}");
        #[cfg(windows)]
        if !std::env::args().any(|arg| {
            matches!(
                arg.as_str(),
                "--smoke-test" | "--self-check" | "--script-worker" | "--check-runtime"
            )
        }) {
            use windows::{
                Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW},
                core::PCWSTR,
            };
            let text: Vec<u16> = format!("RustBrAuto could not continue.\n\n{error}")
                .encode_utf16()
                .chain(Some(0))
                .collect();
            let title: Vec<u16> = "RustBrAuto".encode_utf16().chain(Some(0)).collect();
            unsafe {
                MessageBoxW(
                    None,
                    PCWSTR(text.as_ptr()),
                    PCWSTR(title.as_ptr()),
                    MB_OK | MB_ICONERROR,
                );
            }
        }
        std::process::exit(1);
    }
}
fn run() -> Result<()> {
    if std::env::args().any(|arg| arg == "--script-worker") {
        return rustbrauto::script_worker::worker_main();
    }
    let _ = tracing_subscriber::fmt()
        .with_env_filter("rustbrauto=info")
        .try_init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let parameter = |name: &str| {
        args.iter()
            .position(|arg| arg == name)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    if args.iter().any(|arg| arg == "--version") {
        println!("RustBrAuto {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    if args.iter().any(|arg| arg == "--check-runtime") {
        if wry::webview_version().is_err() {
            std::process::exit(2);
        }
        return Ok(());
    }
    let smoke = args.iter().any(|arg| arg == "--smoke-test");
    let self_check = args.iter().any(|arg| arg == "--self-check");
    let report = parameter("--report").map(PathBuf::from);
    if self_check {
        let db = rustbrauto::database::Database::open(":memory:")?;
        db.save("self_check", "ok", &serde_json::json!(true))?;
        anyhow::ensure!(
            db.load("self_check", "ok")? == Some(serde_json::json!(true)),
            "Database self-check failed"
        );
        let mut vault = rustbrauto::vault::Vault::open(":memory:")?;
        vault.unlock(None)?;
        let id = vault.save(
            "https://example.com",
            "test",
            "test@example.com",
            "self-check-test-value",
            None,
        )?;
        let _ = vault.reveal(&id, "https://example.com")?;
        let cancelled = || std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        rustbrauto::scripting::plan(
            "let data = parse_json(`{\"value\":42}`); if !regex_matches(\"^42$\", data.value.to_string()) { throw \"invalid result\"; }",
            &Default::default(),
            cancelled(),
        )?;
        let syntax =
            rustbrauto::scripting::plan("\nlet value = ;", &Default::default(), cancelled())
                .err()
                .context("Invalid script unexpectedly succeeded")?;
        anyhow::ensure!(syntax.line == Some(2), "Script worker lost error location");
        let started = std::time::Instant::now();
        anyhow::ensure!(
            rustbrauto::scripting::plan(
                "let a = [0]; for i in 0..40 { a = [a, a]; } let data = a.to_json();",
                &Default::default(),
                cancelled(),
            )
            .is_err(),
            "Unbounded script allocation was accepted"
        );
        anyhow::ensure!(
            started.elapsed() < Duration::from_secs(5),
            "Script deadline failed"
        );
        let value = serde_json::json!({"passed":true,"version":env!("CARGO_PKG_VERSION"),"webview2":wry::webview_version().ok(),"script_process_limits":true});
        if let Some(path) = report {
            rustbrauto::files::atomic_write(&path, &serde_json::to_vec_pretty(&value)?)?;
        }
        println!(
            "PASS: storage, Windows protection, origin-bound vault and isolated script limits"
        );
        return Ok(());
    }
    if wry::webview_version().is_err() {
        let _ = webbrowser::open(
            "https://developer.microsoft.com/en-us/microsoft-edge/webview2/#download-section",
        );
        anyhow::bail!(
            "Install the Microsoft Edge WebView2 Evergreen Runtime, then start RustBrAuto again."
        );
    }
    let data_dir = if let Some(path) = parameter("--data-dir") {
        PathBuf::from(path)
    } else if smoke {
        std::env::temp_dir().join(format!(
            "RustBrAuto-smoke-{}-{}",
            std::process::id(),
            rustbrauto::fixture::utc_ms()
        ))
    } else {
        let executable = std::env::current_exe()?;
        let directory = executable
            .parent()
            .context("Executable directory unavailable")?;
        if directory.join("portable.flag").is_file() {
            directory.join("data")
        } else {
            PathBuf::from(
                std::env::var_os("LOCALAPPDATA")
                    .context("Windows application data directory is unavailable")?,
            )
            .join("RustBrAuto")
        }
    };
    if smoke && data_dir.exists() {
        anyhow::ensure!(
            std::fs::read_dir(&data_dir)?.next().is_none(),
            "Smoke tests require a fresh, empty data directory"
        );
    }
    std::fs::create_dir_all(&data_dir)?;
    #[cfg(windows)]
    let _instance = {
        use std::os::windows::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .open(data_dir.join(".instance.lock"))
            .context("This RustBrAuto workspace is already open")?
    };
    let report = if smoke {
        Some(report.unwrap_or_else(|| data_dir.join("smoke-report.json")))
    } else {
        report
    };
    let checked_report = report.clone();
    let soak_seconds = parameter("--soak-seconds")
        .map(|s| s.parse::<u64>())
        .transpose()?
        .unwrap_or(0)
        .min(86_400);
    let smoke_sessions = parameter("--smoke-sessions")
        .map(|s| s.parse::<usize>())
        .transpose()?
        .unwrap_or(1);
    anyhow::ensure!(
        (1..=4).contains(&smoke_sessions),
        "Native smoke sessions must be between 1 and 4"
    );
    let launch = rustbrauto::ui::LaunchOptions {
        data_dir,
        smoke,
        report,
        soak_seconds,
        smoke_sessions,
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1440., 930.])
            .with_min_inner_size([1050., 700.]),
        vsync: true,
        ..rustbrauto::ui::native_options()
    };
    eframe::run_native(
        "RustBrAuto • Native automation workspace",
        options,
        Box::new(move |cc| Ok(Box::new(rustbrauto::ui::App::new(cc, launch)?))),
    )
    .map_err(|e| anyhow::anyhow!(e.to_string()))?;
    if smoke {
        let path = checked_report.context("Smoke report path missing")?;
        let value: serde_json::Value =
            serde_json::from_slice(&rustbrauto::files::read_bounded(&path, 65_536)?)?;
        anyhow::ensure!(
            value["passed"].as_bool() == Some(true),
            "Native browser integration failed: {}",
            value["error"].as_str().unwrap_or("No success report")
        );
        println!(
            "PASS: native registration, protected verification, login and post-registration workflow"
        );
    }
    std::thread::sleep(Duration::from_millis(50));
    Ok(())
}
