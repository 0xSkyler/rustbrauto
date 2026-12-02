use anyhow::{Context, Result, bail};
use eframe::egui;
use raw_window_handle::{HandleError, HasWindowHandle, RawWindowHandle, WindowHandle};
use serde_json::{Value, json};
use std::{
    cell::Cell,
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
};
use url::Url;
use webview2_com::{CallDevToolsProtocolMethodCompletedHandler, ProcessFailedEventHandler};
use windows::core::PCWSTR;
use wry::{
    WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows, WebViewExtWindows,
    dpi::{LogicalPosition, LogicalSize},
};
use zeroize::{Zeroize, Zeroizing};

pub enum BrowserEvent {
    Navigation {
        tab: u64,
        url: String,
        epoch: u64,
        finished: bool,
    },
    Title {
        tab: u64,
        title: String,
    },
    Popup(String),
    Blocked,
    Crashed {
        tab: u64,
    },
    Download {
        tab: u64,
        url: String,
        path: Option<PathBuf>,
        success: bool,
    },
    Record {
        tab: u64,
        origin: String,
        body: String,
    },
    Evaluation {
        tab: u64,
        epoch: u64,
        request: u64,
        result: Value,
    },
    Protocol {
        tab: u64,
        epoch: u64,
        request: u64,
        result: Result<Value, String>,
    },
    Overflow,
}

struct ParentWindow(RawWindowHandle);
impl HasWindowHandle for ParentWindow {
    fn window_handle(&self) -> std::result::Result<WindowHandle<'_>, HandleError> {
        // The host window outlives every child view owned by the eframe application.
        Ok(unsafe { WindowHandle::borrow_raw(self.0) })
    }
}

pub struct BrowserTab {
    pub id: u64,
    pub name: String,
    pub title: String,
    pub view: WebView,
    pub epoch: Arc<AtomicU64>,
    pub loading: bool,
    pub crashed: bool,
}

pub struct Browser {
    parent: ParentWindow,
    context: WebContext,
    pub tabs: Vec<BrowserTab>,
    pub active: usize,
    next_tab: u64,
    sender: SyncSender<BrowserEvent>,
    receiver: Receiver<BrowserEvent>,
    overflow: Arc<AtomicBool>,
    origins: Arc<Mutex<Option<BTreeSet<String>>>>,
    recording: Arc<AtomicBool>,
    download_grant: Arc<Mutex<Option<DownloadGrant>>>,
    ctx: egui::Context,
    capture_pending: Cell<Option<(u64, u64)>>,
}

struct DownloadGrant {
    tab: u64,
    url: Url,
    path: PathBuf,
}
impl DownloadGrant {
    fn matches(&self, tab: u64, url: &str) -> bool {
        self.tab == tab && browser_url(url).is_ok_and(|url| url == self.url)
    }
}

fn emit(
    sender: &SyncSender<BrowserEvent>,
    overflow: &AtomicBool,
    ctx: &egui::Context,
    event: BrowserEvent,
) {
    if sender.try_send(event).is_err() {
        overflow.store(true, Ordering::SeqCst);
    }
    ctx.request_repaint();
}

pub fn browser_url(input: &str) -> Result<Url> {
    let text = input.trim();
    let url = Url::parse(text).or_else(|_| Url::parse(&format!("https://{text}")))?;
    anyhow::ensure!(
        matches!(url.scheme(), "http" | "https") && url.host_str().is_some(),
        "Use an HTTP or HTTPS address"
    );
    anyhow::ensure!(
        url.username().is_empty() && url.password().is_none(),
        "Credentials in URLs are not allowed"
    );
    Ok(url)
}

