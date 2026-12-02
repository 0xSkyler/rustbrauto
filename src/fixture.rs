use anyhow::{Context, Result};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    net::{Shutdown, SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use zeroize::Zeroizing;

struct FixtureAccount {
    email: String,
    password: Zeroizing<String>,
    code: Zeroizing<String>,
    verified: bool,
}
#[derive(Default)]
struct FixtureState {
    accounts: BTreeMap<String, FixtureAccount>,
    sessions: BTreeMap<String, String>,
    submissions: usize,
}
pub struct TestSite {
    pub url: String,
    state: Arc<Mutex<FixtureState>>,
    stop: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
    address: SocketAddr,
    active_client: Arc<Mutex<Option<TcpStream>>>,
}
fn random_id() -> Result<String> {
    let mut bytes = [0u8; 24];
    getrandom::fill(&mut bytes).map_err(|_| anyhow::anyhow!("OS randomness unavailable"))?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}
fn verification_code() -> Result<String> {
    loop {
        let mut bytes = [0u8; 4];
        getrandom::fill(&mut bytes).map_err(|_| anyhow::anyhow!("OS randomness unavailable"))?;
        let value = u32::from_le_bytes(bytes);
        if value < u32::MAX - u32::MAX % 1_000_000 {
            return Ok(format!("{:06}", value % 1_000_000));
        }
    }
}
struct Request {
    method: String,
    path: String,
    headers: BTreeMap<String, String>,
    body: Zeroizing<Vec<u8>>,
}
fn read_request(stream: &mut TcpStream) -> Result<Request> {
    stream.set_read_timeout(Some(Duration::from_millis(500)))?;
    stream.set_write_timeout(Some(Duration::from_millis(500)))?;
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut bytes = Zeroizing::new(Vec::new());
    let header_end = loop {
        anyhow::ensure!(
            Instant::now() < deadline && bytes.len() < 8192,
            "Fixture request header limit"
        );
        let mut byte = [0u8; 1];
        stream.read_exact(&mut byte)?;
        bytes.push(byte[0]);
        if bytes.ends_with(b"\r\n\r\n") {
            break bytes.len();
        }
    };
    let header = std::str::from_utf8(&bytes)?;
    let mut lines = header.split("\r\n");
    let first: Vec<_> = lines
        .next()
        .context("Request line missing")?
        .split(' ')
        .collect();
    anyhow::ensure!(
        first.len() == 3
            && matches!(first[0], "GET" | "POST")
            && matches!(first[2], "HTTP/1.0" | "HTTP/1.1")
            && first[1].starts_with('/')
            && !first[1].starts_with("//")
            && first[1].len() <= 2048
            && !first[1].chars().any(char::is_control),
        "Invalid fixture request line"
    );
    let method = first[0].to_owned();
    let path = first[1].to_owned();
    let mut headers = BTreeMap::new();
    for line in lines.filter(|line| !line.is_empty()) {
        let (name, value) = line.split_once(':').context("Invalid fixture header")?;
        anyhow::ensure!(
            !name.is_empty()
                && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                && !value.chars().any(|c| c.is_control() && c != '\t'),
            "Invalid fixture header"
        );
        anyhow::ensure!(
            headers
                .insert(name.to_ascii_lowercase(), value.trim().to_owned())
                .is_none(),
            "Duplicate fixture header"
        );
    }
    anyhow::ensure!(
        !headers.contains_key("transfer-encoding"),
        "Fixture accepts Content-Length requests only"
    );
    let length = headers
        .get("content-length")
        .map(|v| v.parse::<usize>())
        .transpose()?
        .unwrap_or(0);
    anyhow::ensure!(length <= 16_384, "Fixture request body limit");
    while bytes.len() < header_end + length {
        anyhow::ensure!(Instant::now() < deadline, "Fixture body deadline");
        let mut buffer = [0u8; 1024];
        let remaining = (header_end + length - bytes.len()).min(buffer.len());
        let count = stream.read(&mut buffer[..remaining])?;
        anyhow::ensure!(count > 0, "Truncated fixture body");
        bytes.extend_from_slice(&buffer[..count]);
    }
    Ok(Request {
        method,
        path,
        headers,
        body: Zeroizing::new(bytes[header_end..].to_vec()),
    })
}
fn respond(
    stream: &mut TcpStream,
    status: u16,
    content_type: &str,
    body: &str,
    cookie: Option<&str>,
) -> Result<()> {
    let cookie = cookie
        .map(|value| format!("Set-Cookie: {value}\r\n"))
        .unwrap_or_default();
    write!(
        stream,
        "HTTP/1.1 {status} RustBrAuto\r\nContent-Length: {}\r\nContent-Type: {content_type}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nContent-Security-Policy: default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; frame-ancestors 'none'\r\nConnection: close\r\n{cookie}\r\n",
        body.len()
    )?;
    stream.write_all(body.as_bytes())?;
    Ok(())
}
impl TestSite {
    pub fn start() -> Result<Self> {
        let server = TcpListener::bind("127.0.0.1:0")?;
        let address = server.local_addr()?;
        let url = format!("http://{address}");
        let state = Arc::new(Mutex::new(FixtureState::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let worker_state = state.clone();
        let worker_stop = stop.clone();
        let active_client = Arc::new(Mutex::new(None));
        let worker_client = active_client.clone();
        let expected_origin = url.clone();
        let thread = thread::spawn(move || {
            while !worker_stop.load(Ordering::SeqCst) {
                let Ok((mut stream, _)) = server.accept() else {
                    break;
                };
                if worker_stop.load(Ordering::SeqCst) {
                    break;
                }
                if let Ok(mut client) = worker_client.lock() {
                    *client = stream.try_clone().ok();
                }
                let request = read_request(&mut stream);
                if let Ok(mut client) = worker_client.lock() {
                    client.take();
                }
                let Ok(request) = request else {
                    let _ = respond(
                        &mut stream,
                        400,
                        "text/plain",
                        "Invalid or expired test request",
                        None,
                    );
                    continue;
                };
                if request.headers.get("host") != Some(&address.to_string())
                    || request
                        .headers
                        .get("origin")
                        .is_some_and(|o| o != &expected_origin)
                {
                    let _ = respond(&mut stream, 403, "text/plain", "Test origin rejected", None);
                    continue;
                }
                let path = request.path.split('?').next().unwrap_or("/");
                let fields: BTreeMap<String, String> = url::form_urlencoded::parse(&request.body)
                    .map(|(k, v)| (k.into_owned(), v.into_owned()))
                    .collect();
                let mut store = match worker_state.lock() {
                    Ok(s) => s,
                    Err(_) => break,
                };
                let mut status = 200;
                let mut cookie = None;
                let (content_type, body) = match (request.method.as_str(), path) {
                    ("GET", "/") | ("GET", "/register") => (
                        "text/html; charset=utf-8",
                        include_str!("fixture_site.html").to_owned(),
                    ),
                    ("POST", "/register") => {
                        let email = fields.get("email").cloned().unwrap_or_default();
                        let password = fields.get("password").cloned().unwrap_or_default();
                        if !email.contains('@')
                            || password.len() < 12
                            || password.len() > 1024
                            || email.len() > 320
                            || store.accounts.len() >= 1024
                            || store.accounts.contains_key(&email)
                        {
                            status = 400;
                            (
                                "application/json",
                                r#"{"error":"Invalid or duplicate test registration"}"#.to_owned(),
                            )
                        } else if let Ok(code) = verification_code() {
                            store.submissions += 1;
                            store.accounts.insert(
                                email.clone(),
                                FixtureAccount {
                                    email,
                                    password: Zeroizing::new(password),
                                    code: Zeroizing::new(code),
                                    verified: false,
                                },
                            );
                            (
                                "application/json",
                                r#"{"status":"verification_sent"}"#.to_owned(),
                            )
                        } else {
                            status = 500;
                            (
                                "application/json",
                                r#"{"error":"randomness unavailable"}"#.to_owned(),
                            )
                        }
                    }
                    ("POST", "/confirm") => {
                        let email = fields.get("email").cloned().unwrap_or_default();
                        let code = fields.get("code").cloned().unwrap_or_default();
                        if let Some(account) = store
                            .accounts
                            .get_mut(&email)
                            .filter(|a| *a.code == code && !a.verified)
                        {
                            account.verified = true;
                            ("application/json", r#"{"status":"verified"}"#.to_owned())
                        } else {
                            status = 400;
                            (
                                "application/json",
                                r#"{"error":"Verification rejected"}"#.to_owned(),
                            )
                        }
                    }
                    ("POST", "/login") => {
                        let email = fields.get("email").cloned().unwrap_or_default();
                        let password = fields.get("password").cloned().unwrap_or_default();
                        if store
                            .accounts
                            .get(&email)
                            .is_some_and(|a| a.verified && *a.password == password)
                            && store.sessions.len() < 4096
                        {
                            if let Ok(session) = random_id() {
                                store.sessions.insert(session.clone(), email);
                                cookie = Some(format!(
                                    "rba_fixture={session}; HttpOnly; SameSite=Strict; Path=/"
                                ));
                                ("application/json", r#"{"status":"logged_in"}"#.to_owned())
                            } else {
                                status = 500;
                                (
                                    "application/json",
                                    r#"{"error":"randomness unavailable"}"#.to_owned(),
                                )
                            }
                        } else {
                            status = 401;
                            (
                                "application/json",
                                r#"{"error":"Login rejected"}"#.to_owned(),
                            )
                        }
                    }
                    ("GET", "/dashboard") => {
                        let authenticated = request
                            .headers
                            .get("cookie")
                            .and_then(|value| {
                                value
                                    .split(';')
                                    .map(str::trim)
                                    .find_map(|part| part.strip_prefix("rba_fixture="))
                            })
                            .is_some_and(|id| store.sessions.contains_key(id));
                        if authenticated {
                            (
                                "text/html; charset=utf-8",
                                include_str!("fixture_dashboard.html").to_owned(),
                            )
                        } else {
                            status = 401;
                            ("text/plain", "Sign in first".to_owned())
                        }
                    }
                    ("GET", "/health") => ("text/plain", "RustBrAuto test site".to_owned()),
                    ("GET", "/download") => (
                        "application/octet-stream",
                        "RustBrAuto controlled download\n".to_owned(),
                    ),
                    _ => {
                        status = 404;
                        ("text/plain", "Not found".to_owned())
                    }
                };
                drop(store);
                let _ = respond(&mut stream, status, content_type, &body, cookie.as_deref());
            }
        });
        Ok(Self {
            url,
            state,
            stop,
            thread: Some(thread),
            address,
            active_client,
        })
    }
    pub fn verification_code(&self, email: &str) -> Result<Zeroizing<String>> {
        self.state
            .lock()
            .map_err(|_| anyhow::anyhow!("Fixture state unavailable"))?
            .accounts
            .get(email)
            .map(|a| Zeroizing::new(a.code.to_string()))
            .context("Test verification request not found")
    }
    pub fn raw_message(&self, email: &str) -> Result<Zeroizing<Vec<u8>>> {
        let state = self
            .state
            .lock()
            .map_err(|_| anyhow::anyhow!("Fixture state unavailable"))?;
        let account = state
            .accounts
            .get(email)
            .context("No test mailbox message")?;
        Ok(Zeroizing::new(format!("From: register@fixture.test\r\nTo: {}\r\nSubject: RustBrAuto test registration verification\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nConfirm your requested test registration using this code: {}\r\n",account.email,*account.code).into_bytes()))
    }
    pub fn submissions(&self) -> usize {
        self.state.lock().map(|s| s.submissions).unwrap_or(0)
    }
}
impl Drop for TestSite {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Ok(mut active) = self.active_client.lock()
            && let Some(stream) = active.take()
        {
            let _ = stream.shutdown(Shutdown::Both);
        }
        let _ = TcpStream::connect_timeout(&self.address, Duration::from_millis(100));
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
pub fn utc_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u64::MAX as u128) as u64
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn incomplete_requests_cannot_hold_shutdown_and_foreign_origins_are_rejected() {
        let site = TestSite::start().unwrap();
        let mut socket = TcpStream::connect(site.address).unwrap();
        write!(
            socket,
            "POST /register HTTP/1.1\r\nHost: {}\r\nContent-Length: 10\r\n\r\na",
            site.address
        )
        .unwrap();
        for _ in 0..50 {
            if site.active_client.lock().unwrap().is_some() {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        let start = Instant::now();
        drop(site);
        assert!(start.elapsed() < Duration::from_secs(2));
        let site = TestSite::start().unwrap();
        let response = reqwest::blocking::Client::new()
            .post(format!("{}/register", site.url))
            .header("Origin", "https://untrusted.example")
            .form(&[
                ("email", "test@fixture.test"),
                ("password", "Fixture-password-42!"),
            ])
            .send()
            .unwrap();
        assert_eq!(response.status(), 403);
        assert_eq!(site.submissions(), 0);
    }
    #[test]
    fn registration_requires_matching_verification_before_login() {
        let site = TestSite::start().unwrap();
        let client = reqwest::blocking::Client::new();
        let fields = [
            ("email", "test@fixture.test"),
            ("password", "Fixture-password-42!"),
        ];
        assert!(
            client
                .post(format!("{}/register", site.url))
                .form(&fields)
                .send()
                .unwrap()
                .status()
                .is_success()
        );
        assert_eq!(
            client
                .post(format!("{}/login", site.url))
                .form(&fields)
                .send()
                .unwrap()
                .status()
                .as_u16(),
            401
        );
        assert_eq!(
            client
                .post(format!("{}/confirm", site.url))
                .form(&[("email", "test@fixture.test"), ("code", "wrong")])
                .send()
                .unwrap()
                .status()
                .as_u16(),
            400
        );
        let code = site.verification_code("test@fixture.test").unwrap();
        assert!(
            client
                .post(format!("{}/confirm", site.url))
                .form(&[("email", "test@fixture.test"), ("code", code.as_str())])
                .send()
                .unwrap()
                .status()
                .is_success()
        );
        assert!(
            client
                .post(format!("{}/login", site.url))
                .form(&fields)
                .send()
                .unwrap()
                .status()
                .is_success()
        );
        assert_eq!(site.submissions(), 1);
    }
}
