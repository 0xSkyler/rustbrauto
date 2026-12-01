//! Read-only mailbox access. Call blocking operations from a bounded background worker.
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use oauth2::{
    AuthUrl, ClientId, CsrfToken, PkceCodeChallenge, PkceCodeVerifier, RedirectUrl, Scope,
    basic::BasicClient,
};
use reqwest::{blocking::Client, redirect::Policy};
use serde::{Deserialize, Serialize};
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use url::Url;
use zeroize::{Zeroize, Zeroizing};

const MAX_MAIL_BYTES: usize = 1024 * 1024;
const MAX_HTTP_BYTES: usize = 2 * 1024 * 1024;
const MAX_ITEMS: usize = 50;
const OPERATION_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    Gmail,
    Outlook,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MailAccount {
    pub id: String,
    pub provider: Provider,
    pub address: String,
    pub client_id: String,
    pub tenant: Option<String>,
}
pub struct OAuthConfig {
    pub provider: Provider,
    pub client_id: String,
    pub tenant: Option<String>,
}
pub struct ConnectedAccount {
    pub account: MailAccount,
    pub tokens: TokenSet,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum MailError {
    #[error("Invalid mailbox configuration")]
    InvalidConfiguration,
    #[error("Operation cancelled")]
    Cancelled,
    #[error("Mailbox operation timed out")]
    Timeout,
    #[error("Invalid authorization callback")]
    InvalidCallback,
    #[error("Authorization denied")]
    Denied,
    #[error("Mailbox network request failed")]
    Network,
    #[error("Mailbox reconnection is required")]
    Unauthorized,
    #[error("Mailbox provider rate limit reached")]
    RateLimited,
    #[error("Invalid mailbox response")]
    InvalidResponse,
    #[error("Mailbox response exceeds the size limit")]
    TooLarge,
    #[error("Mailbox is disconnected")]
    Disconnected,
    #[error("Mailbox operation is unsupported")]
    Unsupported,
    #[error("Mailbox identity changed; refresh the message list")]
    MailboxChanged,
}

pub struct TokenSet {
    access: Zeroizing<String>,
    refresh: Option<Zeroizing<String>>,
    expires_utc_ms: u64,
    scopes: Vec<String>,
}
#[derive(Serialize)]
struct TokenExport<'a> {
    version: u8,
    access_token: &'a str,
    refresh_token: Option<&'a str>,
    expires_utc_ms: u64,
    scopes: &'a [String],
}
#[derive(Deserialize, Zeroize)]
#[serde(deny_unknown_fields)]
struct TokenImport {
    version: u8,
    access_token: String,
    refresh_token: Option<String>,
    expires_utc_ms: u64,
    scopes: Vec<String>,
}
impl Drop for TokenImport {
    fn drop(&mut self) {
        self.zeroize();
    }
}
impl TokenSet {
    pub fn import_from_vault(bytes: &[u8]) -> Result<Self, MailError> {
        if bytes.len() > 65536 {
            return Err(MailError::TooLarge);
        }
        let mut payload: TokenImport =
            serde_json::from_slice(bytes).map_err(|_| MailError::InvalidResponse)?;
        if payload.version != 1
            || !valid_secret(&payload.access_token)
            || payload
                .refresh_token
                .as_ref()
                .is_some_and(|s| !valid_secret(s))
            || payload.scopes.len() > 32
        {
            return Err(MailError::InvalidResponse);
        }
        Ok(Self {
            access: Zeroizing::new(std::mem::take(&mut payload.access_token)),
            refresh: payload.refresh_token.take().map(Zeroizing::new),
            expires_utc_ms: payload.expires_utc_ms,
            scopes: std::mem::take(&mut payload.scopes),
        })
    }
    pub fn export_for_vault(&self) -> Result<Zeroizing<Vec<u8>>, MailError> {
        serde_json::to_vec(&TokenExport {
            version: 1,
            access_token: &self.access,
            refresh_token: self.refresh.as_ref().map(|s| s.as_str()),
            expires_utc_ms: self.expires_utc_ms,
            scopes: &self.scopes,
        })
        .map(Zeroizing::new)
        .map_err(|_| MailError::InvalidResponse)
    }
}
fn valid_secret(value: &str) -> bool {
    !value.is_empty() && value.len() <= 16384 && !value.chars().any(char::is_control)
}
pub(crate) fn utc_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

