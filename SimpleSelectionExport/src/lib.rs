use basekeepass::{Plugin, PluginDescriptor, Record, egui::Ui};
use std::{
    io::{self, Write},
    path::Path,
};

use basekeepass::{EntryTimes, SelectedEntry, SelectionKind};
basekeepass::export_plugin!(DESCRIPTOR);

pub const DESCRIPTOR: PluginDescriptor = PluginDescriptor {
    name: "SimpleSelectionExport",
    start: || Ok(Box::new(Export("匯出單筆或多筆 TXT / CSV"))),
};

struct Export(&'static str);

impl Plugin for Export {
    fn status(&self) -> &str {
        self.0
    }
    fn uses_draft(&self) -> bool {
        true
    }
    fn selection_kind(&self) -> Option<SelectionKind> {
        Some(SelectionKind::Export)
    }
    fn selection_ui(&mut self, ui: &mut Ui, rows: &[SelectedEntry]) -> Option<Vec<EntryTimes>> {
        self.buttons(ui, &rows.iter().map(|r| &r.record).collect::<Vec<_>>());
        None
    }
    fn ui(&mut self, ui: &mut Ui, draft: Option<&mut Record>) -> bool {
        let Some(record) = draft else {
            ui.label("可分享目前草稿，或多選已儲存的項目。");
            return false;
        };
        self.buttons(ui, &[record]);
        false
    }
}
impl Export {
    fn buttons(&mut self, ui: &mut Ui, records: &[&Record]) {
        if records.is_empty() {
            return;
        }
        ui.colored_label(
            basekeepass::egui::Color32::from_rgb(160, 48, 42),
            "檔案含明文密碼及備註。請存放於安全位置，並用純文字檢視，以免執行試算表公式。",
        );
        ui.label(format!("將按清單順序匯出 {} 筆。", records.len()));
        ui.collapsing("核對匯出順序（只列出標題）", |ui| {
            basekeepass::egui::ScrollArea::vertical()
                .max_height(basekeepass::list_height(ui, 1))
                .show(ui, |ui| {
                    for (index, r) in records.iter().enumerate() {
                        ui.label(format!("{}. {}", index + 1, r.title));
                    }
                });
        });
        ui.horizontal(|ui| {
            for (label, ext) in [("匯出明文 TXT", "txt"), ("匯出明文 CSV", "csv")] {
                if ui.button(label).clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .set_title(label)
                        .add_filter(label, &[ext])
                        .set_file_name(format!("entry.{ext}"))
                        .save_file()
                {
                    let path = with_extension(path, ext);
                    self.0 = match save(records, &path, ext) {
                        Ok(()) => "已匯出選取的明文資料。",
                        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                            "檔案已存在，請改用新的檔名。"
                        }
                        Err(_) => "匯出失敗，請檢查副檔名、權限或可用空間。",
                    };
                }
            }
        });
    }
}

fn with_extension(mut path: std::path::PathBuf, ext: &str) -> std::path::PathBuf {
    if path.extension().is_none() {
        path.set_extension(ext);
    }
    path
}

