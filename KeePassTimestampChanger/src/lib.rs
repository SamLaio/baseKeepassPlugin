use basekeepass::{
    EntryTimes, Plugin, PluginDescriptor, SelectedEntry, SelectionKind,
    egui::{Grid, TextEdit, Ui},
};
use chrono::{Datelike, Local, NaiveDateTime, TimeZone, Timelike};

basekeepass::export_plugin!(DESCRIPTOR);

pub const DESCRIPTOR: PluginDescriptor = PluginDescriptor {
    name: "KeePassTimestampChanger",
    start: || Ok(Box::<Changer>::default()),
};

const FORMAT: &str = "%Y-%m-%d %H:%M:%S";

#[derive(Default)]
struct Changer {
    checked: [bool; 3],
    values: Option<[String; 3]>,
    message: &'static str,
    individual: bool,
    index: usize,
    changes: Vec<([bool; 3], [String; 3])>,
}

fn local(value: Option<NaiveDateTime>) -> String {
    value
        .map(|v| v.and_utc().with_timezone(&Local).format(FORMAT).to_string())
        .unwrap_or_default()
}

fn apply(
    times: &mut EntryTimes,
    checked: [bool; 3],
    values: &[String; 3],
) -> Result<(), &'static str> {
    let mut next = times.clone();
    for (index, field) in [
        &mut next.creation,
        &mut next.last_modification,
        &mut next.last_access,
    ]
    .into_iter()
    .enumerate()
    {
        if checked[index] {
            let date = NaiveDateTime::parse_from_str(&values[index], FORMAT)
                .map_err(|_| "日期或時間無效，請確認格式及日期。")?;
            let utc = Local
                .from_local_datetime(&date)
                .single()
                .ok_or("本機時區沒有此時間，或有兩個相同時間。")?
                .naive_utc();
            if !(1..=9999).contains(&utc.year()) || utc.nanosecond() != 0 {
                return Err("時間超出可用範圍。");
            }
            *field = Some(utc);
        }
    }
    *times = next;
    Ok(())
}

impl Plugin for Changer {
    fn status(&self) -> &str {
        "修改單筆或多筆項目的建立、修改與最後存取時間。"
    }
    fn uses_timestamps(&self) -> bool {
        true
    }
    fn selection_kind(&self) -> Option<SelectionKind> {
        Some(SelectionKind::Timestamps)
    }
    fn selection_ui(&mut self, ui: &mut Ui, rows: &[SelectedEntry]) -> Option<Vec<EntryTimes>> {
        let first = rows.first()?.times.as_ref()?;
        ui.checkbox(&mut self.individual, "逐筆指定時間");
        if self.individual {
            if self.changes.len() != rows.len() {
                self.index = 0;
                self.changes = rows
                    .iter()
                    .map(|r| {
                        let t = r.times.as_ref()?;
                        Some((
                            [false; 3],
                            [t.creation, t.last_modification, t.last_access].map(local),
                        ))
                    })
                    .collect::<Option<_>>()?;
            }
            basekeepass::egui::ComboBox::from_id_salt("timestamp-row")
                .selected_text(format!(
                    "{} · {}",
                    self.index + 1,
                    rows[self.index].record.title
                ))
                .show_ui(ui, |ui| {
                    for (i, row) in rows.iter().enumerate() {
                        ui.selectable_value(
                            &mut self.index,
                            i,
                            format!("{} · {}", i + 1, row.record.title),
                        );
                    }
                });
            let (checked, values) = &mut self.changes[self.index];
            if ui
                .push_id(self.index, |ui| Self::inputs(ui, checked, values))
                .inner
            {
                self.message = "";
            }
            ui.label(self.message);
            if ui
                .add_enabled(
                    self.changes.iter().any(|(c, _)| c.contains(&true)),
                    basekeepass::egui::Button::new("預覽逐筆變更"),
                )
                .clicked()
            {
                match self.batch(rows) {
                    Ok(times) => return Some(times),
                    Err(error) => self.message = error,
                }
            }
            return None;
        }
        ui.label("預設顯示第一筆的時間。勾選欄位會統一設定，其他欄位保持各筆原值。");
        if self.form(ui, first, "預覽整批變更") {
            match self.batch(rows) {
                Ok(times) => return Some(times),
                Err(error) => self.message = error,
            }
        }
        None
    }
    fn timestamps_ui(&mut self, ui: &mut Ui, times: Option<&mut EntryTimes>) {
        let Some(times) = times else {
            *self = Self::default();
            ui.label("請選取並分享一筆項目的時間。");
            return;
        };
        if self.form(ui, times, "套用時間") {
            self.message = match apply(times, self.checked, self.values.as_ref().unwrap()) {
                Ok(()) => "已套用至草稿，請在主視窗儲存。",
                Err(message) => message,
            };
        }
    }
}

