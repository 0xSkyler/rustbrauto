use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde_json::Value;
use std::{
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const JSON_LIMIT: usize = 1_048_576;
const ROW_LIMIT: usize = 4096;
const SCHEMA_VERSION: i64 = 1;

pub struct Database {
    pub(crate) connection: Connection,
}

impl Database {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let had_data = path.metadata().is_ok_and(|m| m.len() > 0);
        let mut connection =
            Connection::open(path).context("could not open application database")?;
        let version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
        ensure!(
            version <= SCHEMA_VERSION,
            "database was created by a newer application"
        );
        connection.busy_timeout(Duration::from_secs(3))?;
        connection.execute_batch("PRAGMA foreign_keys=ON; PRAGMA synchronous=FULL; PRAGMA secure_delete=ON; PRAGMA trusted_schema=OFF;")?;
        if version < SCHEMA_VERSION {
            if had_data {
                let snapshot = path.with_extension(format!(
                    "pre-migration-{}.sqlite3",
                    SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
                ));
                ensure!(!snapshot.exists(), "migration snapshot already exists");
                connection
                    .backup(rusqlite::MAIN_DB, &snapshot, rusqlite::backup::NO_PROGRESS)
                    .context("could not snapshot database before migration")?;
            }
            let transaction =
                connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            transaction.execute_batch(
                "CREATE TABLE records(collection TEXT NOT NULL,id TEXT NOT NULL,json TEXT NOT NULL CHECK(length(json)<=1048576),updated_at INTEGER NOT NULL,PRIMARY KEY(collection,id));
                 CREATE TABLE workflow_revisions(workflow_id TEXT NOT NULL,revision INTEGER NOT NULL,json TEXT NOT NULL CHECK(length(json)<=1048576),created_at INTEGER NOT NULL,PRIMARY KEY(workflow_id,revision));
                 CREATE TABLE execution_journal(sequence INTEGER PRIMARY KEY AUTOINCREMENT,run_id TEXT NOT NULL,json TEXT NOT NULL CHECK(length(json)<=1048576),created_at INTEGER NOT NULL);
                 CREATE INDEX journal_run ON execution_journal(run_id,sequence);
                 CREATE TABLE vault_header(singleton INTEGER PRIMARY KEY CHECK(singleton=1),vault_id BLOB NOT NULL CHECK(length(vault_id)=16),epoch INTEGER NOT NULL CHECK(epoch>0),capsule BLOB NOT NULL CHECK(length(capsule)<=4096),nonce BLOB NOT NULL CHECK(length(nonce)=24),key_check BLOB NOT NULL);
                 CREATE TABLE vault_entries(id TEXT PRIMARY KEY CHECK(length(id)=32),origin TEXT NOT NULL CHECK(length(origin)<=2048),nonce BLOB NOT NULL UNIQUE CHECK(length(nonce)=24),ciphertext BLOB NOT NULL CHECK(length(ciphertext) BETWEEN 16 AND 65552),updated_at INTEGER NOT NULL);"
            )?;
            transaction.pragma_update(None, "user_version", SCHEMA_VERSION)?;
            transaction.commit()?;
        }
        Ok(Self { connection })
    }

    pub fn save(&self, collection: &str, id: &str, value: &Value) -> Result<()> {
        validate_key(collection, id)?;
        let json = encode(value)?;
        self.connection.execute("INSERT INTO records(collection,id,json,updated_at) VALUES(?1,?2,?3,?4) ON CONFLICT(collection,id) DO UPDATE SET json=excluded.json,updated_at=excluded.updated_at",params![collection,id,json,now()?])?;
        Ok(())
    }
    pub fn load(&self, collection: &str, id: &str) -> Result<Option<Value>> {
        validate_key(collection, id)?;
        let text: Option<String> = self
            .connection
            .query_row(
                "SELECT json FROM records WHERE collection=?1 AND id=?2",
                params![collection, id],
                |row| row.get(0),
            )
            .optional()?;
        text.map(|text| decode(&text)).transpose()
    }
    pub fn list(&self, collection: &str) -> Result<Vec<(String, Value)>> {
        validate_key(collection, "list")?;
        let mut statement = self
            .connection
            .prepare("SELECT id,json FROM records WHERE collection=?1 ORDER BY id LIMIT 4097")?;
        let rows = statement.query_map([collection], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut values = Vec::new();
        let mut total = 0;
        for row in rows {
            let (id, text) = row?;
            total += text.len();
            ensure!(
                values.len() < ROW_LIMIT && total <= 16 * JSON_LIMIT,
                "record list exceeds limit; narrow the collection"
            );
            values.push((id, decode(&text)?));
        }
        Ok(values)
    }
    pub fn delete(&self, collection: &str, id: &str) -> Result<bool> {
        validate_key(collection, id)?;
        Ok(self.connection.execute(
            "DELETE FROM records WHERE collection=?1 AND id=?2",
            params![collection, id],
        )? > 0)
    }
    pub fn save_revision(&mut self, workflow_id: &str, value: &Value) -> Result<i64> {
        validate_key("workflow", workflow_id)?;
        let json = encode(value)?;
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let revision: i64 = tx.query_row(
            "SELECT COALESCE(MAX(revision),0)+1 FROM workflow_revisions WHERE workflow_id=?1",
            [workflow_id],
            |row| row.get(0),
        )?;
        tx.execute("INSERT INTO workflow_revisions(workflow_id,revision,json,created_at) VALUES(?1,?2,?3,?4)",params![workflow_id,revision,json,now()?])?;
        tx.commit()?;
        Ok(revision)
    }
    pub fn revisions(&self, workflow_id: &str) -> Result<Vec<(i64, Value)>> {
        validate_key("workflow", workflow_id)?;
        let mut statement = self.connection.prepare("SELECT revision,json FROM workflow_revisions WHERE workflow_id=?1 ORDER BY revision LIMIT 4097")?;
        let rows = statement.query_map([workflow_id], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut result = Vec::new();
        let mut total = 0;
        for row in rows {
            let (revision, text) = row?;
            total += text.len();
            ensure!(
                result.len() < ROW_LIMIT && total <= 16 * JSON_LIMIT,
                "revision list exceeds limit"
            );
            result.push((revision, decode(&text)?));
        }
        Ok(result)
    }
    pub fn append_journal(&self, run_id: &str, value: &Value) -> Result<i64> {
        validate_key("run", run_id)?;
        let json = encode(value)?;
        self.connection.execute(
            "INSERT INTO execution_journal(run_id,json,created_at) VALUES(?1,?2,?3)",
            params![run_id, json, now()?],
        )?;
        Ok(self.connection.last_insert_rowid())
    }
    pub fn journal(&self, run_id: &str) -> Result<Vec<Value>> {
        validate_key("run", run_id)?;
        let mut statement = self.connection.prepare(
            "SELECT json FROM execution_journal WHERE run_id=?1 ORDER BY sequence LIMIT 4097",
        )?;
        let rows = statement.query_map([run_id], |row| row.get::<_, String>(0))?;
        let mut result = Vec::new();
        let mut total = 0;
        for row in rows {
            let text = row?;
            total += text.len();
            ensure!(
                result.len() < ROW_LIMIT && total <= 16 * JSON_LIMIT,
                "journal list exceeds limit"
            );
            result.push(decode(&text)?);
        }
        Ok(result)
    }
}

pub(crate) fn now() -> Result<i64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)?
        .as_secs()
        .try_into()?)
}
fn validate_key(collection: &str, id: &str) -> Result<()> {
    ensure!(
        !collection.is_empty()
            && collection.len() <= 64
            && collection
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b)),
        "invalid collection"
    );
    ensure!(
        !id.is_empty() && id.len() <= 128 && !id.chars().any(char::is_control),
        "invalid record identifier"
    );
    Ok(())
}
fn encode(value: &Value) -> Result<String> {
    validate_json(value)?;
    let text = serde_json::to_string(value)?;
    ensure!(text.len() <= JSON_LIMIT, "JSON record exceeds limit");
    Ok(text)
}
fn decode(text: &str) -> Result<Value> {
    ensure!(text.len() <= JSON_LIMIT, "JSON record exceeds limit");
    let value = serde_json::from_str(text).context("invalid stored JSON record")?;
    validate_json(&value)?;
    Ok(value)
}
fn validate_json(value: &Value) -> Result<()> {
    let mut pending = vec![(value, 0usize)];
    let mut nodes = 0usize;
    let mut text_bytes = 0usize;
    while let Some((value, depth)) = pending.pop() {
        nodes += 1;
        ensure!(
            depth <= 64 && nodes <= 65_536,
            "JSON structure exceeds limit"
        );
        match value {
            Value::Array(values) => {
                ensure!(
                    nodes + pending.len() + values.len() <= 65_536,
                    "JSON structure exceeds limit"
                );
                pending.extend(values.iter().map(|value| (value, depth + 1)));
            }
            Value::Object(values) => {
                ensure!(
                    nodes + pending.len() + values.len() <= 65_536,
                    "JSON structure exceeds limit"
                );
                text_bytes += values.keys().map(String::len).sum::<usize>();
                pending.extend(values.values().map(|value| (value, depth + 1)));
            }
            Value::String(text) => text_bytes += text.len(),
            _ => {}
        }
        ensure!(text_bytes <= JSON_LIMIT, "JSON text exceeds limit");
    }
    Ok(())
}
#[cfg(test)]
pub(crate) mod test_support {
    use std::{
        path::PathBuf,
        sync::atomic::{AtomicU64, Ordering},
        time::{SystemTime, UNIX_EPOCH},
    };
    static NEXT: AtomicU64 = AtomicU64::new(0);
    pub struct TestFile(pub PathBuf);
    impl TestFile {
        pub fn new() -> Self {
            Self(std::env::temp_dir().join(format!(
                    "rustbrauto-{}-{}-{}.db",
                    std::process::id(),
                    SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap()
                        .as_nanos(),
                    NEXT.fetch_add(1, Ordering::Relaxed)
                )))
        }
    }
    impl Drop for TestFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn records_persist_and_delete_without_crossing_collections() {
        let file = test_support::TestFile::new();
        {
            let db = Database::open(&file.0).unwrap();
            db.save("workflow", "one", &json!({"name":"example"}))
                .unwrap();
            db.save("settings", "one", &json!({"theme":"dark"}))
                .unwrap();
        }
        let db = Database::open(&file.0).unwrap();
        assert_eq!(
            db.load("workflow", "one").unwrap(),
            Some(json!({"name":"example"}))
        );
        assert_eq!(db.list("workflow").unwrap().len(), 1);
        assert!(db.delete("workflow", "one").unwrap());
        assert!(!db.delete("workflow", "one").unwrap());
        assert!(db.load("settings", "one").unwrap().is_some());
    }

