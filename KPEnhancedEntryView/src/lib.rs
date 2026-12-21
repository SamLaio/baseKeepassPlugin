use basekeepass::{
    BatchEdit, CustomField, DetailKind, EntryDetails, EntryTimes, Plugin, PluginDescriptor, Record,
    SelectedEntry, SelectionKind,
    egui::{Grid, Id, TextEdit, Ui},
};

basekeepass::export_plugin!(DESCRIPTOR);

pub const DESCRIPTOR: PluginDescriptor = PluginDescriptor {
    name: "KPEnhancedEntryView",
    start: || Ok(Box::<EntryView>::default()),
};

#[derive(Default)]
struct EntryView {
    filter: String,
    fields: Record,
    replace: [bool; 5],
    preview: bool,
}

fn matches(name: &str, filter: &str) -> bool {
    name.to_lowercase().contains(&filter.trim().to_lowercase())
}
fn masked(protected: bool, pressed: bool) -> bool {
    protected && !pressed
}

impl Plugin for EntryView {
    fn status(&self) -> &str {
        "單筆修改草稿，多筆則在主視窗確認後直接儲存。"
    }
    fn selection_kind(&self) -> Option<SelectionKind> {
        Some(SelectionKind::Edit)
    }
    fn selection_ui(&mut self, ui: &mut Ui, rows: &[SelectedEntry]) -> Option<Vec<EntryTimes>> {
        ui.label(format!(
            "批次修改 {} 筆。只會取代勾選的欄位，勾選後留空將清空原值。",
            rows.len()
        ));
        Grid::new("edit-selection").striped(true).show(ui, |ui| {
            for (i, (name, value)) in [
                ("標題", &mut self.fields.title),
                ("帳號", &mut self.fields.username),
                ("密碼", &mut self.fields.password),
                ("網址", &mut self.fields.url),
                ("備註", &mut self.fields.notes),
            ]
            .into_iter()
            .enumerate()
            {
                ui.checkbox(&mut self.replace[i], name);
                let edit = if i == 4 {
                    TextEdit::multiline(value).desired_rows(2)
                } else {
                    TextEdit::singleline(value).password(i == 2)
                };
                ui.add_enabled(self.replace[i], edit.id(Id::unique(("batch-edit", i))));
                ui.end_row();
            }
        });
        let valid = !self.replace[0] || !self.fields.title.trim().is_empty();
        if !valid {
            ui.label("標題不能留空。");
        }
        self.preview = ui
            .add_enabled(
                valid && self.replace.contains(&true) && !rows.is_empty(),
                basekeepass::egui::Button::new("預覽批次變更"),
            )
            .clicked();
        None
    }
    fn take_edits(&mut self) -> Option<BatchEdit> {
        if !std::mem::take(&mut self.preview) {
            return None;
        }
        let [t, u, p, l, n] = self.replace;
        Some(BatchEdit {
            title: t.then(|| self.fields.title.clone()),
            username: u.then(|| self.fields.username.clone()),
            password: p.then(|| self.fields.password.clone()),
            url: l.then(|| self.fields.url.clone()),
            notes: n.then(|| self.fields.notes.clone()),
        })
    }
    fn uses_draft(&self) -> bool {
        true
    }
    fn detail_kind(&self) -> Option<DetailKind> {
        Some(DetailKind::FieldsAndAttachments)
    }
    fn details_ui(&mut self, ui: &mut Ui, _: &mut Record, data: &mut EntryDetails<'_>) {
        ui.separator();
        ui.strong("自訂欄位");
        ui.add(TextEdit::singleline(&mut self.filter).hint_text("篩選自訂欄位與附件名稱"));
        let reveal = ui
            .button("按住暫時顯示受保護欄位")
            .is_pointer_button_down_on();
        let mut remove = None;
        let width = (ui.available_width() * 0.38).max(100.);
        ui.add_enabled_ui(!data.read_only, |ui| {
            Grid::new("enhanced-fields").striped(true).show(ui, |ui| {
                for (index, field) in data.fields.iter_mut().enumerate() {
                    if !matches(&field.name, &self.filter) {
                        continue;
                    }
                    ui.add(
                        TextEdit::singleline(&mut field.name)
                            .id(Id::unique(("enhanced-name", index)))
                            .hint_text("名稱")
                            .desired_width(width * 0.65),
                    );
                    ui.add(
                        TextEdit::multiline(&mut field.value)
                            .id(Id::unique(("enhanced-value", index)))
                            .password(masked(field.protected, reveal))
                            .hint_text("值")
                            .desired_width(width)
                            .desired_rows(1),
                    );
                    ui.checkbox(&mut field.protected, "保護");
                    if ui.small_button("移除").clicked() {
                        remove = Some(index);
                    }
                    ui.end_row();
                }
            });
            if let Some(index) = remove {
                data.fields.remove(index);
                ui.ctx().data_mut(|d| {
                    d.remove_by_type::<basekeepass::egui::text_edit::TextEditState>()
                });
            }
            if ui.button("＋ 新增自訂欄位").clicked() {
                self.filter.clear();
                data.fields.push(CustomField {
                    name: String::new(),
                    value: String::new(),
                    protected: true,
                });
            }
        });
        if !data.attachments.is_empty() {
            ui.strong("附件");
            for (index, (name, size)) in data.attachments.iter().enumerate() {
                if !matches(name, &self.filter) {
                    continue;
                }
                ui.horizontal_wrapped(|ui| {
                    ui.label(format!("{name}（{size} 位元組）"));
                    if ui.button("另存附件").clicked() {
                        data.export = Some(index);
                    }
                });
            }
        }
    }
    fn ui(&mut self, ui: &mut Ui, draft: Option<&mut Record>) -> bool {
        let Some(record) = draft else {
            self.filter.clear();
            ui.label("請先選取並分享一個項目，再於表格內修改欄位。");
            return false;
        };
        let width = (ui.available_width() - 96.).max(120.);
        let reveal = ui.button("按住暫時顯示密碼").is_pointer_button_down_on();
        let mut changed = false;
        Grid::new("KPEnhancedEntryView")
            .striped(true)
            .num_columns(2)
            .show(ui, |ui| {
                for (label, field) in [
                    ("標題", TextEdit::singleline(&mut record.title)),
                    ("帳號", TextEdit::singleline(&mut record.username)),
                    (
                        "密碼",
                        TextEdit::singleline(&mut record.password).password(!reveal),
                    ),
                    ("網址", TextEdit::singleline(&mut record.url)),
                    (
                        "備註",
                        TextEdit::multiline(&mut record.notes).desired_rows(3),
                    ),
                ] {
                    let caption = ui.strong(label);
                    let response = ui.add(
                        field
                            .id(Id::unique(("KPEnhancedEntryView", label)))
                            .margin(7)
                            .desired_width(width),
                    );
                    changed |= response.changed();
                    response.labelled_by(caption.id);
                    ui.end_row();
                }
            });
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use basekeepass::egui::{self, Event};

    #[test]
    fn protected_field_edit_preserves_protection_and_attachment_is_not_opened() {
        let mut plugin = (DESCRIPTOR.start)().unwrap();
        assert_eq!(plugin.detail_kind(), Some(DetailKind::FieldsAndAttachments));
        let mut fields = vec![CustomField {
            name: "測試".into(),
            value: String::new(),
            protected: true,
        }];
        let files = [("test.bin".to_owned(), 5)];
        let mut draft = Record::default();
        egui::__run_test_ui(|ui| {
            if ui.ctx().current_pass_index() == 0 {
                ui.memory_mut(|m| m.request_focus(Id::unique(("enhanced-value", 0usize))));
                ui.ctx()
                    .input_mut(|i| i.events.push(Event::Text("fixture".into())));
            }
            let mut data = EntryDetails {
                fields: &mut fields,
                read_only: false,
                template: None,
                attachments: &files,
                export: None,
            };
            plugin.details_ui(ui, &mut draft, &mut data);
            assert!(data.export.is_none());
        });
        assert!(fields[0].protected && fields[0].value == "fixture");
        egui::__run_test_ui(|ui| {
            let mut data = EntryDetails {
                fields: &mut fields,
                read_only: true,
                template: None,
                attachments: &files,
                export: None,
            };
            plugin.details_ui(ui, &mut draft, &mut data);
        });
        assert!(fields[0].protected && fields[0].value == "fixture");
    }

    #[test]
    fn filter_only_edits_visible_names_and_reveal_preserves_protection() {
        let mut plugin = EntryView {
            filter: "member".into(),
            ..Default::default()
        };
        let mut fields = ["隱藏", "Member"]
            .map(|name| CustomField {
                name: name.into(),
                value: String::new(),
                protected: true,
            })
            .to_vec();
        egui::__run_test_ui(|ui| {
            if ui.ctx().current_pass_index() == 0 {
                ui.memory_mut(|m| m.request_focus(Id::unique(("enhanced-value", 1usize))));
                ui.ctx()
                    .input_mut(|i| i.events.push(Event::Text("test-value".into())));
            }
            plugin.details_ui(
                ui,
                &mut Record::default(),
                &mut EntryDetails {
                    fields: &mut fields,
                    read_only: false,
                    template: None,
                    attachments: &[],
                    export: None,
                },
            );
        });
        assert!(fields[0].value.is_empty());
        assert_eq!(fields[1].value, "test-value");
        assert!(!masked(fields[1].protected, true));
        assert!(masked(fields[1].protected, false));
    }

    #[test]
    fn batch_edit_requires_preview_and_does_not_send_unchecked_values() {
        let mut view = EntryView {
            replace: [false, true, false, false, true],
            ..Default::default()
        };
        view.fields.password = "not-shared".into();
        let rows = [SelectedEntry {
            record: Record::default(),
            times: None,
        }];
        egui::__run_test_ui(|ui| {
            if ui.ctx().current_pass_index() == 0 {
                ui.memory_mut(|m| m.request_focus(Id::unique(("batch-edit", 1usize))));
                ui.ctx()
                    .input_mut(|i| i.events.push(Event::Text("user".into())));
            }
            assert!(view.selection_ui(ui, &rows).is_none());
        });
        assert!(view.take_edits().is_none());
        view.preview = true;
        let edit = view.take_edits().unwrap();
        assert!(edit.title.is_none() && edit.password.is_none() && edit.url.is_none());
        assert_eq!(edit.username.as_deref(), Some("user"));
        assert_eq!(edit.notes.as_deref(), Some(""));
        assert!(view.take_edits().is_none());
    }
    #[test]
    fn inline_edit_changes_only_the_shared_draft() {
        let mut view = (DESCRIPTOR.start)().unwrap();
        let mut draft = Record::default();
        draft.password = "dummy".into();
        let mut changed = false;
        egui::__run_test_ui(|ui| {
            assert!(!view.ui(ui, None));
            if ui.ctx().current_pass_index() == 0 {
                ui.memory_mut(|m| m.request_focus(Id::unique(("KPEnhancedEntryView", "標題"))));
                ui.ctx()
                    .input_mut(|i| i.events.push(Event::Text("修改".into())));
            }
            changed |= view.ui(ui, Some(&mut draft));
        });
        assert!(changed);
        assert_eq!(draft.title, "修改");
        assert_eq!(draft.password, "dummy");
        assert!(draft.notes.is_empty() && draft.url.is_empty() && draft.username.is_empty());
    }
}
