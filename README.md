# baseKeepass Rust 外掛

[下載主程式](https://github.com/SamLaio/baseKeepass/releases/latest) · [下載外掛包與 Firefox XPI](https://github.com/SamLaio/baseKeepassPlugin/releases/latest) · [KeePass、原版外掛與第三方來源](SOURCES.md) · [GPLv3 授權](LICENSE)

## 開始使用

已下載主程式整合包的使用者無須再下載外掛包。若分開下載，請將外掛包解壓縮至空白資料夾，再將 `PluginPackages`、`OptionalPlugins`、`FirefoxBridge` 和 `basekeepass-plugins.exe` 放到同版主程式旁。

完整解壓縮 0.11.9 版，將 `PluginPackages` 保留在執行檔旁。開啟 `basekeepass.exe` 或 `basekeepass-plugins.exe`，解鎖資料庫並按「外掛管理」。在獨立視窗左側選擇套件，右側會顯示用途、使用步驟和權限。從其他位置安裝時選取套件的 `plugin.json`，同資料夾需有配套的 `plugin.dll`。

核對來源後再確認安裝，從「已安裝」選取外掛並按「啟用」。可移除安裝副本並保留原始套件。原生程式碼與主程式共用權限，請只使用可信任且與主程式建置相容的套件。BaseFirefox 和一個其他工具可以同時啟用。並行時瀏覽器不能寫入，停用工具後需重新授權。

**WebDAV**　在首頁按「從網址開啟」，下載並解鎖後，按「外掛管理」。唯讀和讀寫都能使用 BaseFirefox。唯讀時，其他外掛可取得你同意分享的副本，但不保留變更，時間編輯停用。單筆草稿按「寫回遠端」更新檔案，批次欄位、時間、圖示及瀏覽器寫入則在主視窗核准後立即寫回。本機唯讀庫有相同的分享限制。從可寫本機庫選擇「與網址同步」時會停用外掛，完成後可重新啟用。切換資料庫分頁會停止外掛，需在新分頁重新啟用及授權。

**Firefox 本機整合**　[BaseFirefox](BaseFirefox/README.md) 透過 Windows 原生訊息連到本機，可查詢、填入、產生密碼及請求新增或更新。查詢或寫入前請核對網站。

**分享項目**　勾選後外掛可讀取該筆草稿的五個欄位，包含密碼。時間外掛單筆只取得三項時間。多筆模式先用群組或搜尋篩選，勾「選擇多筆已儲存項目」，核對欄位與筆數後分享。「依群組勾選目前清單」包含子群組，只會從目前列表取用項目。若要選整個子樹，先清除左邊的群組篩選。範本與受保護的自訂欄位需要額外授權。多筆分享後按「返回重選」，調整勾選項目後再分享。單筆可按「撤銷分享」或回主視窗改選。切換項目或外掛管理視窗失去焦點時會撤銷分享，原工具仍可使用。單筆草稿按「儲存」或「寫回遠端」才會寫入資料庫。外掛已輸出的檔案或已送出的請求無法收回。

**選用的額外網址轉換工具**　開啟舊庫即可搜尋及編輯 KeePassRPC 額外網址。若其他工具需要一個網址一個欄位，請從 `OptionalPlugins/KeePassUrlConverter/plugin.json` 安裝 KeePassUrlConverter，預覽後另存加密副本。選用外掛可在使用後移除。

## 從主視窗叫用外掛

首次使用可展開「安裝其他外掛…」並選擇本版隨附的套件。已安裝的外掛可從「工具」找到。項目右鍵和上方的「項目」共用同一組操作。按住 Ctrl 點選數筆或按住 Shift 選取一段，再在其中一筆按右鍵。支援批次的工具會先列出待分享項目，確認後才會取得資料。

| 外掛 | 原版主要入口 | 本版操作與差異 |
| --- | --- | --- |
| SimpleSelectionExport | 項目右鍵的文字與 CSV 匯出 | 從項目右鍵或「檔案 → 匯出」開啟。核對選取筆數及分享範圍後，選 TXT 或 CSV。兩者都含明文密碼。 |
| theVaultExport | KeePass 匯出格式 | 在「檔案 → 匯出」選 theVault CSV。預設四欄，群組和備註要另外授權。 |
| BaseFirefox | Firefox 工具列 | 從「工具」管理本機連線，在群組按右鍵選「設為瀏覽器根群組…」限制查詢範圍。 |
| HaveIBeenPwned | 工具、群組及項目右鍵 | 從選取範圍開啟線上密碼檢查。傳送前要再確認。未提供原版的帳號外洩查詢。 |
| HIBPOfflineCheck | 工具、項目、搜尋和項目右鍵 | 從項目右鍵啟用離線檢查，再選本機清單。結果可篩選，未寫回原版狀態標記。 |
| YetAnotherFaviconDownloader | 工具、群組及項目右鍵 | 從群組或項目開啟，授權網址後選來源、預覽並確認套用。 |
| KeePassTimestampChanger | 項目右鍵、歷史版本右鍵 | 在可寫入的資料庫選項目調整時間。歷史版本右鍵改時間尚未移植。 |
| KPEntryTemplates | 項目右鍵、編輯視窗 | 從項目右鍵開啟範本工具，另行分享自訂欄位及指定範本。未提供原版的範本字串複製子選單。 |
| KPEnhancedEntryView | 項目詳細區、工具選項 | 從項目右鍵叫出表格工具，在外掛視窗編輯。主視窗保留原有詳細區。 |
| KeeAgent | 工具、項目、群組、系統匣 | 從工具或右鍵開啟 OpenSSH 代理管理，須自行選擇本機金鑰檔。未從資料庫附件載入金鑰。 |
| KeeAnywhere | 檔案開啟、另存及工具設定 | 從「檔案」開啟雲端工具，使用已設定的 rclone 複製加密資料庫。沒有原版的帳號管理。 |
| SourceForgeUpdateChecker | KeePass 更新檢查流程 | 在「工具」中手動核對專案版本，未在背景自動檢查或安裝。 |

群組右鍵的批次工具只帶入目前顯示的項目。要一併選取子群組，請先切至「所有項目」，在批次工具按「依群組勾選目前清單」。

## 外掛功能與限制

每列連至對應外掛的使用說明。BaseFirefox 為本專案開發，其餘外掛的原始版本與參考檔案列於[原始碼對照表](SOURCES.md)。

| 外掛 | 可用功能 | 限制與注意事項 |
| --- | --- | --- |
| [BaseFirefox](BaseFirefox/README.md) | 查詢本站帳密、跨站搜尋、填入、產生密碼、新增及更新 | 需安裝 Firefox 本機通訊程式及「baseKeepass 連線助手」擴充套件。點鎖頭查本站，單筆自動填入，多筆選擇。輸入關鍵字即可跨站搜尋，核對網站後填入一次，產生及寫入仍須逐次核准。 |
| [KPEnhancedEntryView](KPEnhancedEntryView/README.md) | 編輯標準及自訂欄位、名稱篩選、按住顯示保護值、查看及另存附件 | 可批次修改五個標準欄位，須確認後寫入。附件另存為明文 |
| [KPEntryTemplates](KPEntryTemplates/README.md) | 指定原庫範本、依欄位類型填寫及連結草稿 | 支援密碼確認、到期日和 HTTPS 覆寫，進階編輯器仍有限制 |
| [KeePassTimestampChanger](KeePassTimestampChanger/README.md) | 修改建立、最後修改、最後存取時間 | 可填入現在時間、單筆、批次或逐筆指定，依本機時區輸入，核對 UTC 後套用 |
| [SimpleSelectionExport](SimpleSelectionExport/README.md) | 單筆或多筆 TXT 或 CSV 五欄匯出 | **含明文密碼**，勿以試算表開啟 |
| [theVaultExport](theVaultExport/README.md) | 預設為 2.0 四欄 CSV，可另行授權 2.7 五欄 | **含明文密碼**，2.0 資料夾為 Unknown，2.7 包含群組與備註 |
| [HIBPOfflineCheck](HIBPOfflineCheck/README.md) | 批次掃描本機 HIBP 文字檔、建立及查詢原版格式的 Bloom 篩選器 | 可排除個別項目、篩選結果。篩選器可能誤判，不讀壓縮檔 |
| [HaveIBeenPwned](HaveIBeenPwned/README.md) | 密碼前綴查詢、結果篩選與重試，或下載公開網站外洩清單在本機比對 | 密碼查詢服務可見 IP 和密碼 SHA-1 的前五個十六進位字元 |
| [YetAnotherFaviconDownloader](YetAnotherFaviconDownloader/README.md) | 選擇圖示來源和大小，批次預覽、另存 PNG、套用或重設 | 最多 32 個不同網域，限公開 IPv4 的標準 HTTPS |
| [SourceForgeUpdateChecker](SourceForgeUpdateChecker/README.md) | 查詢發行檔名、解析原版版本網址與擷取規則、數字版號比較 | 不自動安裝更新 |
| [KeeAgent](KeeAgent/README.md) | 查看指紋與公鑰、比對 .pub、移除指定公鑰、指定加入代理的期限及是否每次使用需確認 | 需 Windows OpenSSH 代理，不支援 Pageant 或附件金鑰。鎖定程式不會撤回已加入的金鑰 |
| [KeeAnywhere](KeeAnywhere/README.md) | 以已設定的 [rclone](https://rclone.org/docs/) 瀏覽遠端、複製 KDBX、離線快取、檢查衝突和備份還原 | 限 64 MiB，上傳後回讀核對位元組，未解密驗證。沒有自動同步與雲端帳號管理 |

## 外掛轉換

轉換工具須搭配兩個相鄰的原始碼目錄使用。請將結果寫入新的輸出目錄。

已登記的相同版本原檔會依 SHA-256 產出對應的 Rust 套件與 `PORTING.md`。其他版本需要人工移植。工具能抽取部分 C# 列舉，不會自動翻譯任意 C# 程式或反編譯 DLL。詳見[轉換程式說明](Converter/README.md)。

兩個入口都能在執行時安裝移植後的相容套件，無法直接執行 KeePass 原版 PLGX 或 .NET DLL。打包和測試請參閱[外掛建置說明](Host/README.md)。
