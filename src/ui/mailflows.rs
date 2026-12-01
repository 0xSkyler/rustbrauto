use super::*;
use crate::{
    email::{
        ImapClient, ImapConfig, ImapCredential, MailAccount, MailClient, MailFilter, TokenSet,
    },
    mailflow::{MailJob, MailOperation},
    verification::VerificationDecision,
};
use secrecy::ExposeSecret;

pub(super) fn requested_mailboxes(steps: &[Step]) -> BTreeSet<String> {
    let mut mailboxes = BTreeSet::new();
    for step in steps {
        match &step.action {
            Action::Email {
                operation: MailOperation::Begin { mailbox_id, .. },
            } => {
                mailboxes.insert(mailbox_id.clone());
            }
            Action::Branch {
                then_steps,
                else_steps,
                ..
            } => {
                mailboxes.extend(requested_mailboxes(then_steps));
                mailboxes.extend(requested_mailboxes(else_steps));
            }
            Action::Repeat { steps, .. } => mailboxes.extend(requested_mailboxes(steps)),
            _ => {}
        }
    }
    mailboxes
}
enum MailBackend {
    Rest(Box<MailClient>),
    Imap(Box<ImapClient>),
}
impl MailBackend {
    fn list(&mut self, filter: &MailFilter) -> Result<Vec<crate::email::MailSummary>> {
        Ok(match self {
            Self::Rest(c) => c.list(filter)?,
            Self::Imap(c) => c.list(filter)?,
        })
    }
    fn read(&mut self, id: &str) -> Result<crate::email::MailMessage> {
        Ok(match self {
            Self::Rest(c) => c.read(id)?,
            Self::Imap(c) => c.read(id)?,
        })
    }
}
impl App {
    pub(super) fn route_mail_result(
        &mut self,
        job: MailJob,
        result: std::result::Result<VerificationDecision, String>,
    ) -> Result<()> {
        if job.scope.session_id == self.active_session {
            self.runner.accept_mail(job, result, &self.db)
        } else {
            self.inactive_sessions
                .get_mut(&job.scope.session_id)
                .context("Browser session is no longer resident")?
                .runner
                .accept_mail(job, result, &self.db)
        }
    }
    pub(super) fn poll_mail_jobs(&mut self) {
        if self.busy.is_some() {
            return;
        }
        let job = self.runner.mail_job.take().or_else(|| {
            self.inactive_sessions
                .values_mut()
                .find_map(|s| s.runner.mail_job.take())
        });
        let Some(job) = job else {
            return;
        };
        if self.smoke && job.mailbox_id == format!("fixture-{}", job.scope.session_id) {
            let result = (|| -> Result<VerificationDecision> {
                anyhow::ensure!(
                    job.policy.origin == self.site.url
                        && job.policy.sender == "register@fixture.test",
                    "Test mailbox scope changed"
                );
                let raw = self.site.raw_message(&job.policy.recipient)?;
                let message = crate::email::MailMessage::from_rfc822(
                    &format!("registration-{}", job.scope.session_id),
                    &job.mailbox_id,
                    utc_ms(),
                    &raw,
                )?;
                Ok(crate::verification::match_messages(
                    &job.policy,
                    &[message],
                    utc_ms(),
                )?)
            })()
            .map_err(|_| "Controlled registration mailbox failed".to_owned());
            let result = self.route_mail_result(job, result);
            self.message(result);
            return;
        }
        let setup = (|| -> Result<(Value, Zeroizing<String>)> {
            let record = self
                .db
                .load("mail_accounts", &job.mailbox_id)?
                .context("Authorized mailbox record missing")?;
            let origin = record["origin"]
                .as_str()
                .context("Mailbox origin missing")?;
            let reference = record["vault_id"]
                .as_str()
                .context("Mailbox vault reference missing")?;
            let credential = self
                .vault
                .as_mut()
                .context("Unlock vault to read this mailbox")?
                .reveal(reference, origin)?;
            let secret = Zeroizing::new(credential.password.expose_secret().to_owned());
            Ok((record, secret))
        })();
        let (record, secret) = match setup {
            Ok(result) => result,
            Err(error) => {
                let message = error.to_string();
                let result = self.route_mail_result(job, Err(message));
                self.message(result);
                return;
            }
        };
        let (sender, cancel) = match self.begin_job("Waiting for the requested registration email")
        {
            Ok(result) => result,
            Err(error) => {
                self.message(Err(error));
                return;
            }
        };
        std::thread::spawn(move || {
            let mut token_update = None;
            let result = (|| -> Result<VerificationDecision> {
                let value: Value = serde_json::from_str(&secret)?;
                let mut backend = if record["kind"].as_str() == Some("rest") {
                    let account: MailAccount = serde_json::from_value(value["account"].clone())?;
                    anyhow::ensure!(account.id == job.mailbox_id, "Mailbox identity changed");
                    let token_bytes = Zeroizing::new(serde_json::to_vec(&value["tokens"])?);
                    MailBackend::Rest(Box::new(MailClient::new(
                        account,
                        TokenSet::import_from_vault(&token_bytes)?,
                    )?))
                } else {
                    let config = ImapConfig {
                        host: value["host"].as_str().context("IMAP host missing")?.into(),
                        port: 993,
                        mailbox: value["mailbox"].as_str().unwrap_or("INBOX").into(),
                        account_id: job.mailbox_id.clone(),
                        address: value["address"]
                            .as_str()
                            .context("IMAP identity missing")?
                            .into(),
                    };
                    let password = Zeroizing::new(
                        value["secret"]
                            .as_str()
                            .context("IMAP credential missing")?
                            .to_owned(),
                    );
                    MailBackend::Imap(Box::new(ImapClient::connect(
                        config,
                        ImapCredential::AppPassword(password),
                    )?))
                };
                let outcome=(|| -> Result<VerificationDecision> {
                let filter = MailFilter {
                    since_utc_ms: job.policy.started_utc_ms,
                    sender: Some(job.policy.sender.clone()),
                    recipient: Some(job.policy.recipient.clone()),
                    text: None,
                    limit: 10,
                };
                anyhow::ensure!(!cancel.load(Ordering::SeqCst), "Mailbox request cancelled");
                let rows = backend.list(&filter)?;
                let mut messages = Vec::new();
                for row in rows.into_iter().take(3) {
                    anyhow::ensure!(
                        !cancel.load(Ordering::SeqCst) && utc_ms() < job.policy.deadline_utc_ms,
                        "Mailbox request expired or cancelled"
                    );
                    messages.push(backend.read(&row.id)?);
                }
                Ok(crate::verification::match_messages(
                    &job.policy,
                    &messages,
                    utc_ms(),
                )?)
                })();
                if let MailBackend::Rest(client)=&backend {
                    let tokens=client.export_tokens()?;
                    let payload=Zeroizing::new(json!({"account":client.account(),"tokens":serde_json::from_slice::<Value>(&tokens)?}).to_string());
                    token_update=Some((record["vault_id"].as_str().context("Mailbox reference missing")?.to_owned(),record["origin"].as_str().context("Mailbox origin missing")?.to_owned(),payload));
                }
                outcome
            })()
            .map_err(|_| "Mailbox verification request failed".to_owned());
            let _ = sender.send(services::WorkerReply::Verification {
                job,
                result,
                token_update,
            });
        });
    }
    pub(super) fn verification_action_dialog(&mut self, ctx: &egui::Context) {
        if let Some(id) = self.runner.mail_review.clone()
            && self.section != Section::Browser
        {
            let (mut yes, mut no) = (false, false);
            egui::Window::new("Approve matching registration email").collapsible(false).show(ctx,|ui|{ui.label(format!("Browser session: {}",self.active_session));ui.label(format!("Registration request: {id}"));ui.label("The message matches the approved mailbox, sender, recipient and request time. Sender authentication remains unverified. Approve only the registration email you requested. The code/link stays protected and is restricted to this session and run.");yes=ui.button("Approve this registration message").clicked();no=ui.button("Reject").clicked();});
            if yes || no {
                let result = self.runner.review_mail(yes, &self.db);
                self.message(result);
            }
        }
    }
}