pub struct OAuthPending {
    config: OAuthConfig,
    listener: TcpListener,
    redirect: Url,
    authorization_url: String,
    state: CsrfToken,
    verifier: PkceCodeVerifier,
    endpoints: Endpoints,
    deadline: Instant,
}
impl OAuthPending {
    pub fn begin(config: OAuthConfig) -> Result<Self, MailError> {
        let endpoints = Endpoints::for_config(config.provider, config.tenant.as_deref())?;
        Self::begin_with_endpoints(config, endpoints)
    }
    fn begin_with_endpoints(config: OAuthConfig, endpoints: Endpoints) -> Result<Self, MailError> {
        if config.client_id.is_empty()
            || config.client_id.len() > 512
            || config.client_id.chars().any(char::is_control)
        {
            return Err(MailError::InvalidConfiguration);
        }
        let listener = TcpListener::bind("127.0.0.1:0").map_err(|_| MailError::Network)?;
        listener
            .set_nonblocking(true)
            .map_err(|_| MailError::Network)?;
        let port = listener
            .local_addr()
            .map_err(|_| MailError::Network)?
            .port();
        let host = if config.provider == Provider::Gmail {
            "127.0.0.1"
        } else {
            "localhost"
        };
        let redirect = Url::parse(&format!("http://{host}:{port}/oauth/callback"))
            .map_err(|_| MailError::InvalidConfiguration)?;
        let client = BasicClient::new(ClientId::new(config.client_id.clone()))
            .set_auth_uri(
                AuthUrl::new(endpoints.auth.clone())
                    .map_err(|_| MailError::InvalidConfiguration)?,
            )
            .set_redirect_uri(
                RedirectUrl::new(redirect.to_string())
                    .map_err(|_| MailError::InvalidConfiguration)?,
            );
        let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
        let mut request = client
            .authorize_url(|| CsrfToken::new_random_len(32))
            .set_pkce_challenge(challenge);
        for scope in scopes(config.provider) {
            request = request.add_scope(Scope::new(scope.to_string()));
        }
        let (authorization_url, state) = request.url();
        Ok(Self {
            config,
            listener,
            redirect,
            authorization_url: authorization_url.to_string(),
            state,
            verifier,
            endpoints,
            deadline: Instant::now() + Duration::from_secs(180),
        })
    }
    pub fn authorization_url(&self) -> &str {
        &self.authorization_url
    }
    pub fn wait(self, cancel: &AtomicBool) -> Result<ConnectedAccount, MailError> {
        while Instant::now() < self.deadline {
            if cancel.load(Ordering::Relaxed) {
                return Err(MailError::Cancelled);
            }
            match self.listener.accept() {
                Ok((mut socket, peer)) => {
                    if !peer.ip().is_loopback() {
                        continue;
                    }
                    socket
                        .set_read_timeout(Some(Duration::from_millis(500)))
                        .map_err(|_| MailError::Network)?;
                    socket
                        .set_write_timeout(Some(Duration::from_millis(500)))
                        .map_err(|_| MailError::Network)?;
                    let result = read_callback(&mut socket, &self.redirect, &self.state);
                    let valid = matches!(&result, Ok(Some(_)) | Err(MailError::Denied));
                    let text = if valid {
                        "Authorization received. Close this tab and return to RustBrAuto."
                    } else {
                        "Authorization response rejected. Return to the original authorization page."
                    };
                    let _ = write!(
                        socket,
                        "HTTP/1.1 {}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nContent-Security-Policy: default-src 'none'\r\nConnection: close\r\n\r\n{}",
                        if valid { "200 OK" } else { "400 Bad Request" },
                        text.len(),
                        text
                    );
                    match result {
                        Ok(Some(code)) => {
                            if cancel.load(Ordering::Relaxed) {
                                return Err(MailError::Cancelled);
                            }
                            let http = http_client()?;
                            let response = http
                                .post(&self.endpoints.token)
                                .form(&[
                                    ("grant_type", "authorization_code"),
                                    ("client_id", self.config.client_id.as_str()),
                                    ("redirect_uri", self.redirect.as_str()),
                                    ("code", code.as_str()),
                                    ("code_verifier", self.verifier.secret().as_str()),
                                ])
                                .send()
                                .map_err(|_| MailError::Network)?;
                            let tokens = parse_tokens(response, None)?;
                            let (id, address) = account_identity(
                                &http,
                                &self.endpoints,
                                self.config.provider,
                                &tokens.access,
                            )?;
                            return Ok(ConnectedAccount {
                                account: MailAccount {
                                    id,
                                    provider: self.config.provider,
                                    address,
                                    client_id: self.config.client_id,
                                    tenant: self.config.tenant,
                                },
                                tokens,
                            });
                        }
                        Err(MailError::Denied) => return Err(MailError::Denied),
                        _ => {}
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(25))
                }
                Err(_) => return Err(MailError::Network),
            }
        }
        Err(MailError::Timeout)
    }
}
fn read_callback(
    socket: &mut TcpStream,
    redirect: &Url,
    state: &CsrfToken,
) -> Result<Option<Zeroizing<String>>, MailError> {
    let mut raw = Zeroizing::new(Vec::new());
    let mut chunk = [0; 1024];
    loop {
        let n = socket
            .read(&mut chunk)
            .map_err(|_| MailError::InvalidCallback)?;
        if n == 0 {
            return Err(MailError::InvalidCallback);
        }
        raw.extend_from_slice(&chunk[..n]);
        if raw.len() > 8192 {
            return Err(MailError::InvalidCallback);
        }
        if raw.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
    }
    let request = std::str::from_utf8(&raw).map_err(|_| MailError::InvalidCallback)?;
    parse_callback(request, redirect, state)
}
fn parse_callback(
    request: &str,
    redirect: &Url,
    state: &CsrfToken,
) -> Result<Option<Zeroizing<String>>, MailError> {
    let mut lines = request.split("\r\n");
    let first = lines.next().ok_or(MailError::InvalidCallback)?;
    let fields: Vec<_> = first.split(' ').collect();
    if fields.len() != 3
        || fields[0] != "GET"
        || fields[2] != "HTTP/1.1"
        || !fields[1].starts_with('/')
        || fields[1].starts_with("//")
    {
        return Err(MailError::InvalidCallback);
    }
    let expected_host = format!(
        "{}:{}",
        redirect.host_str().ok_or(MailError::InvalidCallback)?,
        redirect.port().ok_or(MailError::InvalidCallback)?
    );
    let hosts: Vec<_> = lines
        .take_while(|line| !line.is_empty())
        .filter_map(|line| line.split_once(':'))
        .filter(|(name, _)| name.eq_ignore_ascii_case("host"))
        .map(|(_, value)| value.trim())
        .collect();
    if hosts.len() != 1 || !hosts[0].eq_ignore_ascii_case(&expected_host) {
        return Err(MailError::InvalidCallback);
    }
    let url = redirect
        .join(fields[1])
        .map_err(|_| MailError::InvalidCallback)?;
    if url.origin() != redirect.origin()
        || url.path() != redirect.path()
        || url.fragment().is_some()
    {
        return Err(MailError::InvalidCallback);
    }
    let mut got_state = None;
    let mut code = None;
    let mut error = None;
    for (key, value) in url.query_pairs() {
        match key.as_ref() {
            "state" => {
                if got_state.replace(value.into_owned()).is_some() {
                    return Err(MailError::InvalidCallback);
                }
            }
            "code" => {
                if code.replace(Zeroizing::new(value.into_owned())).is_some() {
                    return Err(MailError::InvalidCallback);
                }
            }
            "error" if error.replace(value.into_owned()).is_some() => {
                return Err(MailError::InvalidCallback);
            }
            _ => {}
        }
    }
    let got_state = CsrfToken::new(got_state.ok_or(MailError::InvalidCallback)?);
    if &got_state != state || code.is_some() && error.is_some() {
        return Err(MailError::InvalidCallback);
    }
    if error.is_some() {
        return Err(MailError::Denied);
    }
    let code = code.ok_or(MailError::InvalidCallback)?;
    if !valid_secret(&code) {
        return Err(MailError::InvalidCallback);
    }
    Ok(Some(code))
}
fn scopes(provider: Provider) -> &'static [&'static str] {
    match provider {
        Provider::Gmail => &["https://www.googleapis.com/auth/gmail.readonly"],
        Provider::Outlook => &[
            "https://graph.microsoft.com/Mail.Read",
            "https://graph.microsoft.com/User.Read",
            "offline_access",
        ],
    }
}
#[derive(Clone)]
struct Endpoints {
    auth: String,
    token: String,
    api: String,
}
impl Endpoints {
    fn for_config(provider: Provider, tenant: Option<&str>) -> Result<Self, MailError> {
        Ok(match provider {
            Provider::Gmail => Self {
                auth: "https://accounts.google.com/o/oauth2/v2/auth".into(),
                token: "https://oauth2.googleapis.com/token".into(),
                api: "https://gmail.googleapis.com".into(),
            },
            Provider::Outlook => {
                let tenant = tenant.unwrap_or("common");
                if tenant.is_empty()
                    || tenant.len() > 128
                    || !tenant
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.'))
                {
                    return Err(MailError::InvalidConfiguration);
                }
                Self {
                    auth: format!(
                        "https://login.microsoftonline.com/{tenant}/oauth2/v2.0/authorize"
                    ),
                    token: format!("https://login.microsoftonline.com/{tenant}/oauth2/v2.0/token"),
                    api: "https://graph.microsoft.com".into(),
                }
            }
        })
    }
}
fn http_client() -> Result<Client, MailError> {
    Client::builder()
        .redirect(Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .timeout(OPERATION_TIMEOUT)
        .build()
        .map_err(|_| MailError::Network)
}
fn response_bytes(
    response: reqwest::blocking::Response,
    limit: usize,
) -> Result<Zeroizing<Vec<u8>>, MailError> {
    match response.status().as_u16() {
        200..=299 => {}
        401 | 403 => return Err(MailError::Unauthorized),
        429 => return Err(MailError::RateLimited),
        _ => return Err(MailError::InvalidResponse),
    }
    if response.content_length().is_some_and(|n| n > limit as u64) {
        return Err(MailError::TooLarge);
    }
    let mut bytes = Zeroizing::new(Vec::new());
    response
        .take((limit + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| MailError::Network)?;
    if bytes.len() > limit {
        return Err(MailError::TooLarge);
    }
    Ok(bytes)
}
fn response_json(
    response: reqwest::blocking::Response,
    limit: usize,
) -> Result<serde_json::Value, MailError> {
    serde_json::from_slice(&response_bytes(response, limit)?)
        .map_err(|_| MailError::InvalidResponse)
}
#[derive(Deserialize, Zeroize)]
struct TokenResponse {
    access_token: String,
    refresh_token: Option<String>,
    expires_in: u64,
    token_type: String,
    scope: Option<String>,
}
impl Drop for TokenResponse {
    fn drop(&mut self) {
        self.zeroize();
    }
}
fn parse_tokens(
    response: reqwest::blocking::Response,
    old_refresh: Option<&str>,
) -> Result<TokenSet, MailError> {
    if response.status().as_u16() == 400 {
        return Err(MailError::Unauthorized);
    }
    let mut payload: TokenResponse = serde_json::from_slice(&response_bytes(response, 65536)?)
        .map_err(|_| MailError::InvalidResponse)?;
    if !valid_secret(&payload.access_token)
        || !payload.token_type.eq_ignore_ascii_case("Bearer")
        || payload.expires_in == 0
        || payload.expires_in > 366 * 24 * 3600
        || payload
            .refresh_token
            .as_ref()
            .is_some_and(|s| !valid_secret(s))
    {
        return Err(MailError::InvalidResponse);
    }
    let expires_utc_ms = utc_ms()
        .checked_add(
            payload
                .expires_in
                .checked_mul(1000)
                .ok_or(MailError::InvalidResponse)?,
        )
        .ok_or(MailError::InvalidResponse)?;
    Ok(TokenSet {
        access: Zeroizing::new(std::mem::take(&mut payload.access_token)),
        refresh: payload
            .refresh_token
            .take()
            .or_else(|| old_refresh.map(str::to_owned))
            .map(Zeroizing::new),
        expires_utc_ms,
        scopes: payload
            .scope
            .take()
            .unwrap_or_default()
            .split_whitespace()
            .map(str::to_owned)
            .collect(),
    })
}
fn account_identity(
    http: &Client,
    endpoints: &Endpoints,
    provider: Provider,
    access: &str,
) -> Result<(String, String), MailError> {
    let path = if provider == Provider::Gmail {
        "/gmail/v1/users/me/profile"
    } else {
        "/v1.0/me?$select=id,mail,userPrincipalName"
    };
    let value = response_json(
        http.get(format!("{}{path}", endpoints.api))
            .bearer_auth(access)
            .send()
            .map_err(|_| MailError::Network)?,
        65536,
    )?;
    let address = if provider == Provider::Gmail {
        value["emailAddress"].as_str()
    } else {
        value["mail"]
            .as_str()
            .or_else(|| value["userPrincipalName"].as_str())
    }
    .ok_or(MailError::InvalidResponse)?;
    let address = canonical_address(address)?;
    let id = if provider == Provider::Gmail {
        format!("gmail:{address}")
    } else {
        format!(
            "outlook:{}",
            value["id"]
                .as_str()
                .filter(|s| !s.is_empty() && s.len() <= 512)
                .ok_or(MailError::InvalidResponse)?
        )
    };
    Ok((id, address))
}

#[derive(Clone)]
pub struct MailFilter {
    pub since_utc_ms: u64,
    pub sender: Option<String>,
    pub recipient: Option<String>,
    pub text: Option<String>,
    pub limit: usize,
}
impl Default for MailFilter {
    fn default() -> Self {
        Self {
            since_utc_ms: 0,
            sender: None,
            recipient: None,
            text: None,
            limit: 25,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SenderAuthentication {
    Unverified,
}
#[derive(Clone)]
pub struct MailSummary {
    pub id: String,
    pub account_id: String,
    pub from: Vec<String>,
    pub to: Vec<String>,
    pub received_utc_ms: u64,
    pub subject: String,
    pub sender_auth: SenderAuthentication,
}
pub struct MailMessage {
    pub summary: MailSummary,
    text: Zeroizing<String>,
    links: Vec<Zeroizing<String>>,
}
impl MailMessage {
    pub fn text(&self) -> &str {
        &self.text
    }
    pub fn links(&self) -> impl Iterator<Item = &str> {
        self.links.iter().map(|s| s.as_str())
    }
    pub fn from_rfc822(
        id: &str,
        account_id: &str,
        received_utc_ms: u64,
        raw: &[u8],
    ) -> Result<Self, MailError> {
        if raw.len() > MAX_MAIL_BYTES {
            return Err(MailError::TooLarge);
        }
        if !valid_id(id) || !valid_id(account_id) {
            return Err(MailError::InvalidResponse);
        }
        let parsed = mail_parser::MessageParser::new()
            .max_depth(8)
            .max_parts(128)
            .max_encoded_nesting(2)
            .parse(raw)
            .ok_or(MailError::InvalidResponse)?;
        if parsed.parts().any(|part| !part.flags().is_empty()) || parsed.header_count() > 512 {
            return Err(MailError::InvalidResponse);
        }
        for name in ["from", "to", "cc"] {
            if parsed
                .headers()
                .iter()
                .filter(|header| header.raw_name().eq_ignore_ascii_case(name))
                .count()
                > 1
            {
                return Err(MailError::InvalidResponse);
            }
        }
        let addresses =
            |list: Option<mail_parser::AddressList<'_>>| -> Result<Vec<String>, MailError> {
                list.map(|l| {
                    l.mailboxes()
                        .map(|a| canonical_address(a.address().ok_or(MailError::InvalidResponse)?))
                        .collect()
                })
                .unwrap_or_else(|| Ok(Vec::new()))
            };
        let from = addresses(parsed.from())?;
        let mut to = addresses(parsed.to())?;
        to.extend(addresses(parsed.cc())?);
        if from.is_empty() || from.len() > 16 || to.len() > 128 {
            return Err(MailError::InvalidResponse);
        }
        let summary = MailSummary {
            id: id.into(),
            account_id: account_id.into(),
            from,
            to,
            received_utc_ms,
            subject: parsed
                .subject()
                .unwrap_or_default()
                .chars()
                .take(1024)
                .collect(),
            sender_auth: SenderAuthentication::Unverified,
        };
        let mut text = Zeroizing::new(String::new());
        let mut links = Vec::new();
        for part in parsed.text_body() {
            let (decoded, problems) = part.text_checked().ok_or(MailError::InvalidResponse)?;
            if !problems.is_empty() {
                return Err(MailError::InvalidResponse);
            }
            let decoded = Zeroizing::new(decoded.into_owned());
            append_text(&mut text, &decoded)?;
        }
        for part in parsed.html_body() {
            let (decoded, problems) = part.text_checked().ok_or(MailError::InvalidResponse)?;
            if !problems.is_empty() {
                return Err(MailError::InvalidResponse);
            }
            let decoded = Zeroizing::new(decoded.into_owned());
            let fragment = scraper::Html::parse_fragment(&decoded);
            let selector =
                scraper::Selector::parse("a[href]").map_err(|_| MailError::InvalidResponse)?;
            for anchor in fragment.select(&selector).take(129) {
                if links.len() >= 128 {
                    return Err(MailError::TooLarge);
                }
                if let Some(href) = anchor.value().attr("href") {
                    if href.len() > 8192 {
                        return Err(MailError::TooLarge);
                    }
                    links.push(Zeroizing::new(href.to_string()));
                }
            }
            let plain = Zeroizing::new(mail_parser::html_to_text(&decoded));
            append_text(&mut text, &plain)?;
        }
        Ok(Self {
            summary,
            text,
            links,
        })
    }
}
fn append_text(output: &mut String, value: &str) -> Result<(), MailError> {
    if output.len().saturating_add(value.len()).saturating_add(1) > MAX_MAIL_BYTES {
        return Err(MailError::TooLarge);
    }
    if !output.is_empty() {
        output.push('\n');
    }
    output.push_str(value);
    Ok(())
}
fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 512 && !id.chars().any(char::is_control)
}
pub(crate) fn canonical_address(address: &str) -> Result<String, MailError> {
    if address.len() > 320 || address.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(MailError::InvalidResponse);
    }
    let (local, domain) = address.rsplit_once('@').ok_or(MailError::InvalidResponse)?;
    if local.is_empty()
        || local.contains('@')
        || domain.is_empty()
        || domain.contains(['/', ':', '\\', '<', '>'])
    {
        return Err(MailError::InvalidResponse);
    }
    let host = url::Host::parse(domain).map_err(|_| MailError::InvalidResponse)?;
    match host {
        url::Host::Domain(domain) => Ok(format!("{local}@{domain}")),
        _ => Err(MailError::InvalidResponse),
    }
}
fn filter_matches(summary: &MailSummary, filter: &MailFilter) -> Result<bool, MailError> {
    if filter.limit == 0
        || filter.limit > MAX_ITEMS
        || filter.text.as_ref().is_some_and(|t| t.len() > 512)
    {
        return Err(MailError::InvalidConfiguration);
    }
    if summary.received_utc_ms < filter.since_utc_ms {
        return Ok(false);
    }
    if let Some(sender) = &filter.sender {
        let address = canonical_address(sender)?;
        if !summary.from.contains(&address) {
            return Ok(false);
        }
    }
    if let Some(recipient) = &filter.recipient {
        let address = canonical_address(recipient)?;
        if !summary.to.contains(&address) {
            return Ok(false);
        }
    }
    if let Some(text) = &filter.text {
        let text = text.to_lowercase();
        if !summary.subject.to_lowercase().contains(&text)
            && !summary
                .from
                .iter()
                .any(|a| a.to_lowercase().contains(&text))
        {
            return Ok(false);
        }
    }
    Ok(true)
}

pub struct MailClient {
    account: MailAccount,
    tokens: Option<TokenSet>,
    http: Client,
    endpoints: Endpoints,
}
impl MailClient {
    pub fn new(account: MailAccount, tokens: TokenSet) -> Result<Self, MailError> {
        if !valid_id(&account.id)
            || canonical_address(&account.address).is_err()
            || account.client_id.is_empty()
            || account.client_id.len() > 512
        {
            return Err(MailError::InvalidConfiguration);
        }
        let endpoints = Endpoints::for_config(account.provider, account.tenant.as_deref())?;
        Ok(Self {
            account,
            tokens: Some(tokens),
            http: http_client()?,
            endpoints,
        })
    }
    pub fn account(&self) -> &MailAccount {
        &self.account
    }
    fn ensure_access(&mut self) -> Result<(), MailError> {
        let tokens = self.tokens.as_ref().ok_or(MailError::Disconnected)?;
        if tokens.expires_utc_ms > utc_ms().saturating_add(30000) {
            return Ok(());
        }
        let refresh = tokens.refresh.as_ref().ok_or(MailError::Unauthorized)?;
        let response = self
            .http
            .post(&self.endpoints.token)
            .form(&[
                ("grant_type", "refresh_token"),
                ("client_id", self.account.client_id.as_str()),
                ("refresh_token", refresh.as_str()),
            ])
            .send()
            .map_err(|_| MailError::Network)?;
        let replacement = parse_tokens(response, Some(refresh))?;
        self.tokens = Some(replacement);
        Ok(())
    }
    fn get(&mut self, url: Url) -> Result<serde_json::Value, MailError> {
        let base = Url::parse(&self.endpoints.api).map_err(|_| MailError::InvalidConfiguration)?;
        if url.origin() != base.origin() || !url.username().is_empty() || url.password().is_some() {
            return Err(MailError::InvalidResponse);
        }
        self.ensure_access()?;
        let token = &self.tokens.as_ref().ok_or(MailError::Disconnected)?.access;
        response_json(
            self.http
                .get(url)
                .bearer_auth(token.as_str())
                .header("Prefer", "outlook.body-content-type=\"text\"")
                .send()
                .map_err(|_| MailError::Network)?,
            MAX_HTTP_BYTES,
        )
    }
    pub fn list(&mut self, filter: &MailFilter) -> Result<Vec<MailSummary>, MailError> {
        if filter.limit == 0
            || filter.limit > MAX_ITEMS
            || filter.text.as_ref().is_some_and(|t| t.len() > 512)
        {
            return Err(MailError::InvalidConfiguration);
        }
        if let Some(s) = &filter.sender {
            canonical_address(s)?;
        }
        if let Some(s) = &filter.recipient {
            canonical_address(s)?;
        }
        let started = Instant::now();
        let mut summaries = Vec::new();
        let mut pages = 0;
        let path = if self.account.provider == Provider::Gmail {
            "/gmail/v1/users/me/messages"
        } else {
            "/v1.0/me/mailFolders/inbox/messages"
        };
        let mut next = Some(
            Url::parse(&format!("{}{path}", self.endpoints.api))
                .map_err(|_| MailError::InvalidConfiguration)?,
        );
        {
            let url = next.as_mut().ok_or(MailError::InvalidConfiguration)?;
            if self.account.provider == Provider::Gmail {
                let query = format!("after:{}", filter.since_utc_ms / 1000);
                url.query_pairs_mut()
                    .append_pair("maxResults", &filter.limit.to_string())
                    .append_pair("labelIds", "INBOX")
                    .append_pair("q", &query);
            } else {
                let date = chrono::DateTime::from_timestamp_millis(
                    i64::try_from(filter.since_utc_ms)
                        .map_err(|_| MailError::InvalidConfiguration)?,
                )
                .ok_or(MailError::InvalidConfiguration)?
                .to_rfc3339();
                url.query_pairs_mut()
                    .append_pair("$top", &filter.limit.to_string())
                    .append_pair("$filter", &format!("receivedDateTime ge {date}"))
                    .append_pair("$orderby", "receivedDateTime desc")
                    .append_pair(
                        "$select",
                        "id,receivedDateTime,from,sender,toRecipients,ccRecipients,subject",
                    );
            }
        }
        while let Some(url) = next.take() {
            if pages >= 3 || started.elapsed() > Duration::from_secs(90) {
                break;
            }
            pages += 1;
            let value = self.get(url.clone())?;
            if self.account.provider == Provider::Gmail {
                if let Some(items) = value.get("messages").and_then(|v| v.as_array()) {
                    if items.len() > MAX_ITEMS {
                        return Err(MailError::TooLarge);
                    }
                    for item in items {
                        if started.elapsed() > Duration::from_secs(90) {
                            return Err(MailError::Timeout);
                        }
                        let id = item["id"].as_str().ok_or(MailError::InvalidResponse)?;
                        let mail = self.read(id)?;
                        if filter_matches(&mail.summary, filter)? {
                            summaries.push(mail.summary);
                        }
                        if summaries.len() >= filter.limit {
                            break;
                        }
                    }
                }
                if let Some(page) = value.get("nextPageToken").and_then(|v| v.as_str()) {
                    if page.len() > 4096 {
                        return Err(MailError::TooLarge);
                    }
                    let mut page_url = url;
                    let mut pairs: Vec<(String, String)> = page_url
                        .query_pairs()
                        .filter(|(k, _)| k != "pageToken")
                        .map(|(k, v)| (k.into_owned(), v.into_owned()))
                        .collect();
                    pairs.push(("pageToken".into(), page.into()));
                    page_url.set_query(None);
                    page_url.query_pairs_mut().extend_pairs(pairs);
                    next = Some(page_url);
                }
            } else {
                let items = value["value"]
                    .as_array()
                    .ok_or(MailError::InvalidResponse)?;
                if items.len() > MAX_ITEMS {
                    return Err(MailError::TooLarge);
                }
                for item in items {
                    let summary = graph_summary(item, &self.account.id)?;
                    if filter_matches(&summary, filter)? {
                        summaries.push(summary);
                    }
                    if summaries.len() >= filter.limit {
                        break;
                    }
                }
                if let Some(link) = value.get("@odata.nextLink").and_then(|v| v.as_str()) {
                    next = Some(Url::parse(link).map_err(|_| MailError::InvalidResponse)?);
                }
            }
            if summaries.len() >= filter.limit {
                break;
            }
        }
        Ok(summaries)
    }
    pub fn read(&mut self, id: &str) -> Result<MailMessage, MailError> {
        if !valid_id(id) {
            return Err(MailError::InvalidConfiguration);
        }
        let mut url =
            Url::parse(&self.endpoints.api).map_err(|_| MailError::InvalidConfiguration)?;
        {
            let mut path = url
                .path_segments_mut()
                .map_err(|_| MailError::InvalidConfiguration)?;
            if self.account.provider == Provider::Gmail {
                path.extend(["gmail", "v1", "users", "me", "messages", id]);
            } else {
                path.extend(["v1.0", "me", "messages", id]);
            }
        }
        if self.account.provider == Provider::Gmail {
            url.query_pairs_mut().append_pair("format", "raw");
            let mut value = self.get(url)?;
            let received = value["internalDate"]
                .as_str()
                .and_then(|s| s.parse().ok())
                .ok_or(MailError::InvalidResponse)?;
            let encoded = match value["raw"].take() {
                serde_json::Value::String(encoded) => Zeroizing::new(encoded),
                _ => return Err(MailError::InvalidResponse),
            };
            if encoded.len() > MAX_HTTP_BYTES {
                return Err(MailError::TooLarge);
            }
            let raw = Zeroizing::new(
                URL_SAFE_NO_PAD
                    .decode(encoded.trim_end_matches('='))
                    .map_err(|_| MailError::InvalidResponse)?,
            );
            MailMessage::from_rfc822(id, &self.account.id, received, &raw)
        } else {
            url.query_pairs_mut().append_pair("$select","id,receivedDateTime,from,sender,toRecipients,ccRecipients,subject,body,internetMessageHeaders");
            let mut value = self.get(url)?;
            let summary = graph_summary(&value, &self.account.id)?;
            let content = match value["body"]["content"].take() {
                serde_json::Value::String(content) => Zeroizing::new(content),
                _ => return Err(MailError::InvalidResponse),
            };
            if content.len() > MAX_MAIL_BYTES {
                return Err(MailError::TooLarge);
            }
            let mut links = Vec::new();
            let text = if value["body"]["contentType"]
                .as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case("html"))
            {
                let fragment = scraper::Html::parse_fragment(&content);
                let selector =
                    scraper::Selector::parse("a[href]").map_err(|_| MailError::InvalidResponse)?;
                for anchor in fragment.select(&selector).take(129) {
                    if links.len() >= 128 {
                        return Err(MailError::TooLarge);
                    }
                    let href = anchor
                        .value()
                        .attr("href")
                        .ok_or(MailError::InvalidResponse)?;
                    if href.len() > 8192 {
                        return Err(MailError::TooLarge);
                    }
                    links.push(Zeroizing::new(href.to_string()));
                }
                mail_parser::html_to_text(&content)
            } else {
                content.to_string()
            };
            Ok(MailMessage {
                summary,
                text: Zeroizing::new(text),
                links,
            })
        }
    }
    pub fn export_tokens(&self) -> Result<Zeroizing<Vec<u8>>, MailError> {
        self.tokens
            .as_ref()
            .ok_or(MailError::Disconnected)?
            .export_for_vault()
    }
    pub fn disconnect(mut self, revoke: bool) -> Result<(), MailError> {
        let tokens = self.tokens.take().ok_or(MailError::Disconnected)?;
        if revoke {
            if self.account.provider != Provider::Gmail {
                return Err(MailError::Unsupported);
            }
            let response = self
                .http
                .post("https://oauth2.googleapis.com/revoke")
                .form(&[(
                    "token",
                    tokens
                        .refresh
                        .as_ref()
                        .map_or(tokens.access.as_str(), |t| t.as_str()),
                )])
                .send()
                .map_err(|_| MailError::Network)?;
            response_bytes(response, 8192)?;
        }
        Ok(())
    }
}
fn graph_summary(value: &serde_json::Value, account_id: &str) -> Result<MailSummary, MailError> {
    let addresses = |key: &str| -> Result<Vec<String>, MailError> {
        let Some(items) = value.get(key).and_then(|v| v.as_array()) else {
            return Ok(Vec::new());
        };
        if items.len() > 128 {
            return Err(MailError::TooLarge);
        }
        items
            .iter()
            .map(|item| {
                canonical_address(
                    item["emailAddress"]["address"]
                        .as_str()
                        .ok_or(MailError::InvalidResponse)?,
                )
            })
            .collect()
    };
    let id = value["id"]
        .as_str()
        .filter(|id| valid_id(id))
        .ok_or(MailError::InvalidResponse)?;
    let received = chrono::DateTime::parse_from_rfc3339(
        value["receivedDateTime"]
            .as_str()
            .ok_or(MailError::InvalidResponse)?,
    )
    .map_err(|_| MailError::InvalidResponse)?
    .timestamp_millis();
    let from = canonical_address(
        value["from"]["emailAddress"]["address"]
            .as_str()
            .ok_or(MailError::InvalidResponse)?,
    )?;
    let mut to = addresses("toRecipients")?;
    to.extend(addresses("ccRecipients")?);
    Ok(MailSummary {
        id: id.into(),
        account_id: account_id.into(),
        from: vec![from],
        to,
        received_utc_ms: u64::try_from(received).map_err(|_| MailError::InvalidResponse)?,
        subject: value["subject"]
            .as_str()
            .unwrap_or_default()
            .chars()
            .take(1024)
            .collect(),
        sender_auth: SenderAuthentication::Unverified,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    pub(super) fn token() -> TokenSet {
        TokenSet {
            access: Zeroizing::new("secret-access".into()),
            refresh: Some(Zeroizing::new("secret-refresh".into())),
            expires_utc_ms: u64::MAX,
            scopes: vec![],
        }
    }
    fn account(provider: Provider) -> MailAccount {
        MailAccount {
            id: "account-1".into(),
            provider,
            address: "owner@example.com".into(),
            client_id: "desktop-client".into(),
            tenant: None,
        }
    }
    pub(super) fn server(
        responses: Vec<serde_json::Value>,
    ) -> (String, thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let handle = thread::spawn(move || {
            let mut requests = Vec::new();
            for response in responses {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut bytes = Vec::new();
                let mut chunk = [0; 4096];
                let header_end;
                loop {
                    let n = stream.read(&mut chunk).unwrap();
                    assert!(n > 0);
                    bytes.extend_from_slice(&chunk[..n]);
                    if let Some(end) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                        header_end = end + 4;
                        break;
                    }
                }
                let headers = String::from_utf8_lossy(&bytes[..header_end]);
                let length = headers
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .and_then(|x| x.trim().parse::<usize>().ok())
                    })
                    .unwrap_or(0);
                while bytes.len() < header_end + length {
                    let n = stream.read(&mut chunk).unwrap();
                    if n == 0 {
                        break;
                    }
                    bytes.extend_from_slice(&chunk[..n]);
                }
                requests.push(String::from_utf8(bytes).unwrap());
                let body = response.to_string();
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
            }
            requests
        });
        (base, handle)
    }
    pub(super) fn fixture_client(
        provider: Provider,
        base: String,
        token_set: TokenSet,
    ) -> MailClient {
        MailClient {
            account: account(provider),
            tokens: Some(token_set),
            http: Client::builder()
                .no_proxy()
                .redirect(Policy::none())
                .build()
                .unwrap(),
            endpoints: Endpoints {
                auth: base.clone(),
                token: format!("{base}/token"),
                api: base,
            },
        }
    }
    #[test]
    fn token_round_trip_stays_in_explicit_vault_payload() {
        let payload = token().export_for_vault().unwrap();
        let restored = TokenSet::import_from_vault(&payload).unwrap();
        assert_eq!(restored.access.as_str(), "secret-access");
        assert_eq!(
            restored.refresh.as_deref().map(|s| s.as_str()),
            Some("secret-refresh")
        );
        assert!(TokenSet::import_from_vault(br#"{"access_token":""}"#).is_err());
    }
    #[test]
    fn oauth_requests_pkce_and_a_bound_loopback_redirect() {
        let pending = OAuthPending::begin(OAuthConfig {
            provider: Provider::Gmail,
            client_id: "desktop-client".into(),
            tenant: None,
        })
        .unwrap();
        let auth = Url::parse(pending.authorization_url()).unwrap();
        let params: std::collections::BTreeMap<_, _> = auth.query_pairs().collect();
        assert_eq!(
            params.get("code_challenge_method").map(|s| s.as_ref()),
            Some("S256")
        );
        assert!(params.get("state").unwrap().len() >= 32);
        let redirect = Url::parse(params.get("redirect_uri").unwrap()).unwrap();
        assert_eq!(redirect.host_str(), Some("127.0.0.1"));
        assert!(TcpStream::connect(("127.0.0.1", redirect.port().unwrap())).is_ok());
    }
    #[test]
    fn rfc822_parser_uses_real_mailboxes_and_decodes_body() {
        let mail = MailMessage::from_rfc822("m1", "account-1", 1000, b"From: Display <sender@example.com>\r\nTo: Owner <owner@example.com>\r\nSubject: Verify\r\nContent-Transfer-Encoding: base64\r\n\r\nQ29kZSAxMjM0NTY=\r\n").unwrap();
        assert_eq!(mail.summary.from, ["sender@example.com"]);
        assert_eq!(mail.summary.to, ["owner@example.com"]);
        assert!(mail.text().contains("123456"));
        assert_eq!(mail.summary.sender_auth, SenderAuthentication::Unverified);
    }
    #[test]
    fn gmail_reads_and_filters_actual_mock_http_response() {
        let raw = URL_SAFE_NO_PAD.encode(b"From: sender@example.com\r\nTo: owner@example.com\r\nSubject: Verify account\r\n\r\nCode 123456\r\n");
        let (base, handle) = server(vec![
            serde_json::json!({"messages":[{"id":"m1"}]}),
            serde_json::json!({"id":"m1","internalDate":"1000","raw":raw}),
        ]);
        let mut client = fixture_client(Provider::Gmail, base, token());
        let messages = client
            .list(&MailFilter {
                since_utc_ms: 500,
                sender: Some("sender@example.com".into()),
                ..MailFilter::default()
            })
            .unwrap();
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].subject, "Verify account");
        let requests = handle.join().unwrap();
        assert!(requests[0].starts_with("GET /gmail/v1/users/me/messages?"));
        assert!(requests[1].contains("format=raw"));
        assert!(requests.iter().all(|r| {
            r.to_ascii_lowercase()
                .contains("authorization: bearer secret-access")
        }));
    }
    #[test]
    fn refresh_uses_returned_replacement_and_never_exposes_provider_error() {
        let (base, handle) = server(vec![
            serde_json::json!({"access_token":"new-access","refresh_token":"new-refresh","expires_in":3600,"token_type":"Bearer"}),
            serde_json::json!({"messages":[]}),
        ]);
        let mut expired = token();
        expired.expires_utc_ms = 0;
        let mut client = fixture_client(Provider::Gmail, base, expired);
        assert!(client.list(&MailFilter::default()).unwrap().is_empty());
        let restored = TokenSet::import_from_vault(&client.export_tokens().unwrap()).unwrap();
        assert_eq!(
            restored.refresh.as_deref().map(|s| s.as_str()),
            Some("new-refresh")
        );
        let requests = handle.join().unwrap();
        assert!(requests[0].starts_with("POST /token "));
        assert!(requests[0].contains("grant_type=refresh_token"));
        assert!(
            requests[1]
                .to_ascii_lowercase()
                .contains("authorization: bearer new-access")
        );
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImapConfig {
    pub host: String,
    pub port: u16,
    pub mailbox: String,
    pub account_id: String,
    pub address: String,
}
pub enum ImapCredential {
    AppPassword(Zeroizing<String>),
    OAuthBearer(Zeroizing<String>),
}
pub struct ImapClient {
    config: ImapConfig,
    session: Option<imap::Session<ImapBudgetStream<native_tls::TlsStream<TcpStream>>>>,
    uid_validity: u32,
}
struct ImapBudgetStream<T> {
    inner: T,
    remaining: usize,
}
impl<T: Read> Read for ImapBudgetStream<T> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        if self.remaining == 0 {
            return Err(std::io::Error::other("IMAP byte budget exhausted"));
        }
        let limit = buffer.len().min(self.remaining);
        let n = self.inner.read(&mut buffer[..limit])?;
        self.remaining -= n;
        Ok(n)
    }
}
impl<T: Write> Write for ImapBudgetStream<T> {
    fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
        self.inner.write(buffer)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}
