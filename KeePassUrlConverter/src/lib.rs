use basekeepass::{Plugin, PluginDescriptor, egui::Ui};

basekeepass::export_plugin!(DESCRIPTOR);

pub const DESCRIPTOR: PluginDescriptor = PluginDescriptor {
    name: "KeePassUrlConverter",
    start: || Ok(Box::new(Converter)),
};

struct Converter;

impl Plugin for Converter {
    fn status(&self) -> &str {
        "將 KeePassRPC 額外網址逐筆轉成獨立欄位，保留原設定。"
    }

    fn url_copy_prefix(&self) -> Option<&'static str> {
        Some("額外網址")
    }

    fn url_copy_preview(&self, ui: &mut Ui, entries: usize, fields: usize, skipped: usize) {
        if fields == 0 {
            ui.label("沒有可新增的額外網址欄位。");
        } else {
            ui.strong(format!("將為 {entries} 筆項目新增 {fields} 個欄位"));
            ui.label("新欄位保留轉換當下的網址。日後變更瀏覽器設定時，不會自動更新這些欄位。");
        }
        if skipped != 0 {
            ui.label(format!(
                "已略過 {skipped} 筆重複、無效的網址或無法解析的設定。"
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_only_requests_counts() {
        let plugin = (DESCRIPTOR.start)().unwrap();
        assert!(!plugin.uses_draft());
        assert!(plugin.selection_kind().is_none());
        assert_eq!(plugin.url_copy_prefix(), Some("額外網址"));
        basekeepass::egui::__run_test_ui(|ui| {
            plugin.url_copy_preview(ui, 0, 0, 1);
            plugin.url_copy_preview(ui, 2, 5, 0);
        });
    }
}
