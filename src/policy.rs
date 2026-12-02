use crate::workflow::{Action, FilePurpose, ValueSource, safe_url};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    time::{Duration, Instant},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrowserContext {
    pub tab_id: u64,
    pub document_epoch: u64,
    pub top_origin: Option<String>,
    pub frame_origin: Option<String>,
    pub revision: String,
}
impl BrowserContext {
    pub fn top_level(
        tab_id: u64,
        document_epoch: u64,
        url: &str,
        revision: impl Into<String>,
    ) -> Result<Self, PolicyError> {
        let origin = canonical_origin(url)?;
        Ok(Self {
            tab_id,
            document_epoch,
            frame_origin: Some(origin.clone()),
            top_origin: Some(origin),
            revision: revision.into(),
        })
    }
}
#[derive(Debug, thiserror::Error)]
#[error("{code}")]
pub struct PolicyError {
    pub code: &'static str,
}
#[derive(Clone)]
pub struct FileGrant {
    pub path: PathBuf,
    pub purpose: FilePurpose,
}
#[derive(Clone)]
pub struct GrantSet {
    revision: String,
    origins: BTreeSet<String>,
    secret_origins: BTreeSet<String>,
    files: BTreeMap<String, FileGrant>,
    mailboxes: BTreeSet<String>,
}
impl GrantSet {
    pub fn origins(&self) -> BTreeSet<String> {
        self.origins.clone()
    }
    pub fn approve_mailbox(&mut self, id: &str) -> Result<(), PolicyError> {
        if !crate::workflow::valid_id(id) {
            return Err(PolicyError {
                code: "invalid_mailbox_grant",
            });
        }
        self.mailboxes.insert(id.into());
        Ok(())
    }
    pub fn new(revision: impl Into<String>) -> Self {
        Self {
            revision: revision.into(),
            origins: BTreeSet::new(),
            secret_origins: BTreeSet::new(),
            files: BTreeMap::new(),
            mailboxes: BTreeSet::new(),
        }
    }
    pub fn approve_origin(&mut self, url: &str) -> Result<(), PolicyError> {
        self.origins.insert(canonical_origin(url)?);
        Ok(())
    }
    pub fn approve_secret_origin(&mut self, url: &str) -> Result<(), PolicyError> {
        let origin = canonical_origin(url)?;
        self.origins.insert(origin.clone());
        self.secret_origins.insert(origin);
        Ok(())
    }
    pub fn approve_file(
        &mut self,
        request_id: &str,
        purpose: FilePurpose,
        path: PathBuf,
    ) -> Result<(), PolicyError> {
        if !crate::workflow::valid_id(request_id) || !path.is_absolute() {
            return Err(PolicyError {
                code: "invalid_file_grant",
            });
        }
        let path = if purpose == FilePurpose::Upload {
            if !path.is_file() {
                return Err(PolicyError {
                    code: "upload_file_missing",
                });
            }
            path.canonicalize().map_err(|_| PolicyError {
                code: "file_grant_unavailable",
            })?
        } else {
            let name = path.file_name().ok_or(PolicyError {
                code: "invalid_file_grant",
            })?;
            let parent = path
                .parent()
                .ok_or(PolicyError {
                    code: "invalid_file_grant",
                })?
                .canonicalize()
                .map_err(|_| PolicyError {
                    code: "file_grant_unavailable",
                })?;
            if !parent.is_dir() {
                return Err(PolicyError {
                    code: "invalid_file_grant",
                });
            }
            parent.join(name)
        };
        self.files
            .insert(request_id.to_owned(), FileGrant { path, purpose });
        Ok(())
    }
    pub fn file(&self, request_id: &str, purpose: FilePurpose) -> Option<&std::path::Path> {
        self.files
            .get(request_id)
            .filter(|grant| grant.purpose == purpose)
            .map(|grant| grant.path.as_path())
    }
    pub fn revision(&self) -> &str {
        &self.revision
    }
}
pub fn same_selected_file(actual: &std::path::Path, expected: &std::path::Path) -> bool {
    match (actual.canonicalize(), expected.canonicalize()) {
        (Ok(actual), Ok(expected)) => actual == expected,
        _ => false,
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    Allowed,
    NeedsApproval { reason: &'static str },
    Denied { reason: &'static str },
}
pub struct ApprovalToken {
    context: BrowserContext,
    action: Vec<u8>,
    expires: Instant,
    used: std::sync::atomic::AtomicBool,
}
impl ApprovalToken {
    pub fn issue(action: &Action, context: &BrowserContext) -> Result<Self, PolicyError> {
        Ok(Self {
            context: context.clone(),
            action: serde_json::to_vec(action).map_err(|_| PolicyError {
                code: "invalid_action",
            })?,
            expires: Instant::now() + Duration::from_secs(120),
            used: std::sync::atomic::AtomicBool::new(false),
        })
    }
    fn matches(&self, action: &Action, context: &BrowserContext) -> bool {
        self.expires > Instant::now()
            && self.context == *context
            && serde_json::to_vec(action).is_ok_and(|bytes| bytes == self.action)
            && !self.used.swap(true, std::sync::atomic::Ordering::SeqCst)
    }
}
pub fn canonical_origin(url: &str) -> Result<String, PolicyError> {
    safe_url(url)
        .map(|url| url.origin().ascii_serialization())
        .map_err(|code| PolicyError { code })
}
pub fn authorize(
    action: &Action,
    context: &BrowserContext,
    grants: &GrantSet,
    approval: Option<&ApprovalToken>,
) -> Decision {
    let deny = |reason| Decision::Denied { reason };
    if context.revision != grants.revision {
        return deny("workflow_revision_changed");
    }
    if let Action::Email {
        operation:
            crate::mailflow::MailOperation::Begin {
                mailbox_id, origin, ..
            },
    } = action
    {
        if !grants.mailboxes.contains(mailbox_id) {
            return deny("mailbox_not_granted");
        }
        let origin = canonical_origin(origin).ok();
        if origin.as_ref() != context.top_origin.as_ref()
            || origin
                .as_ref()
                .is_none_or(|o| !grants.secret_origins.contains(o))
        {
            return deny("registration_origin_not_granted");
        }
    }
    let native_only = matches!(
        action,
        Action::SetVariable { .. }
            | Action::Repeat { .. }
            | Action::CallWorkflow { .. }
            | Action::Pause { .. }
            | Action::Script { .. }
            | Action::SaveResult { .. }
    );
    let destination = match action {
        Action::Navigate { url } | Action::NewTab { url, .. } | Action::Download { url, .. } => {
            Some(url)
        }
        _ => None,
    };
    if let Some(url) = destination {
        let Ok(origin) = canonical_origin(url) else {
            return deny("unsafe_destination");
        };
        if !grants.origins.contains(&origin) {
            return deny("destination_not_granted");
        }
    }
    if !native_only && !matches!(action, Action::Navigate { .. } | Action::NewTab { .. }) {
        let Some(origin) = &context.top_origin else {
            return deny("unknown_current_origin");
        };
        if canonical_origin(origin).ok().as_ref() != Some(origin)
            || !grants.origins.contains(origin)
        {
            return deny("current_origin_not_granted");
        }
    }
    if let Action::Fill { value, .. } | Action::Select { value, .. } = action
        && matches!(
            value,
            ValueSource::Secret { .. }
                | ValueSource::Verification { .. }
                | ValueSource::Manual {
                    sensitive: true,
                    ..
                }
        )
    {
        let Some(origin) = &context.top_origin else {
            return deny("unknown_secret_origin");
        };
        if context.frame_origin.as_ref() != Some(origin) || !grants.secret_origins.contains(origin)
        {
            return deny("secret_origin_not_granted");
        }
    }
    let file = match action {
        Action::Upload {
            file_request_id, ..
        } => Some((file_request_id, FilePurpose::Upload)),
        Action::Download {
            file_request_id, ..
        } => Some((file_request_id, FilePurpose::Download)),
        Action::Screenshot { file_request_id } => Some((file_request_id, FilePurpose::Screenshot)),
        Action::SaveResult {
            file_request_id, ..
        } => Some((file_request_id, FilePurpose::SaveResult)),
        _ => None,
    };
    if let Some((id, purpose)) = file
        && grants.file(id, purpose).is_none()
    {
        return deny("file_not_granted");
    }
    let needs_confirmation = matches!(
        action,
        Action::Click { .. }
            | Action::Email {
                operation: crate::mailflow::MailOperation::ConfirmLink { .. }
            }
            | Action::DoubleClick { .. }
            | Action::RightClick { .. }
            | Action::Fill { .. }
            | Action::Select { .. }
            | Action::Check { .. }
            | Action::Key { .. }
            | Action::Upload { .. }
            | Action::Download { .. }
    );
    if needs_confirmation && !approval.is_some_and(|token| token.matches(action, context)) {
        Decision::NeedsApproval {
            reason: "confirm_website_effect",
        }
    } else {
        Decision::Allowed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn download_path_checks_accept_native_windows_prefixes_and_reject_other_files() {
        let directory = std::env::temp_dir().join(format!(
            "RustBrAuto-path-{}-{}",
            std::process::id(),
            crate::fixture::utc_ms()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let first = directory.join("first.txt");
        let other = directory.join("other.txt");
        std::fs::write(&first, b"selected").unwrap();
        std::fs::write(&other, b"different").unwrap();
        assert!(same_selected_file(&first, &first.canonicalize().unwrap()));
        assert!(!same_selected_file(&first, &other));
        assert!(!same_selected_file(&first, &directory.join("missing.txt")));
    }
    use crate::workflow::Target;
    #[test]
    fn approval_cannot_be_replayed_for_the_next_attempt() {
        let mut grants = GrantSet::new("revision");
        grants.approve_origin("https://example.com").unwrap();
        let action = Action::Click {
            target: Target::Css {
                selector: "button".into(),
            },
        };
        let context = BrowserContext::top_level(1, 1, "https://example.com", "revision").unwrap();
        let token = ApprovalToken::issue(&action, &context).unwrap();
        assert_eq!(
            authorize(&action, &context, &grants, Some(&token)),
            Decision::Allowed
        );
        assert!(matches!(
            authorize(&action, &context, &grants, Some(&token)),
            Decision::NeedsApproval { .. }
        ));
    }
    #[test]
    fn a_host_suffix_is_not_an_origin_grant() {
        let mut grants = GrantSet::new("revision");
        grants.approve_origin("https://example.com").unwrap();
        let context =
            BrowserContext::top_level(1, 1, "https://example.com.evil.test", "revision").unwrap();
        assert!(matches!(
            authorize(
                &Action::Extract {
                    target: Target::Css {
                        selector: "body".into()
                    },
                    variable: "text".into()
                },
                &context,
                &grants,
                None
            ),
            Decision::Denied { .. }
        ));
    }
    #[test]
    fn approval_is_invalidated_by_navigation() {
        let mut grants = GrantSet::new("revision");
        grants.approve_origin("https://example.com").unwrap();
        let action = Action::Click {
            target: Target::Css {
                selector: "button".into(),
            },
        };
        let mut context =
            BrowserContext::top_level(1, 1, "https://example.com", "revision").unwrap();
        let token = ApprovalToken::issue(&action, &context).unwrap();
        assert_eq!(
            authorize(&action, &context, &grants, Some(&token)),
            Decision::Allowed
        );
        context.document_epoch += 1;
        assert!(matches!(
            authorize(&action, &context, &grants, Some(&token)),
            Decision::NeedsApproval { .. }
        ));
    }
    #[test]
    fn secrets_require_a_separate_origin_and_top_frame_grant() {
        let mut grants = GrantSet::new("revision");
        grants.approve_origin("https://example.com").unwrap();
        let action = Action::Fill {
            target: Target::Css {
                selector: "input".into(),
            },
            value: ValueSource::Secret {
                vault_id: "password".into(),
            },
        };
        let mut context =
            BrowserContext::top_level(1, 1, "https://example.com", "revision").unwrap();
        assert!(matches!(
            authorize(&action, &context, &grants, None),
            Decision::Denied { .. }
        ));
        grants.approve_secret_origin("https://example.com").unwrap();
        context.frame_origin = Some("https://other.test".into());
        assert!(matches!(
            authorize(&action, &context, &grants, None),
            Decision::Denied { .. }
        ));
    }
}
