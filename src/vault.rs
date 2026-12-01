use crate::database::{Database, now};
use anyhow::{Context, Result, bail, ensure};
use argon2::{Algorithm, Argon2, Block, Params, Version};
use chacha20poly1305::{
    XChaCha20Poly1305, XNonce,
    aead::{Aead, KeyInit, Payload},
};
use rand::{TryRng, rngs::SysRng};
use rusqlite::{OptionalExtension, TransactionBehavior, params};
use secrecy::{ExposeSecret, ExposeSecretMut, SecretBox, SecretString};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    path::Path,
    time::{Duration, Instant},
};
use zeroize::{Zeroize, Zeroizing};

const PAYLOAD_LIMIT: usize = 65_536;
const BACKUP_LIMIT: usize = 32 * 1024 * 1024;
const ENTRY_LIMIT: usize = 4096;
const BACKUP_MAGIC: &[u8; 8] = b"RBAKVLT1";
const KEY_CHECK: &[u8] = b"RustBrAuto authenticated vault key v1";

pub struct Credentials {
    pub username: SecretString,
    pub email: SecretString,
    pub password: SecretString,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VaultSummary {
    pub id: String,
    pub origin: String,
    pub updated_at: i64,
}
pub struct PasswordRules {
    pub length: usize,
    pub uppercase: bool,
    pub lowercase: bool,
    pub digits: bool,
    pub symbols: bool,
}
impl Default for PasswordRules {
    fn default() -> Self {
        Self {
            length: 24,
            uppercase: true,
            lowercase: true,
            digits: true,
            symbols: true,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlainCredentials {
    username: String,
    email: String,
    password: String,
}
impl Drop for PlainCredentials {
    fn drop(&mut self) {
        self.username.zeroize();
        self.email.zeroize();
        self.password.zeroize();
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SealedRow {
    id: String,
    origin: String,
    nonce: Vec<u8>,
    ciphertext: Vec<u8>,
    updated_at: i64,
}

pub struct Vault {
    database: Database,
    vault_id: [u8; 16],
    epoch: i64,
    key: Option<SecretBox<[u8; 32]>>,
    last_activity: Instant,
    timeout: Duration,
    generation: u64,
}

impl Vault {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let database = Database::open(path)?;
        let exists: bool = database.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM vault_header WHERE singleton=1)",
            [],
            |row| row.get(0),
        )?;
        if !exists {
            let vault_id = random_array::<16>()?;
            let key = new_key()?;
            let capsule = protect_key(&key, &vault_id, 1, None)?;
            let nonce = random_array::<24>()?;
            let check = encrypt(&key, &nonce, KEY_CHECK, &header_aad(&vault_id, 1))?;
            database.connection.execute("INSERT OR IGNORE INTO vault_header(singleton,vault_id,epoch,capsule,nonce,key_check) VALUES(1,?1,1,?2,?3,?4)",params![vault_id.as_slice(),capsule,nonce.as_slice(),check])?;
        }
        let (id, epoch): (Vec<u8>, i64) = database.connection.query_row(
            "SELECT vault_id,epoch FROM vault_header WHERE singleton=1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let vault_id = id
            .try_into()
            .map_err(|_| anyhow::anyhow!("invalid vault header"))?;
        ensure!(epoch > 0, "invalid vault epoch");
        Ok(Self {
            database,
            vault_id,
            epoch,
            key: None,
            last_activity: Instant::now(),
            timeout: Duration::from_secs(300),
            generation: 0,
        })
    }

    pub fn unlock(&mut self, master: Option<&str>) -> Result<()> {
        self.lock();
        let (capsule, nonce, check): (Vec<u8>, Vec<u8>, Vec<u8>) =
            self.database.connection.query_row(
                "SELECT capsule,nonce,key_check FROM vault_header WHERE singleton=1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )?;
        let key = unprotect_key(&capsule, &self.vault_id, self.epoch, master)?;
        ensure!(
            decrypt(
                &key,
                &nonce,
                &check,
                &header_aad(&self.vault_id, self.epoch)
            )?
            .as_slice()
                == KEY_CHECK,
            "vault authentication failed"
        );
        self.key = Some(key);
        self.last_activity = Instant::now();
        Ok(())
    }
    pub fn lock(&mut self) {
        self.key = None;
        self.generation = self.generation.wrapping_add(1);
    }
    pub fn is_unlocked(&mut self) -> bool {
        if self.key.is_some() && self.last_activity.elapsed() >= self.timeout {
            self.lock();
        }
        self.key.is_some()
    }
    pub fn generation(&self) -> u64 {
        self.generation
    }
    pub fn touch(&mut self) {
        if self.is_unlocked() {
            self.last_activity = Instant::now();
        }
    }
    pub fn set_lock_timeout(&mut self, timeout: Duration) {
        self.timeout = timeout;
    }
    fn require_unlocked(&mut self) -> Result<()> {
        ensure!(self.is_unlocked(), "vault is locked");
        Ok(())
    }
    fn key(&self) -> Result<&SecretBox<[u8; 32]>> {
        self.key.as_ref().context("vault is locked")
    }

    pub fn list(&mut self) -> Result<Vec<VaultSummary>> {
        self.is_unlocked();
        let mut statement = self.database.connection.prepare(
            "SELECT id,origin,updated_at FROM vault_entries ORDER BY origin,id LIMIT 4097",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(VaultSummary {
                id: row.get(0)?,
                origin: row.get(1)?,
                updated_at: row.get(2)?,
            })
        })?;
        let result = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        ensure!(result.len() <= ENTRY_LIMIT, "vault entry limit exceeded");
        for row in &result {
            validate_id(&row.id)?;
            ensure!(
                canonical_origin(&row.origin)? == row.origin,
                "invalid stored origin"
            );
        }
        Ok(result)
    }

    pub fn search(&mut self, query: &str) -> Result<Vec<VaultSummary>> {
        self.require_unlocked()?;
        ensure!(query.len() <= 1024, "search query exceeds limit");
        let query = Zeroizing::new(query.to_lowercase());
        let mut results = Vec::new();
        for row in self.rows()? {
            let plain = open_row(self.key()?, &self.vault_id, self.epoch, &row)?;
            let username = Zeroizing::new(plain.username.to_lowercase());
            let email = Zeroizing::new(plain.email.to_lowercase());
            if row.origin.contains(query.as_str())
                || username.contains(query.as_str())
                || email.contains(query.as_str())
            {
                results.push(VaultSummary {
                    id: row.id,
                    origin: row.origin,
                    updated_at: row.updated_at,
                });
            }
        }
        Ok(results)
    }
    pub fn save(
        &mut self,
        origin: &str,
        username: &str,
        email: &str,
        password: &str,
        id: Option<&str>,
    ) -> Result<String> {
        self.require_unlocked()?;
        let origin = canonical_origin(origin)?;
        ensure!(
            username.len() <= 32_768 && email.len() <= 32_768 && password.len() <= 32_768,
            "credential field exceeds limit"
        );
        #[derive(Serialize)]
        struct Input<'a> {
            username: &'a str,
            email: &'a str,
            password: &'a str,
        }
        let plaintext = Zeroizing::new(serde_json::to_vec(&Input {
            username,
            email,
            password,
        })?);
        ensure!(plaintext.len() <= PAYLOAD_LIMIT, "credential exceeds limit");
        let id = match id {
            Some(id) => {
                validate_id(id)?;
                let exists: bool = self.database.connection.query_row(
                    "SELECT EXISTS(SELECT 1 FROM vault_entries WHERE id=?1)",
                    [id],
                    |row| row.get(0),
                )?;
                ensure!(exists, "credential was not found");
                id.to_owned()
            }
            None => {
                let count: i64 = self.database.connection.query_row(
                    "SELECT COUNT(*) FROM vault_entries",
                    [],
                    |row| row.get(0),
                )?;
                ensure!(count < ENTRY_LIMIT as i64, "vault entry limit exceeded");
                random_array::<16>()?
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect()
            }
        };
        let nonce = random_array::<24>()?;
        let ciphertext = encrypt(
            self.key()?,
            &nonce,
            &plaintext,
            &row_aad(&self.vault_id, self.epoch, &id, &origin)?,
        )?;
        self.database.connection.execute("INSERT INTO vault_entries(id,origin,nonce,ciphertext,updated_at) VALUES(?1,?2,?3,?4,?5) ON CONFLICT(id) DO UPDATE SET origin=excluded.origin,nonce=excluded.nonce,ciphertext=excluded.ciphertext,updated_at=excluded.updated_at",params![id,origin,nonce.as_slice(),ciphertext,now()?])?;
        Ok(id)
    }

    pub fn delete(&mut self, id: &str) -> Result<()> {
        self.require_unlocked()?;
        validate_id(id)?;
        self.database
            .connection
            .execute("DELETE FROM vault_entries WHERE id=?1", [id])?;
        self.generation = self.generation.wrapping_add(1);
        Ok(())
    }

    /// The native browser must recheck its document and vault generation before using this result.
    pub fn reveal(&mut self, id: &str, origin: &str) -> Result<Credentials> {
        self.require_unlocked()?;
        validate_id(id)?;
        let origin = canonical_origin(origin)?;
        let row = self
            .database
            .connection
            .query_row(
                "SELECT id,origin,nonce,ciphertext,updated_at FROM vault_entries WHERE id=?1",
                [id],
                read_row,
            )
            .optional()?
            .context("credential was not found")?;
        ensure!(
            row.origin == origin,
            "credential origin does not match the current browser origin"
        );
        let plain = open_row(self.key()?, &self.vault_id, self.epoch, &row)?;
        Ok(Credentials {
            username: SecretString::from(plain.username.as_str()),
            email: SecretString::from(plain.email.as_str()),
            password: SecretString::from(plain.password.as_str()),
        })
    }

    pub fn change_master(&mut self, master: Option<&str>) -> Result<()> {
        self.require_unlocked()?;
        if let Some(password) = master {
            validate_passphrase(password)?;
        }
        let epoch = self
            .epoch
            .checked_add(1)
            .context("vault key epoch exhausted")?;
        let key = new_key()?;
        let capsule = protect_key(&key, &self.vault_id, epoch, master)?;
        let mut rows = self.rows()?;
        for row in &mut rows {
            let plaintext = decrypt(
                self.key()?,
                &row.nonce,
                &row.ciphertext,
                &row_aad(&self.vault_id, self.epoch, &row.id, &row.origin)?,
            )?;
            parse_credentials(&plaintext)?;
            row.nonce = random_array::<24>()?.to_vec();
            row.ciphertext = encrypt(
                &key,
                &row.nonce,
                &plaintext,
                &row_aad(&self.vault_id, epoch, &row.id, &row.origin)?,
            )?;
        }
        let nonce = random_array::<24>()?;
        let check = encrypt(&key, &nonce, KEY_CHECK, &header_aad(&self.vault_id, epoch))?;
        let tx = self
            .database
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        for row in &rows {
            tx.execute(
                "UPDATE vault_entries SET nonce=?1,ciphertext=?2 WHERE id=?3",
                params![row.nonce, row.ciphertext, row.id],
            )?;
        }
        tx.execute(
            "UPDATE vault_header SET epoch=?1,capsule=?2,nonce=?3,key_check=?4 WHERE singleton=1",
            params![epoch, capsule, nonce.as_slice(), check],
        )?;
        tx.commit()?;
        self.epoch = epoch;
        self.key = Some(key);
        self.generation = self.generation.wrapping_add(1);
        Ok(())
    }

    pub fn generate(rules: &PasswordRules) -> Result<SecretString> {
        ensure!(
            (8..=128).contains(&rules.length),
            "password length must be between 8 and 128"
        );
        let mut classes: Vec<&[u8]> = Vec::new();
        if rules.uppercase {
            classes.push(b"ABCDEFGHIJKLMNOPQRSTUVWXYZ");
        }
        if rules.lowercase {
            classes.push(b"abcdefghijklmnopqrstuvwxyz");
        }
        if rules.digits {
            classes.push(b"0123456789");
        }
        if rules.symbols {
            classes.push(b"!#$%&()*+,-./:;<=>?@[]^_{|}~");
        }
        ensure!(
            !classes.is_empty(),
            "select at least one password character class"
        );
        let alphabet: Vec<u8> = classes
            .iter()
            .flat_map(|class| class.iter().copied())
            .collect();
        let mut output = Zeroizing::new(Vec::with_capacity(rules.length));
        for class in classes {
            output.push(class[random_index(class.len())?]);
        }
        while output.len() < rules.length {
            output.push(alphabet[random_index(alphabet.len())?]);
        }
        for index in (1..output.len()).rev() {
            let other = random_index(index + 1)?;
            output.swap(index, other);
        }
        let text = std::str::from_utf8(&output).context("invalid generated password")?;
        Ok(SecretString::from(text))
    }

    pub fn export(&mut self, passphrase: &str) -> Result<Vec<u8>> {
        self.require_unlocked()?;
        validate_passphrase(passphrase)?;
        let rows = self.rows()?;
        for row in &rows {
            open_row(self.key()?, &self.vault_id, self.epoch, row)?;
        }
        let json = serde_json::to_vec(&rows)?;
        ensure!(
            json.len() + 56 <= BACKUP_LIMIT,
            "vault backup exceeds limit"
        );
        let mut body = Zeroizing::new(Vec::with_capacity(json.len() + 56));
        body.extend_from_slice(&self.vault_id);
        body.extend_from_slice(&self.epoch.to_le_bytes());
        body.extend_from_slice(self.key()?.expose_secret());
        body.extend_from_slice(&json);
        let salt = random_array::<16>()?;
        let nonce = random_array::<24>()?;
        let key = derive_key(passphrase, &salt)?;
        let mut header = Vec::with_capacity(48);
        header.extend_from_slice(BACKUP_MAGIC);
        header.extend_from_slice(&salt);
        header.extend_from_slice(&nonce);
        let ciphertext = encrypt(&key, &nonce, &body, &header)?;
        header.extend_from_slice(&ciphertext);
        Ok(header)
    }

    /// Replaces all entries; the native UI must confirm replacement before calling.
    pub fn import(&mut self, bytes: &[u8], passphrase: &str) -> Result<usize> {
        self.require_unlocked()?;
        validate_passphrase(passphrase)?;
        ensure!(
            (64..=BACKUP_LIMIT + 64).contains(&bytes.len()) && &bytes[..8] == BACKUP_MAGIC,
            "invalid or unsupported vault backup"
        );
        let key = derive_key(passphrase, &bytes[8..24])?;
        let body = decrypt(&key, &bytes[24..48], &bytes[48..], &bytes[..48])?;
        ensure!(
            body.len() >= 56 && body.len() <= BACKUP_LIMIT,
            "invalid vault backup body"
        );
        let source_id: [u8; 16] = body[..16].try_into()?;
        let source_epoch = i64::from_le_bytes(body[16..24].try_into()?);
        ensure!(source_epoch > 0, "invalid backup key epoch");
        let source_key = key_from_slice(&body[24..56])?;
        let mut rows: Vec<SealedRow> = serde_json::from_slice(&body[56..])
            .map_err(|_| anyhow::anyhow!("invalid vault backup records"))?;
        ensure!(rows.len() <= ENTRY_LIMIT, "backup entry limit exceeded");
        let mut ids = HashSet::new();
        for row in &mut rows {
            validate_id(&row.id)?;
            ensure!(ids.insert(row.id.clone()), "duplicate backup entry");
            ensure!(
                canonical_origin(&row.origin)? == row.origin,
                "invalid backup origin"
            );
            let plaintext = decrypt(
                &source_key,
                &row.nonce,
                &row.ciphertext,
                &row_aad(&source_id, source_epoch, &row.id, &row.origin)?,
            )?;
            parse_credentials(&plaintext)?;
            row.nonce = random_array::<24>()?.to_vec();
            row.ciphertext = encrypt(
                self.key()?,
                &row.nonce,
                &plaintext,
                &row_aad(&self.vault_id, self.epoch, &row.id, &row.origin)?,
            )?;
        }
        let tx = self
            .database
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute("DELETE FROM vault_entries", [])?;
        for row in &rows {
            tx.execute("INSERT INTO vault_entries(id,origin,nonce,ciphertext,updated_at) VALUES(?1,?2,?3,?4,?5)",params![row.id,row.origin,row.nonce,row.ciphertext,row.updated_at])?;
        }
        tx.commit()?;
        self.generation = self.generation.wrapping_add(1);
        Ok(rows.len())
    }

    fn rows(&self) -> Result<Vec<SealedRow>> {
        let mut statement=self.database.connection.prepare("SELECT id,origin,nonce,ciphertext,updated_at FROM vault_entries ORDER BY id LIMIT 4097")?;
        let rows = statement.query_map([], read_row)?;
        let result = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        ensure!(result.len() <= ENTRY_LIMIT, "vault entry limit exceeded");
        ensure!(
            result
                .iter()
                .map(|row| row.ciphertext.len() + row.origin.len() + 128)
                .sum::<usize>()
                <= BACKUP_LIMIT,
            "vault exceeds backup limit"
        );
        Ok(result)
    }
}

fn read_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<SealedRow> {
    Ok(SealedRow {
        id: row.get(0)?,
        origin: row.get(1)?,
        nonce: row.get(2)?,
        ciphertext: row.get(3)?,
        updated_at: row.get(4)?,
    })
}

pub fn canonical_origin(input: &str) -> Result<String> {
    ensure!(input.len() <= 2048, "origin exceeds limit");
    let url = url::Url::parse(input).context("invalid credential origin")?;
    ensure!(
        url.username().is_empty() && url.password().is_none(),
        "credential origin cannot contain user information"
    );
    let loopback = match url.host() {
        Some(url::Host::Domain(host)) => host == "localhost",
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    };
    ensure!(
        url.scheme() == "https" || (url.scheme() == "http" && loopback),
        "credentials require HTTPS or an explicitly approved loopback fixture"
    );
    ensure!(url.host().is_some(), "credential origin needs a host");
    Ok(url.origin().ascii_serialization())
}
fn validate_id(id: &str) -> Result<()> {
    ensure!(
        id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()),
        "invalid credential identifier"
    );
    Ok(())
}
fn validate_passphrase(password: &str) -> Result<()> {
    ensure!(
        !password.is_empty() && password.len() <= 1024,
        "passphrase must contain between 1 and 1024 bytes"
    );
    Ok(())
}
fn row_aad(vault_id: &[u8; 16], epoch: i64, id: &str, origin: &str) -> Result<Vec<u8>> {
    Ok(serde_json::to_vec(&(
        "RustBrAuto/credential/v1",
        vault_id,
        epoch,
        id,
        origin,
    ))?)
}
fn header_aad(vault_id: &[u8; 16], epoch: i64) -> Vec<u8> {
    let mut data = b"RustBrAuto/key/v1".to_vec();
    data.extend_from_slice(vault_id);
    data.extend_from_slice(&epoch.to_le_bytes());
    data
}
fn random_array<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    SysRng
        .try_fill_bytes(&mut bytes)
        .map_err(|_| anyhow::anyhow!("Windows secure randomness is unavailable"))?;
    Ok(bytes)
}
fn new_key() -> Result<SecretBox<[u8; 32]>> {
    let mut key = SecretBox::new(Box::new([0; 32]));
    SysRng
        .try_fill_bytes(key.expose_secret_mut())
        .map_err(|_| anyhow::anyhow!("Windows secure randomness is unavailable"))?;
    Ok(key)
}
fn key_from_slice(bytes: &[u8]) -> Result<SecretBox<[u8; 32]>> {
    ensure!(bytes.len() == 32, "invalid vault key");
    let mut key = SecretBox::new(Box::new([0; 32]));
    key.expose_secret_mut().copy_from_slice(bytes);
    Ok(key)
}
fn random_index(upper: usize) -> Result<usize> {
    ensure!((1..=256).contains(&upper), "invalid random sample range");
    let limit = 256 - (256 % upper);
    loop {
        let value = usize::from(random_array::<1>()?[0]);
        if value < limit {
            return Ok(value % upper);
        }
    }
}
fn derive_key(password: &str, salt: &[u8]) -> Result<SecretBox<[u8; 32]>> {
    validate_passphrase(password)?;
    ensure!(salt.len() == 16, "invalid key salt");
    let params = Params::new(65_536, 3, 4, Some(32))
        .map_err(|_| anyhow::anyhow!("invalid key derivation parameters"))?;
    let mut blocks = Zeroizing::new(Vec::new());
    blocks
        .try_reserve_exact(params.block_count())
        .context("insufficient memory to unlock vault")?;
    blocks.resize(params.block_count(), Block::default());
    let mut key = SecretBox::new(Box::new([0; 32]));
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into_with_memory(
            password.as_bytes(),
            salt,
            key.expose_secret_mut(),
            &mut blocks[..],
        )
        .map_err(|_| anyhow::anyhow!("vault key derivation failed"))?;
    Ok(key)
}
fn encrypt(
    key: &SecretBox<[u8; 32]>,
    nonce: &[u8],
    plaintext: &[u8],
    aad: &[u8],
) -> Result<Vec<u8>> {
    ensure!(nonce.len() == 24, "invalid vault nonce");
    let cipher = XChaCha20Poly1305::new_from_slice(key.expose_secret())
        .map_err(|_| anyhow::anyhow!("invalid vault key"))?;
    cipher
        .encrypt(
            &XNonce::try_from(nonce).map_err(|_| anyhow::anyhow!("invalid vault nonce"))?,
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .map_err(|_| anyhow::anyhow!("vault encryption failed"))
}
fn decrypt(
    key: &SecretBox<[u8; 32]>,
    nonce: &[u8],
    ciphertext: &[u8],
    aad: &[u8],
) -> Result<Zeroizing<Vec<u8>>> {
    ensure!(
        nonce.len() == 24 && ciphertext.len() >= 16 && ciphertext.len() <= BACKUP_LIMIT + 16,
        "invalid encrypted payload"
    );
    let cipher = XChaCha20Poly1305::new_from_slice(key.expose_secret())
        .map_err(|_| anyhow::anyhow!("invalid vault key"))?;
    let bytes = cipher
        .decrypt(
            &XNonce::try_from(nonce).map_err(|_| anyhow::anyhow!("invalid vault nonce"))?,
            Payload {
                msg: ciphertext,
                aad,
            },
        )
        .map_err(|_| anyhow::anyhow!("vault authentication failed"))?;
    Ok(Zeroizing::new(bytes))
}
fn parse_credentials(bytes: &[u8]) -> Result<PlainCredentials> {
    ensure!(
        bytes.len() <= PAYLOAD_LIMIT,
        "credential payload exceeds limit"
    );
    let plain: PlainCredentials =
        serde_json::from_slice(bytes).map_err(|_| anyhow::anyhow!("invalid credential payload"))?;
    ensure!(
        plain.username.len() <= 32_768
            && plain.email.len() <= 32_768
            && plain.password.len() <= 32_768,
        "credential field exceeds limit"
    );
    Ok(plain)
}
fn open_row(
    key: &SecretBox<[u8; 32]>,
    vault_id: &[u8; 16],
    epoch: i64,
    row: &SealedRow,
) -> Result<PlainCredentials> {
    ensure!(
        row.ciphertext.len() <= PAYLOAD_LIMIT + 16,
        "credential payload exceeds limit"
    );
    parse_credentials(&decrypt(
        key,
        &row.nonce,
        &row.ciphertext,
        &row_aad(vault_id, epoch, &row.id, &row.origin)?,
    )?)
}

fn protect_key(
    key: &SecretBox<[u8; 32]>,
    vault_id: &[u8; 16],
    epoch: i64,
    master: Option<&str>,
) -> Result<Vec<u8>> {
    let mut capsule = Zeroizing::new(Vec::with_capacity(114));
    capsule.extend_from_slice(&[1, u8::from(master.is_some())]);
    capsule.extend_from_slice(vault_id);
    capsule.extend_from_slice(&epoch.to_le_bytes());
    match master {
        None => capsule.extend_from_slice(key.expose_secret()),
        Some(password) => {
            let salt = random_array::<16>()?;
            let wrapping_key = derive_key(password, &salt)?;
            let nonce = random_array::<24>()?;
            let ciphertext = encrypt(
                &wrapping_key,
                &nonce,
                key.expose_secret(),
                &header_aad(vault_id, epoch),
            )?;
            capsule.extend_from_slice(&salt);
            capsule.extend_from_slice(&nonce);
            capsule.extend_from_slice(&ciphertext);
        }
    }
    Ok(dpapi(&capsule, true)?.to_vec())
}
fn unprotect_key(
    capsule: &[u8],
    vault_id: &[u8; 16],
    epoch: i64,
    master: Option<&str>,
) -> Result<SecretBox<[u8; 32]>> {
    ensure!(
        !capsule.is_empty() && capsule.len() <= 4096,
        "invalid vault key capsule"
    );
    let capsule = dpapi(capsule, false)?;
    ensure!(
        capsule.len() >= 26
            && capsule[0] == 1
            && &capsule[2..18] == vault_id
            && capsule[18..26] == epoch.to_le_bytes(),
        "invalid vault key capsule"
    );
    match capsule[1] {
        0 => {
            ensure!(capsule.len() == 58, "invalid vault key capsule");
            key_from_slice(&capsule[26..])
        }
        1 => {
            ensure!(capsule.len() == 114, "invalid vault key capsule");
            let password = master.context("master password is required")?;
            let wrapping_key = derive_key(password, &capsule[26..42])?;
            key_from_slice(&decrypt(
                &wrapping_key,
                &capsule[42..66],
                &capsule[66..],
                &header_aad(vault_id, epoch),
            )?)
        }
        _ => bail!("unsupported vault key capsule"),
    }
}

#[cfg(windows)]
fn dpapi(input: &[u8], protect: bool) -> Result<Zeroizing<Vec<u8>>> {
    use windows::{
        Win32::{
            Foundation::{HLOCAL, LocalFree},
            Security::Cryptography::{
                CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
            },
        },
        core::PCWSTR,
    };
    struct NativeBuffer(CRYPT_INTEGER_BLOB);
    impl Drop for NativeBuffer {
        fn drop(&mut self) {
            if !self.0.pbData.is_null() {
                // DPAPI owns this allocation; wipe it before returning it to LocalFree.
                unsafe {
                    std::slice::from_raw_parts_mut(self.0.pbData, self.0.cbData as usize).zeroize();
                    let _ = LocalFree(Some(HLOCAL(self.0.pbData.cast())));
                }
            }
        }
    }
    ensure!(
        !input.is_empty() && input.len() <= 4096,
        "invalid Windows protection payload"
    );
    let input_blob = CRYPT_INTEGER_BLOB {
        cbData: input.len().try_into()?,
        pbData: input.as_ptr().cast_mut(),
    };
    let mut output = NativeBuffer(CRYPT_INTEGER_BLOB::default());
    // Input remains borrowed for the call; all optional pointers are null and prompts are disabled.
    let status = unsafe {
        if protect {
            CryptProtectData(
                &input_blob,
                PCWSTR::null(),
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output.0,
            )
        } else {
            CryptUnprotectData(
                &input_blob,
                None,
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output.0,
            )
        }
    };
    status.map_err(|_| {
        anyhow::anyhow!("Windows could not protect or unlock this vault for the current user")
    })?;
    ensure!(
        !output.0.pbData.is_null() && output.0.cbData > 0 && output.0.cbData <= 4096,
        "invalid Windows protection result"
    );
    // NativeBuffer owns this valid DPAPI result until the copied secret buffer has been created.
    let bytes = unsafe { std::slice::from_raw_parts(output.0.pbData, output.0.cbData as usize) };
    Ok(Zeroizing::new(bytes.to_vec()))
}
#[cfg(not(windows))]
fn dpapi(_input: &[u8], _protect: bool) -> Result<Zeroizing<Vec<u8>>> {
    bail!("the credential vault requires Windows DPAPI")
}
#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::database::test_support::TestFile;
    use secrecy::ExposeSecret;

    #[test]
    fn locked_vault_denies_access_then_binds_every_read_to_the_exact_origin() {
        let mut vault = Vault::open(":memory:").unwrap();
        assert!(!vault.is_unlocked());
        assert!(
            vault
                .save(
                    "https://example.com",
                    "user-canary",
                    "mail-canary",
                    "password-canary",
                    None
                )
                .is_err()
        );
        vault.unlock(None).unwrap();
        let id = vault
            .save(
                "https://EXAMPLE.com/path",
                "user-canary",
                "mail-canary",
                "password-canary",
                None,
            )
            .unwrap();
        assert_eq!(
            vault
                .reveal(&id, "https://example.com:443/login")
                .unwrap()
                .password
                .expose_secret(),
            "password-canary"
        );
        for denied in [
            "https://example.com.evil.test",
            "https://evil.example.com",
            "http://example.com",
            "https://example.com:444",
            "https://user@example.com",
        ] {
            assert!(vault.reveal(&id, denied).is_err(), "accepted {denied}");
        }
        vault.lock();
        assert!(vault.reveal(&id, "https://example.com").is_err());
    }

    #[test]
    fn master_password_survives_restart_and_has_no_passwordless_bypass() {
        let file = TestFile::new();
        let id;
        {
            let mut vault = Vault::open(&file.0).unwrap();
            vault.unlock(None).unwrap();
            id = vault
                .save(
                    "https://example.com",
                    "unique-user-canary",
                    "unique-email-canary",
                    "unique-password-canary",
                    None,
                )
                .unwrap();
            vault.change_master(Some("correct master phrase")).unwrap();
        }
        let bytes = std::fs::read(&file.0).unwrap();
        for secret in [
            "unique-user-canary",
            "unique-email-canary",
            "unique-password-canary",
            "correct master phrase",
        ] {
            assert!(
                !bytes
                    .windows(secret.len())
                    .any(|part| part == secret.as_bytes())
            );
        }
        let mut vault = Vault::open(&file.0).unwrap();
        assert!(vault.unlock(None).is_err());
        assert!(vault.unlock(Some("incorrect")).is_err());
        vault.unlock(Some("correct master phrase")).unwrap();
        assert_eq!(
            vault
                .reveal(&id, "https://example.com")
                .unwrap()
                .username
                .expose_secret(),
            "unique-user-canary"
        );
        vault.change_master(None).unwrap();
        vault.lock();
        vault.unlock(None).unwrap();
    }

    #[test]
    fn authenticated_backup_restores_to_a_different_key_and_bad_import_is_atomic() {
        let mut source = Vault::open(":memory:").unwrap();
        source.unlock(None).unwrap();
        let id = source
            .save(
                "https://example.com",
                "alice",
                "alice@example.com",
                "backup-password",
                None,
            )
            .unwrap();
        let backup = source.export("portable backup passphrase").unwrap();
        let mut destination = Vault::open(":memory:").unwrap();
        destination.unlock(None).unwrap();
        let original = destination
            .save("https://other.example.com", "bob", "", "keep-me", None)
            .unwrap();
        assert!(destination.import(&backup, "wrong").is_err());
        assert_eq!(
            destination
                .reveal(&original, "https://other.example.com")
                .unwrap()
                .password
                .expose_secret(),
            "keep-me"
        );
        destination.database.connection.execute_batch("CREATE TRIGGER reject_restore BEFORE INSERT ON vault_entries BEGIN SELECT RAISE(ABORT,'injected restore failure'); END;").unwrap();
        assert!(
            destination
                .import(&backup, "portable backup passphrase")
                .is_err()
        );
        assert_eq!(
            destination
                .reveal(&original, "https://other.example.com")
                .unwrap()
                .password
                .expose_secret(),
            "keep-me"
        );
        destination
            .database
            .connection
            .execute_batch("DROP TRIGGER reject_restore;")
            .unwrap();
        assert_eq!(
            destination
                .import(&backup, "portable backup passphrase")
                .unwrap(),
            1
        );
        assert_eq!(
            destination
                .reveal(&id, "https://example.com")
                .unwrap()
                .password
                .expose_secret(),
            "backup-password"
        );
        assert!(
            destination
                .reveal(&original, "https://other.example.com")
                .is_err()
        );
        let mut corrupt = backup;
        *corrupt.last_mut().unwrap() ^= 1;
        assert!(
            destination
                .import(&corrupt, "portable backup passphrase")
                .is_err()
        );
        destination.delete(&id).unwrap();
        assert!(destination.list().unwrap().is_empty());
    }

    #[test]
    fn ciphertext_tampering_and_expired_unlocks_fail_closed() {
        let mut vault = Vault::open(":memory:").unwrap();
        vault.unlock(None).unwrap();
        let id = vault
            .save("https://example.com", "alice", "", "secret", None)
            .unwrap();
        vault
            .database
            .connection
            .execute(
                "UPDATE vault_entries SET ciphertext=zeroblob(length(ciphertext)) WHERE id=?1",
                [&id],
            )
            .unwrap();
        assert!(vault.reveal(&id, "https://example.com").is_err());
        assert!(vault.export("do not bless corrupted rows").is_err());
        let generation = vault.generation();
        vault.set_lock_timeout(Duration::ZERO);
        assert!(!vault.is_unlocked());
        assert!(vault.generation() > generation);
    }

    #[test]
    fn search_uses_encrypted_usernames_and_email_but_never_passwords() {
        let mut vault = Vault::open(":memory:").unwrap();
        vault.unlock(None).unwrap();
        let id = vault
            .save(
                "https://example.com",
                "Alice_Smith",
                "private-inbox@example.org",
                "must-not-be-searchable",
                None,
            )
            .unwrap();
        assert_eq!(vault.search("ALICE_SMITH").unwrap()[0].id, id);
        assert_eq!(vault.search("private-inbox").unwrap().len(), 1);
        assert!(vault.search("must-not-be-searchable").unwrap().is_empty());
        vault.lock();
        assert!(vault.search("Alice").is_err());
    }

    #[test]
    fn key_rotation_invalidates_old_keys_and_origin_metadata_is_authenticated() {
        let mut vault = Vault::open(":memory:").unwrap();
        vault.unlock(None).unwrap();
        let id = vault
            .save("https://example.com", "alice", "", "secret", None)
            .unwrap();
        let previous_key = key_from_slice(vault.key().unwrap().expose_secret()).unwrap();
        vault.change_master(None).unwrap();
        let rows = vault.rows().unwrap();
        assert!(open_row(&previous_key, &vault.vault_id, vault.epoch, &rows[0]).is_err());
        assert_eq!(
            vault
                .reveal(&id, "https://example.com")
                .unwrap()
                .password
                .expose_secret(),
            "secret"
        );
        vault
            .database
            .connection
            .execute(
                "UPDATE vault_entries SET origin='https://other.example.com' WHERE id=?1",
                [&id],
            )
            .unwrap();
        assert!(vault.reveal(&id, "https://other.example.com").is_err());
    }
    #[test]
    fn generated_passwords_meet_every_requested_class_and_invalid_policies_fail() {
        let rules = PasswordRules::default();
        for _ in 0..16 {
            let password = Vault::generate(&rules).unwrap();
            let text = password.expose_secret();
            assert_eq!(text.len(), 24);
            assert!(text.bytes().any(|c| c.is_ascii_lowercase()));
            assert!(text.bytes().any(|c| c.is_ascii_uppercase()));
            assert!(text.bytes().any(|c| c.is_ascii_digit()));
            assert!(text.bytes().any(|c| c.is_ascii_punctuation()));
        }
        assert!(Vault::generate(&PasswordRules { length: 0, ..rules }).is_err());
        assert!(
            Vault::generate(&PasswordRules {
                length: 24,
                uppercase: false,
                lowercase: false,
                digits: false,
                symbols: false
            })
            .is_err()
        );
    }
}