pub fn safe_history_url(input: &str) -> Option<String> {
    let mut url = browser_url(input).ok()?;
    url.set_query(None);
    url.set_fragment(None);
    Some(url.to_string())
}
pub fn persisted_url(input: &str, protected: bool) -> Option<String> {
    if protected {
        Some(browser_url(input).ok()?.origin().ascii_serialization())
    } else {
        safe_history_url(input)
    }
}
pub fn inspection_without_form_values(mut value: Value) -> Value {
    if let Some(nodes) = value.get_mut("nodes").and_then(Value::as_array_mut) {
        for node in nodes {
            if let Some(fields) = node.as_object_mut() {
                fields.remove("value");
                if let Some(properties) = fields.get_mut("properties").and_then(Value::as_array_mut)
                {
                    properties.retain(|p| {
                        !matches!(
                            p.get("name").and_then(Value::as_str),
                            Some("value" | "valuetext" | "valuenow")
                        )
                    });
                }
            }
        }
    }
    value
}

impl Browser {
    pub fn fork(&self, profile: &Path) -> Result<Self> {
        std::fs::create_dir_all(profile)?;
        let (sender, receiver) = mpsc::sync_channel(256);
        Ok(Self {
            parent: ParentWindow(self.parent.0),
            context: WebContext::new(Some(profile.to_path_buf())),
            tabs: Vec::new(),
            active: 0,
            next_tab: 1,
            sender,
            receiver,
            overflow: Arc::new(AtomicBool::new(false)),
            origins: Arc::new(Mutex::new(None)),
            recording: Arc::new(AtomicBool::new(false)),
            download_grant: Arc::new(Mutex::new(None)),
            ctx: self.ctx.clone(),
            capture_pending: Cell::new(None),
        })
    }
    pub fn new(cc: &eframe::CreationContext<'_>, profile: &Path) -> Result<Self> {
        std::fs::create_dir_all(profile)?;
        let (sender, receiver) = mpsc::sync_channel(256);
        Ok(Self {
            parent: ParentWindow(cc.window_handle()?.as_raw()),
            context: WebContext::new(Some(profile.to_path_buf())),
            tabs: Vec::new(),
            active: 0,
            next_tab: 1,
            sender,
            receiver,
            overflow: Arc::new(AtomicBool::new(false)),
            origins: Arc::new(Mutex::new(None)),
            recording: Arc::new(AtomicBool::new(false)),
            download_grant: Arc::new(Mutex::new(None)),
            ctx: cc.egui_ctx.clone(),
            capture_pending: Cell::new(None),
        })
    }

