use basekeepass::{
    Plugin, PluginDescriptor, Record,
    egui::{Color32, Ui},
};
use std::{
    io::{self, Write},
    path::Path,
};

use basekeepass::{EntryTimes, SelectedEntry, SelectionKind};
basekeepass::export_plugin!(DESCRIPTOR);

pub const DESCRIPTOR: PluginDescriptor = PluginDescriptor {
    name: "theVaultExport",
    start: || {
        Ok(Box::new(Export(
            "theVault 2.0 單筆或多筆 CSV",
            String::new(),
        )))
    },
};

struct Export(&'static str, String);

impl Plugin for Export {
    fn status(&self) -> &str {
        self.0
    }
    fn uses_draft(&self) -> bool {
        true
    }
    fn selection_kind(&self) -> Option<SelectionKind> {
        Some(SelectionKind::Credentials)
    }
    fn supports_folder_export(&self) -> bool {
        true
    }
    fn folder_export_ui(&mut self, ui: &mut Ui, rows: &[SelectedEntry], folders: &[String]) {
        ui.colored_label(
            Color32::from_rgb(160, 48, 42),
            "theVault 2.7 五欄檔案含明文密碼及備註，請存放於安全位置。",
        );
        ui.label("資料夾名稱前綴（選填）");
        ui.text_edit_singleline(&mut self.1);
        if ui
            .button(format!("匯出 {} 筆明文 CSV（2.7）", rows.len()))
            .clicked()
            && let Some(path) = rfd::FileDialog::new()
                .set_title("匯出至 theVault 2.7")
                .add_filter("CSV", &["csv"])
                .set_file_name("theVault.csv")
                .save_file()
        {
            self.0 = match save27(rows, folders, &self.1, &path) {
                Ok(()) => "已匯出五欄明文 CSV。",
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => "檔案已存在，請改用新檔名。",
                Err(_) => "匯出失敗，請檢查副檔名、權限或可用空間。",
            };
        }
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
            Color32::from_rgb(160, 48, 42),
            "CSV 包含明文密碼。請妥善保管，只用 theVault 或純文字編輯器開啟。",
        );
        ui.label(format!(
            "將匯出 {} 筆。Folder 依原版 2.0 規則寫入 Unknown。",
            records.len()
        ));
        if ui.button("匯出明文 CSV").clicked()
            && let Some(path) = rfd::FileDialog::new()
                .set_title("匯出至 theVault 2.0")
                .add_filter("CSV", &["csv"])
                .set_file_name("theVault.csv")
                .save_file()
        {
            self.0 = match save(records, &path) {
                Ok(()) => "已匯出選取的明文資料。",
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    "檔案已存在，請改用新的檔名。"
                }
                Err(_) => "匯出失敗，請檢查副檔名、權限或可用空間。",
            };
        }
    }
}

fn output(path: &Path) -> io::Result<tempfile::NamedTempFile> {
    if !path
        .extension()
        .is_some_and(|suffix| suffix.eq_ignore_ascii_case("csv"))
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    tempfile::NamedTempFile::new_in(path.parent().ok_or(io::ErrorKind::InvalidInput)?)
}

fn save27(rows: &[SelectedEntry], folders: &[String], prefix: &str, path: &Path) -> io::Result<()> {
    if rows.is_empty() || rows.len() != folders.len() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut file = output(path)?;
    file.write_all(b"\"Folder\",\"Title\",\"Username\",\"Password\",\"Notes\"\r\n")?;
    for (row, folder) in rows.iter().zip(folders) {
        let entry = &row.record;
        let name = format!("{prefix}{folder}");
        for (i, value) in [
            &name,
            &entry.title,
            &entry.username,
            &entry.password,
            &entry.notes,
        ]
        .into_iter()
        .enumerate()
        {
            if i > 0 {
                file.write_all(b",")?;
            }
            file.write_all(b"\"")?;
            for part in value.split_inclusive('"') {
                file.write_all(part.as_bytes())?;
                if part.ends_with('"') {
                    file.write_all(b"\"")?;
                }
            }
            file.write_all(b"\"")?;
        }
        file.write_all(b"\r\n")?;
    }
    file.as_file().sync_all()?;
    file.persist_noclobber(path).map_err(|e| e.error)?;
    Ok(())
}

fn save(records: &[&Record], path: &Path) -> io::Result<()> {
    if records.is_empty() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut file = output(path)?;
    file.write_all(b"\"Folder\",\"Title\",\"Username\",\"Password\"\r\n")?;
    for record in records {
        file.write_all(b"\"Unknown\"")?;
        for field in [&record.title, &record.username, &record.password] {
            file.write_all(b",\"")?;
            // theVault 2.0 以反斜線跳脫雙引號與反斜線。
            let mut rest = field.as_str();
            while let Some(index) = rest.find(['\\', '"']) {
                file.write_all(&rest.as_bytes()[..index])?;
                file.write_all(b"\\")?;
                file.write_all(&rest.as_bytes()[index..index + 1])?;
                rest = &rest[index + 1..];
            }
            file.write_all(rest.as_bytes())?;
            file.write_all(b"\"")?;
        }
        file.write_all(b"\r\n")?;
    }
    file.as_file().sync_all()?;
    file.persist_noclobber(path).map_err(|e| e.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn extended_export_requires_matching_groups_and_escapes_quoted_notes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v27.csv");
        let mut record = Record::default();
        record.title = "one".into();
        record.url = "omit".into();
        record.notes = "含\"引號\"\n說明".into();
        let rows = [SelectedEntry {
            record,
            times: None,
        }];
        let groups = ["群組".into()];
        assert!(save27(&rows, &[], "folder-", &path).is_err());
        save27(&rows, &groups, "folder-", &path).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "\"Folder\",\"Title\",\"Username\",\"Password\",\"Notes\"\r\n\"folder-群組\",\"one\",\"\",\"\",\"含\"\"引號\"\"\n說明\"\r\n"
        );
        assert!(save27(&rows, &groups, "", &path).is_err());
    }
    #[test]
    fn group_export_preserves_order_and_escapes_adjacent_delimiters() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("群組.CSV");
        assert!(save(&[], &file).is_err() && !file.exists());
        let mut first = Record::default();
        first.title = "🔐B".into();
        first.password = "\\\"".into();
        let mut second = Record::default();
        second.title = "A\r\n測試".into();
        save(&[&first, &second], &file).unwrap();
        let result = std::fs::read_to_string(file).unwrap();
        let expected = format!(
            "\"Folder\",\"Title\",\"Username\",\"Password\"\r\n\"Unknown\",\"🔐B\",\"\",\"{}\"\r\n\"Unknown\",\"A\r\n測試\",\"\",\"\"\r\n",
            r#"\\\""#
        );
        assert_eq!(result, expected);
    }
    #[test]
    fn writes_only_v200_fields_with_original_escaping_and_never_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("theVault.csv");
        let mut record = Record {
            title: "信箱,帳號".into(),
            username: "domain\\alice".into(),
            password: "x\"y\nz".into(),
            url: "不匯出網址".into(),
            notes: "不匯出備註".into(),
        };
        save(&[&record, &Record::default()], &path).unwrap();
        let before = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            before,
            "\"Folder\",\"Title\",\"Username\",\"Password\"\r\n\"Unknown\",\"信箱,帳號\",\"domain\\\\alice\",\"x\\\"y\nz\"\r\n\"Unknown\",\"\",\"\",\"\"\r\n"
        );
        record.title.clear();
        assert!(save(&[&record], &path).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
        assert!(save(&[&record], &dir.path().join("wrong.txt")).is_err());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
