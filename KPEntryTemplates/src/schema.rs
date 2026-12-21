use basekeepass::{
    CustomField, EntryDetails, Record, TemplateDefinition,
    egui::{ComboBox, TextEdit, Ui},
};

const LINK: &str = "_etm_template_uuid";
const MARKER: &str = "_etm_template";

struct Spec<'a> {
    name: &'a str,
    title: &'a str,
    kind: &'a str,
    options: &'a str,
    position: i32,
}

fn get<'a>(fields: &'a [CustomField], key: &str) -> Option<&'a str> {
    fields
        .iter()
        .find(|f| f.name == key)
        .map(|f| f.value.as_str())
}

const TYPES: &[&str] = &[
    "Inline",
    "Inline URL",
    "Protected Inline",
    "Popout",
    "Protected Popout",
    "RichTextbox",
    "Divider",
    "Checkbox",
    "Listbox",
    "Date",
    "Time",
    "Date Time",
];

fn valid_name(name: &str) -> bool {
    !name.trim().is_empty()
        && name.trim() == name
        && (!name.starts_with('@') || matches!(name, "@confirm" | "@override" | "@exp_date"))
        && !name.starts_with("_etm_")
        && !name.chars().any(char::is_control)
        && !matches!(
            name,
            "KPRPC JSON" | "KeePassRPC JSON" | "KeeFox Hide" | "KPRPC Hide"
        )
}
fn properties(name: &str) -> [String; 4] {
    ["title", "type", "position", "options"].map(|p| format!("_etm_{p}_{name}"))
}
fn define(fields: &mut Vec<CustomField>, name: &str) -> bool {
    let keys = properties(name);
    if !valid_name(name)
        || get(fields, MARKER).is_none()
        || keys.iter().any(|key| get(fields, key).is_some())
    {
        return false;
    }
    let position = schema(fields)
        .last()
        .map_or(0, |s| s.position.saturating_add(1));
    let default_kind = match name {
        "Password" | "@confirm" => "Protected Inline",
        "@exp_date" => "Date Time",
        "URL" | "@override" => "Inline URL",
        _ => "Inline",
    };
    for (key, val) in keys
        .into_iter()
        .zip([name, default_kind, &position.to_string(), ""])
    {
        fields.push(CustomField {
            name: key,
            value: val.into(),
            protected: false,
        });
    }
    true
}
pub(super) fn design(ui: &mut Ui, fields: &mut Vec<CustomField>, new_field: &mut String) -> bool {
    if get(fields, LINK).is_some() {
        if ui.button("解除範本連結並保留所有欄位").clicked() {
            fields.retain(|f| f.name != LINK);
            return true;
        }
        return false;
    }
    if get(fields, MARKER).is_none() {
        if ui.button("將本項目設為範本").clicked() {
            fields.push(CustomField {
                name: MARKER.into(),
                value: "1".into(),
                protected: false,
            });
        } else {
            return false;
        }
    }
    ui.strong("範本設計器");
    ui.horizontal_wrapped(|ui| {
        for (name, label) in [
            ("@confirm", "確認密碼"),
            ("@exp_date", "到期日期"),
            ("@override", "覆寫網址"),
        ] {
            if ui
                .add_enabled(
                    get(fields, &format!("_etm_title_{name}")).is_none(),
                    basekeepass::egui::Button::new(label),
                )
                .clicked()
            {
                define(fields, name);
            }
        }
    });
    ui.label("請將範本存入資料庫指定的範本群組。變更只會套用到目前草稿。");
    let names = fields
        .iter()
        .filter_map(|f| f.name.strip_prefix("_etm_title_"))
        .map(str::to_owned)
        .collect::<Vec<_>>();
    for name in names {
        let keys = properties(&name);
        if !valid_name(&name) || fields.iter().any(|f| keys.contains(&f.name) && f.protected) {
            ui.label("略過特殊或受保護的定義。");
            continue;
        }
        ui.push_id(&name, |ui| {
            ui.collapsing(&name, |ui| {
                for (key, label) in keys.iter().zip(["顯示名稱", "欄位類型", "排序值", "選項"])
                {
                    ui.horizontal(|ui| {
                        ui.label(label);
                        if let Some(field) = fields.iter_mut().find(|f| &f.name == key) {
                            if label == "欄位類型" {
                                ComboBox::from_id_salt("type")
                                    .selected_text(&field.value)
                                    .show_ui(ui, |ui| {
                                        for &kind in TYPES {
                                            ui.selectable_value(
                                                &mut field.value,
                                                kind.into(),
                                                kind,
                                            );
                                        }
                                    });
                            } else {
                                ui.text_edit_singleline(&mut field.value);
                            }
                        } else if ui.button("補上定義").clicked() {
                            fields.push(CustomField {
                                name: key.clone(),
                                value: String::new(),
                                protected: false,
                            });
                        }
                    });
                }
                if ui.button("移除這項定義，保留資料欄位").clicked() {
                    fields.retain(|f| !keys.contains(&f.name));
                }
            });
        });
    }
    ui.horizontal(|ui| {
        ui.add(TextEdit::singleline(new_field).hint_text("欄位名稱，例如 UserName、會員等級"));
        if ui.button("新增定義").clicked() && define(fields, new_field) {
            new_field.clear();
        }
    });
    if !new_field.is_empty()
        && (!valid_name(new_field)
            || properties(new_field)
                .iter()
                .any(|k| get(fields, k).is_some()))
    {
        ui.label("名稱重複、含空白邊界或為保留欄位。");
    }
    if ui.button("取消範本身分並保留定義").clicked() {
        fields.retain(|f| f.name != MARKER);
    }
    true
}

