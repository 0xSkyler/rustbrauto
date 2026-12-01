//! Optional local planning only; returned workflows still require native approval.
use crate::workflow::{Action, Limits, ValidatedWorkflow, ValueSource, Workflow, parse_workflow};
use reqwest::{blocking::Client, redirect::Policy};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    io::Read,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use url::Url;
use zeroize::Zeroizing;

pub struct OllamaConfig {
    pub endpoint: String,
    pub model: String,
    pub local_only_confirmed: bool,
}
impl Default for OllamaConfig {
    fn default() -> Self {
        Self {
            endpoint: "http://127.0.0.1:11434".into(),
            model: String::new(),
            local_only_confirmed: false,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AiError {
    #[error("Confirm local-only Ollama operation and choose a local model")]
    InvalidConfiguration,
    #[error("Planning cancelled")]
    Cancelled,
    #[error("Local model is unavailable")]
    Unavailable,
    #[error("Local model response exceeds the limit")]
    TooLarge,
    #[error("Model returned an invalid workflow proposal")]
    InvalidProposal,
    #[error("Cloud or remote Ollama models are not permitted")]
    RemoteModel,
}
/// Pass only a user-approved nonsensitive task description. This API accepts no page or mail data.
pub fn plan(
    config: &OllamaConfig,
    user_approved_nonsensitive_intent: &str,
    allowed_origins: &[String],
    cancel: &AtomicBool,
) -> Result<Workflow, AiError> {
    if !config.local_only_confirmed
        || config.model.is_empty()
        || config.model.len() > 128
        || !config
            .model
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
        || config.model.to_ascii_lowercase().contains("cloud")
    {
        return Err(AiError::InvalidConfiguration);
    }
    let endpoint = Url::parse(&config.endpoint).map_err(|_| AiError::InvalidConfiguration)?;
    let local = endpoint
        .host_str()
        .and_then(|h| h.trim_matches(['[', ']']).parse::<std::net::IpAddr>().ok())
        .is_some_and(|ip| ip.is_loopback());
    if endpoint.scheme() != "http"
        || !local
        || !endpoint.username().is_empty()
        || endpoint.password().is_some()
        || endpoint.path() != "/"
        || endpoint.query().is_some()
        || endpoint.fragment().is_some()
    {
        return Err(AiError::InvalidConfiguration);
    }
    if user_approved_nonsensitive_intent.trim().is_empty()
        || user_approved_nonsensitive_intent.len() > 4096
        || allowed_origins.len() > 32
    {
        return Err(AiError::InvalidConfiguration);
    }
    let mut origins = BTreeSet::new();
    for value in allowed_origins {
        let url = crate::workflow::safe_url(value).map_err(|_| AiError::InvalidConfiguration)?;
        if url.path() != "/" || url.query().is_some() || url.fragment().is_some() {
            return Err(AiError::InvalidConfiguration);
        }
        origins.insert(url.origin().ascii_serialization());
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(AiError::Cancelled);
    }
    let client = Client::builder()
        .no_proxy()
        .redirect(Policy::none())
        .connect_timeout(Duration::from_secs(3))
        .timeout(Duration::from_secs(60))
        .build()
        .map_err(|_| AiError::Unavailable)?;
    let show = post_json(
        &client,
        endpoint
            .join("api/show")
            .map_err(|_| AiError::InvalidConfiguration)?,
        &json!({"model":config.model}),
        256 * 1024,
    )?;
    if remote_model(&show) {
        return Err(AiError::RemoteModel);
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(AiError::Cancelled);
    }
    let system = "Create a declarative RustBrAuto workflow proposal using the provided JSON schema. Only the listed exact origins are permitted. Use manual inputs for form values; do not invent passwords, tokens, credentials, vault references, scripts, file access or permissions. The native user will review this proposal. Return JSON only.";
    let request = json!({"model":config.model,"messages":[{"role":"system","content":system},{"role":"user","content":format!("Authorized origins: {}\nTask: {}",serde_json::to_string(&origins).map_err(|_|AiError::InvalidConfiguration)?,user_approved_nonsensitive_intent)}],"format":workflow_schema(),"stream":false,"options":{"temperature":0,"num_predict":8192}});
    let mut response = post_json(
        &client,
        endpoint
            .join("api/chat")
            .map_err(|_| AiError::InvalidConfiguration)?,
        &request,
        256 * 1024,
    )?;
    if cancel.load(Ordering::Relaxed) {
        return Err(AiError::Cancelled);
    }
    if remote_model(&response) {
        return Err(AiError::RemoteModel);
    }
    if response.get("done").and_then(Value::as_bool) != Some(true) {
        return Err(AiError::InvalidProposal);
    }
    let content = match response["message"]["content"].take() {
        Value::String(content) => content,
        _ => return Err(AiError::InvalidProposal),
    };
    let content = Zeroizing::new(content);
    if content.len() > 65536 {
        return Err(AiError::TooLarge);
    }
    let mut workflow = parse_workflow(content.as_bytes(), &Limits::default())
        .map_err(|_| AiError::InvalidProposal)?;
    if !workflow.permissions.files.is_empty()
        || workflow.permissions.origins.iter().any(|o| {
            Url::parse(o)
                .ok()
                .is_none_or(|u| !origins.contains(&u.origin().ascii_serialization()))
        })
    {
        return Err(AiError::InvalidProposal);
    }
    for step in &mut workflow.steps {
        match &mut step.action {
            Action::Navigate { url } => {
                let parsed =
                    crate::workflow::safe_url(url).map_err(|_| AiError::InvalidProposal)?;
                if !origins.contains(&parsed.origin().ascii_serialization()) {
                    return Err(AiError::InvalidProposal);
                }
            }
            Action::Fill {
                value: ValueSource::Manual { sensitive, .. },
                ..
            } => *sensitive = true,
            Action::Click { .. }
            | Action::WaitElement { .. }
            | Action::AssertText { .. }
            | Action::Extract { .. }
            | Action::Pause { .. }
            | Action::Scroll { .. } => {}
            _ => return Err(AiError::InvalidProposal),
        }
    }
    ValidatedWorkflow::new(workflow)
        .map(|valid| valid.into_workflow())
        .map_err(|_| AiError::InvalidProposal)
}
fn remote_model(value: &Value) -> bool {
    ["remote_host", "remote_model"].iter().any(|key| {
        value
            .get(key)
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty())
    })
}
fn post_json(client: &Client, url: Url, body: &Value, limit: usize) -> Result<Value, AiError> {
    let response = client
        .post(url)
        .json(body)
        .send()
        .map_err(|_| AiError::Unavailable)?;
    if !response.status().is_success() {
        return Err(AiError::Unavailable);
    }
    if response.content_length().is_some_and(|n| n > limit as u64) {
        return Err(AiError::TooLarge);
    }
    let mut bytes = Zeroizing::new(Vec::new());
    response
        .take((limit + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| AiError::Unavailable)?;
    if bytes.len() > limit {
        return Err(AiError::TooLarge);
    }
    serde_json::from_slice(&bytes).map_err(|_| AiError::InvalidProposal)
}
fn workflow_schema() -> Value {
    let target = json!({"type":"object","additionalProperties":false,"properties":{"type":{"const":"css"},"selector":{"type":"string","maxLength":2048}},"required":["type","selector"]});
    let navigate = json!({"type":"object","additionalProperties":false,"properties":{"type":{"const":"navigate"},"url":{"type":"string","maxLength":8192}},"required":["type","url"]});
    let click = json!({"type":"object","additionalProperties":false,"properties":{"type":{"const":"click"},"target":target},"required":["type","target"]});
    let fill = json!({"type":"object","additionalProperties":false,"properties":{"type":{"const":"fill"},"target":target,"value":{"type":"object","additionalProperties":false,"properties":{"type":{"const":"manual"},"input_id":{"type":"string","maxLength":128},"sensitive":{"const":true}},"required":["type","input_id","sensitive"]}},"required":["type","target","value"]});
    let pause = json!({"type":"object","additionalProperties":false,"properties":{"type":{"const":"pause"},"reason":{"type":"string","maxLength":512}},"required":["type","reason"]});
    json!({"type":"object","additionalProperties":false,"properties":{"version":{"const":1},"id":{"type":"string","maxLength":128},"name":{"type":"string","maxLength":256},"permissions":{"type":"object","additionalProperties":false,"properties":{"origins":{"type":"array","items":{"type":"string"},"maxItems":32},"files":{"type":"array","maxItems":0}},"required":["origins","files"]},"steps":{"type":"array","maxItems":128,"items":{"type":"object","additionalProperties":false,"properties":{"id":{"type":"string","maxLength":128},"name":{"type":"string","maxLength":256},"action":{"oneOf":[navigate,click,fill,pause]},"timeout_ms":{"type":"integer","minimum":1,"maximum":120000},"on_error":{"type":"object","additionalProperties":false,"properties":{"type":{"const":"stop"}},"required":["type"]},"breakpoint":{"type":"boolean"},"position":{"type":"array","items":{"type":"number"},"minItems":2,"maxItems":2}},"required":["id","name","action","timeout_ms","on_error","breakpoint","position"]}}},"required":["version","id","name","permissions","steps"]})
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpListener,
        thread,
    };
    fn serve(responses: Vec<Value>) -> (String, thread::JoinHandle<Vec<Value>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let worker = thread::spawn(move || {
            let mut bodies = vec![];
            for response in responses {
                let (mut socket, _) = listener.accept().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut raw = Vec::new();
                let mut chunk = [0; 4096];
                let end;
                loop {
                    let n = socket.read(&mut chunk).unwrap();
                    assert!(n > 0);
                    raw.extend_from_slice(&chunk[..n]);
                    if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                        end = pos + 4;
                        break;
                    }
                }
                let headers = String::from_utf8_lossy(&raw[..end]);
                let length = headers
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .and_then(|s| s.trim().parse::<usize>().ok())
                    })
                    .unwrap_or(0);
                while raw.len() < end + length {
                    let n = socket.read(&mut chunk).unwrap();
                    assert!(n > 0);
                    raw.extend_from_slice(&chunk[..n]);
                }
                bodies.push(serde_json::from_slice(&raw[end..end + length]).unwrap());
                let body = response.to_string();
                write!(socket,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",body.len(),body).unwrap();
            }
            bodies
        });
        (base, worker)
    }
    fn proposed() -> Value {
        json!({"version":1,"id":"proposal","name":"Visit site","permissions":{"origins":["https://example.com"],"files":[]},"steps":[{"id":"visit","name":"Visit","action":{"type":"navigate","url":"https://example.com"},"timeout_ms":10000,"on_error":{"type":"stop"},"breakpoint":false,"position":[0.0,0.0]}]})
    }
    #[test]
    fn real_local_http_response_becomes_a_validated_workflow_without_execution() {
        let (base, worker) = serve(vec![
            json!({"details":{"family":"local"},"capabilities":["completion"]}),
            json!({"done":true,"message":{"role":"assistant","content":proposed().to_string()}}),
        ]);
        let config = OllamaConfig {
            endpoint: base,
            model: "local-model".into(),
            local_only_confirmed: true,
        };
        let workflow = plan(
            &config,
            "Visit the authorized website",
            &["https://example.com".into()],
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(workflow.steps.len(), 1);
        let requests = worker.join().unwrap();
        assert_eq!(requests[1]["stream"], false);
        assert!(requests[1]["format"].is_object());
        assert!(requests[1].get("tools").is_none());
    }
    #[test]
    fn remote_model_is_rejected_before_sending_any_intent() {
        let (base, worker) = serve(vec![
            json!({"remote_model":"cloud-model","remote_host":"https://ollama.com"}),
        ]);
        let config = OllamaConfig {
            endpoint: base,
            model: "apparently-local".into(),
            local_only_confirmed: true,
        };
        assert_eq!(
            plan(&config, "Private local task", &[], &AtomicBool::new(false)).err(),
            Some(AiError::RemoteModel)
        );
        let requests = worker.join().unwrap();
        assert_eq!(requests.len(), 1);
        assert!(requests[0].get("messages").is_none());
    }
    #[test]
    fn public_endpoints_and_cloud_names_are_rejected() {
        for (endpoint, model, confirmed) in [
            ("http://example.com:11434", "model", true),
            ("http://127.0.0.1:11434", "model:cloud", true),
            ("http://127.0.0.1:11434", "model", false),
        ] {
            let config = OllamaConfig {
                endpoint: endpoint.into(),
                model: model.into(),
                local_only_confirmed: confirmed,
            };
            assert_eq!(
                plan(&config, "Task", &[], &AtomicBool::new(false)).err(),
                Some(AiError::InvalidConfiguration)
            );
        }
    }
    #[test]
    fn model_cannot_expand_the_allowed_origins() {
        let mut proposal = proposed();
        proposal["permissions"]["origins"] = json!(["https://evil.test"]);
        let (base, _worker) = serve(vec![
            json!({"details":{}}),
            json!({"done":true,"message":{"role":"assistant","content":proposal.to_string()}}),
        ]);
        let config = OllamaConfig {
            endpoint: base,
            model: "local".into(),
            local_only_confirmed: true,
        };
        assert_eq!(
            plan(
                &config,
                "Visit site",
                &["https://example.com".into()],
                &AtomicBool::new(false)
            )
            .err(),
            Some(AiError::InvalidProposal)
        );
    }
}