struct ImapOAuth<'a> {
    address: &'a str,
    token: &'a str,
}
struct OAuthResponse(Zeroizing<Vec<u8>>);
impl AsRef<[u8]> for OAuthResponse {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}
impl imap::Authenticator for ImapOAuth<'_> {
    type Response = OAuthResponse;
    fn process(&self, challenge: &[u8]) -> Self::Response {
        if challenge.is_empty() {
            OAuthResponse(Zeroizing::new(
                format!(
                    "user={}\x01auth=Bearer {}\x01\x01",
                    self.address, self.token
                )
                .into_bytes(),
            ))
        } else {
            OAuthResponse(Zeroizing::new(Vec::new()))
        }
    }
}
impl ImapClient {
    /// The caller must obtain native approval for this exact host, account and mailbox first.
    pub fn connect(config: ImapConfig, credential: ImapCredential) -> Result<Self, MailError> {
        use std::net::ToSocketAddrs;
        if config.port == 0
            || !valid_id(&config.account_id)
            || canonical_address(&config.address).is_err()
            || config.host.len() > 253
            || config.host.contains(['/', ':', '\\'])
            || config
                .host
                .chars()
                .any(|c| c.is_control() || c.is_whitespace())
            || url::Host::parse(&config.host).is_err()
            || config.mailbox.is_empty()
            || config.mailbox.len() > 256
            || config.mailbox.chars().any(char::is_control)
        {
            return Err(MailError::InvalidConfiguration);
        }
        let secret = match &credential {
            ImapCredential::AppPassword(secret) | ImapCredential::OAuthBearer(secret) => secret,
        };
        if !valid_secret(secret) {
            return Err(MailError::InvalidConfiguration);
        }
        let addresses: Vec<_> = (config.host.as_str(), config.port)
            .to_socket_addrs()
            .map_err(|_| MailError::Network)?
            .take(4)
            .collect();
        let mut connected = None;
        for address in addresses {
            if let Ok(socket) = TcpStream::connect_timeout(&address, Duration::from_secs(10)) {
                connected = Some(socket);
                break;
            }
        }
        let socket = connected.ok_or(MailError::Network)?;
        socket
            .set_read_timeout(Some(OPERATION_TIMEOUT))
            .map_err(|_| MailError::Network)?;
        socket
            .set_write_timeout(Some(OPERATION_TIMEOUT))
            .map_err(|_| MailError::Network)?;
        let connector = native_tls::TlsConnector::builder()
            .min_protocol_version(Some(native_tls::Protocol::Tlsv12))
            .build()
            .map_err(|_| MailError::Network)?;
        let tls = connector
            .connect(&config.host, socket)
            .map_err(|_| MailError::Network)?;
        // shortcut: a connection reads at most 16 MiB, reconnect for larger inbox batches.
        let mut client = imap::Client::new(ImapBudgetStream {
            inner: tls,
            remaining: 16 * 1024 * 1024,
        });
        client
            .read_greeting()
            .map_err(|_| MailError::InvalidResponse)?;
        let mut session = match &credential {
            ImapCredential::AppPassword(password) => {
                client.login(&config.address, password.as_str())
            }
            ImapCredential::OAuthBearer(token) => client.authenticate(
                "XOAUTH2",
                &ImapOAuth {
                    address: &config.address,
                    token,
                },
            ),
        }
        .map_err(|_| MailError::Unauthorized)?;
        let mailbox = session
            .examine(&config.mailbox)
            .map_err(|_| MailError::InvalidResponse)?;
        let uid_validity = mailbox
            .uid_validity
            .filter(|n| *n > 0)
            .ok_or(MailError::Unsupported)?;
        Ok(Self {
            config,
            session: Some(session),
            uid_validity,
        })
    }
    pub fn list(&mut self, filter: &MailFilter) -> Result<Vec<MailSummary>, MailError> {
        if filter.limit == 0 || filter.limit > MAX_ITEMS {
            return Err(MailError::InvalidConfiguration);
        }
        let session = self.session.as_mut().ok_or(MailError::Disconnected)?;
        let mailbox = session
            .examine(&self.config.mailbox)
            .map_err(|_| MailError::Network)?;
        if mailbox.uid_validity != Some(self.uid_validity) {
            return Err(MailError::MailboxChanged);
        }
        if mailbox.exists == 0 {
            return Ok(Vec::new());
        }
        let next = mailbox
            .uid_next
            .filter(|n| *n > 0)
            .ok_or(MailError::Unsupported)?;
        if next <= 1 {
            return Ok(Vec::new());
        }
        let upper = next - 1;
        let lower = upper.saturating_sub(9999).max(1);
        let date = chrono::DateTime::from_timestamp_millis(
            i64::try_from(filter.since_utc_ms).map_err(|_| MailError::InvalidConfiguration)?,
        )
        .ok_or(MailError::InvalidConfiguration)?
        .format("%d-%b-%Y");
        // shortcut: search the newest 10,000 UIDs, add explicit older-page navigation when needed.
        let mut ids: Vec<_> = session
            .uid_search(format!("UID {lower}:{upper} SINCE {date}"))
            .map_err(|_| MailError::Network)?
            .into_iter()
            .collect();
        if ids.len() > 10000 {
            return Err(MailError::TooLarge);
        }
        ids.sort_unstable_by(|a, b| b.cmp(a));
        let mut summaries = Vec::new();
        let started = Instant::now();
        for uid in ids.into_iter().take(150) {
            if started.elapsed() > Duration::from_secs(90) {
                return Err(MailError::Timeout);
            }
            let id = format!("{}:{uid}", self.uid_validity);
            let message = imap_read(session, &self.config, self.uid_validity, &id)?;
            if filter_matches(&message.summary, filter)? {
                summaries.push(message.summary);
            }
            if summaries.len() >= filter.limit {
                break;
            }
        }
        Ok(summaries)
    }
    pub fn read(&mut self, id: &str) -> Result<MailMessage, MailError> {
        imap_read(
            self.session.as_mut().ok_or(MailError::Disconnected)?,
            &self.config,
            self.uid_validity,
            id,
        )
    }
    pub fn disconnect(mut self) -> Result<(), MailError> {
        if let Some(mut session) = self.session.take() {
            session.logout().map_err(|_| MailError::Network)?;
        }
        Ok(())
    }
}
fn imap_read<T: Read + Write>(
    session: &mut imap::Session<T>,
    config: &ImapConfig,
    uid_validity: u32,
    id: &str,
) -> Result<MailMessage, MailError> {
    let (validity, uid) = id.split_once(':').ok_or(MailError::InvalidConfiguration)?;
    let validity = validity
        .parse::<u32>()
        .map_err(|_| MailError::InvalidConfiguration)?;
    let uid = uid
        .parse::<u32>()
        .map_err(|_| MailError::InvalidConfiguration)?;
    if validity != uid_validity || uid == 0 {
        return Err(MailError::MailboxChanged);
    }
    let mailbox = session
        .examine(&config.mailbox)
        .map_err(|_| MailError::Network)?;
    if mailbox.uid_validity != Some(uid_validity) {
        return Err(MailError::MailboxChanged);
    }
    let fetched = session
        .uid_fetch(
            uid.to_string(),
            format!(
                "(UID INTERNALDATE RFC822.SIZE BODY.PEEK[]<0.{}>)",
                MAX_MAIL_BYTES + 1
            ),
        )
        .map_err(|_| MailError::Network)?;
    if fetched.len() != 1 {
        return Err(MailError::InvalidResponse);
    }
    let item = fetched.iter().next().ok_or(MailError::InvalidResponse)?;
    if item.uid != Some(uid) {
        return Err(MailError::InvalidResponse);
    }
    let raw = item.body().ok_or(MailError::InvalidResponse)?;
    if raw.len() > MAX_MAIL_BYTES || item.size.is_some_and(|size| size as usize > MAX_MAIL_BYTES) {
        return Err(MailError::TooLarge);
    }
    if item.size != Some(raw.len() as u32) {
        return Err(MailError::InvalidResponse);
    }
    let received = u64::try_from(
        item.internal_date()
            .ok_or(MailError::InvalidResponse)?
            .timestamp_millis(),
    )
    .map_err(|_| MailError::InvalidResponse)?;
    let raw = Zeroizing::new(raw.to_vec());
    MailMessage::from_rfc822(
        &format!("{uid_validity}:{uid}"),
        &config.account_id,
        received,
        &raw,
    )
}
#[cfg(test)]
mod imap_tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader},
        thread,
    };
    fn config() -> ImapConfig {
        ImapConfig {
            host: "127.0.0.1".into(),
            port: 993,
            mailbox: "INBOX".into(),
            account_id: "imap-owner".into(),
            address: "owner@example.com".into(),
        }
    }
    #[test]
    fn imap_fetches_by_uid_without_marking_mail_read() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            write!(socket, "* OK test IMAP ready\r\n").unwrap();
            let mut reader = BufReader::new(socket.try_clone().unwrap());
            let mut requests = Vec::new();
            for _ in 0..3 {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let tag = line.split_whitespace().next().unwrap();
                if line.contains(" LOGIN ") {
                    write!(socket, "{tag} OK login\r\n").unwrap();
                } else if line.contains(" EXAMINE ") {
                    write!(socket,"* 1 EXISTS\r\n* OK [UIDVALIDITY 7] valid\r\n* OK [UIDNEXT 43] next\r\n{tag} OK [READ-ONLY] examined\r\n").unwrap();
                } else {
                    let raw=b"From: verify@example.com\r\nTo: owner@example.com\r\nSubject: Confirm\r\n\r\nCode 123456\r\n";
                    write!(socket,"* 1 FETCH (UID 42 INTERNALDATE \"01-Dec-2026 00:00:00 +0000\" RFC822.SIZE {} BODY[]<0> {{{}}}\r\n",raw.len(),raw.len()).unwrap();
                    socket.write_all(raw).unwrap();
                    write!(socket, ")\r\n{tag} OK fetched\r\n").unwrap();
                }
                requests.push(line);
            }
            requests
        });
        let mut client = imap::Client::new(TcpStream::connect(addr).unwrap());
        client.read_greeting().unwrap();
        let mut session = client
            .login("owner@example.com", "test-credential")
            .map_err(|e| e.0)
            .unwrap();
        let message = imap_read(&mut session, &config(), 7, "7:42").unwrap();
        assert!(message.text().contains("123456"));
        assert_eq!(message.summary.id, "7:42");
        let requests = server.join().unwrap();
        assert!(requests[1].contains(" EXAMINE "));
        assert!(requests[2].contains("UID FETCH 42"));
        assert!(requests[2].contains("BODY.PEEK[]<0.1048577>"));
        assert!(
            !requests
                .iter()
                .any(|r| r.contains("STORE") || r.contains("EXPUNGE"))
        );
    }
    #[test]
    fn imap_never_sends_credentials_to_a_plaintext_server() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            socket
                .write_all(b"* OK plaintext is forbidden\r\n")
                .unwrap();
            let mut bytes = [0; 4096];
            let n = socket.read(&mut bytes).unwrap_or(0);
            bytes[..n].to_vec()
        });
        let mut cfg = config();
        cfg.port = addr.port();
        assert_eq!(
            ImapClient::connect(
                cfg,
                ImapCredential::AppPassword(Zeroizing::new("do-not-send".into()))
            )
            .err(),
            Some(MailError::Network)
        );
        let bytes = server.join().unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("do-not-send"));
    }
}

