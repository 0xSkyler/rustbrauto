use super::*;
use crate::{
    ai::{self, OllamaConfig},
    email::{
        ConnectedAccount, ImapClient, ImapConfig, ImapCredential, MailAccount, MailClient,
        MailFilter, MailMessage, MailSummary, OAuthConfig, OAuthPending, Provider, TokenSet,
    },
    vault::PasswordRules,
    verification::{
        self, VerificationDecision, VerificationKind, VerificationLease, VerificationPolicy,
    },
    workflow::{ElementState, FilePermissionRequest, FilePurpose, ValueSource},
};
use secrecy::ExposeSecret;

pub(super) enum WorkerReply {
    Verification {
        job: crate::mailflow::MailJob,
        result: std::result::Result<VerificationDecision, String>,
        token_update: Option<(String, String, Zeroizing<String>)>,
    },
    Vault(Vault, std::result::Result<String, String>),
    Connected(std::result::Result<ConnectedAccount, String>),
    MailList(MailClient, std::result::Result<Vec<MailSummary>, String>),
    MailRead(MailClient, std::result::Result<MailMessage, String>),
    ImapConnected {
        client: std::result::Result<ImapClient, String>,
        config: ImapConfig,
        secret: Zeroizing<String>,
    },
    ImapList(ImapClient, std::result::Result<Vec<MailSummary>, String>),
    ImapRead(ImapClient, std::result::Result<MailMessage, String>),
    Plan(std::result::Result<Vec<Step>, String>),
    Ai(std::result::Result<Workflow, String>),
}
pub(super) struct ServiceState {
    script: String,
    script_plan: Vec<Step>,
    ai_endpoint: String,
    ai_model: String,
    ai_intent: String,
    ai_local: bool,
    ai_proposal: Option<Workflow>,
    vault_origin: String,
    vault_user: Zeroizing<String>,
    vault_email: Zeroizing<String>,
    vault_password: Zeroizing<String>,
    master: Zeroizing<String>,
    new_master: Zeroizing<String>,
    backup_phrase: Zeroizing<String>,
    vault_filter: String,
    vault_delete: Option<String>,
    restore_path: Option<PathBuf>,
    rules: PasswordRules,
    provider: Provider,
    client_id: String,
    tenant: String,
    mail_filter: String,
    pub mail_client: Option<MailClient>,
    imap_client: Option<ImapClient>,
    mail_rows: Vec<MailSummary>,
    pub mail_body: Option<MailMessage>,
    mail_vault_id: Option<String>,
    imap_host: String,
    imap_address: Zeroizing<String>,
    imap_password: Zeroizing<String>,
    imap_mailbox: String,
    mail_saved: Vec<Value>,
    verification_sender: String,
    verification_recipient: Zeroizing<String>,
    verification_origin: String,
    verification_started: u64,
    verification_digits: u8,
    verification_link: bool,
    verification_path: String,
    verification_lease: Option<VerificationLease>,
    verification_review: bool,
    account_origin: String,
    account_vault_id: String,
    account_category: String,
    account_filter: String,
    pub screenshot_path: Option<PathBuf>,
    pub confirm_clear_cookies: bool,
    was_unlocked: bool,
}
impl Default for ServiceState {
    fn default() -> Self {
        let example = Step::new(
            "review",
            Action::Pause {
                reason: "Review the browser then resume".into(),
            },
        );
        Self {
            script: format!(
                "// Plan typed actions. No shell, filesystem or network access.\nemit(`{}`);",
                serde_json::to_string(&example).unwrap_or_default()
            ),
            script_plan: vec![],
            ai_endpoint: "http://127.0.0.1:11434".into(),
            ai_model: String::new(),
            ai_intent: String::new(),
            ai_local: false,
            ai_proposal: None,
            vault_origin: "https://example.com".into(),
            vault_user: Zeroizing::new(String::new()),
            vault_email: Zeroizing::new(String::new()),
            vault_password: Zeroizing::new(String::new()),
            master: Zeroizing::new(String::new()),
            new_master: Zeroizing::new(String::new()),
            backup_phrase: Zeroizing::new(String::new()),
            vault_filter: String::new(),
            vault_delete: None,
            restore_path: None,
            rules: PasswordRules::default(),
            provider: Provider::Gmail,
            client_id: String::new(),
            tenant: "common".into(),
            mail_filter: String::new(),
            mail_client: None,
            imap_client: None,
            mail_rows: vec![],
            mail_body: None,
            mail_vault_id: None,
            imap_host: "imap.mail.yahoo.com".into(),
            imap_address: Zeroizing::new(String::new()),
            imap_password: Zeroizing::new(String::new()),
            imap_mailbox: "INBOX".into(),
            mail_saved: vec![],
            verification_sender: String::new(),
            verification_recipient: Zeroizing::new(String::new()),
            verification_origin: "https://example.com".into(),
            verification_started: 0,
            verification_digits: 6,
            verification_link: false,
            verification_path: "/confirm".into(),
            verification_lease: None,
            verification_review: false,
            account_origin: "https://example.com".into(),
            account_vault_id: String::new(),
            account_category: "General".into(),
            account_filter: String::new(),
            screenshot_path: None,
            confirm_clear_cookies: false,
            was_unlocked: false,
        }
    }
}
impl ServiceState {
    pub fn modal_open(&self) -> bool {
        self.vault_delete.is_some()
            || self.restore_path.is_some()
            || self.confirm_clear_cookies
            || self.verification_review
    }
}
impl App {
    pub(super) fn begin_job(
        &mut self,
        label: &str,
    ) -> Result<(mpsc::SyncSender<WorkerReply>, Arc<AtomicBool>)> {
        anyhow::ensure!(
            self.busy.is_none(),
            "Wait for the active background operation"
        );
        self.busy = Some(label.into());
        self.worker_cancel = Arc::new(AtomicBool::new(false));
        Ok((self.worker_sender.clone(), self.worker_cancel.clone()))
    }
    fn vault_job(
        &mut self,
        label: &str,
        work: impl FnOnce(&mut Vault) -> Result<String> + Send + 'static,
    ) -> Result<()> {
        let (sender, _) = self.begin_job(label)?;
        let mut vault = self.vault.take().context("Vault is processing a request")?;
        std::thread::spawn(move || {
            let result = work(&mut vault).map_err(|e| e.to_string());
            let _ = sender.send(WorkerReply::Vault(vault, result));
        });
        Ok(())
    }
    pub(super) fn poll_workers(&mut self) {
        while let Ok(reply) = self.worker_receiver.try_recv() {
            self.busy = None;
            let result = (|| -> Result<()> {
                match reply {
                    WorkerReply::Verification {
                        job,
                        result,
                        token_update,
                    } => {
                        if let Some((reference, origin, payload)) = token_update
                            && self.db.load("mail_accounts", &job.mailbox_id)?.is_some_and(
                                |record| {
                                    record["vault_id"].as_str() == Some(reference.as_str())
                                        && record["origin"].as_str() == Some(origin.as_str())
                                },
                            )
                        {
                            self.vault
                                .as_mut()
                                .context("Vault locked before token renewal could be saved")?
                                .save(&origin, "mailbox", "", &payload, Some(&reference))?;
                        }
                        self.route_mail_result(job, result)?;
                    }
                    WorkerReply::Vault(vault, result) => {
                        self.vault = Some(vault);
                        self.success(&result.map_err(anyhow::Error::msg)?);
                    }
                    WorkerReply::Connected(result) => {
                        let connected = result.map_err(anyhow::Error::msg)?;
                        let origin = provider_origin(connected.account.provider);
                        let tokens = connected.tokens.export_for_vault()?;
                        let payload=Zeroizing::new(json!({"account":connected.account,"tokens":serde_json::from_slice::<Value>(&tokens)?}).to_string());
                        let id = self
                            .vault
                            .as_mut()
                            .context("Vault unavailable")?
                            .save(origin, "mailbox", "", &payload, None)?;
                        self.db.save("mail_accounts",&connected.account.id,&json!({"id":connected.account.id,"provider":connected.account.provider,"origin":origin,"vault_id":id,"kind":"rest"}))?;
                        self.service.mail_vault_id = Some(id);
                        self.service.mail_client =
                            Some(MailClient::new(connected.account, connected.tokens)?);
                        self.service.imap_client = None;
                        self.success("Mailbox connected; authorization encrypted in the vault");
                    }
                    WorkerReply::MailList(client, result) => {
                        self.service.mail_client = Some(client);
                        self.save_mail_tokens()?;
                        self.service.mail_rows = result.map_err(anyhow::Error::msg)?;
                        self.success("Mailbox refreshed");
                    }
                    WorkerReply::MailRead(client, result) => {
                        self.service.mail_client = Some(client);
                        self.save_mail_tokens()?;
                        self.service.mail_body = Some(result.map_err(anyhow::Error::msg)?);
                    }
                    WorkerReply::ImapConnected {
                        client,
                        config,
                        secret,
                    } => {
                        let client = client.map_err(anyhow::Error::msg)?;
                        let origin = "https://imap.rustbrauto.invalid".to_owned();
                        let payload=Zeroizing::new(json!({"host":config.host,"mailbox":config.mailbox,"account_id":config.account_id,"address":config.address,"secret":secret.as_str()}).to_string());
                        let vault_id = self
                            .vault
                            .as_mut()
                            .context("Vault unavailable")?
                            .save(&origin, "imap", "", &payload, None)?;
                        self.db.save("mail_accounts",&config.account_id,&json!({"id":config.account_id,"origin":origin,"vault_id":vault_id,"kind":"imap"}))?;
                        self.service.imap_client = Some(client);
                        self.service.mail_client = None;
                        self.success("Read-only TLS IMAP connected");
                    }
                    WorkerReply::ImapList(client, result) => {
                        self.service.imap_client = Some(client);
                        self.service.mail_rows = result.map_err(anyhow::Error::msg)?;
                    }
                    WorkerReply::ImapRead(client, result) => {
                        self.service.imap_client = Some(client);
                        self.service.mail_body = Some(result.map_err(anyhow::Error::msg)?);
                    }
                    WorkerReply::Plan(result) => {
                        self.service.script_plan = result.map_err(anyhow::Error::msg)?;
                        self.success("Restricted script produced a validated plan");
                    }
                    WorkerReply::Ai(result) => {
                        self.service.ai_proposal = Some(result.map_err(anyhow::Error::msg)?);
                        self.success("Local AI proposal ready for native review");
                    }
                }
                Ok(())
            })();
            self.message(result);
        }
        if let Some(vault) = self.vault.as_mut() {
            let unlocked = vault.is_unlocked();
            if self.service.was_unlocked && !unlocked {
                self.service.mail_client = None;
                self.service.imap_client = None;
                self.service.mail_body = None;
                self.service.verification_lease = None;
                self.service.vault_user.clear();
                self.service.vault_email.clear();
                self.service.vault_password.clear();
                self.service.new_master.clear();
                self.service.backup_phrase.clear();
                self.worker_cancel.store(true, Ordering::SeqCst);
            }
            self.service.was_unlocked = unlocked;
        }
    }
    fn save_mail_tokens(&mut self) -> Result<()> {
        let Some(client) = self.service.mail_client.as_ref() else {
            return Ok(());
        };
        let Some(id) = self.service.mail_vault_id.as_ref() else {
            return Ok(());
        };
        let tokens = client.export_tokens()?;
        let payload = Zeroizing::new(
            json!({"account":client.account(),"tokens":serde_json::from_slice::<Value>(&tokens)?})
                .to_string(),
        );
        let record = self
            .db
            .load("mail_accounts", &client.account().id)?
            .context("Mailbox record missing")?;
        let origin = record["origin"]
            .as_str()
            .context("Mailbox origin missing")?;
        self.vault.as_mut().context("Vault unavailable")?.save(
            origin,
            "mailbox",
            "",
            &payload,
            Some(id),
        )?;
        Ok(())
    }
    pub(super) fn commands(&mut self, ui: &mut egui::Ui) {
        ui.heading("Custom commands");
        ui.label("Rhai scripts build typed plans under native permissions. Functions, variables, expressions, JSON and bounded loops are supported.");
        let before_script = self.service.script.clone();
        ui.add_enabled_ui(self.busy.is_none(), |ui| {
            super::code_editor::show(ui, &mut self.service.script, 18);
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(self.busy.is_none(), egui::Button::new("Validate and plan"))
                    .clicked()
                {
                    let result = (|| -> Result<()> {
                        self.service.script_plan.clear();
                        let (sender, cancel) = self.begin_job("Planning restricted script")?;
                        let source = self.service.script.clone();
                        std::thread::spawn(move || {
                            let result = crate::scripting::plan(&source, &BTreeMap::new(), cancel)
                                .map_err(|e| e.to_string());
                            let _ = sender.send(WorkerReply::Plan(result));
                        });
                        Ok(())
                    })();
                    self.message(result);
                }
                if ui.button("Insert pause action").clicked() {
                    let step = Step::new(
                        unique_id("script"),
                        Action::Pause {
                            reason: "Review live page".into(),
                        },
                    );
                    if let Ok(text) = serde_json::to_string(&step) {
                        self.service.script.push_str(&format!("\nemit(`{text}`);"));
                    }
                }
                if ui.button("Save script").clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .set_file_name("command.rhai")
                        .save_file()
                {
                    let result = crate::files::atomic_write(&path, self.service.script.as_bytes());
                    self.message(result);
                }
                if ui.button("Open script").clicked()
                    && let Some(path) = rfd::FileDialog::new().pick_file()
                {
                    let result = (|| -> Result<()> {
                        self.service.script =
                            String::from_utf8(crate::files::read_bounded(&path, 32_768)?)?;
                        Ok(())
                    })();
                    self.message(result);
                }
            });
        });
        if self.service.script != before_script {
            self.service.script_plan.clear();
            if self.busy.is_none() {
                self.success("Script changed; validate to produce a new plan");
            }
        }
        ui.collapsing("Language and limits",|ui|{ui.monospace("let x = 3; if x > 1 { /* emit typed step */ }\nfor n in 0..3 { /* bounded work */ }\nvariables[\"name\"]\nemit(`{...Step JSON...}`);");ui.label("Imports, eval, OS commands, arbitrary files and network are denied. Source: 32 KiB; emitted actions: 128 including nested groups.");});
        ui.label(format!(
            "{} proposed actions",
            self.service.script_plan.len()
        ));
        for step in &self.service.script_plan {
            ui.label(format!("{} • {}", step.name, step.action.label()));
        }
        if !self.service.script_plan.is_empty() && ui.button("Append reviewed plan").clicked() {
            self.remember_edit();
            let mut steps = self.service.script_plan.clone();
            for step in &mut steps {
                rename_tree(step);
            }
            self.workflow.steps.extend(steps);
            self.section = Section::Builder;
        }
    }
    pub(super) fn ai_view(&mut self, ui: &mut egui::Ui) {
        ui.heading("Optional local AI planning");
        field(ui, "Loopback endpoint", &mut self.service.ai_endpoint);
        field(ui, "Local model", &mut self.service.ai_model);
        ui.checkbox(
            &mut self.service.ai_local,
            "I disabled cloud models and remote inference in Ollama",
        );
        ui.label("Enter a non-sensitive task. No page, mail, screenshot, credential or verification data enters the prompt.");
        ui.add(
            egui::TextEdit::multiline(&mut self.service.ai_intent)
                .desired_rows(5)
                .desired_width(f32::INFINITY),
        );
        if ui
            .add_enabled(
                self.busy.is_none(),
                egui::Button::new("Generate proposed workflow"),
            )
            .clicked()
        {
            let result = (|| -> Result<()> {
                let (sender, cancel) = self.begin_job("Waiting for local AI")?;
                let config = OllamaConfig {
                    endpoint: self.service.ai_endpoint.clone(),
                    model: self.service.ai_model.clone(),
                    local_only_confirmed: self.service.ai_local,
                };
                let intent = self.service.ai_intent.clone();
                let origins = self.workflow.permissions.origins.clone();
                std::thread::spawn(move || {
                    let result =
                        ai::plan(&config, &intent, &origins, &cancel).map_err(|e| e.to_string());
                    let _ = sender.send(WorkerReply::Ai(result));
                });
                Ok(())
            })();
            self.message(result);
        }
        if let Some(workflow) = self.service.ai_proposal.clone() {
            ui.heading(&workflow.name);
            for step in &workflow.steps {
                ui.label(format!("{} • {}", step.name, step.action.label()));
            }
            for origin in &workflow.permissions.origins {
                ui.monospace(origin);
            }
            if ui.button("Approve editable draft").clicked() {
                self.remember_edit();
                self.workflow = workflow;
                self.workflow.id = unique_id("ai");
                self.selected = None;
                self.section = Section::Builder;
                self.service.ai_proposal = None;
            }
        }
    }
    pub(super) fn vault_view(&mut self, ui: &mut egui::Ui) {
        ui.heading("Password vault");
        ui.label("Credentials are encrypted locally and browser use is origin-bound.");
        let unlocked = self.vault.as_mut().is_some_and(Vault::is_unlocked);
        if !unlocked {
            ui.add(
                egui::TextEdit::singleline(&mut *self.service.master)
                    .password(true)
                    .hint_text("Master password, if configured"),
            );
            if ui
                .add_enabled(self.busy.is_none(), egui::Button::new("Unlock vault"))
                .clicked()
            {
                let master =
                    std::mem::replace(&mut self.service.master, Zeroizing::new(String::new()));
                let result = self.vault_job("Unlocking vault", move |vault| {
                    vault.unlock(if master.is_empty() {
                        None
                    } else {
                        Some(master.as_str())
                    })?;
                    Ok("Vault unlocked".into())
                });
                self.message(result);
            }
            return;
        }
        if ui.button("Lock vault now").clicked() {
            if let Some(vault) = self.vault.as_mut() {
                vault.lock();
            }
            return;
        }
        ui.add(
            egui::TextEdit::singleline(&mut self.service.vault_filter)
                .hint_text("Search origin, username or email"),
        );
        let rows = self
            .vault
            .as_mut()
            .and_then(|vault| vault.search(&self.service.vault_filter).ok())
            .unwrap_or_default();
        for row in rows {
            if row.origin.ends_with(".rustbrauto.invalid") {
                continue;
            }
            ui.horizontal(|ui| {
                ui.label(&row.origin);
                ui.monospace(&row.id);
                if ui.small_button("Use reference").clicked() {
                    self.service.account_vault_id = row.id.clone();
                    ui.ctx().copy_text(row.id.clone());
                }
                if ui.small_button("Delete").clicked() {
                    self.service.vault_delete = Some(row.id);
                }
            });
        }
        ui.separator();
        field(ui, "Website origin", &mut self.service.vault_origin);
        secret_field(ui, "Username", &mut self.service.vault_user, false);
        secret_field(ui, "Email", &mut self.service.vault_email, false);
        secret_field(ui, "Password", &mut self.service.vault_password, true);
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::DragValue::new(&mut self.service.rules.length)
                    .range(12..=256)
                    .prefix("Length "),
            );
            ui.checkbox(&mut self.service.rules.uppercase, "A–Z");
            ui.checkbox(&mut self.service.rules.lowercase, "a–z");
            ui.checkbox(&mut self.service.rules.digits, "0–9");
            ui.checkbox(&mut self.service.rules.symbols, "Symbols");
            if ui.button("Generate password").clicked() {
                match Vault::generate(&self.service.rules) {
                    Ok(password) => {
                        *self.service.vault_password = password.expose_secret().to_owned()
                    }
                    Err(error) => self.message(Err(error)),
                }
            }
        });
        if ui.button("Encrypt and save credential").clicked() {
            let result = (|| -> Result<()> {
                let id = self.vault.as_mut().context("Vault unavailable")?.save(
                    &self.service.vault_origin,
                    &self.service.vault_user,
                    &self.service.vault_email,
                    &self.service.vault_password,
                    None,
                )?;
                self.service.account_vault_id = id;
                self.service.vault_user.clear();
                self.service.vault_email.clear();
                self.service.vault_password.clear();
                self.success("Credential encrypted and saved");
                Ok(())
            })();
            self.message(result);
        }
        ui.collapsing("Master password and encrypted backups", |ui| {
            secret_field(
                ui,
                "New master password (empty removes it)",
                &mut self.service.new_master,
                true,
            );
            if ui.button("Change master password").clicked() {
                let master =
                    std::mem::replace(&mut self.service.new_master, Zeroizing::new(String::new()));
                let result = self.vault_job("Re-encrypting vault", move |vault| {
                    vault.change_master(if master.is_empty() {
                        None
                    } else {
                        Some(master.as_str())
                    })?;
                    Ok("Master protection updated and data key rotated".into())
                });
                self.message(result);
            }
            secret_field(
                ui,
                "Backup passphrase",
                &mut self.service.backup_phrase,
                true,
            );
            ui.horizontal(|ui| {
                if ui.button("Export encrypted backup").clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .set_file_name("RustBrAuto-vault.backup")
                        .save_file()
                {
                    let phrase = std::mem::replace(
                        &mut self.service.backup_phrase,
                        Zeroizing::new(String::new()),
                    );
                    let result = self.vault_job("Encrypting backup", move |vault| {
                        crate::files::atomic_write(&path, &vault.export(&phrase)?)?;
                        Ok("Encrypted backup saved".into())
                    });
                    self.message(result);
                }
                if ui.button("Restore encrypted backup").clicked() {
                    self.service.restore_path = rfd::FileDialog::new().pick_file();
                }
            });
            ui.label(
                "Restore replaces encrypted entries and preserves the destination master policy.",
            );
        });
    }
    pub(super) fn email_view(&mut self, ui: &mut egui::Ui) {
        ui.heading("Email manager");
        ui.label("Authorized Gmail, Outlook and TLS IMAP. Yahoo uses its supported IMAP/app-password settings.");
        if !self.vault.as_mut().is_some_and(Vault::is_unlocked) {
            ui.label("Unlock the vault before connecting a mailbox.");
            if ui.button("Open vault").clicked() {
                self.section = Section::Vault;
            }
            return;
        }
        ui.collapsing("Official OAuth",|ui|{ui.horizontal(|ui|{ui.selectable_value(&mut self.service.provider,Provider::Gmail,"Gmail");ui.selectable_value(&mut self.service.provider,Provider::Outlook,"Outlook");});field(ui,"Desktop/public client ID",&mut self.service.client_id);if self.service.provider==Provider::Outlook{field(ui,"Microsoft tenant",&mut self.service.tenant);}ui.label("Configure the provider's desktop loopback redirect. Official login opens in the system browser.");if ui.add_enabled(self.busy.is_none(),egui::Button::new("Connect approved mailbox")).clicked(){let result=(||->Result<()>{let config=OAuthConfig{provider:self.service.provider,client_id:self.service.client_id.clone(),tenant:if self.service.provider==Provider::Outlook{Some(self.service.tenant.clone())}else{None}};let pending=OAuthPending::begin(config)?;webbrowser::open(pending.authorization_url())?;let(sender,cancel)=self.begin_job("Waiting for provider authentication")?;std::thread::spawn(move||{let result=pending.wait(&cancel).map_err(|e|e.to_string());let _=sender.send(WorkerReply::Connected(result));});Ok(())})();self.message(result);}});
        ui.collapsing("TLS IMAP (including Yahoo)",|ui|{field(ui,"IMAP host",&mut self.service.imap_host);secret_field(ui,"Mailbox address",&mut self.service.imap_address,false);field(ui,"Mailbox folder",&mut self.service.imap_mailbox);secret_field(ui,"Provider app password",&mut self.service.imap_password,true);ui.label("Approve this host receiving the provided credential over verified TLS on port 993.");if ui.add_enabled(self.busy.is_none(),egui::Button::new("Approve host and connect IMAP")).clicked(){let result=(||->Result<()>{let(sender,_)=self.begin_job("Connecting TLS IMAP")?;let config=ImapConfig{host:self.service.imap_host.clone(),port:993,mailbox:self.service.imap_mailbox.clone(),account_id:unique_id("imap"),address:self.service.imap_address.to_string()};let secret=std::mem::replace(&mut self.service.imap_password,Zeroizing::new(String::new()));let worker_config=ImapConfig{host:config.host.clone(),port:config.port,mailbox:config.mailbox.clone(),account_id:config.account_id.clone(),address:config.address.clone()};std::thread::spawn(move||{let credential=ImapCredential::AppPassword(Zeroizing::new(secret.to_string()));let client=ImapClient::connect(worker_config,credential).map_err(|e|e.to_string());let _=sender.send(WorkerReply::ImapConnected{client,config,secret});});Ok(())})();self.message(result);}});
        self.service.mail_saved = self
            .db
            .list("mail_accounts")
            .unwrap_or_default()
            .into_iter()
            .map(|(_, value)| value)
            .collect();
        ui.collapsing("Saved connections",|ui|{for saved in self.service.mail_saved.clone(){ui.horizontal_wrapped(|ui|{ui.label(saved["origin"].as_str().unwrap_or("Mailbox"));ui.monospace(saved["id"].as_str().unwrap_or(""));if ui.small_button("Restore").clicked(){let result=self.restore_mailbox(&saved);self.message(result);}
if ui.small_button("Remove local connection").clicked(){let result=(||->Result<()>{let id=saved["id"].as_str().context("Mailbox id missing")?;let vault_id=saved["vault_id"].as_str().context("Vault reference missing")?;self.vault.as_mut().context("Vault unavailable")?.delete(vault_id)?;self.db.delete("mail_accounts",id)?;self.service.mail_client=None;self.service.imap_client=None;self.success("Local connection removed; revoke provider consent in the provider account settings");Ok(())})();self.message(result);}});}});
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            ui.label(
                self.service
                    .mail_client
                    .as_ref()
                    .map(|c| c.account().address.as_str())
                    .unwrap_or(if self.service.imap_client.is_some() {
                        "TLS IMAP connected"
                    } else {
                        "No active mailbox"
                    }),
            );
            ui.add(
                egui::TextEdit::singleline(&mut self.service.mail_filter)
                    .hint_text("Search email")
                    .desired_width(180.),
            );
            if ui
                .add_enabled(self.busy.is_none(), egui::Button::new("Refresh inbox"))
                .clicked()
            {
                let result = self.mail_refresh();
                self.message(result);
            }
            if ui.button("Disconnect in memory").clicked() {
                self.service.mail_client = None;
                self.service.imap_client = None;
                self.service.mail_body = None;
            }
        });
        let mut read = None;
        for row in &self.service.mail_rows {
            ui.horizontal(|ui| {
                ui.label(&row.subject);
                ui.small(row.from.join(", "));
                if ui.small_button("Preview").clicked() {
                    read = Some(row.id.clone());
                }
            });
        }
        if let Some(id) = read {
            let result = self.mail_read(&id);
            self.message(result);
        }
        if let Some(body) = &self.service.mail_body {
            ui.heading(&body.summary.subject);
            egui::ScrollArea::vertical()
                .id_salt("email-preview")
                .max_height(230.)
                .show(ui, |ui| {
                    ui.label(body.text());
                });
        }
        ui.collapsing("Registration verification", |ui| {
            field(
                ui,
                "Expected sender mailbox",
                &mut self.service.verification_sender,
            );
            secret_field(
                ui,
                "Exact registration recipient",
                &mut self.service.verification_recipient,
                false,
            );
            field(
                ui,
                "Approved website origin",
                &mut self.service.verification_origin,
            );
            ui.checkbox(
                &mut self.service.verification_link,
                "Expect a confirmation link",
            );
            if self.service.verification_link {
                field(
                    ui,
                    "Exact confirmation path",
                    &mut self.service.verification_path,
                );
            } else {
                ui.add(
                    egui::DragValue::new(&mut self.service.verification_digits)
                        .range(4..=10)
                        .prefix("Code digits "),
                );
            }
            if ui.button("Begin verification request window").clicked() {
                self.service.verification_started = utc_ms();
                self.success("Verification window started; initiate the authorized registration");
            }
            if ui.button("Check selected message").clicked() {
                let result = self.check_verification();
                self.message(result);
            }
        });
    }
    fn restore_mailbox(&mut self, saved: &Value) -> Result<()> {
        let origin = saved["origin"].as_str().context("Mailbox origin missing")?;
        let id = saved["vault_id"]
            .as_str()
            .context("Vault reference missing")?;
        let credentials = self
            .vault
            .as_mut()
            .context("Vault unavailable")?
            .reveal(id, origin)?;
        let value: Value = serde_json::from_str(credentials.password.expose_secret())?;
        if saved["kind"].as_str() == Some("rest") {
            let account: MailAccount = serde_json::from_value(value["account"].clone())?;
            let bytes = Zeroizing::new(serde_json::to_vec(&value["tokens"])?);
            let tokens = TokenSet::import_from_vault(&bytes)?;
            self.service.mail_client = Some(MailClient::new(account, tokens)?);
            self.service.imap_client = None;
            self.service.mail_vault_id = Some(id.into());
        } else {
            let (sender, _) = self.begin_job("Restoring TLS IMAP")?;
            let config = ImapConfig {
                host: value["host"].as_str().context("IMAP host missing")?.into(),
                port: 993,
                mailbox: value["mailbox"].as_str().unwrap_or("INBOX").into(),
                account_id: value["account_id"]
                    .as_str()
                    .context("IMAP id missing")?
                    .into(),
                address: value["address"]
                    .as_str()
                    .context("IMAP identity missing")?
                    .into(),
            };
            let secret = Zeroizing::new(
                value["secret"]
                    .as_str()
                    .context("IMAP credential missing")?
                    .to_owned(),
            );
            std::thread::spawn(move || {
                match ImapClient::connect(config, ImapCredential::AppPassword(secret)) {
                    Ok(mut client) => {
                        let result = client
                            .list(&MailFilter::default())
                            .map_err(|e| e.to_string());
                        let _ = sender.send(WorkerReply::ImapList(client, result));
                    }
                    Err(error) => {
                        let _ = sender.send(WorkerReply::Plan(Err(error.to_string())));
                    }
                }
            });
        }
        Ok(())
    }
    fn mail_refresh(&mut self) -> Result<()> {
        let (sender, _) = self.begin_job("Fetching authorized inbox")?;
        let filter = MailFilter {
            text: if self.service.mail_filter.is_empty() {
                None
            } else {
                Some(self.service.mail_filter.clone())
            },
            since_utc_ms: self.service.verification_started,
            ..MailFilter::default()
        };
        if let Some(mut client) = self.service.mail_client.take() {
            std::thread::spawn(move || {
                let result = client.list(&filter).map_err(|e| e.to_string());
                let _ = sender.send(WorkerReply::MailList(client, result));
            });
        } else if let Some(mut client) = self.service.imap_client.take() {
            std::thread::spawn(move || {
                let result = client.list(&filter).map_err(|e| e.to_string());
                let _ = sender.send(WorkerReply::ImapList(client, result));
            });
        } else {
            self.busy = None;
            anyhow::bail!("Connect a mailbox first");
        }
        Ok(())
    }
    fn mail_read(&mut self, id: &str) -> Result<()> {
        let (sender, _) = self.begin_job("Reading permitted message")?;
        let id = id.to_owned();
        if let Some(mut client) = self.service.mail_client.take() {
            std::thread::spawn(move || {
                let result = client.read(&id).map_err(|e| e.to_string());
                let _ = sender.send(WorkerReply::MailRead(client, result));
            });
        } else if let Some(mut client) = self.service.imap_client.take() {
            std::thread::spawn(move || {
                let result = client.read(&id).map_err(|e| e.to_string());
                let _ = sender.send(WorkerReply::ImapRead(client, result));
            });
        } else {
            self.busy = None;
            anyhow::bail!("Connect a mailbox first");
        }
        Ok(())
    }
    fn check_verification(&mut self) -> Result<()> {
        let mail = self
            .service
            .mail_body
            .take()
            .context("Select a message first")?;
        anyhow::ensure!(
            self.service.verification_started > 0,
            "Begin a verification window first"
        );
        let policy = VerificationPolicy {
            account_id: mail.summary.account_id.clone(),
            recipient: self.service.verification_recipient.to_string(),
            sender: self.service.verification_sender.clone(),
            started_utc_ms: self.service.verification_started,
            deadline_utc_ms: self.service.verification_started.saturating_add(600_000),
            origin: self.service.verification_origin.clone(),
            confirmation_path: self
                .service
                .verification_link
                .then(|| self.service.verification_path.clone()),
            kind: if self.service.verification_link {
                VerificationKind::Link
            } else {
                VerificationKind::Code {
                    digits: self.service.verification_digits,
                }
            },
        };
        let decision =
            verification::match_messages(&policy, std::slice::from_ref(&mail), utc_ms())?;
        self.service.mail_body = Some(mail);
        match decision {
            VerificationDecision::Ready(lease) => {
                self.service.verification_lease = Some(lease);
                self.service.verification_review = true;
            }
            VerificationDecision::ManualReview { reason, candidate } => {
                self.service.verification_lease = candidate;
                if self.service.verification_lease.is_some() {
                    self.service.verification_review = true;
                } else {
                    anyhow::bail!("Verification requires manual review: {reason:?}");
                }
            }
            VerificationDecision::NoMatch => {
                anyhow::bail!("Message does not match the active request")
            }
        };
        Ok(())
    }
    pub(super) fn accounts_view(&mut self, ui: &mut egui::Ui) {
        ui.heading("Account manager");
        ui.label("Identities and passwords stay in the encrypted vault. Account records hold secure references and status history.");
        field(
            ui,
            "Filter website, category or status",
            &mut self.service.account_filter,
        );
        let filter = self.service.account_filter.to_lowercase();
        for mut account in self.accounts.list().unwrap_or_default() {
            let mut category = self
                .db
                .load("account_categories", &account.id)
                .ok()
                .flatten()
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_else(|| "General".into());
            let session = self
                .db
                .load("account_sessions", &account.id)
                .ok()
                .flatten()
                .and_then(|v| v.as_str().map(str::to_owned));
            if !format!("{} {} {:?}", account.website, category, account.status)
                .to_lowercase()
                .contains(&filter)
            {
                continue;
            }
            card(ui, |ui| {
                ui.label(RichText::new(&account.website).strong());
                ui.monospace(&account.credential_ref);
                ui.horizontal(|ui| {
                    ui.label("Category");
                    if ui
                        .add(egui::TextEdit::singleline(&mut category).char_limit(64))
                        .changed()
                    {
                        let result =
                            self.db
                                .save("account_categories", &account.id, &json!(category));
                        self.message(result);
                    }
                });
                ui.small(format!(
                    "Persistent browser session: {}",
                    session.as_deref().unwrap_or("Unassigned")
                ));
                if ui.small_button("Link current browser session").clicked() {
                    let result =
                        self.db
                            .save("account_sessions", &account.id, &json!(self.active_session));
                    self.message(result);
                }
                let mut changed = false;
                egui::ComboBox::from_id_salt(&account.id)
                    .selected_text(format!("{:?}", account.status))
                    .show_ui(ui, |ui| {
                        for status in [
                            crate::accounts::RegistrationStatus::Pending,
                            crate::accounts::RegistrationStatus::Submitted,
                            crate::accounts::RegistrationStatus::Verified,
                            crate::accounts::RegistrationStatus::NeedsReview,
                            crate::accounts::RegistrationStatus::Failed,
                        ] {
                            let label = format!("{status:?}");
                            changed |= ui
                                .selectable_value(&mut account.status, status, label)
                                .changed();
                        }
                    });
                if changed {
                    let result = self.accounts.save(&account);
                    self.message(result);
                }
                if ui.button("Open authorized website").clicked() {
                    let result = (|| -> Result<()> {
                        if let Some(session) = session.as_deref() {
                            self.select_session(session)?;
                        }
                        self.browser.navigate(&account.website)
                    })();
                    self.message(result);
                    self.section = Section::Browser;
                }
            });
        }
        ui.separator();
        field(ui, "Website", &mut self.service.account_origin);
        field(
            ui,
            "Encrypted credential ID",
            &mut self.service.account_vault_id,
        );
        field(ui, "Category", &mut self.service.account_category);
        if ui.button("Add account record").clicked() {
            let result = (|| -> Result<()> {
                let _ = self
                    .vault
                    .as_mut()
                    .context("Unlock vault first")?
                    .reveal(&self.service.account_vault_id, &self.service.account_origin)?;
                let id = unique_id("account");
                let account = crate::accounts::Account {
                    id: id.clone(),
                    website: self.service.account_origin.clone(),
                    credential_ref: self.service.account_vault_id.clone(),
                    status: crate::accounts::RegistrationStatus::Pending,
                    created_at: utc_ms() as i64,
                    history: vec![crate::accounts::AccountEvent {
                        at: utc_ms() as i64,
                        kind: crate::accounts::AccountEventKind::Created,
                    }],
                };
                self.accounts.save(&account)?;
                self.db.save(
                    "account_categories",
                    &id,
                    &json!(self.service.account_category),
                )?;
                self.db
                    .save("account_sessions", &id, &json!(self.active_session))?;
                self.success("Account record saved");
                Ok(())
            })();
            self.message(result);
        }
        if ui.button("Inspect live registration form").clicked() {
            let result = self.browser.dom(0, json!({"op":"inspect"}));
            self.message(result);
            self.section = Section::Browser;
        }
    }
    pub(super) fn scheduler_view(&mut self, ui: &mut egui::Ui) {
        ui.heading("Task scheduler");
        ui.label("Queues pinned revisions while RustBrAuto is running. Native permission and consequential-action reviews still apply.");
        ui.label(format!("Workflow: {}", self.workflow.name));
        ui.add(
            egui::DragValue::new(&mut self.schedule_delay)
                .range(1..=31_536_000)
                .prefix("Start after seconds "),
        );
        ui.add(
            egui::DragValue::new(&mut self.schedule_interval)
                .range(1..=31_536_000)
                .prefix("Repeat every seconds "),
        );
        ui.add(
            egui::DragValue::new(&mut self.schedule_priority)
                .range(-100..=100)
                .prefix("Priority "),
        );
        ui.horizontal(|ui| {
            for recurring in [false, true] {
                if ui
                    .button(if recurring {
                        "Schedule recurring"
                    } else {
                        "Schedule once"
                    })
                    .clicked()
                {
                    let result = (|| -> Result<()> {
                        self.save_workflow()?;
                        let at = utc_ms().saturating_add(self.schedule_delay.saturating_mul(1000));
                        let spec = crate::scheduler::ScheduleSpec {
                            id: unique_id("schedule"),
                            workflow: WorkflowRef {
                                id: self.workflow.id.clone(),
                                revision_id: self.revision,
                            },
                            priority: self.schedule_priority,
                            when: if recurring {
                                crate::scheduler::Schedule::Interval {
                                    anchor_utc_ms: at,
                                    every_ms: std::num::NonZeroU64::new(
                                        self.schedule_interval.saturating_mul(1000),
                                    )
                                    .context("Interval must be positive")?,
                                }
                            } else {
                                crate::scheduler::Schedule::Once { at_utc_ms: at }
                            },
                            enabled: true,
                        };
                        self.scheduler.add(spec.clone())?;
                        self.db
                            .save("schedules", &spec.id, &serde_json::to_value(&spec)?)?;
                        self.schedule_specs.push(spec);
                        self.db.save(
                            "scheduler",
                            "snapshot",
                            &serde_json::to_value(self.scheduler.snapshot())?,
                        )?;
                        Ok(())
                    })();
                    self.message(result);
                }
            }
        });
        ui.separator();
        for spec in self.schedule_specs.clone() {
            ui.horizontal(|ui| {
                ui.label(format!("{} • priority {}", spec.workflow.id, spec.priority));
                if ui.button("Remove schedule").clicked() {
                    self.scheduler.remove(&spec.id);
                    self.schedule_specs.retain(|item| item.id != spec.id);
                    let result = (|| -> Result<()> {
                        self.db.delete("schedules", &spec.id)?;
                        self.db.save(
                            "scheduler",
                            "snapshot",
                            &serde_json::to_value(self.scheduler.snapshot())?,
                        )?;
                        Ok(())
                    })();
                    self.message(result);
                }
            });
        }
        for occurrence in self.scheduler.pending() {
            ui.horizontal(|ui| {
                ui.label(format!("Queued: {}", occurrence.workflow.id));
                if ui.button("Review and run").clicked() {
                    self.schedule_review = Some(occurrence.clone());
                    let result = (|| -> Result<()> {
                        let value = self
                            .db
                            .revisions(&occurrence.workflow.id)?
                            .into_iter()
                            .find(|(id, _)| *id == occurrence.workflow.revision_id)
                            .context("Scheduled revision missing")?
                            .1;
                        self.workflow = serde_json::from_value(value)?;
                        self.prepare_run()?;
                        self.scheduler.mark_running(&occurrence.key)?;
                        self.running_occurrence = Some(occurrence.key);
                        self.db.save(
                            "scheduler",
                            "snapshot",
                            &serde_json::to_value(self.scheduler.snapshot())?,
                        )?;
                        Ok(())
                    })();
                    self.message(result);
                }
            });
        }
    }
    pub(super) fn scheduler_tick(&mut self) {
        let result = (|| -> Result<()> {
            let before = self.scheduler.snapshot();
            let claimed = self.scheduler.claim_due(utc_ms(), 32)?;
            if !claimed.is_empty() {
                if let Err(error) = self.db.save(
                    "scheduler",
                    "snapshot",
                    &serde_json::to_value(self.scheduler.snapshot())?,
                ) {
                    self.scheduler = Scheduler::restore(before)?;
                    return Err(error);
                }
                self.success("Scheduled workflow queued for review");
            }
            if matches!(
                self.runner.engine.state(),
                EngineState::Succeeded | EngineState::Failed | EngineState::Cancelled
            ) && let Some(key) = self.running_occurrence.take()
            {
                self.scheduler.finish(&key)?;
                self.db.save(
                    "scheduler",
                    "snapshot",
                    &serde_json::to_value(self.scheduler.snapshot())?,
                )?;
            }
            Ok(())
        })();
        self.message(result);
    }
    pub(super) fn service_dialogs(&mut self, ctx: &egui::Context) {
        if let Some(id) = self.service.vault_delete.clone() {
            let (mut confirm, mut cancel) = (false, false);
            egui::Window::new("Delete encrypted credential?")
                .collapsible(false)
                .show(ctx, |ui| {
                    ui.label("Removes this local entry. Account references may need updating.");
                    ui.monospace(&id);
                    confirm = ui.button("Delete this credential").clicked();
                    cancel = ui.button("Keep credential").clicked();
                });
            if confirm {
                let result = self
                    .vault
                    .as_mut()
                    .context("Vault unavailable")
                    .and_then(|v| v.delete(&id));
                self.message(result);
                self.service.vault_delete = None;
            }
            if cancel {
                self.service.vault_delete = None;
            }
        }
        if let Some(path) = self.service.restore_path.clone() {
            let (mut confirm, mut cancel) = (false, false);
            egui::Window::new("Replace vault from encrypted backup?").collapsible(false).show(ctx,|ui|{ui.label("All current entries will be replaced. The destination master-password policy is preserved. Keep a separate backup first.");confirm=ui.button("Replace vault entries").clicked();cancel=ui.button("Cancel").clicked();});
            if confirm {
                self.service.restore_path = None;
                let phrase = std::mem::replace(
                    &mut self.service.backup_phrase,
                    Zeroizing::new(String::new()),
                );
                let result = self.vault_job("Restoring authenticated backup", move |vault| {
                    let bytes = crate::files::read_bounded(&path, 64 * 1024 * 1024)?;
                    let count = vault.import(&bytes, &phrase)?;
                    Ok(format!("Restored {count} encrypted credentials"))
                });
                self.message(result);
            }
            if cancel {
                self.service.restore_path = None;
            }
        }
        if self.service.confirm_clear_cookies {
            let (mut yes, mut no) = (false, false);
            egui::Window::new("Clear this browser profile's cookies?")
                .collapsible(false)
                .show(ctx, |ui| {
                    ui.label("Websites in this RustBrAuto profile will be signed out.");
                    yes = ui.button("Clear profile cookies").clicked();
                    no = ui.button("Keep cookies").clicked();
                });
            if yes {
                let result = self.browser.clear_cookies();
                self.message(result);
            }
            if yes || no {
                self.service.confirm_clear_cookies = false;
            }
        }
        if self.service.verification_review {
            let (mut yes, mut no) = (false, false);
            egui::Window::new("Review registration verification").collapsible(false).show(ctx,|ui|{ui.label("Sender authentication could not be independently established. Confirm this is the requested registration from the expected sender, recipient and website.");ui.label(&self.service.verification_origin);ui.label("The hidden value is consumed once at the current approved origin.");yes=ui.button("Approve this verification").clicked();no=ui.button("Reject").clicked();});
            if yes {
                let result = (|| -> Result<()> {
                    let mut lease = self
                        .service
                        .verification_lease
                        .take()
                        .context("Verification expired")?;
                    let value = lease.consume(&self.browser.current_url()?)?;
                    if matches!(lease.kind(), VerificationKind::Link) {
                        self.runner.protected_navigation = true;
                        self.browser.navigate(&value)?;
                    } else {
                        anyhow::ensure!(
                            self.runner.manual_needed.is_some(),
                            "Pause on the intended protected verification input first"
                        );
                        self.runner.manual_value = value;
                        self.runner.supply_manual();
                    }
                    Ok(())
                })();
                self.message(result);
            }
            if yes || no {
                self.service.verification_review = false;
                self.service.verification_lease = None;
            }
        }
        if let Some(label) = self.busy.clone()
            && self.section != Section::Browser
        {
            egui::Window::new("Background operation")
                .collapsible(false)
                .show(ctx, |ui| {
                    ui.spinner();
                    ui.label(label);
                    if ui.button("Request cancellation").clicked() {
                        self.worker_cancel.store(true, Ordering::SeqCst);
                    }
                });
        }
    }
}
fn provider_origin(provider: Provider) -> &'static str {
    match provider {
        Provider::Gmail => "https://gmail.rustbrauto.invalid",
        Provider::Outlook => "https://outlook.rustbrauto.invalid",
    }
}
fn field(ui: &mut egui::Ui, label: &str, value: &mut String) {
    ui.label(label);
    ui.add(egui::TextEdit::singleline(value).desired_width(450.));
}
fn secret_field(ui: &mut egui::Ui, label: &str, value: &mut Zeroizing<String>, password: bool) {
    ui.label(label);
    ui.add(
        egui::TextEdit::singleline(&mut **value)
            .id(ui.id().with(("secret-field", label)))
            .password(password)
            .desired_width(450.),
    );
}
fn rename_tree(step: &mut Step) {
    step.id = unique_id("node");
    match &mut step.action {
        Action::Branch {
            then_steps,
            else_steps,
            ..
        } => {
            for child in then_steps.iter_mut().chain(else_steps.iter_mut()) {
                rename_tree(child)
            }
        }
        Action::Repeat { steps, .. } => {
            for child in steps {
                rename_tree(child)
            }
        }
        _ => {}
    }
}
pub(super) fn registration_fixture_workflow(url: &str) -> Workflow {
    let css = |s: &str| Target::Css { selector: s.into() };
    let fill = |selector: &str, value: ValueSource| Action::Fill {
        target: css(selector),
        value,
    };
    let text = |s: &str| ValueSource::Literal { value: s.into() };
    let manual = |id: &str| ValueSource::Manual {
        input_id: id.into(),
        sensitive: true,
    };
    let wait = |text: &str| Action::WaitElement {
        target: Target::Text {
            text: text.into(),
            exact: true,
        },
        state: ElementState::Visible {},
    };
    let actions = vec![
        Action::Navigate { url: url.into() },
        fill("#email", text("test@fixture.test")),
        fill("#password", manual("password")),
        Action::Click {
            target: css("#register"),
        },
        wait("verification_sent"),
        fill("#verify-email", text("test@fixture.test")),
        fill("#verification-code", manual("verification")),
        Action::Click {
            target: css("#verify"),
        },
        wait("verified"),
        fill("#login-email", text("test@fixture.test")),
        fill("#login-password", manual("password")),
        Action::Click {
            target: css("#login"),
        },
        Action::WaitNavigation {
            expected_url: Some(format!("{url}/dashboard")),
        },
        Action::AssertText {
            target: css("#dashboard"),
            text: "Registration workflow complete".into(),
            exact: true,
        },
        Action::Click {
            target: css("#finish"),
        },
        Action::AssertText {
            target: css("#result"),
            text: "Profile updated".into(),
            exact: true,
        },
        Action::Screenshot {
            file_request_id: "screenshot".into(),
        },
    ];
    let steps = actions
        .into_iter()
        .enumerate()
        .map(|(i, action)| {
            let mut step = Step::new(format!("fixture-{}", i + 1), action);
            step.name = step.action.label().into();
            step.position = [40. + (i % 3) as f32 * 250., 40. + (i / 3) as f32 * 125.];
            step
        })
        .collect();
    Workflow {
        version: 1,
        id: "registration-fixture".into(),
        name: "Authorized registration and post-registration lab".into(),
        steps,
        permissions: Permissions {
            origins: vec![url.into()],
            files: vec![FilePermissionRequest {
                id: "screenshot".into(),
                purpose: FilePurpose::Screenshot,
                suggested_name: "registration-complete.png".into(),
            }],
        },
    }
}
