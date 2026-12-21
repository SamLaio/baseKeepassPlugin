mod schema;

use basekeepass::{
    DetailKind, EntryDetails, Plugin, PluginDescriptor, Record,
    egui::{Grid, TextEdit, Ui},
};

basekeepass::export_plugin!(DESCRIPTOR);

pub const DESCRIPTOR: PluginDescriptor = PluginDescriptor {
    name: "KPEntryTemplates",
    start: || Ok(Box::<Template>::default()),
};

#[derive(Default)]
struct Template {
    pair: schema::PasswordPair,
    defaults: Record,
    overwrite: bool,
    new_field: String,
}

const NAMES: [&str; 4] = ["標題", "帳號", "網址", "備註"];

fn fields(record: &Record) -> [&str; 4] {
    [&record.title, &record.username, &record.url, &record.notes]
}

impl Template {
    fn changes(&self, draft: &Record) -> Vec<usize> {
        let current = fields(draft);
        let values = fields(&self.defaults);
        (0..NAMES.len())
            .filter(|&i| {
                !values[i].trim().is_empty()
                    && values[i] != current[i]
                    && (current[i].is_empty() || self.overwrite)
            })
            .collect()
    }

    fn apply(&mut self, draft: &mut Record) -> bool {
        let changes = self.changes(draft);
        let values = fields(&self.defaults);
        let targets = [
            &mut draft.title,
            &mut draft.username,
            &mut draft.url,
            &mut draft.notes,
        ];
        for &i in &changes {
            *targets[i] = values[i].into();
        }
        self.overwrite = false;
        !changes.is_empty()
    }
}

impl Plugin for Template {
    fn status(&self) -> &str {
        "套用既有範本的欄位，或暫時填入預設值。修改後請儲存草稿。"
    }
    fn uses_draft(&self) -> bool {
        true
    }
    fn detail_kind(&self) -> Option<DetailKind> {
        Some(DetailKind::Template)
    }
    fn details_ui(&mut self, ui: &mut Ui, draft: &mut Record, data: &mut EntryDetails<'_>) {
        if !data.read_only && schema::design(ui, data.fields, &mut self.new_field) {
            return;
        }
        schema::render(ui, draft, data, &mut self.pair)
    }
    fn ui(&mut self, ui: &mut Ui, draft: Option<&mut Record>) -> bool {
        ui.label("原版範本須另行分享自訂欄位並指定範本。暫存預設值不會取代密碼。");
        ui.collapsing("暫存預設值", |ui| self.defaults_ui(ui, draft))
            .body_returned
            .unwrap_or(false)
    }
}

impl Template {
    fn defaults_ui(&mut self, ui: &mut Ui, draft: Option<&mut Record>) -> bool {
        let width = (ui.available_width() - 96.).max(120.);
        Grid::new("template").striped(true).show(ui, |ui| {
            for (name, field) in NAMES.into_iter().zip([
                TextEdit::singleline(&mut self.defaults.title),
                TextEdit::singleline(&mut self.defaults.username),
                TextEdit::singleline(&mut self.defaults.url),
                TextEdit::multiline(&mut self.defaults.notes).desired_rows(2),
            ]) {
                let label = ui.label(name);
                let edit = ui.add(field.desired_width(width).margin(6));
                if edit.changed() {
                    self.overwrite = false;
                }
                edit.labelled_by(label.id);
                ui.end_row();
            }
        });
        let Some(record) = draft else {
            self.overwrite = false;
            ui.label("選取一筆項目並勾選分享，即可預覽變更。");
            return false;
        };
        ui.checkbox(&mut self.overwrite, "允許取代已有內容的欄位");
        let changes = self.changes(record);
        if changes.is_empty() {
            ui.label("沒有符合條件的欄位。");
            return false;
        }
        let current = fields(record);
        let fields = changes
            .iter()
            .map(|&i| {
                format!(
                    "{}（{}）",
                    NAMES[i],
                    if current[i].is_empty() {
                        "填入"
                    } else {
                        "取代"
                    }
                )
            })
            .collect::<Vec<_>>();
        ui.label(format!("將修改 {}，請確認後再套用。", fields.join("、")));
        ui.button("確認套用至草稿").clicked() && self.apply(record)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_is_read_only_and_overwriting_requires_new_consent() {
        let mut template = Template::default();
        template.defaults.title = "新標題".into();
        template.defaults.username = "account".into();
        template.defaults.notes = "  ".into();
        let mut draft = Record::default();
        draft.title = "原標題".into();
        draft.notes = "原備註".into();
        draft.password = "dummy".into();
        let original = draft.clone();
        assert_eq!(template.changes(&draft), [1]);
        assert!(draft == original);
        assert!(template.apply(&mut draft));
        assert_eq!(draft.username, "account");
        assert_eq!(draft.title, "原標題");
        template.overwrite = true;
        assert_eq!(template.changes(&draft), [0]);
        assert!(template.apply(&mut draft));
        assert_eq!(draft.title, "新標題");
        assert_eq!(draft.notes, "原備註");
        assert_eq!(draft.password, "dummy");
        assert!(!template.overwrite);
        assert!(!template.apply(&mut draft));
    }
}
