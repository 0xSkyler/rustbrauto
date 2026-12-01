use super::*;
use crate::data::Dataset;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use secrecy::ExposeSecret;
const DATA_ORIGIN: &str = "https://datasets.rustbrauto.invalid";
impl App {
    fn save_dataset(&mut self) -> Result<()> {
        let data = self.dataset.as_ref().context("Import a dataset first")?;
        let bytes = Zeroizing::new(serde_json::to_vec(data)?);
        let mut refs = Vec::new();
        let vault = self.vault.as_mut().context("Unlock vault first")?;
        for chunk in bytes.chunks(24_000) {
            let encoded = Zeroizing::new(STANDARD.encode(chunk));
            match vault.save(DATA_ORIGIN, "dataset", "", &encoded, None) {
                Ok(id) => refs.push(id),
                Err(error) => {
                    for id in &refs {
                        let _ = vault.delete(id);
                    }
                    return Err(error);
                }
            }
        }
        let id = unique_id("dataset");
        let value = json!({"chunks":refs,"rows":data.rows.len(),"columns":data.columns.len(),"created":utc_ms()});
        if let Err(error) = self.db.save("datasets", &id, &value) {
            for id in &refs {
                let _ = vault.delete(id);
            }
            return Err(error);
        }
        self.success("Dataset encrypted in the vault; SQLite contains references only");
        Ok(())
    }
    fn load_dataset(&mut self, value: &Value) -> Result<()> {
        let refs = value["chunks"]
            .as_array()
            .context("Dataset references missing")?;
        anyhow::ensure!(refs.len() <= 128, "Dataset exceeds read budget");
        let vault = self.vault.as_mut().context("Unlock vault first")?;
        let mut bytes = Zeroizing::new(Vec::new());
        for reference in refs {
            let id = reference.as_str().context("Invalid dataset reference")?;
            let credentials = vault.reveal(id, DATA_ORIGIN)?;
            let chunk = Zeroizing::new(STANDARD.decode(credentials.password.expose_secret())?);
            anyhow::ensure!(
                bytes.len() + chunk.len() <= 2_097_152,
                "Dataset exceeds read budget"
            );
            bytes.extend_from_slice(&chunk);
        }
        self.dataset = Some(Dataset::from_json(&bytes)?);
        self.data_row = 0;
        Ok(())
    }
    pub(super) fn data_view(&mut self, ui: &mut egui::Ui) {
        ui.heading("Data manager");
        ui.label("Import CSV or JSON, bind a row to workflow variables and export permitted data. Saved datasets are encrypted; password/token/verification columns are excluded from ordinary exports and workflow variables.");
        if !self.vault.as_mut().is_some_and(Vault::is_unlocked) {
            self.dataset = None;
            ui.label("Unlock the vault to work with local datasets.");
            if ui.button("Open vault").clicked() {
                self.section = Section::Vault;
            }
            return;
        }
        ui.horizontal_wrapped(|ui| {
            if ui.button("Import CSV or JSON").clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("Data", &["csv", "json"])
                    .pick_file()
            {
                let result = (|| -> Result<()> {
                    let bytes = Zeroizing::new(crate::files::read_bounded(&path, 1_048_576)?);
                    self.dataset = Some(
                        if path
                            .extension()
                            .is_some_and(|e| e.eq_ignore_ascii_case("csv"))
                        {
                            Dataset::from_csv(&bytes)?
                        } else {
                            Dataset::from_json(&bytes)?
                        },
                    );
                    self.data_row = 0;
                    Ok(())
                })();
                self.message(result);
            }
            if ui.button("Save encrypted dataset").clicked() {
                let result = self.save_dataset();
                self.message(result);
            }
            for csv in [true, false] {
                if ui
                    .add_enabled(
                        self.dataset.is_some(),
                        egui::Button::new(if csv {
                            "Export public CSV"
                        } else {
                            "Export public JSON"
                        }),
                    )
                    .clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .set_file_name(if csv { "data.csv" } else { "data.json" })
                        .save_file()
                {
                    let result = (|| -> Result<()> {
                        let data = self.dataset.as_ref().context("Dataset missing")?;
                        let bytes = if csv {
                            data.export_csv()?
                        } else {
                            data.export_json()?
                        };
                        crate::files::atomic_write(&path, &bytes)
                    })();
                    self.message(result);
                }
            }
        });
        ui.collapsing("Saved encrypted datasets", |ui| {
            for (id, value) in self.db.list("datasets").unwrap_or_default() {
                ui.horizontal(|ui| {
                    ui.label(format!(
                        "{} • {} rows, {} columns",
                        id, value["rows"], value["columns"]
                    ));
                    if ui.button("Load").clicked() {
                        let result = self.load_dataset(&value);
                        self.message(result);
                    }
                });
            }
        });
        if let Some(data) = self.dataset.as_ref() {
            ui.label(format!(
                "{} rows • {} columns",
                data.rows.len(),
                data.columns.len()
            ));
            ui.add(
                egui::DragValue::new(&mut self.data_row)
                    .range(0..=data.rows.len().saturating_sub(1))
                    .prefix("Row index "),
            );
            if let Ok(row) = data.public_row(self.data_row) {
                egui::Grid::new("data-row").striped(true).show(ui, |ui| {
                    for (column, value) in &row {
                        ui.label(column);
                        ui.label(value);
                        ui.end_row();
                    }
                });
                if ui.button("Append row variables to workflow").clicked() {
                    self.remember_edit();
                    for (name, value) in row {
                        self.workflow.steps.push(Step::new(
                            unique_id("data"),
                            Action::SetVariable {
                                name,
                                value: value.into(),
                            },
                        ));
                    }
                    self.section = Section::Builder;
                }
            }
        }
    }
}
