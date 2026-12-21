# baseKeepassPlugin 專案慣例

本專案是相鄰的 [baseKeepass](https://github.com/SamLaio/baseKeepass) 的 Rust 外掛、外掛宿主、轉換工具及 Firefox 擴充套件。各子目錄獨立建置。自製程式碼採 GPL-3.0-only，授權全文見根目錄 LICENSE。

## 文件語言

所有自行撰寫的說明、文件、介面文字及使用者回覆一律使用正體中文（臺灣用語），包含 README、慣例檔、技能文件、release notes、操作說明與進度訊息。程式識別字、API、檔名、外部產品名稱與第三方授權可保留原文。使用者當次明確指示優先。

## Orca 四角色協作（單一對話）

每項專案任務先由外層 Codex 依 `switch-orca` 判斷是否需要 Orca。能安全獨力完成的簡單工作直接處理並驗證，不載入角色或版本。需要分工才選 Plus 或 Pro 100，交由原對話的 Mai 統籌。一般問答直接回答。子代理不再選版或派工，不另開一般對話。若缺少選版技能，說明限制，勿省略複雜或高風險工作的分工與驗收。

## 文件分工

- README 僅說明產品功能、安裝與使用方式，可連結其他文件。開發、建置、測試與簽章說明放在 `Host/README.md`、`Converter/README.md` 與 `BaseFirefox/SIGNING.md`。
- 根目錄 `CHANGELOG.md` 隨原始碼維護，記錄新增、調整、修正及遷移。發版時由對應版本整理 release notes，不得只在被忽略的檔案保留變更紀錄。
- 兩者固定採「版本、日期、新增／修改／刪除內容」格式。將已完成且提交的具體變更列入對應版本，不加發行狀態標籤或免責敘述。測試紀錄、內部操作歷程及待辦事項另存。整理紀錄不代表已獲 GitHub 發布授權。

## Git 操作授權

可讀取狀態、修改工作檔案、建置、測試與產出本機檔案。只有當前最新使用者訊息明確要求時，才可於授權範圍內變更暫存區、歷史、分支或遠端。commit、push、tag、建立或更新 release、上傳附件須分別獲得授權。先前授權不自動延用，撰寫本檔不授權上述操作。

## Commit 前檢查

- 核對需求範圍、差異、已暫存檔案與相關文件。隨程式碼維護 `Cargo.lock`，排除建置產物、發版檔案、真實密碼資料庫、金鑰與其他機密。
- Rust 變更在各受影響套件目錄執行 `cargo fmt --check`、`cargo clippy --locked --all-targets -- -D warnings`、`cargo test --locked`，並驗證受影響的行為。純文件修改核對內容即可。

## Push 前檢查

完成 Commit 前檢查，另核對目標遠端、分支、待推送的 commits、版本及相關文件，確認全數在授權範圍內。

## EXE、DLL 與 XPI 產出前版本檢查

- 發行目錄和發行標籤依對應主程式的 Cargo.toml 版號決定。核對各 Cargo.lock 中的 basekeepass 版本。原生外掛和宿主依各自 Cargo.toml，Firefox 擴充套件依 BaseFirefox/firefox-extension/manifest.json。不可用主程式版號取代各套件自身版本。
- 行為變更才評估升版。僅更新文件、授權或壓縮內容時沿用相同版本，核對執行檔雜湊不變，不移動已發布標籤。

## Release 前檢查

核對兩個倉庫的來源提交、版本、發行標籤、變更紀錄和說明。依 Host/README.md 建置並在隔離環境驗證正式 DLL 的載入、操作、停用及移除，分開驗證選用套件。依 BaseFirefox/SIGNING.md 核對 XPI。打包、送簽、提交、推送、標籤、發行及上傳附件各自依授權執行。

## Release 輸出慣例

發行檔集中於 dist/<主程式版本>/。外掛 ZIP 包含外掛入口、PluginPackages、OptionalPlugins、FirefoxBridge、使用說明、上游來源和完整授權，XPI 獨立提供。解壓後核對檔案清單與 SHA-256。忽略 target、dist、連線設定、資料庫、金鑰及本機憑證。移植用原始 PLGX 與 DLL 不納入版本控制。

## 簽章設定慣例

Windows 產物未設定 Authenticode。Firefox 的 XPI 使用 Mozilla 自行分發簽署。未經授權不建立金鑰或憑證，不讀取、輸出或提交密碼及私鑰。