    #[test]
    fn revisions_and_journal_preserve_order_and_reject_oversized_records() {
        let mut db = Database::open(":memory:").unwrap();
        assert_eq!(db.save_revision("flow", &json!({"v":1})).unwrap(), 1);
        assert_eq!(db.save_revision("flow", &json!({"v":2})).unwrap(), 2);
        assert_eq!(
            db.revisions("flow").unwrap(),
            vec![(1, json!({"v":1})), (2, json!({"v":2}))]
        );
        db.append_journal("run", &json!({"state":"before_submit"}))
            .unwrap();
        db.append_journal("run", &json!({"state":"needs_review"}))
            .unwrap();
        assert_eq!(
            db.journal("run").unwrap()[1],
            json!({"state":"needs_review"})
        );
        assert!(
            db.save("workflow", "large", &json!("x".repeat(1_048_577)))
                .is_err()
        );
    }

    #[test]
    fn deeply_nested_json_is_rejected_before_serializing() {
        let db = Database::open(":memory:").unwrap();
        let mut value = serde_json::json!(0);
        for _ in 0..70 {
            value = serde_json::json!([value]);
        }
        assert!(db.save("workflow", "deep", &value).is_err());
    }
    #[test]
    fn failed_migration_rolls_back_earlier_statements_and_retains_original_data() {
        let file = test_support::TestFile::new();
        {
            let connection = Connection::open(&file.0).unwrap();
            connection.execute_batch("CREATE TABLE workflow_revisions(sentinel TEXT); INSERT INTO workflow_revisions VALUES('retained');").unwrap();
        }
        assert!(Database::open(&file.0).is_err());
        let connection = Connection::open(&file.0).unwrap();
        let retained: String = connection
            .query_row("SELECT sentinel FROM workflow_revisions", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(retained, "retained");
        let records: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE name='records'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(records, 0);
        assert_eq!(
            connection
                .pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
                .unwrap(),
            0
        );
    }
    #[test]
    fn opening_a_future_schema_leaves_it_untouched() {
        let file = test_support::TestFile::new();
        {
            let connection = Connection::open(&file.0).unwrap();
            connection.pragma_update(None, "user_version", 999).unwrap();
        }
        assert!(Database::open(&file.0).is_err());
        let connection = Connection::open(&file.0).unwrap();
        assert_eq!(
            connection
                .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
                .unwrap(),
            999
        );
    }
}