#[cfg(test)]
mod security_tests {
    use super::*;
    #[test]
    fn callback_rejects_origin_confusion_duplicate_state_and_mismatch() {
        let redirect = Url::parse("http://127.0.0.1:4567/oauth/callback").unwrap();
        let state = CsrfToken::new("expected-state".into());
        for target in [
            "/oauth/callback?code=test&state=wrong",
            "/oauth/callback?code=test&state=expected-state&state=expected-state",
            "/\\evil.test/oauth/callback?code=test&state=expected-state",
        ] {
            let request = format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1:4567\r\n\r\n");
            assert!(matches!(
                parse_callback(&request, &redirect, &state),
                Err(MailError::InvalidCallback)
            ));
        }
    }
    #[test]
    fn duplicate_from_headers_cannot_look_like_one_trusted_sender() {
        assert!(MailMessage::from_rfc822("m1","a1",1000,b"From: verify@example.com\r\nFrom: attacker@evil.test\r\nTo: owner@example.com\r\n\r\nCode 123456\r\n").is_err());
    }
    #[test]
    fn graph_next_link_cannot_receive_a_bearer_token_on_another_origin() {
        let (base, server) = super::tests::server(vec![
            serde_json::json!({"value":[],"@odata.nextLink":"http://127.0.0.1:1/steal"}),
        ]);
        let mut client =
            super::tests::fixture_client(Provider::Outlook, base, super::tests::token());
        assert_eq!(
            client.list(&MailFilter::default()).err(),
            Some(MailError::InvalidResponse)
        );
        assert_eq!(server.join().unwrap().len(), 1);
    }
}
