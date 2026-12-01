//! Verification material is transient, origin-bound, expiring and consumed once.
use crate::email::{MailMessage, canonical_address};
use std::{
    collections::BTreeSet,
    time::{Duration, Instant},
};
use url::Url;
use zeroize::Zeroizing;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VerificationKind {
    Code { digits: u8 },
    Link,
}
#[derive(Clone)]
pub struct VerificationPolicy {
    pub account_id: String,
    pub recipient: String,
    pub sender: String,
    pub started_utc_ms: u64,
    pub deadline_utc_ms: u64,
    pub origin: String,
    pub confirmation_path: Option<String>,
    pub kind: VerificationKind,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReviewReason {
    UnverifiedSender,
    Ambiguous,
    Malformed,
    WrongOrigin,
}
/// The caller must obtain native approval before using a ManualReview candidate.
pub enum VerificationDecision {
    NoMatch,
    Ready(VerificationLease),
    ManualReview {
        reason: ReviewReason,
        candidate: Option<VerificationLease>,
    },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum VerificationError {
    #[error("Invalid verification policy")]
    InvalidPolicy,
    #[error("Verification has expired")]
    Expired,
    #[error("Verification material was already consumed")]
    Consumed,
    #[error("Verification origin changed")]
    WrongOrigin,
}
pub struct VerificationLease {
    value: Option<Zeroizing<String>>,
    origin: String,
    kind: VerificationKind,
    expires: Instant,
    pub message_id: String,
}
impl VerificationLease {
    pub fn kind(&self) -> VerificationKind {
        self.kind
    }
    pub fn expires(&self) -> Instant {
        self.expires
    }
    /// Call only after any required native review, using the native browser's current URL.
    pub fn consume(&mut self, current_url: &str) -> Result<Zeroizing<String>, VerificationError> {
        if Instant::now() >= self.expires {
            self.value.take();
            return Err(VerificationError::Expired);
        }
        if self.value.is_none() {
            return Err(VerificationError::Consumed);
        }
        if checked_url(current_url)
            .map(|url| url.origin().ascii_serialization())
            .ok()
            .as_deref()
            != Some(self.origin.as_str())
        {
            return Err(VerificationError::WrongOrigin);
        }
        self.value.take().ok_or(VerificationError::Consumed)
    }
}
fn checked_url(value: &str) -> Result<Url, VerificationError> {
    if value.len() > 8192 || value.chars().any(char::is_control) {
        return Err(VerificationError::InvalidPolicy);
    }
    let url = Url::parse(value).map_err(|_| VerificationError::InvalidPolicy)?;
    let loopback = url
        .host_str()
        .and_then(|h| h.parse::<std::net::IpAddr>().ok())
        .is_some_and(|ip| ip.is_loopback());
    if (url.scheme() != "https" && !(url.scheme() == "http" && loopback))
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(VerificationError::InvalidPolicy);
    }
    Ok(url)
}
fn review(reason: ReviewReason) -> VerificationDecision {
    VerificationDecision::ManualReview {
        reason,
        candidate: None,
    }
}
pub fn match_messages(
    policy: &VerificationPolicy,
    messages: &[MailMessage],
    now_utc_ms: u64,
) -> Result<VerificationDecision, VerificationError> {
    let origin = checked_url(&policy.origin)?;
    if origin.path() != "/"
        || origin.query().is_some()
        || origin.fragment().is_some()
        || policy.account_id.is_empty()
        || policy.account_id.len() > 512
        || policy.deadline_utc_ms <= policy.started_utc_ms
        || policy.deadline_utc_ms - policy.started_utc_ms > 600000
        || messages.len() > 150
    {
        return Err(VerificationError::InvalidPolicy);
    }
    if now_utc_ms >= policy.deadline_utc_ms {
        return Err(VerificationError::Expired);
    }
    let recipient =
        canonical_address(&policy.recipient).map_err(|_| VerificationError::InvalidPolicy)?;
    let sender = canonical_address(&policy.sender).map_err(|_| VerificationError::InvalidPolicy)?;
    if let VerificationKind::Code { digits } = policy.kind
        && !(4..=10).contains(&digits)
    {
        return Err(VerificationError::InvalidPolicy);
    }
    if matches!(policy.kind, VerificationKind::Link)
        && policy.confirmation_path.as_deref().is_none_or(|p| {
            !p.starts_with('/')
                || p.starts_with("//")
                || p.len() > 2048
                || p.contains(['?', '#'])
                || p.chars().any(char::is_control)
        })
    {
        return Err(VerificationError::InvalidPolicy);
    }
    let mut candidates = Vec::new();
    let mut seen_ids = BTreeSet::new();
    let pattern = match policy.kind {
        VerificationKind::Code { digits } => format!(r"\b[0-9]{{{digits}}}\b"),
        VerificationKind::Link => r#"https?://[^\s<>\"']+"#.to_owned(),
    };
    let regex = regex::Regex::new(&pattern).map_err(|_| VerificationError::InvalidPolicy)?;
    let unrelated = regex::Regex::new(
        r"(?i)\b(sign[ -]?in|log[ -]?in|password[ -]?reset|reset[ -]?password|multi[ -]?factor|two[ -]?(factor|step)|mfa|2fa|payment|transaction)\b",
    ).map_err(|_| VerificationError::InvalidPolicy)?;
    for message in messages {
        let summary = &message.summary;
        if summary.account_id != policy.account_id
            || unrelated.is_match(&summary.subject)
            || summary.received_utc_ms < policy.started_utc_ms
            || summary.received_utc_ms >= policy.deadline_utc_ms
            || summary.received_utc_ms > now_utc_ms
            || summary.from.len() != 1
            || summary.from[0] != sender
            || !summary.to.contains(&recipient)
        {
            continue;
        }
        if !seen_ids.insert(summary.id.clone()) {
            return Ok(review(ReviewReason::Ambiguous));
        }
        let mut values: Vec<Zeroizing<String>> = Vec::new();
        match policy.kind {
            VerificationKind::Code { .. } => {
                for found in regex.find_iter(message.text()).take(17) {
                    if !values.iter().any(|v| v.as_str() == found.as_str()) {
                        values.push(Zeroizing::new(found.as_str().to_string()));
                    }
                }
            }
            VerificationKind::Link => {
                let sources: Vec<&str> = message
                    .links()
                    .chain(
                        regex
                            .find_iter(message.text())
                            .take(129)
                            .map(|m| m.as_str()),
                    )
                    .collect();
                if sources.len() > 256 {
                    return Ok(review(ReviewReason::Malformed));
                }
                for source in sources {
                    let Ok(url) = Url::parse(source) else {
                        return Ok(review(ReviewReason::Malformed));
                    };
                    if url.path() != policy.confirmation_path.as_deref().unwrap_or_default() {
                        continue;
                    }
                    if checked_url(source).is_err()
                        || url.origin() != origin.origin()
                        || url.fragment().is_some()
                    {
                        return Ok(review(ReviewReason::WrongOrigin));
                    }
                    if !values.iter().any(|v| v.as_str() == url.as_str()) {
                        values.push(Zeroizing::new(url.to_string()));
                    }
                }
            }
        }
        if values.len() > 1 {
            return Ok(review(ReviewReason::Ambiguous));
        }
        if let Some(value) = values.pop() {
            candidates.push((summary.id.clone(), value));
        }
        if candidates.len() > 1 {
            return Ok(review(ReviewReason::Ambiguous));
        }
    }
    let Some((message_id, value)) = candidates.pop() else {
        return Ok(VerificationDecision::NoMatch);
    };
    let lease = VerificationLease {
        value: Some(value),
        origin: origin.origin().ascii_serialization(),
        kind: policy.kind,
        expires: Instant::now() + Duration::from_millis(policy.deadline_utc_ms - now_utc_ms),
        message_id,
    };
    // Raw authentication headers cannot establish the provider's trusted boundary.
    Ok(VerificationDecision::ManualReview {
        reason: ReviewReason::UnverifiedSender,
        candidate: Some(lease),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unrelated_login_or_reset_codes_are_rejected() {
        for subject in [
            "Sign-in code",
            "Reset password",
            "MFA verification",
            "Payment confirmation",
        ] {
            let mut message = mail("m1", "Owner@example.com", "Code: 123456");
            message.summary.subject = subject.into();
            assert!(matches!(
                match_messages(&policy(), &[message], 2500).unwrap(),
                VerificationDecision::NoMatch
            ));
        }
    }
    use crate::email::MailMessage;
    fn policy() -> VerificationPolicy {
        VerificationPolicy {
            account_id: "a1".into(),
            recipient: "Owner@example.com".into(),
            sender: "verify@example.com".into(),
            started_utc_ms: 1000,
            deadline_utc_ms: 5000,
            origin: "https://example.com".into(),
            confirmation_path: Some("/confirm".into()),
            kind: VerificationKind::Code { digits: 6 },
        }
    }
    fn mail(id: &str, recipient: &str, body: &str) -> MailMessage {
        MailMessage::from_rfc822(
            id,
            "a1",
            2000,
            format!(
                "From: verify@example.com\r\nTo: {recipient}\r\nSubject: Verify\r\n\r\n{body}\r\n"
            )
            .as_bytes(),
        )
        .unwrap()
    }
    #[test]
    fn unverified_sender_requires_native_review_even_with_matching_code() {
        match match_messages(
            &policy(),
            &[mail("m1", "Owner@example.com", "Code: 123456")],
            2500,
        )
        .unwrap()
        {
            VerificationDecision::ManualReview {
                reason: ReviewReason::UnverifiedSender,
                candidate: Some(mut lease),
            } => {
                assert_eq!(
                    lease
                        .consume("https://example.com/register")
                        .unwrap()
                        .as_str(),
                    "123456"
                );
                assert_eq!(
                    lease.consume("https://example.com/register").err(),
                    Some(VerificationError::Consumed)
                );
            }
            _ => panic!("unverified sender must require review"),
        }
    }
    #[test]
    fn ambiguous_codes_never_produce_an_approvable_lease() {
        assert!(matches!(
            match_messages(
                &policy(),
                &[mail("m1", "Owner@example.com", "123456 or 987654")],
                2500
            )
            .unwrap(),
            VerificationDecision::ManualReview {
                reason: ReviewReason::Ambiguous,
                candidate: None
            }
        ));
    }
    #[test]
    fn recipient_aliases_old_mail_and_wrong_accounts_do_not_match() {
        let alias = mail("m1", "Owner+alias@example.com", "123456");
        let mut old = mail("m2", "Owner@example.com", "123456");
        old.summary.received_utc_ms = 999;
        let mut other = mail("m3", "Owner@example.com", "123456");
        other.summary.account_id = "other".into();
        assert!(matches!(
            match_messages(&policy(), &[alias, old, other], 2500).unwrap(),
            VerificationDecision::NoMatch
        ));
    }
    #[test]
    fn origin_mismatch_does_not_consume_lease_but_expiry_does() {
        let mut lease = VerificationLease {
            value: Some(Zeroizing::new("123456".into())),
            origin: "https://example.com".into(),
            kind: VerificationKind::Code { digits: 6 },
            expires: Instant::now() + Duration::from_secs(10),
            message_id: "m1".into(),
        };
        assert_eq!(
            lease.consume("https://example.com.evil.test").err(),
            Some(VerificationError::WrongOrigin)
        );
        assert_eq!(
            lease.consume("https://example.com/path").unwrap().as_str(),
            "123456"
        );
        lease.value = Some(Zeroizing::new("987654".into()));
        lease.expires = Instant::now() - Duration::from_secs(1);
        assert_eq!(
            lease.consume("https://example.com").err(),
            Some(VerificationError::Expired)
        );
        assert!(lease.value.is_none());
    }
    #[test]
    fn confirmation_link_requires_exact_origin_and_path() {
        let mut p = policy();
        p.kind = VerificationKind::Link;
        let evil = mail(
            "m1",
            "Owner@example.com",
            "https://example.com.evil.test/confirm?token=123",
        );
        assert!(matches!(
            match_messages(&p, &[evil], 2500).unwrap(),
            VerificationDecision::ManualReview {
                reason: ReviewReason::WrongOrigin,
                candidate: None
            }
        ));
        let good = mail(
            "m2",
            "Owner@example.com",
            "https://example.com/confirm?token=123",
        );
        match match_messages(&p, &[good], 2500).unwrap() {
            VerificationDecision::ManualReview {
                candidate: Some(mut lease),
                ..
            } => assert_eq!(
                lease.consume("https://example.com").unwrap().as_str(),
                "https://example.com/confirm?token=123"
            ),
            _ => panic!("expected review candidate"),
        }
    }
}