fn save(records: &[&Record], path: &Path, ext: &str) -> io::Result<()> {
    if records.is_empty() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    if !path
        .extension()
        .is_some_and(|suffix| suffix.eq_ignore_ascii_case(ext))
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let folder = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let mut file = tempfile::NamedTempFile::new_in(folder)?;
    if ext == "csv" {
        file.write_all(b"Title,Username,Password,Url,Notes\r\n")?;
    }
    for record in records {
        let fields = [
            &record.title,
            &record.username,
            &record.password,
            &record.url,
            &record.notes,
        ];
        match ext {
            "csv" => {
                for (index, field) in fields.iter().enumerate() {
                    if index > 0 {
                        file.write_all(b",")?;
                    }
                    if field.contains([',', '"', '\r', '\n'])
                        || field.starts_with(' ')
                        || field.ends_with(' ')
                    {
                        file.write_all(b"\"")?;
                        for part in field.split_inclusive('"') {
                            file.write_all(part.as_bytes())?;
                            if part.ends_with('"') {
                                file.write_all(b"\"")?;
                            }
                        }
                        file.write_all(b"\"")?;
                    } else {
                        file.write_all(field.as_bytes())?;
                    }
                }
                file.write_all(b"\r\n")?;
            }
            "txt" => {
                for (name, value) in ["Title", "Username", "Password", "Url", "Notes"]
                    .into_iter()
                    .zip(fields)
                {
                    write!(file, "{name}: {value}\r\n")?;
                }
                file.write_all(
                    b"----------------------------------------------------------\r\n\r\n",
                )?;
            }
            _ => return Err(io::ErrorKind::InvalidInput.into()),
        }
    }
    file.as_file().sync_all()?;
    file.persist_noclobber(path).map_err(|err| err.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn default_extension_preserves_existing_suffix_and_blank_raw_fields() {
        let dir = tempfile::tempdir().unwrap();
        let path = with_extension(dir.path().join("test"), "csv");
        assert_eq!(path, dir.path().join("test.csv"));
        assert_eq!(with_extension(path.clone(), "txt"), path);
        let mut record = Record::default();
        record.password = "{REF:P@I:test}".into();
        save(&[&record], &path, "csv").unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "Title,Username,Password,Url,Notes\r\n,,{REF:P@I:test},,\r\n"
        );
    }
    #[test]
    fn export_keeps_selection_order_duplicates_and_utf8_crlf() {
        let dir = tempfile::tempdir().unwrap();
        for ext in ["txt", "csv"] {
            let file = dir.path().join(format!("資料.{}", ext.to_uppercase()));
            assert!(save(&[], &file, ext).is_err() && !file.exists());
            let mut first = Record::default();
            first.title = "🔐 -B".into();
            first.notes = "甲\r\n乙".into();
            let mut other = Record::default();
            other.title = "A".into();
            save(&[&first, &other, &first], &file, ext).unwrap();
            let bytes = std::fs::read_to_string(file).unwrap();
            let row = if ext == "csv" {
                "🔐 -B,,,,\"甲\r\n乙\"\r\n"
            } else {
                "Title: 🔐 -B\r\n"
            };
            assert_eq!(bytes.matches(row).count(), 2);
            let parts: Vec<_> = bytes.split(row).collect();
            assert!(parts[1].contains(if ext == "csv" {
                "A,,,,\r\n"
            } else {
                "Title: A\r\n"
            }));
        }
    }
    #[test]
    fn exports_five_fields_and_preserves_existing_files() {
        let dir = tempfile::tempdir().unwrap();
        let mut data = Record {
            title: "信箱,測試".into(),
            username: "alice".into(),
            password: "\"pw\"".into(),
            url: "https://example.invalid".into(),
            notes: "a\nb".into(),
        };
        let csv = dir.path().join("entry.csv");
        let txt = dir.path().join("entry.txt");
        let mut second = Record::default();
        second.title = " spaced ".into();
        save(&[&data, &second], &csv, "csv").unwrap();
        save(&[&data, &second], &txt, "txt").unwrap();
        let before = std::fs::read_to_string(&csv).unwrap();
        assert_eq!(
            before,
            "Title,Username,Password,Url,Notes\r\n\"信箱,測試\",alice,\"\"\"pw\"\"\",https://example.invalid,\"a\nb\"\r\n\" spaced \",,,,\r\n"
        );
        assert_eq!(
            std::fs::read_to_string(&txt).unwrap(),
            "Title: 信箱,測試\r\nUsername: alice\r\nPassword: \"pw\"\r\nUrl: https://example.invalid\r\nNotes: a\nb\r\n----------------------------------------------------------\r\n\r\nTitle:  spaced \r\nUsername: \r\nPassword: \r\nUrl: \r\nNotes: \r\n----------------------------------------------------------\r\n\r\n"
        );
        data.title = "改名".into();
        assert!(save(&[&data], &csv, "csv").is_err());
        assert_eq!(std::fs::read_to_string(csv).unwrap(), before);
        assert!(save(&[&data], &dir.path().join("forbidden.exe"), "txt").is_err());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    }
}