impl Changer {
    fn batch(&mut self, rows: &[SelectedEntry]) -> Result<Vec<EntryTimes>, &'static str> {
        rows.iter()
            .enumerate()
            .map(|(index, r)| {
                let (checked, values) = if self.individual {
                    let (checked, values) = self.changes.get(index).ok_or("缺少時間設定。")?;
                    (*checked, values)
                } else {
                    (self.checked, self.values.as_ref().ok_or("請先輸入時間。")?)
                };
                let mut times = r.times.clone().ok_or("缺少原始時間。")?;
                apply(&mut times, checked, values).inspect_err(|_| self.index = index)?;
                Ok(times)
            })
            .collect()
    }

    fn form(&mut self, ui: &mut Ui, times: &EntryTimes, label: &str) -> bool {
        let values = self.values.get_or_insert_with(|| {
            [times.creation, times.last_modification, times.last_access].map(local)
        });
        if Self::inputs(ui, &mut self.checked, values) {
            self.message = "";
        }
        if !self.message.is_empty() {
            ui.label(self.message);
        }
        ui.add_enabled(
            self.checked.contains(&true),
            basekeepass::egui::Button::new(label),
        )
        .clicked()
    }
    fn inputs(ui: &mut Ui, checked: &mut [bool; 3], values: &mut [String; 3]) -> bool {
        let mut changed = false;
        ui.label("本機時間，格式為 YYYY-MM-DD HH:MM:SS。只套用已勾選的欄位。");
        Grid::new("timestamps").striped(true).show(ui, |ui| {
            for (i, name) in ["建立時間", "最後修改時間", "最後存取時間"]
                .into_iter()
                .enumerate()
            {
                changed |= ui.checkbox(&mut checked[i], name).changed();
                if ui
                    .add_enabled(
                        checked[i],
                        TextEdit::singleline(&mut values[i]).desired_width(240.),
                    )
                    .changed()
                {
                    changed = true;
                }
                if ui.push_id(i, |ui| ui.button("現在")).inner.clicked() {
                    Self::use_now(checked, values, i, EntryTimes::now());
                    changed = true;
                }
                ui.end_row();
            }
        });
        changed
    }
    fn use_now(
        checked: &mut [bool; 3],
        values: &mut [String; 3],
        index: usize,
        utc: NaiveDateTime,
    ) {
        values[index] = local(Some(utc));
        checked[index] = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn current_time_shortcut_changes_only_the_selected_local_field() {
        let utc = NaiveDateTime::parse_from_str("2026-12-21 03:12:50", FORMAT).unwrap();
        let mut values = Default::default();
        let mut checked = [false; 3];
        Changer::use_now(&mut checked, &mut values, 1, utc);
        assert_eq!(checked, [false, true, false]);
        let mut times = EntryTimes::new();
        let old = times.clone();
        apply(&mut times, checked, &values).unwrap();
        assert_eq!(times.last_modification, Some(utc));
        assert_eq!(times.creation, old.creation);
        assert_eq!(times.last_access, old.last_access);
    }
    #[test]
    fn batch_preserves_individual_unchecked_values() {
        let mut first = EntryTimes::default();
        first.last_access = Some(EntryTimes::epoch());
        let rows = [first, EntryTimes::default()].map(|t| SelectedEntry {
            record: Default::default(),
            times: Some(t),
        });
        let mut changer = Changer {
            checked: [true, false, false],
            values: Some(["2020-06-01 12:00:00".into(), String::new(), String::new()]),
            ..Default::default()
        };
        let result = changer.batch(&rows).unwrap();
        assert_eq!(result[0].creation, result[1].creation);
        assert!(result[0].creation.is_some());
        assert_ne!(result[0].last_access, result[1].last_access);
    }
    #[test]
    fn separate_rows_validate_before_submission() {
        let rows = [EntryTimes::new(), EntryTimes::new()].map(|t| SelectedEntry {
            record: Default::default(),
            times: Some(t),
        });
        let edit = |date: &str| {
            (
                [true, false, false],
                [date.into(), String::new(), String::new()],
            )
        };
        let mut changer = Changer {
            individual: true,
            changes: vec![edit("2024-02-29 10:00:00"), edit("2025-02-29 10:00:00")],
            ..Default::default()
        };
        assert!(changer.batch(&rows).is_err());
        assert_eq!(changer.index, 1);
        changer.changes[1] = edit("2025-02-28 10:00:00");
        for (i, v) in changer.batch(&rows).unwrap().iter().enumerate() {
            assert_eq!(local(v.creation), changer.changes[i].1[0]);
            assert_eq!(v.last_access, rows[i].times.as_ref().unwrap().last_access);
        }
    }
    #[test]
    fn validates_before_applying_only_checked_dates() {
        let mut times = EntryTimes::new();
        let old = times.clone();
        let mut values = [
            "2000-02-29 12:34:56".into(),
            "2025-02-29 10:11:12".into(),
            "2024-01-10 12:00:30".into(),
        ];
        assert!(apply(&mut times, [true; 3], &values).is_err());
        assert_eq!(times, old);
        apply(&mut times, [true, false, true], &values).unwrap();
        assert_eq!(local(times.creation), values[0]);
        assert_eq!(local(times.last_access), values[2]);
        assert_eq!(times.last_modification, old.last_modification);
        values[1] = "2025-02-28 09:30:00".into();
        apply(&mut times, [false, true, false], &values).unwrap();
        assert_eq!(local(times.last_modification), values[1]);
    }
}