fn schema(fields: &[CustomField]) -> Vec<Spec<'_>> {
    let mut specs = Vec::new();
    for title in fields {
        let Some(name) = title.name.strip_prefix("_etm_title_") else {
            continue;
        };
        if !valid_name(name) {
            continue;
        }
        let property = |prefix: &str| get(fields, &format!("_etm_{prefix}_{name}")).unwrap_or("");
        let kind = property("type");
        if !TYPES.contains(&kind) {
            continue;
        }
        specs.push(Spec {
            name,
            title: if title.value.is_empty() {
                name
            } else {
                &title.value
            },
            kind,
            options: property("options"),
            position: property("position").parse().unwrap_or(0),
        });
    }
    specs.sort_by_key(|s| (s.position, s.name));
    specs
}

fn standard(name: &str) -> bool {
    matches!(
        name,
        "Title"
            | "UserName"
            | "Password"
            | "URL"
            | "Notes"
            | "@confirm"
            | "@exp_date"
            | "@override"
    )
}

fn attach(fields: &mut Vec<CustomField>, parent: &TemplateDefinition, specs: &[Spec<'_>]) {
    if let Some(link) = fields.iter_mut().find(|f| f.name == LINK) {
        link.value.clone_from(&parent.uuid);
    } else {
        fields.push(CustomField {
            name: LINK.into(),
            value: parent.uuid.clone(),
            protected: false,
        });
    }
    for spec in specs {
        if spec.kind == "Divider" || standard(spec.name) {
            continue;
        }
        let protected = spec.kind.starts_with("Protected");
        if let Some(existing) = fields.iter_mut().find(|f| f.name == spec.name) {
            existing.protected |= protected;
        } else {
            fields.push(CustomField {
                name: spec.name.into(),
                value: String::new(),
                protected,
            });
        }
    }
}

fn editor(ui: &mut Ui, spec: &Spec<'_>, value: &mut String, protected: bool) {
    ui.label(spec.title);
    if !protected && spec.kind == "Checkbox" {
        let mut checked = value.eq_ignore_ascii_case("true");
        if ui.checkbox(&mut checked, "勾選").changed() {
            *value = if checked { "True" } else { "False" }.into();
        }
    } else if !protected && spec.kind == "Listbox" {
        ComboBox::from_id_salt("list")
            .selected_text(value.as_str())
            .show_ui(ui, |ui| {
                for option in spec.options.split(',').filter(|s| !s.is_empty()) {
                    ui.selectable_value(value, option.to_owned(), option);
                }
            });
    } else {
        let rows = spec
            .options
            .parse::<usize>()
            .ok()
            .filter(|v| (1..=100).contains(v))
            .unwrap_or(1);
        let text = if rows > 1 && spec.kind != "Inline URL" {
            TextEdit::multiline(value).desired_rows(rows)
        } else {
            TextEdit::singleline(value)
        };
        ui.add(text.password(protected).desired_width(f32::INFINITY));
    }
}

// 使用 CustomField 僅保留一份暫存值，切換或停用時由其 Drop 清除。
#[derive(Default)]
pub(super) struct PasswordPair {
    owner: String,
    password: CustomField,
    repeat: CustomField,
}

impl PasswordPair {
    fn ready(&self) -> bool {
        !self.password.value.is_empty() && self.password.value == self.repeat.value
    }
    fn apply(&mut self, draft: &mut Record) {
        if self.ready() {
            std::mem::swap(&mut self.password.value, &mut draft.password);
            *self = Self::default();
        }
    }
    fn ui(&mut self, ui: &mut Ui, draft: &mut Record) {
        ui.label("變更密碼時請輸入兩次。未確認時保留草稿原密碼。");
        for (label, value) in [
            ("新密碼", &mut self.password.value),
            ("確認密碼", &mut self.repeat.value),
        ] {
            ui.label(label);
            ui.add(TextEdit::singleline(value).password(true));
        }
        if ui
            .add_enabled(
                self.ready(),
                basekeepass::egui::Button::new("確認並更新草稿密碼"),
            )
            .clicked()
        {
            self.apply(draft);
        }
    }
}

pub(super) fn render(
    ui: &mut Ui,
    draft: &mut Record,
    data: &mut EntryDetails<'_>,
    pair: &mut PasswordPair,
) {
    if data.template.map(|t| t.uuid.as_str()) != Some(pair.owner.as_str()) {
        *pair = PasswordPair::default();
    }
    if get(data.fields, MARKER).is_some() {
        ui.label("目前項目是範本本身。可於主視窗的自訂欄位修改範本定義。");
        return;
    }
    let Some(parent) = data.template else {
        if get(data.fields, LINK).is_some() {
            ui.label("目前項目已連結範本。請選擇標示「目前連結」的範本以開啟表單。");
        }
        return;
    };
    let specs = schema(&parent.fields);
    pair.owner.clone_from(&parent.uuid);
    if specs.is_empty() {
        ui.label("沒有可套用的欄位定義。");
        return;
    }
    let linked = get(data.fields, LINK).is_some_and(|uuid| uuid.eq_ignore_ascii_case(&parent.uuid));
    let missing = specs.iter().any(|s| {
        !standard(s.name)
            && s.kind != "Divider"
            && !data
                .fields
                .iter()
                .any(|f| f.name == s.name && (!s.kind.starts_with("Protected") || f.protected))
    });
    if !linked || missing {
        ui.label("套用後會更新範本連結，補上缺少的欄位並沿用已有的值。");
        for spec in &specs {
            ui.label(format!("{}（{}）", spec.title, spec.kind));
        }
        if data.read_only || !ui.button("確認套用範本至草稿").clicked() {
            return;
        }
        attach(data.fields, parent, &specs);
    }
    ui.add_enabled_ui(!data.read_only, |ui| {
        let confirm = specs.iter().any(|s| s.name == "@confirm");
        for spec in specs {
            ui.push_id(spec.name, |ui| {
                if spec.name == "@confirm" {
                    pair.ui(ui, draft);
                    return;
                }
                if spec.name.starts_with('@') || (confirm && spec.name == "Password") {
                    return;
                }
                if spec.kind == "Divider" {
                    ui.separator();
                    ui.strong(spec.title);
                    return;
                }
                let mut protected = spec.kind.starts_with("Protected") || spec.name == "Password";
                let value = match spec.name {
                    "Title" => &mut draft.title,
                    "UserName" => &mut draft.username,
                    "Password" => &mut draft.password,
                    "URL" => &mut draft.url,
                    "Notes" => &mut draft.notes,
                    name => {
                        let Some(field) = data.fields.iter_mut().find(|f| f.name == name) else {
                            return;
                        };
                        protected |= field.protected;
                        &mut field.value
                    }
                };
                editor(ui, &spec, value, protected);
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use basekeepass::egui;

    fn field(name: &str, value: &str) -> CustomField {
        CustomField {
            name: name.into(),
            value: value.into(),
            protected: false,
        }
    }

    #[test]
    fn designer_roundtrip_retains_user_fields_and_rejects_duplicates() {
        let mut fields = vec![field(MARKER, "1"), field("會員等級", "existing")];
        assert!(define(&mut fields, "會員等級"));
        assert!(define(&mut fields, "Password"));
        for bad in ["會員等級", "_etm_template", "@unknown", "KPRPC Hide", ""] {
            assert!(!define(&mut fields, bad));
        }
        let specs = schema(&fields);
        assert_eq!(specs.len(), 2);
        assert_eq!(specs[1].kind, "Protected Inline");
        assert_eq!(specs[1].position, 1);
        assert_eq!(get(&fields, "會員等級"), Some("existing"));
        let mut child = Vec::new();
        let template = TemplateDefinition {
            uuid: "ab".repeat(16),
            fields,
        };
        attach(&mut child, &template, &schema(&template.fields));
        assert_eq!(get(&child, "會員等級"), Some(""));
        assert_eq!(get(&child, LINK), Some(template.uuid.as_str()));
    }
    #[test]
    fn specials_do_not_create_plaintext_fields_and_password_requires_confirmation() {
        let mut fields = vec![field(MARKER, "1")];
        for name in ["Password", "@confirm", "@override", "@exp_date"] {
            assert!(define(&mut fields, name));
        }
        let parent = TemplateDefinition {
            uuid: "a".repeat(32),
            fields,
        };
        let mut child = vec![];
        let specs = schema(&parent.fields);
        assert_eq!(specs.len(), 4);
        assert_eq!(specs[1].kind, "Protected Inline");
        assert_eq!(specs[3].kind, "Date Time");
        attach(&mut child, &parent, &specs);
        assert_eq!(child.len(), 1);
        assert_eq!(child[0].name, LINK);
        let mut pair = PasswordPair::default();
        let mut draft = Record::default();
        draft.password = "old".into();
        pair.password.value = "new".into();
        pair.repeat.value = "not-new".into();
        pair.apply(&mut draft);
        assert_eq!(draft.password, "old");
        pair.repeat.value = "new".into();
        pair.apply(&mut draft);
        assert_eq!(draft.password, "new");
        assert!(!pair.ready() && pair.repeat.value.is_empty());
        egui::__run_test_ui(|ui| {
            render(
                ui,
                &mut draft,
                &mut EntryDetails {
                    fields: &mut child,
                    template: Some(&parent),
                    read_only: false,
                    attachments: &[],
                    export: None,
                },
                &mut pair,
            )
        });
        assert_eq!(child.len(), 1);
    }
    #[test]
    fn parent_schema_links_an_existing_child_without_overwriting_values() {
        let parent = TemplateDefinition {
            uuid: "0123456789ABCDEF0123456789ABCDEF".into(),
            fields: vec![
                field("_etm_title_Member", "會員編號"),
                field("_etm_position_Member", "2"),
                field("_etm_type_Member", "Protected Inline"),
                field("_etm_title_Level", "等級"),
                field("_etm_type_Level", "Listbox"),
                field("_etm_position_Level", "1"),
                field("_etm_options_Level", "A,B,C"),
                field("_etm_title_Password", "密碼"),
                field("_etm_type_Password", "Protected Inline"),
                field("_etm_position_Password", "3"),
                field("_etm_title_KPRPC Hide", "不允許"),
                field("_etm_type_KPRPC Hide", "Inline"),
            ],
        };
        let specs = schema(&parent.fields);
        assert_eq!(specs.len(), 3);
        assert!(specs[0].title == "等級" && specs[0].options == "A,B,C");
        let mut fields = vec![field("Member", "existing"), field("other", "retained")];
        let mut draft = Record::default();
        draft.password = "test-secret".into();
        egui::__run_test_ui(|ui| {
            render(
                ui,
                &mut draft,
                &mut EntryDetails {
                    fields: &mut fields,
                    read_only: true,
                    template: Some(&parent),
                    attachments: &[],
                    export: None,
                },
                &mut PasswordPair::default(),
            );
        });
        assert_eq!(fields.len(), 2);
        attach(&mut fields, &parent, &specs);
        attach(&mut fields, &parent, &specs);
        assert_eq!(fields.len(), 4);
        assert!(fields[0].protected && fields[0].value == "existing");
        assert!(get(&fields, LINK) == Some(parent.uuid.as_str()));
        assert!(get(&fields, "Level") == Some(""));
        egui::__run_test_ui(|ui| {
            render(
                ui,
                &mut draft,
                &mut EntryDetails {
                    fields: &mut fields,
                    read_only: false,
                    template: Some(&parent),
                    attachments: &[],
                    export: None,
                },
                &mut PasswordPair::default(),
            );
        });
        assert!(draft.password == "test-secret");
    }
}
