# baseKeepass 外掛入口

`basekeepass-plugins.exe` 與 `basekeepass.exe` 使用相同的外掛管理視窗。將 `PluginPackages` 放在執行檔旁，解鎖資料庫後按「外掛管理」，選取外掛、核對來源、確認安裝，再按「啟用」。也可以按「從檔案安裝」，選取外部套件的 `plugin.json`。使用方式見[外掛清單](../README.md)。

僅安裝及啟用可信任的原生套件。外掛與主程式具有相同權限，SHA-256 可檢查檔案是否與說明檔一致，無法證明作者身分。停用會結束外掛工作，移除會刪除安裝副本。已載入的 DLL 會在主程式結束後釋放。原版 KeePass 的 PLGX 和 .NET DLL 不能直接載入。

## 本機建置與驗證

將 `baseKeepass` 和 `baseKeepassPlugin` 放在同一個父目錄。在 Windows PowerShell 7 從 `baseKeepass` 根目錄執行下列指令。使用相同原始碼、工具鏈、架構和建置設定產生主程式與外掛。

```powershell
cargo build --locked --release
cargo build --manifest-path ..\baseKeepassPlugin\Host\Cargo.toml --locked --release --target-dir target
pwsh -File ..\baseKeepassPlugin\Build-PluginPackages.ps1 -OutputDir .\target\release
$env:BASEKEEPASS_TEST_PACKAGES = (Resolve-Path .\target\release\PluginPackages).Path
cargo test --release --locked --manifest-path ..\baseKeepassPlugin\Host\Cargo.toml --target-dir target -- --ignored --nocapture
```

打包指令會掃描各外掛子目錄的 `plugin.json`，建置 `cdylib`，並寫入版本及 DLL 的 SHA-256。請使用空白的套件輸出目錄，避免混入舊檔。整合測試會在暫存目錄安裝、啟用、繪製介面、重新啟用及移除每份套件，使用虛構資料。設定 `"bundled": false` 的外掛不隨附。若輸出目錄已有該外掛，請另選乾淨的輸出目錄。

在 `"bundled": false` 之外另設 `"optional": true` 時，腳本會把選用外掛的 `plugin.dll`、`plugin.json` 和 `README.md` 放在 `OptionalPlugins/<外掛名稱>/`，並從輸出的說明檔移除兩個打包欄位。一般套件仍在 `PluginPackages/`。如需 KeePassUrlConverter，請按「從檔案安裝」選取 `OptionalPlugins/KeePassUrlConverter/plugin.json`。舊版 KeePassRPC 不會打包。
