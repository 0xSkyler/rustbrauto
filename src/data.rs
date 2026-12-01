use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use zeroize::Zeroize;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dataset {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
}
impl Drop for Dataset {
    fn drop(&mut self) {
        self.columns.zeroize();
        self.rows.zeroize();
    }
}
impl Dataset {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.columns.is_empty() && self.columns.len() <= 128 && self.rows.len() <= 10_000,
            "Dataset dimensions exceed the local resource budget"
        );
        let mut names = BTreeSet::new();
        for column in &self.columns {
            ensure!(
                !column.is_empty()
                    && column.len() <= 128
                    && !column.chars().any(char::is_control)
                    && names.insert(column),
                "Invalid or duplicate data column"
            );
        }
        for row in &self.rows {
            ensure!(
                row.len() == self.columns.len() && row.iter().all(|v| v.len() <= 16_384),
                "Invalid data row"
            );
        }
        Ok(())
    }
    pub fn from_csv(bytes: &[u8]) -> Result<Self> {
        ensure!(
            bytes.len() <= 1_048_576,
            "CSV exceeds the local import budget"
        );
        let mut reader = csv::ReaderBuilder::new().flexible(false).from_reader(bytes);
        let columns = reader.headers()?.iter().map(str::to_owned).collect();
        let rows = reader
            .records()
            .take(10_001)
            .map(|r| r.map(|row| row.iter().map(str::to_owned).collect()))
            .collect::<std::result::Result<_, _>>()?;
        let data = Self { columns, rows };
        data.validate()?;
        Ok(data)
    }
    pub fn from_json(bytes: &[u8]) -> Result<Self> {
        ensure!(
            bytes.len() <= 1_048_576,
            "JSON exceeds the local import budget"
        );
        let value: serde_json::Value = serde_json::from_slice(bytes)?;
        let data = if let Some(items) = value.as_array() {
            ensure!(
                !items.is_empty() && items.len() <= 10_000,
                "JSON rows are empty or exceed the budget"
            );
            let first = items[0]
                .as_object()
                .ok_or_else(|| anyhow::anyhow!("JSON rows must be objects"))?;
            let columns: Vec<String> = first.keys().cloned().collect();
            let mut rows = Vec::new();
            for item in items {
                let item = item
                    .as_object()
                    .ok_or_else(|| anyhow::anyhow!("JSON rows must be objects"))?;
                ensure!(
                    item.len() == columns.len() && columns.iter().all(|k| item.contains_key(k)),
                    "JSON rows must have the same columns"
                );
                let mut row = Vec::new();
                for column in &columns {
                    let cell = &item[column];
                    ensure!(
                        !cell.is_array() && !cell.is_object(),
                        "JSON cells must be scalar values"
                    );
                    row.push(cell.as_str().map(str::to_owned).unwrap_or_else(|| {
                        if cell.is_null() {
                            String::new()
                        } else {
                            cell.to_string()
                        }
                    }));
                }
                rows.push(row);
            }
            Self { columns, rows }
        } else {
            serde_json::from_value(value)?
        };
        data.validate()?;
        Ok(data)
    }
    pub fn public_row(&self, index: usize) -> Result<BTreeMap<String, String>> {
        let row = self
            .rows
            .get(index)
            .ok_or_else(|| anyhow::anyhow!("Data row was not found"))?;
        Ok(self
            .columns
            .iter()
            .zip(row)
            .filter(|(column, _)| !sensitive_column(column))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect())
    }
    pub fn export_csv(&self) -> Result<Vec<u8>> {
        let mut writer = csv::Writer::from_writer(Vec::new());
        let selected: Vec<_> = self
            .columns
            .iter()
            .enumerate()
            .filter(|(_, c)| !sensitive_column(c))
            .collect();
        writer.write_record(selected.iter().map(|(_, c)| spreadsheet_cell(c)))?;
        for row in &self.rows {
            writer.write_record(selected.iter().map(|(i, _)| spreadsheet_cell(&row[*i])))?;
        }
        Ok(writer.into_inner()?)
    }
    pub fn export_json(&self) -> Result<Vec<u8>> {
        let rows = (0..self.rows.len())
            .map(|i| self.public_row(i))
            .collect::<Result<Vec<_>>>()?;
        Ok(serde_json::to_vec_pretty(&rows)?)
    }
}
pub fn sensitive_column(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    [
        "password",
        "passwd",
        "pwd",
        "token",
        "secret",
        "otp",
        "verification",
        "credit",
        "cvv",
        "cvc",
        "api_key",
        "private_key",
    ]
    .iter()
    .any(|key| name.contains(key))
}
fn spreadsheet_cell(value: &str) -> String {
    if value
        .trim_start_matches([' ', '\t', '\r', '\n'])
        .starts_with(['=', '+', '-', '@'])
    {
        format!("'{value}")
    } else {
        value.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn imports_quoted_csv_and_excludes_secrets_from_exports() {
        let data = Dataset::from_csv(
            b"name,note,password\nAlice,\"one,two\",secret-canary\nBob,=1+2,hidden\n",
        )
        .unwrap();
        assert_eq!(data.rows[0][1], "one,two");
        let exported = String::from_utf8(data.export_csv().unwrap()).unwrap();
        assert!(!exported.contains("secret-canary"));
        assert!(!exported.contains("password"));
        assert!(exported.contains("'=1+2"));
        assert!(
            !String::from_utf8(data.export_json().unwrap())
                .unwrap()
                .contains("hidden")
        );
    }
    #[test]
    fn import_rejects_duplicate_columns_and_malformed_rows() {
        assert!(Dataset::from_csv(b"name,name\na,b\n").is_err());
        assert!(Dataset::from_csv(b"name,city\na\n").is_err());
        assert!(
            Dataset::from_json(br#"{"columns":["a"],"rows":[["x"]],"grant_all":true}"#).is_err()
        );
    }
}
