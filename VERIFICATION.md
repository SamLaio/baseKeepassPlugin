# 0.11.9 外掛驗收

2026-12-22　驗證 12 個隨附套件、選用的 KeePassUrlConverter、轉換工具與 BaseFirefox。詳見[主程式及外掛驗收報告](https://github.com/SamLaio/baseKeepass/blob/v0.11.9/docs/驗收報告-0.11.9.md)。

# 2026-12-21 本機驗證

## 0.9.0 移轉驗證

整合主程式 0.9.0、Host 和 12 個外掛 0.4.0，轉換程式 0.1.0。外掛共 74 項，另跑 Host 及轉換產物。包含兩項需使用 `-- --include-ignored` 的測試，分別連線至 HIBP 的公開網站清單及四個圖示來源。實測資料均為合成或公開測試值。見[逐項測試、未覆蓋範圍及檔案雜湊](https://github.com/SamLaio/baseKeepass/blob/v0.11.9/docs/驗收報告-0.9.0.md)。

## 0.8.0 移轉驗證

主程式 0.8.0 搭配 Host 與 12 個 Rust 外掛 0.3.0、轉換程式 0.1.0。參閱[逐一實測、與原版的差異及測試環境](https://github.com/SamLaio/baseKeepass/blob/v0.11.9/docs/驗收報告-0.8.0.md)。本次另測試 KeePassRPC 與其餘 11 個外掛逐一並行，及逐檔與整批轉換的輸出一致性。

## 0.7.0 移轉驗證

主程式 0.7.0、整合啟動程式及 12 個外掛 0.2.0，轉換程式 0.1.0。各套件請使用自己的鎖定檔。詳見[移轉驗收報告](https://github.com/SamLaio/baseKeepass/blob/v0.11.9/docs/驗收報告-0.7.0.md)與[原版差異](https://github.com/SamLaio/baseKeepass/blob/v0.11.9/docs/移轉差異.md)。

- 主程式使用 KeePass 2.62 合成資料驗證金鑰檔、群組、附件、圖示、歷史還原及 WebDAV 合併，另以原版程式庫重讀結果。
- KeePassRPC 使用 Kee 官方 TypeScript 產生 v1/v2 寫入資料，在隔離的動態連接埠執行配對、查詢、核准或拒絕新增及更新、版本衝突、鎖庫斷線等測試。沒有使用瀏覽器個人設定或真實密碼。
- 批次授權以兩筆假資料測試，未點選時不應提出時間或圖示變更。KPEntryTemplates 額外驗證原版範本識別碼與保護欄位。SSH 與雲端使用測試替身。

## 歷次驗證

以下為主程式 `basekeepass` 0.3.0 的初次移植紀錄。整合啟動程式 `basekeepass-plugins`、轉換程式 `basekeepass-convert` 與各外掛為 0.1.0。主程式和外掛在相鄰的 `baseKeepass` 與 `baseKeepassPlugin` 目錄。各套件均有自己的 Cargo 清單與鎖定檔。以主程式中的 [Rust 外掛介面](https://github.com/SamLaio/baseKeepass/blob/v0.11.9/docs/development.md) 靜態註冊，整合版啟動時呼叫同一個 `basekeepass::run`。

## 0.6.0 本機與 WebDAV 同步驗證

- 12 個外掛逐檔與批次轉換結果相同，5 份列舉檔共 16 個列舉，均通過編譯檢查。逐檔產出套件通過 34 項發行版測試，整批輸出另以 Host 建置，通過 12 個外掛的註冊、顯示、停用與重新啟動測試。
- 以主程式面板程式碼檢查本機和遠端的可寫與唯讀狀態。兩種可寫來源都可啟用 12 個外掛，唯讀來源各可啟用 11 個，時間編輯拒絕啟用。
- 使用 Kee 的 TypeScript 通訊程式碼查詢唯讀與可寫 WebDAV 庫，以及合併完成的本機庫。同步後兩種協定都取得符合條件的 4 筆已存項目，測試前後本機檔案雜湊相同。若兩端各自修改群組與隱藏設定，合併不得產生原本兩端都不能查詢的網站登入。
- 詳細測試範圍與限制見[移轉驗收報告](https://github.com/SamLaio/baseKeepass/blob/v0.11.9/docs/驗收報告-0.6.0.md)。

## 0.5.0 WebDAV 外掛驗證

- 在一次性本機 WsgiDAV 服務上，使用 KeePass 2.62 產生的虛構 KDBX 4.1 檔。以主程式面板程式碼驗證 12 個外掛在讀寫模式的啟動與分享。唯讀模式有 11 個可啟動，時間外掛拒絕啟用，單筆副本未改動草稿。兩輪都只有 GET。
- 另以模擬 WebDAV 及 [Kee 官方 TypeScript](https://github.com/kee-org/browser-addon) 的配對與加密程式碼，從下載、解鎖到實際 KeePassRPC 介面做 v1 和 v2 查詢。無 ETag 的唯讀模式、強 ETag 的可寫模式都只回傳同來源、已核准的已儲存項目。測試使用隔離的動態連接埠，沒有連到已安裝的 KeePass 或個人瀏覽器。
- 0.5.0 使用原網址條件式寫回，0.6.0 加入本機與網址副本雙向合併。詳見[主程式開發說明](https://github.com/SamLaio/baseKeepass/blob/v0.11.9/docs/development.md)。

## 0.4.0 相容性驗證

主程式加入 WebDAV 讀寫。已更新整合版與各外掛的 Cargo.lock，使用轉換器重新產出全部 12 個套件，逐一核對原始碼與鎖定檔，重新建置整合版並通過註冊及啟停測試。遠端資料庫不啟用外掛。

## 本機重建

在 `baseKeepassPlugin` 根目錄執行。測試需要本機連接埠 12546 或 12547 其中一個可用。整合版輸出為 `..\baseKeepass\target\release\basekeepass-plugins.exe`。

```powershell
$env:CARGO_TARGET_DIR = (Resolve-Path ..\baseKeepass).Path + '\target'
cargo test --locked --manifest-path ..\baseKeepass\Cargo.toml
cargo test --locked --manifest-path .\Converter\Cargo.toml
cargo test --locked --manifest-path .\KeePassRPC\Cargo.toml
cargo test --locked --manifest-path .\Host\Cargo.toml
cargo build --locked --release --manifest-path .\Host\Cargo.toml
```

逐一檢查其他外掛時，把 `KeePassRPC` 換成各自的目錄名稱。Host 測試涵蓋註冊、生命週期與介面顯示，個別功能要執行各外掛的單元測試。轉換後的資料夾可用 `cargo test --locked --manifest-path "$out\KeePassRPC\Cargo.toml"` 直接測試。若要重新整合整批輸出，在新輸出目錄複製一份 `Host` 的 `src`、`Cargo.toml` 與 `Cargo.lock`，調整複本中 `basekeepass` 的路徑指向主程式，其餘套件使用同層資料夾。

## 0.3.0 結果

15 個套件皆通過 `cargo fmt --check`、`cargo clippy --all-targets --locked -- -D warnings` 和 `cargo test --locked`。共 51 項，未重複計算重跑與以下額外測試。

| 範圍 | 測試數 | 核對重點 |
| --- | ---: | --- |
| 主程式 | 11 | 加密讀寫、錯誤密碼、唯讀、衝突、鎖定、授權和時間持久化 |
| 轉換程式 | 5 | 輸入檢查、受限解壓、列舉、指紋比對與拒絕覆寫 |
| Host | 1 | 一次遍歷 12 個註冊項目，逐一啟動、顯示、停止及重新啟動 |
| KeePassRPC | 9 | 配對、加密通訊、查詢、禁止寫入及斷線 |
| SimpleSelectionExport、theVaultExport、KPEnhancedEntryView、KPEntryTemplates、KeePassTimestampChanger | 各 1 | 單筆匯出格式、編輯、套用範本及日期解析 |
| HIBPOfflineCheck、HaveIBeenPwned、SourceForgeUpdateChecker | 各 2 | 離線比對、線上請求格式、回應及版本解析 |
| YetAnotherFaviconDownloader | 4 | 網域與位址限制、解碼、重編碼與另存 |
| KeeAgent、KeeAnywhere | 各 5 | 模擬命令、路徑限制、狀態處理及拒絕覆寫 |

## 額外驗證與限制

- 對 11 個 PLGX 及 SimpleSelectionExport.dll 逐一轉換，再以整個原始資料夾轉換。兩種輸出逐檔比對一致。CsvHelper.dll 為相依檔案。5 份獨立列舉檔含 16 個列舉，均經 rustc 檢查。12 份產出套件均通過 Release 測試，再由產出套件建置整合版及執行 Host 測試。
- 以暫存的主程式副本進入實際工作區，模擬介面繪製，測試全部 12 個外掛的啟用、分享與撤銷。7 個外掛使用草稿，1 個使用時間，4 個不取得草稿或時間。沒有觸發寫入時，磁碟內容維持原樣。
- 以 KeePass 2.62 官方程式庫檢查虛構資料的五個欄位及三項 UTC 時間。另以 3.1、4.0、4.1 樣本確認原有資料庫唯讀，刪除項目不出現在搜尋結果，嘗試儲存後原檔未變。
- 使用 [Kee 瀏覽器擴充套件](https://github.com/kee-org/browser-addon) 的 TypeScript 配對及加密程式碼，在本機 12547 測試 v1、v2 登入查詢、拒絕、禁止寫入及關閉連線。未操作真實瀏覽器自動填寫。
- 以 KeePass 公開端點實測 SourceForge 檔名解析與網站圖示下載。版本為 2.62，32 × 32 圖示另存 PNG 後解碼像素一致。密碼外洩查詢只使用測試資料與模擬回應。
- 以一次性本機測試程式模擬 rclone 子行程，進行虛構 KDBX 的來回複製。位元組一致，重複寫入和無效檔頭均被拒絕。未驗證真實雲端、SSH Agent 或代理期限，未操作個人金鑰。
