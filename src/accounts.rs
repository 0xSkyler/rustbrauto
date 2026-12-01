use crate::database::Database;
use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegistrationStatus {
    Pending,
    Submitted,
    Verified,
    NeedsReview,
    Failed,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountEventKind {
    Created,
    RegistrationSubmitted,
    EmailVerified,
    LoginSucceeded,
    NeedsReview,
    Failed,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountEvent {
    pub at: i64,
    pub kind: AccountEventKind,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Account {
    pub id: String,
    pub website: String,
    pub credential_ref: String,
    pub status: RegistrationStatus,
    pub created_at: i64,
    pub history: Vec<AccountEvent>,
}
pub struct AccountStore {
    database: Database,
}
impl AccountStore {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Ok(Self {
            database: Database::open(path)?,
        })
    }
    pub fn save(&self, account: &Account) -> Result<()> {
        validate(account)?;
        let mut account = account.clone();
        account.website = crate::vault::canonical_origin(&account.website)?;
        self.database
            .save("accounts", &account.id, &serde_json::to_value(&account)?)
    }
    pub fn get(&self, id: &str) -> Result<Option<Account>> {
        self.database.load("accounts", id)?.map(decode).transpose()
    }
    pub fn list(&self) -> Result<Vec<Account>> {
        self.database
            .list("accounts")?
            .into_iter()
            .map(|(_, value)| decode(value))
            .collect()
    }
    pub fn delete(&self, id: &str) -> Result<bool> {
        self.database.delete("accounts", id)
    }
}
fn decode(value: serde_json::Value) -> Result<Account> {
    let account: Account =
        serde_json::from_value(value).map_err(|_| anyhow::anyhow!("invalid account metadata"))?;
    validate(&account)?;
    Ok(account)
}
fn validate(account: &Account) -> Result<()> {
    if account.id.is_empty() || account.id.len() > 128 || account.id.chars().any(char::is_control) {
        bail!("invalid account identifier");
    }
    if account.credential_ref.len() != 32
        || !account
            .credential_ref
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
    {
        bail!("invalid account credential reference");
    }
    crate::vault::canonical_origin(&account.website)?;
    if account.created_at < 0
        || account.history.len() > 512
        || account.history.iter().any(|event| event.at < 0)
    {
        bail!("invalid account history");
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn account_roundtrip_uses_only_a_secure_reference_and_bounded_history() {
        let store = AccountStore::open(":memory:").unwrap();
        let mut account = Account {
            id: "account-one".into(),
            website: "https://example.com".into(),
            credential_ref: "0123456789abcdef0123456789abcdef".into(),
            status: RegistrationStatus::Pending,
            created_at: 1,
            history: vec![AccountEvent {
                at: 1,
                kind: AccountEventKind::Created,
            }],
        };
        store.save(&account).unwrap();
        assert_eq!(
            store.get("account-one").unwrap().unwrap().credential_ref,
            "0123456789abcdef0123456789abcdef"
        );
        assert_eq!(store.list().unwrap().len(), 1);
        account.history.resize(
            513,
            AccountEvent {
                at: 2,
                kind: AccountEventKind::Failed,
            },
        );
        assert!(store.save(&account).is_err());
        assert!(store.delete("account-one").unwrap());
        assert!(store.get("account-one").unwrap().is_none());
    }
    #[test]
    fn imported_account_metadata_refuses_plaintext_credentials() {
        let value = serde_json::json!({"id":"a","website":"https://example.com","credential_ref":"0123456789abcdef0123456789abcdef","status":"pending","created_at":1,"history":[],"password":"must not survive"});
        assert!(serde_json::from_value::<Account>(value).is_err());
    }
}