    pub fn open(&mut self, name: &str, url: &str) -> Result<()> {
        anyhow::ensure!(
            self.tabs.len() < 16,
            "The 16-tab resource limit has been reached"
        );
        anyhow::ensure!(
            !self.tabs.iter().any(|tab| tab.name == name),
            "Tab name already exists"
        );
        let url = browser_url(url)?;
        let id = self.next_tab;
        self.next_tab += 1;
        let epoch = Arc::new(AtomicU64::new(0));
        let sender = self.sender.clone();
        let overflow = self.overflow.clone();
        let ctx = self.ctx.clone();
        let nav_epoch = epoch.clone();
        let origins = self.origins.clone();
        let nav_sender = sender.clone();
        let nav_overflow = overflow.clone();
        let nav_ctx = ctx.clone();
        let load_epoch = epoch.clone();
        let load_sender = sender.clone();
        let load_overflow = overflow.clone();
        let load_ctx = ctx.clone();
        let title_sender = sender.clone();
        let title_overflow = overflow.clone();
        let title_ctx = ctx.clone();
        let pop_sender = sender.clone();
        let pop_overflow = overflow.clone();
        let pop_ctx = ctx.clone();
        let ipc_sender = sender.clone();
        let ipc_overflow = overflow.clone();
        let ipc_ctx = ctx.clone();
        let recording = self.recording.clone();
        let down_sender = sender.clone();
        let down_overflow = overflow.clone();
        let down_ctx = ctx.clone();
        let grant = self.download_grant.clone();
        let download_origins = self.origins.clone();
        let mut builder = WebViewBuilder::new_with_web_context(&mut self.context)
            // wry's default arguments disable SmartScreen; retain the runtime's security defaults.
            .with_additional_browser_args("");
        if let Some(tab) = self.tabs.first() {
            builder = builder.with_environment(tab.view.environment());
        }
        let view = builder
            .with_url(url.as_str())
            .with_bounds(wry::Rect {
                position: LogicalPosition::new(0., 0.).into(),
                size: LogicalSize::new(1024., 768.).into(),
            })
            .with_visible(false)
            .with_focused(false)
            .with_devtools(true)
            .with_general_autofill_enabled(false)
            .with_hotkeys_zoom(true)
            .with_initialization_script(include_str!("recorder_adapter.js"))
            .with_navigation_handler(move |url| {
                let allowed = browser_url(&url).is_ok_and(|parsed| {
                    origins.lock().ok().is_some_and(|guard| {
                        guard
                            .as_ref()
                            .is_none_or(|set| set.contains(&parsed.origin().ascii_serialization()))
                    })
                });
                if !allowed {
                    emit(&nav_sender, &nav_overflow, &nav_ctx, BrowserEvent::Blocked);
                    return false;
                }
                let epoch = nav_epoch.fetch_add(1, Ordering::SeqCst) + 1;
                emit(
                    &nav_sender,
                    &nav_overflow,
                    &nav_ctx,
                    BrowserEvent::Navigation {
                        tab: id,
                        url,
                        epoch,
                        finished: false,
                    },
                );
                true
            })
            .with_on_page_load_handler(move |event, url| {
                if matches!(event, wry::PageLoadEvent::Finished) {
                    emit(
                        &load_sender,
                        &load_overflow,
                        &load_ctx,
                        BrowserEvent::Navigation {
                            tab: id,
                            url,
                            epoch: load_epoch.load(Ordering::SeqCst),
                            finished: true,
                        },
                    );
                }
            })
            .with_document_title_changed_handler(move |title| {
                emit(
                    &title_sender,
                    &title_overflow,
                    &title_ctx,
                    BrowserEvent::Title {
                        tab: id,
                        title: title.chars().take(150).collect(),
                    },
                );
            })
            .with_new_window_req_handler(move |url, _| {
                if browser_url(&url).is_ok() {
                    emit(
                        &pop_sender,
                        &pop_overflow,
                        &pop_ctx,
                        BrowserEvent::Popup(url),
                    );
                }
                wry::NewWindowResponse::Deny
            })
            .with_ipc_handler(move |request| {
                if recording.load(Ordering::SeqCst) && request.body().len() <= 4096 {
                    emit(
                        &ipc_sender,
                        &ipc_overflow,
                        &ipc_ctx,
                        BrowserEvent::Record {
                            tab: id,
                            origin: request.uri().to_string(),
                            body: request.body().clone(),
                        },
                    );
                }
            })
            .with_download_started_handler(move |url, destination| {
                let selected = grant.lock().ok().and_then(|mut item| {
                    if item.as_ref().is_some_and(|g| g.matches(id, &url)) {
                        item.take()
                    } else {
                        None
                    }
                });
                if let Some(grant) = selected {
                    *destination = grant.path;
                    true
                } else if download_origins
                    .lock()
                    .ok()
                    .is_none_or(|guard| guard.is_some())
                {
                    false
                } else if let Some(path) = rfd::FileDialog::new()
                    .set_title("Save authorized download")
                    .set_file_name("download")
                    .save_file()
                {
                    *destination = path;
                    true
                } else {
                    false
                }
            })
            .with_download_completed_handler(move |url, path, success| {
                emit(
                    &down_sender,
                    &down_overflow,
                    &down_ctx,
                    BrowserEvent::Download {
                        tab: id,
                        url,
                        path,
                        success,
                    },
                )
            })
            .build_as_child(&self.parent)
            .context(
                "Unable to create WebView2; install the Microsoft WebView2 Evergreen Runtime",
            )?;
        let crash_sender = sender;
        let crash_overflow = overflow;
        let crash_ctx = ctx;
        unsafe {
            let settings = view.webview().Settings()?;
            settings.SetAreHostObjectsAllowed(false)?;
            settings.SetAreDefaultScriptDialogsEnabled(true)?;
            let handler = ProcessFailedEventHandler::create(Box::new(move |_, _| {
                emit(
                    &crash_sender,
                    &crash_overflow,
                    &crash_ctx,
                    BrowserEvent::Crashed { tab: id },
                );
                Ok(())
            }));
            let mut token = 0;
            view.webview().add_ProcessFailed(&handler, &mut token)?;
        }
        self.tabs.push(BrowserTab {
            id,
            name: name.to_owned(),
            title: url.host_str().unwrap_or("Tab").to_owned(),
            view,
            epoch,
            loading: true,
            crashed: false,
        });
        self.active = self.tabs.len() - 1;
        Ok(())
    }

