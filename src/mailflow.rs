use crate::verification::{
    VerificationDecision, VerificationKind, VerificationLease, VerificationPolicy,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use zeroize::Zeroizing;
#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum MailOperation {
    Begin {
        request_id: String,
        mailbox_id: String,
        recipient_vault_id: String,
        sender: String,
        origin: String,
        digits: Option<u8>,
        confirmation_path: Option<String>,
    },
    Wait {
        request_id: String,
    },
    RetrieveCode {
        request_id: String,
    },
    ConfirmLink {
        request_id: String,
    },
}
impl MailOperation {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Begin { .. } => "Begin email verification",
            Self::Wait { .. } => "Wait for email",
            Self::RetrieveCode { .. } => "Retrieve verification code",
            Self::ConfirmLink { .. } => "Handle confirmation link",
        }
    }
    pub fn validate(&self) -> Result<()> {
        let request = match self {
            Self::Begin { request_id, .. }
            | Self::Wait { request_id }
            | Self::RetrieveCode { request_id }
            | Self::ConfirmLink { request_id } => request_id,
        };
        ensure!(
            crate::workflow::valid_id(request),
            "Invalid verification request identifier"
        );
        if let Self::Begin {
            mailbox_id,
            recipient_vault_id,
            sender,
            origin,
            digits,
            confirmation_path,
            ..
        } = self
        {
            ensure!(
                crate::workflow::valid_id(mailbox_id)
                    && crate::workflow::valid_id(recipient_vault_id),
                "Invalid mailbox or recipient reference"
            );
            crate::email::canonical_address(sender)?;
            crate::policy::canonical_origin(origin)?;
            if let Some(digits) = digits {
                ensure!((4..=10).contains(digits), "Codes require 4–10 digits");
            } else {
                let path = confirmation_path
                    .as_deref()
                    .context("Confirmation path required")?;
                ensure!(
                    path.starts_with('/')
                        && !path.starts_with("//")
                        && !path.contains(['?', '#'])
                        && path.len() <= 2048,
                    "Invalid confirmation path"
                );
            }
        }
        Ok(())
    }
}
#[derive(Clone, PartialEq, Eq)]
pub struct RegistrationScope {
    pub session_id: String,
    pub run_id: String,
    pub request_id: String,
}
pub struct MailJob {
    pub scope: RegistrationScope,
    pub attempt_id: u64,
    pub mailbox_id: String,
    pub policy: VerificationPolicy,
}
struct Request {
    scope: RegistrationScope,
    mailbox_id: String,
    policy: VerificationPolicy,
    lease: Option<VerificationLease>,
    approved: bool,
}
#[derive(Default)]
pub struct MailFlows {
    requests: BTreeMap<String, Request>,
}
impl MailFlows {
    pub fn begin(
        &mut self,
        scope: RegistrationScope,
        operation: &MailOperation,
        recipient: &str,
        now: u64,
    ) -> Result<()> {
        let MailOperation::Begin {
            request_id,
            mailbox_id,
            sender,
            origin,
            digits,
            confirmation_path,
            ..
        } = operation
        else {
            anyhow::bail!("Expected verification begin action")
        };
        operation.validate()?;
        ensure!(
            self.requests.len() < 32 && !self.requests.contains_key(request_id),
            "Duplicate or excessive verification requests"
        );
        let recipient = crate::email::canonical_address(recipient)?;
        let origin = crate::policy::canonical_origin(origin)?;
        ensure!(
            !self.requests.values().any(|r| r.mailbox_id == *mailbox_id
                && r.policy.recipient == recipient
                && r.policy.origin == origin),
            "Ambiguous overlapping registration requests"
        );
        let policy = VerificationPolicy {
            account_id: mailbox_id.clone(),
            recipient,
            sender: sender.clone(),
            started_utc_ms: now,
            deadline_utc_ms: now.saturating_add(600_000),
            origin,
            confirmation_path: confirmation_path.clone(),
            kind: digits.map_or(VerificationKind::Link, |digits| VerificationKind::Code {
                digits,
            }),
        };
        self.requests.insert(
            request_id.clone(),
            Request {
                scope,
                mailbox_id: mailbox_id.clone(),
                policy,
                lease: None,
                approved: false,
            },
        );
        Ok(())
    }
    pub fn job(&self, scope: &RegistrationScope, attempt_id: u64) -> Result<MailJob> {
        let request = self
            .requests
            .get(&scope.request_id)
            .context("Begin this verification request first")?;
        ensure!(
            &request.scope == scope,
            "Verification belongs to another session or run"
        );
        Ok(MailJob {
            scope: scope.clone(),
            attempt_id,
            mailbox_id: request.mailbox_id.clone(),
            policy: request.policy.clone(),
        })
    }
    pub fn accept(
        &mut self,
        job: &MailJob,
        decision: VerificationDecision,
    ) -> Result<Option<bool>> {
        let request = self
            .requests
            .get_mut(&job.scope.request_id)
            .context("Verification request expired")?;
        ensure!(
            request.scope == job.scope && request.mailbox_id == job.mailbox_id,
            "Reply belongs to another request"
        );
        match decision {
            VerificationDecision::NoMatch => Ok(None),
            VerificationDecision::Ready(lease) => {
                request.lease = Some(lease);
                request.approved = true;
                Ok(Some(true))
            }
            VerificationDecision::ManualReview {
                candidate: Some(lease),
                ..
            } => {
                request.lease = Some(lease);
                request.approved = false;
                Ok(Some(false))
            }
            VerificationDecision::ManualReview { .. } => {
                anyhow::bail!("Verification is ambiguous or requires unsupported review")
            }
        }
    }
    pub fn approve(&mut self, scope: &RegistrationScope) -> Result<()> {
        let request = self
            .requests
            .get_mut(&scope.request_id)
            .context("Verification request expired")?;
        ensure!(
            &request.scope == scope && request.lease.is_some(),
            "Verification belongs to another request"
        );
        request.approved = true;
        Ok(())
    }
    pub fn ready_code(&self, scope: &RegistrationScope) -> Result<()> {
        let request = self
            .requests
            .get(&scope.request_id)
            .context("Verification request missing")?;
        ensure!(
            &request.scope == scope
                && request.approved
                && request
                    .lease
                    .as_ref()
                    .is_some_and(|l| matches!(l.kind(), VerificationKind::Code { .. })),
            "An approved code is not ready"
        );
        Ok(())
    }
    pub fn consume(
        &mut self,
        scope: &RegistrationScope,
        url: &str,
        link: bool,
    ) -> Result<Zeroizing<String>> {
        let request = self
            .requests
            .get_mut(&scope.request_id)
            .context("Verification request missing")?;
        ensure!(
            &request.scope == scope && request.approved,
            "Verification belongs to another session/run or lacks approval"
        );
        let lease = request
            .lease
            .as_mut()
            .context("Verification value already consumed")?;
        ensure!(
            matches!(lease.kind(), VerificationKind::Link) == link,
            "Verification kind does not match"
        );
        Ok(lease.consume(url)?)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replies_and_codes_are_bound_to_session_run_and_request() {
        let operation = MailOperation::Begin {
            request_id: "register".into(),
            mailbox_id: "mail".into(),
            recipient_vault_id: "vault".into(),
            sender: "verify@example.com".into(),
            origin: "https://example.com".into(),
            digits: Some(6),
            confirmation_path: None,
        };
        let scope = RegistrationScope {
            session_id: "browser-1".into(),
            run_id: "run-1".into(),
            request_id: "register".into(),
        };
        let mut flows = MailFlows::default();
        flows
            .begin(scope.clone(), &operation, "owner@example.com", 1000)
            .unwrap();
        let job = flows.job(&scope, 1).unwrap();
        let mail=crate::email::MailMessage::from_rfc822("m1","mail",2000,b"From: verify@example.com\r\nTo: owner@example.com\r\nSubject: Registration\r\n\r\nCode: 123456\r\n").unwrap();
        let decision = crate::verification::match_messages(&job.policy, &[mail], 2500).unwrap();
        assert_eq!(flows.accept(&job, decision).unwrap(), Some(false));
        let wrong = RegistrationScope {
            session_id: "browser-2".into(),
            ..scope.clone()
        };
        assert!(flows.approve(&wrong).is_err());
        assert!(flows.consume(&wrong, "https://example.com", false).is_err());
        flows.approve(&scope).unwrap();
        assert!(
            flows
                .consume(&scope, "https://example.com.evil.test", false)
                .is_err()
        );
        assert_eq!(
            flows
                .consume(&scope, "https://example.com", false)
                .unwrap()
                .as_str(),
            "123456"
        );
        assert!(flows.consume(&scope, "https://example.com", false).is_err());
    }
}
