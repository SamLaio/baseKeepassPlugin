#![windows_subsystem = "windows"]

fn main() {
    if let Err(error) = basekeepass::run(&[]) {
        eprintln!("無法啟動主視窗，{error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use basekeepass::{Record, SelectedEntry, SelectionKind, egui, plugin_store::Catalog};
    use std::{collections::HashSet, env, path::PathBuf};

    #[test]
    #[ignore = "請以 release 模式執行，並將 BASEKEEPASS_TEST_PACKAGES 指向自行建置的 PluginPackages"]
    fn registered_plugins_start_render_and_restart() {
        let available = PathBuf::from(env::var_os("BASEKEEPASS_TEST_PACKAGES").unwrap());
        // Windows 會鎖住載入的 DLL，等子行程結束後才能清除執行副本。
        const CHILD: &str = "BASEKEEPASS_TEST_CHILD";
        if env::var_os(CHILD).is_none() {
            let root = tempfile::tempdir().unwrap();
            // BaseFirefox 會核對啟動程式位置。僅在隔離測試目錄使用正式檔名。
            let exe = root.path().join("basekeepass-plugins.exe");
            std::fs::copy(env::current_exe().unwrap(), &exe).unwrap();
            let status = std::process::Command::new(exe)
                .args([
                    "--ignored",
                    "--nocapture",
                    "--exact",
                    "tests::registered_plugins_start_render_and_restart",
                ])
                .env(CHILD, "1")
                .env("LOCALAPPDATA", root.path())
                .env("TMP", root.path())
                .env("TEMP", root.path())
                .status()
                .unwrap();
            root.close().unwrap();
            assert!(status.success());
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let open = || Catalog::open_at(available.clone(), temp.path().join("Plugins")).unwrap();
        let mut catalog = open();
        let count = available.read_dir().unwrap().count();
        assert!(count > 0);
        assert_eq!(catalog.packages.len(), count);
        for package in catalog.packages.clone() {
            assert!(!package.installed);
            assert!(catalog.load(&package.name).is_err());
            catalog.install(&package).unwrap();
        }
        let mut catalog = open();
        assert_eq!(catalog.packages.len(), count);
        let mut names = HashSet::new();
        for package in catalog.packages.clone() {
            assert!(package.installed);
            println!("驗證 {} {}", package.name, package.version);
            let descriptor = catalog.load(&package.name).unwrap();
            assert_eq!(descriptor.name, package.name);
            assert!(!descriptor.name.is_empty() && names.insert(descriptor.name));
            let mut plugin = (descriptor.start)().unwrap();
            assert!(!plugin.status().is_empty());
            egui::__run_test_ui(|ui| assert!(!plugin.ui(ui, None)));
            let mut record = Record {
                title: "測試".into(),
                username: "user".into(),
                password: "dummy".into(),
                url: "https://example.invalid".into(),
                notes: "範例".into(),
            };
            let original = record.clone();
            if let Some(kind) = plugin.selection_kind() {
                let rows = ["first", "second"].map(|title| {
                    let mut item = Record::default();
                    item.title = title.into();
                    let mut times = None;
                    match kind {
                        SelectionKind::Edit => {}
                        SelectionKind::Export => item = record.clone(),
                        SelectionKind::Passwords => item.password = record.password.clone(),
                        SelectionKind::Credentials => {
                            item.username = record.username.clone();
                            item.password = record.password.clone();
                        }
                        SelectionKind::Timestamps => times = Some(basekeepass::EntryTimes::new()),
                        SelectionKind::Urls => item.url = record.url.clone(),
                    }
                    SelectedEntry {
                        record: item,
                        times,
                    }
                });
                egui::__run_test_ui(|ui| assert!(plugin.selection_ui(ui, &rows).is_none()));
                assert!(plugin.take_icons().is_none());
                assert!(plugin.take_edits().is_none());
            }
            if plugin.uses_draft() {
                egui::__run_test_ui(|ui| assert!(!plugin.ui(ui, Some(&mut record))));
            }
            if plugin.uses_timestamps() {
                let mut times = basekeepass::EntryTimes::new();
                let before = times.clone();
                egui::__run_test_ui(|ui| plugin.timestamps_ui(ui, None));
                egui::__run_test_ui(|ui| plugin.timestamps_ui(ui, Some(&mut times)));
                assert_eq!(times, before);
                egui::__run_test_ui(|ui| plugin.timestamps_ui(ui, None));
            }
            assert!(original == record);
            egui::__run_test_ui(|ui| assert!(!plugin.ui(ui, None)));
            drop(plugin);
            let restarted = (catalog.load(&package.name).unwrap().start)().unwrap();
            assert!(!restarted.status().is_empty());
            drop(restarted);
            catalog.remove(&package.name).unwrap();
            assert!(catalog.load(&package.name).is_err());
        }
        let catalog = open();
        assert_eq!(catalog.packages.len(), count);
        assert!(catalog.packages.iter().all(|p| !p.installed));
    }
}