    pub fn current(&self) -> Result<&BrowserTab> {
        self.tabs.get(self.active).context("No active browser tab")
    }
    pub fn current_url(&self) -> Result<String> {
        Ok(self.current()?.view.url()?)
    }
    pub fn current_origin(&self) -> Result<String> {
        Ok(browser_url(&self.current_url()?)?
            .origin()
            .ascii_serialization())
    }
    pub fn switch(&mut self, name: &str) -> Result<()> {
        self.active = self
            .tabs
            .iter()
            .position(|tab| tab.name == name)
            .context("Tab was not found")?;
        Ok(())
    }
    pub fn close(&mut self) -> Result<()> {
        anyhow::ensure!(self.tabs.len() > 1, "Keep at least one browser tab open");
        self.tabs.remove(self.active);
        self.active = self.active.min(self.tabs.len() - 1);
        Ok(())
    }
    pub fn navigate(&self, url: &str) -> Result<()> {
        self.current()?.view.load_url(browser_url(url)?.as_str())?;
        Ok(())
    }
    pub fn back(&self) -> Result<()> {
        unsafe {
            self.current()?.view.webview().GoBack()?;
        }
        Ok(())
    }
    pub fn forward(&self) -> Result<()> {
        unsafe {
            self.current()?.view.webview().GoForward()?;
        }
        Ok(())
    }
    pub fn reload(&self) -> Result<()> {
        unsafe {
            self.current()?.view.webview().Reload()?;
        }
        Ok(())
    }
    pub fn stop(&self) -> Result<()> {
        self.capture_pending.set(None);
        unsafe {
            self.current()?.view.webview().Stop()?;
        }
        Ok(())
    }
    pub fn devtools(&self) -> Result<()> {
        self.current()?.view.open_devtools();
        Ok(())
    }
    pub fn focus_host(&self) -> Result<()> {
        self.current()?.view.focus_parent()?;
        Ok(())
    }
    pub fn zoom(&self, value: f64) -> Result<()> {
        self.current()?.view.zoom(value.clamp(0.25, 3.0))?;
        Ok(())
    }
    pub fn find(&self, text: &str) -> Result<()> {
        self.current()?.view.evaluate_script(&format!(
            "window.find({},false,false,true)",
            serde_json::to_string(text)?
        ))?;
        Ok(())
    }
    pub fn clear_cookies(&self) -> Result<()> {
        self.protocol(8_000_002, "Network.clearBrowserCookies", json!({}))
    }
    pub fn set_origins(&self, origins: Option<BTreeSet<String>>) -> Result<()> {
        *self
            .origins
            .lock()
            .map_err(|_| anyhow::anyhow!("Browser policy lock failed"))? = origins;
        Ok(())
    }
    pub fn set_recording(&self, enabled: bool) {
        self.recording.store(enabled, Ordering::SeqCst);
    }
    pub fn grant_download(&self, path: PathBuf, url: &str) -> Result<()> {
        *self
            .download_grant
            .lock()
            .map_err(|_| anyhow::anyhow!("Download lock failed"))? = Some(DownloadGrant {
            tab: self.current()?.id,
            url: browser_url(url)?,
            path,
        });
        Ok(())
    }
    pub fn revoke_download(&self) {
        if let Ok(mut grant) = self.download_grant.lock() {
            grant.take();
        }
    }
    pub fn layout(&self, rect: Option<egui::Rect>) -> Result<()> {
        for (index, tab) in self.tabs.iter().enumerate() {
            let visible = rect.is_some() && index == self.active;
            let capture = self
                .capture_pending
                .get()
                .is_some_and(|(id, _)| id == tab.id);
            tab.view.set_visible(visible || capture)?;
            if visible && let Some(rect) = rect {
                tab.view.set_bounds(wry::Rect {
                    position: LogicalPosition::new(rect.min.x as f64, rect.min.y as f64).into(),
                    size: LogicalSize::new(
                        rect.width().max(1.) as f64,
                        rect.height().max(1.) as f64,
                    )
                    .into(),
                })?;
            } else if capture {
                tab.view.set_bounds(wry::Rect {
                    position: LogicalPosition::new(-12000., 0.).into(),
                    size: LogicalSize::new(1024., 768.).into(),
                })?;
            }
        }
        Ok(())
    }
    pub fn layout_background(&self) -> Result<()> {
        for (index, tab) in self.tabs.iter().enumerate() {
            let active = index == self.active;
            tab.view.set_visible(active)?;
            if active {
                tab.view.set_bounds(wry::Rect {
                    position: LogicalPosition::new(-12000., 0.).into(),
                    size: LogicalSize::new(1024., 768.).into(),
                })?;
            }
        }
        Ok(())
    }
    pub fn evaluate(&self, request: u64, expression: &str) -> Result<()> {
        let tab = self.current()?;
        let id = tab.id;
        let epoch = tab.epoch.load(Ordering::SeqCst);
        let sender = self.sender.clone();
        let overflow = self.overflow.clone();
        let ctx = self.ctx.clone();
        tab.view
            .evaluate_script_with_callback(expression, move |raw| {
                let result = if raw.len() > 1_048_576 {
                    json!({"error":"observation_limit"})
                } else {
                    serde_json::from_str(&raw)
                        .unwrap_or_else(|_| json!({"error":"invalid_browser_result"}))
                };
                emit(
                    &sender,
                    &overflow,
                    &ctx,
                    BrowserEvent::Evaluation {
                        tab: id,
                        epoch,
                        request,
                        result,
                    },
                );
            })?;
        Ok(())
    }
    pub fn dom(&self, request: u64, mut argument: Value) -> Result<()> {
        let expression = Zeroizing::new(format!(
            "({})({})",
            include_str!("dom_adapter.js"),
            serde_json::to_string(&argument)?
        ));
        if let Some(Value::String(value)) = argument.get_mut("value") {
            value.zeroize();
        }
        self.evaluate(request, &expression)
    }
    pub fn unmask(&self) -> Result<()> {
        self.dom(8_000_003, json!({"op":"unmask"}))
    }
    pub fn protocol(&self, request: u64, method: &str, params: Value) -> Result<()> {
        let tab = self.current()?;
        if method == "Page.captureScreenshot" {
            self.capture_pending.set(Some((tab.id, request)));
        }
        let id = tab.id;
        let epoch = tab.epoch.load(Ordering::SeqCst);
        let sender = self.sender.clone();
        let overflow = self.overflow.clone();
        let ctx = self.ctx.clone();
        let callback =
            CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |status, result| {
                let result = if status.is_err() {
                    Err("Browser protocol call failed".to_owned())
                } else {
                    let raw = result.to_string();
                    if raw.len() > 8_388_608 {
                        Err("Browser result exceeded limit".to_owned())
                    } else {
                        serde_json::from_str(&raw)
                            .map_err(|_| "Invalid browser protocol result".to_owned())
                    }
                };
                emit(
                    &sender,
                    &overflow,
                    &ctx,
                    BrowserEvent::Protocol {
                        tab: id,
                        epoch,
                        request,
                        result,
                    },
                );
                Ok(())
            }));
        let method: Vec<u16> = method.encode_utf16().chain(Some(0)).collect();
        let params: Vec<u16> = serde_json::to_string(&params)?
            .encode_utf16()
            .chain(Some(0))
            .collect();
        unsafe {
            tab.view.webview().CallDevToolsProtocolMethod(
                PCWSTR(method.as_ptr()),
                PCWSTR(params.as_ptr()),
                &callback,
            )?;
        }
        Ok(())
    }
    pub fn drain(&mut self) -> Vec<BrowserEvent> {
        let mut events: Vec<_> = self.receiver.try_iter().take(128).collect();
        if self.overflow.swap(false, Ordering::SeqCst) {
            events.push(BrowserEvent::Overflow);
        }
        for event in &events {
            if let BrowserEvent::Protocol { tab, request, .. } = event
                && self.capture_pending.get() == Some((*tab, *request))
            {
                self.capture_pending.set(None);
            }
            match event {
                BrowserEvent::Navigation { tab, finished, .. } => {
                    if let Some(found) = self.tabs.iter_mut().find(|item| item.id == *tab) {
                        found.loading = !*finished;
                    }
                }
                BrowserEvent::Title { tab, title } => {
                    if let Some(found) = self.tabs.iter_mut().find(|item| item.id == *tab) {
                        found.title = title.clone();
                    }
                }
                BrowserEvent::Crashed { tab } => {
                    if let Some(found) = self.tabs.iter_mut().find(|item| item.id == *tab) {
                        found.crashed = true;
                    }
                }
                _ => {}
            }
        }
        events
    }
    pub fn check_context(&self, tab: u64, epoch: u64) -> Result<()> {
        let current = self.current()?;
        if current.id != tab || current.epoch.load(Ordering::SeqCst) != epoch {
            bail!("Browser document changed; review the pending action");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accessibility_inspection_retains_roles_but_removes_form_values() {
        let raw = json!({"nodes":[{"role":{"value":"textbox"},"name":{"value":"Code"},"value":{"value":"123456"},"properties":[{"name":"valuetext","value":{"value":"123456"}},{"name":"required","value":{"value":true}}]}]});
        let safe = inspection_without_form_values(raw);
        assert_eq!(safe["nodes"][0]["role"]["value"], "textbox");
        assert_eq!(safe["nodes"][0]["name"]["value"], "Code");
        assert!(!safe.to_string().contains("123456"));
        assert_eq!(safe["nodes"][0]["properties"].as_array().unwrap().len(), 1);
    }
    #[test]
    fn protected_confirmation_paths_are_never_persisted() {
        assert_eq!(
            persisted_url("https://example.com/verify/secret?token=hidden", true).as_deref(),
            Some("https://example.com")
        );
        assert_eq!(
            persisted_url("https://example.com/profile?private=hidden", false).as_deref(),
            Some("https://example.com/profile")
        );
    }
    #[test]
    fn addresses_and_history_reject_credentials_and_secret_queries() {
        assert!(browser_url("javascript:alert(1)").is_err());
        assert!(browser_url("file:///C:/secrets").is_err());
        assert!(browser_url("https://user:pass@example.com").is_err());
        assert_eq!(
            safe_history_url("https://example.com/a?token=secret#code").as_deref(),
            Some("https://example.com/a")
        );
    }
}

#[cfg(test)]
mod download_tests {
    use super::*;
    #[test]
    fn native_download_grants_bind_tab_and_exact_url() {
        let grant = DownloadGrant {
            tab: 7,
            url: Url::parse("https://example.com/file?id=1").unwrap(),
            path: PathBuf::from(r"C:\RustBrAuto-test\file"),
        };
        assert!(grant.matches(7, "https://example.com/file?id=1"));
        assert!(!grant.matches(8, "https://example.com/file?id=1"));
        assert!(!grant.matches(7, "https://example.com.evil.test/file?id=1"));
        assert!(!grant.matches(7, "https://example.com/file?id=2"));
    }
}
