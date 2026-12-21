# BaseFirefox 個人使用與 XPI 簽署

採 Mozilla 的 [自行分發（Unlisted）](https://extensionworkshop.com/documentation/publish/signing-and-distribution-overview/)。一般版 Firefox 可長期安裝簽署過的 XPI，Mozilla 商店不會公開列出。取得 XPI 的其他人也可安裝，請自行保管。此流程沒有把擴充套件綁定到單一帳號。

Firefox 顯示名稱為「baseKeepass 連線助手」。外掛管理仍使用 BaseFirefox。0.1.0 已透過 AMO 開發者中心自行分發，後續更新請沿用同一個項目。詳見[簽署驗收](VERIFICATION.md)。

## 準備送審檔案

從 BaseFirefox 資料夾執行下列檢查。輸出目錄使用新資料夾，勿覆蓋已確認版本。

```powershell
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
node --test .\tests\*.cjs
web-ext lint --source-dir .\firefox-extension --warnings-as-errors
pwsh -File .\Build-Firefox.ps1 -OutputDir .\artifacts\0.1.5
```

只送出 `BaseFirefox-0.1.5.zip`。保留固定的 `basefirefox@basekeepass.local` 識別碼。版本以本專案的 `firefox-extension/manifest.json` 為準，更新時提高版本號。不要沿用其他專案的識別碼或上傳紀錄。ZIP 根目錄應有 manifest、圖示、背景程式、下拉面板 HTML、CSS、JS 與授權文件。0.1.5 的主機權限是 `http://*/*` 與 `https://*/*`，另有 `scripting` 及 `nativeMessaging`，不再使用 `activeTab`。勿夾帶本機通訊程式、DLL、資料庫、憑證或個人設定。

先在 `about:debugging#/runtime/this-firefox` 暫時載入 ZIP，核對展開查詢、單筆自動填入、多筆手動選擇、拒絕、核准、重連及儲存。切換到主程式核准後，再從原分頁展開面板，確認能取回結果。核准期間另開其他分頁，不得取走或清除原要求。使用者確認這份 ZIP 並授權送簽後，再進行下一步。

## 申請不公開簽署

1. 依 [Mozilla 送件說明](https://extensionworkshop.com/documentation/publish/submitting-an-add-on/) 登入 [AMO 開發者中心](https://addons.mozilla.org/developers/)。首次選擇提交新套件，分發方式選 **On your own**。後續版本從同一個套件新增版本並沿用不公開管道。
2. 上傳已驗收的 Firefox ZIP。驗證完成後依介面填寫資料。程式使用可直接閱讀的原生 JavaScript，沒有壓縮混淆或轉譯。若要求審查說明，註明需本機 Windows 程式及測試庫，僅在使用者主動要求時讀寫。不要提供真實帳密。
3. 待 Mozilla 簽署完成後下載 XPI，保留原檔，不再重新壓縮。核對識別碼和版本，逐一比對 ZIP 中檔案與 XPI 內對應檔案的 SHA-256，另確認 XPI 具有 Mozilla 簽章檔案。若僅 `manifest.json` 不同，須檢查差異是否只涉及空白及 Unicode 逸出，且完整 JSON 內容相同。若有其他差異，停止安裝並查明原因。
4. 使用一般版 Firefox 在 `about:addons` 從檔案安裝 XPI，確認沒有簽章錯誤，重啟 Firefox 再驗證功能。不要停用 Firefox 簽章檢查。

若使用 [web-ext](https://extensionworkshop.com/documentation/develop/web-ext-command-reference/) 送件，先將同一份驗收 ZIP 解壓到乾淨的目錄。以該目錄為 `--source-dir`，使用 `web-ext sign --channel=unlisted` 並指定獨立的 `--artifacts-dir`。AMO API 認證資料僅由使用者本機安全提供，不放入原始碼、ZIP、命令列或測試報告。網頁和命令列擇一送審即可。
