# BaseFirefox 0.1.5 與 baseKeepass 0.11.8 驗收

2026-12-22　Rust 外掛與 FirefoxBridge 0.1.3。Firefox 連線助手在 HTTPS 頁面展開時仍查本站，輸入關鍵字後跨站搜尋。33 項 Node 測試及 11 項 Rust 外掛測試通過。隔離 Firefox 在模擬原生訊息及測試頁驗證網址命中、核對、取消及確認填入。詳見[驗收紀錄](https://github.com/SamLaio/baseKeepass/blob/v0.11.9/docs/驗收報告-0.11.8.md)。

## Mozilla 不公開簽署與連線驗收

- Mozilla 已審查通過 0.1.5，檔案編號 5446183，0 個錯誤和 0 個警告。送審 ZIP 有 7 個檔案。簽署的 XPI 多出 5 個 META-INF 簽章檔，manifest.json 排版不同但 JSON 相同，其餘內容完全一致。
- 在隔離 Firefox 162.0.1 安裝簽署版 0.1.4，更新為 0.1.5，重啟前後均為 signedState 2、active true。沒有變更日常 Firefox 設定檔。使用者須自行透過 about:addons 安裝新版 XPI。
- 已將目前使用者的 FirefoxBridge 切換至 0.11.8，核對原生訊息設定路徑，保留舊版目錄與舊設定檔。隔離測試副本呼叫正式原生通訊程式兩次，均收到 offline，測試時未連接已解鎖的資料庫。未以已簽署套件搭配使用者資料庫進行端到端填入。
- 送審 ZIP SHA-256 為 `690EE973A597A0A5B8C2C71A3BA26023F9C8F2A32BCBE5CD911F35D4C41D0EF1`。
- 簽署 XPI SHA-256 為 `EC1163A76333BA01AAFB17F7C3399E6EFF1DC6963F772D208733EE6FEFFFEAE1`。

# BaseFirefox 0.1.4 與 baseKeepass 0.11.6 驗收

2026-12-22。Rust 外掛及 FirefoxBridge 0.1.2。啟用即授權查詢，鎖定、停用及切庫時撤銷。Firefox 取得全部 HTTP 及 HTTPS 網站權限，僅在展開面板時查詢目前 HTTPS 來源。

Rust 測試 8 項、Node 測試 29 項、web-ext lint 及 15 個隔離 Firefox 情境通過。範例頁搭配模擬通訊，確認兩個不同來源在同一工作階段可分別查詢與填入，HTTP 頁面不查詢。另以正式套件驗證主程式的外掛載入與重新啟動。

## Mozilla 簽署及升級

- Mozilla 已通過 0.1.4 不公開審查，檔案編號 5445349。簽署檔包含 5 個 META-INF 簽章相關檔案。比對送件的 7 份檔案，manifest.json 僅排版調整，JSON 完全相同，其餘檔案逐位元組一致。
- 在隔離的 Firefox 162.0.1 安裝正式簽署版 0.1.3，再升級為 0.1.4，重新啟動前後均為 signedState 2，active 為 true，識別碼為 `basefirefox@basekeepass.local`。
- 已將目前 Windows 使用者的原生訊息設定切換到 `dist/0.11.6/FirefoxBridge`，保留 0.11.5 的檔案與設定檔。隔離 Firefox 的測試副本兩次呼叫實際通訊程式，均收到 offline。這項測試確認原生訊息可往返，當時沒有連上的資料庫。未在日常瀏覽器安裝套件，未使用私人資料庫或真實網站帳密。
- 送審 ZIP SHA-256 為 `1897c2c09ef01ae2f37ba54cfbdb3580d8a3d9eb06f120795c2a35988151c762`。
- 簽署 XPI SHA-256 為 `d42fb4454684573971c968e9e7b2b12fdb6b80e5c6354b191e9c3195174cad50`。

# BaseFirefox 0.1.3 與 baseKeepass 0.11.5 驗收

2026-12-22，Windows 桌面版 Firefox 162.0.1。搭配 Rust 外掛及原生通訊程式 0.1.1。使用「本次啟用直接查詢」時，鎖定、切庫及停用會結束授權。取消勾選後新查詢會重新要求核准，既有結果最多保留原先的 30 秒。

## 功能與相容性

- 主程式與 BaseFirefox 均通過格式及 Clippy 檢查。主程式一般及 release 測試各 136 項通過，另執行原本需要正式套件的 8 個外掛重選整合測試並通過。BaseFirefox 的 8 項 Rust 測試通過。正式版外掛宿主驗證 12 個套件的安裝、載入、介面及重新啟動，包含新版 BaseFirefox。
- 主程式測試涵蓋不同 HTTPS 來源、主機與連接埠、已儲存內容、刪除、過期請求、授權撤銷與重新啟用。產生密碼及寫入仍要求核准。原庫兩種 JSON 設定的 NeverAutoFill 同時檢查欄位與自訂資料，大小寫不同或重複時保留限制。只在外掛明確傳回 manualOnly 為 false 時允許單筆自動填入。
- 27 項 Node 測試通過，另核對兩份 JavaScript 語法。測試包含頁面導覽、切換分頁、資料庫工作階段失效、表單重繪、註冊與重設密碼頁、PIN、驗證碼及表單目的地。web-ext lint 與 Mozilla 送件驗證均無錯誤或警告。
- 在隔離的 Firefox 暫時安裝原封 ZIP 成功。下拉面板分別測試 9 個情境，包含仿照 Cloudflare 公開登入頁的帳密欄、混合驗證碼欄、同頁分步登入、多筆篩到一筆仍需點選、收起後核准再展開、禁止自動填入的項目、舊版缺少標記、跨站表單及成功填入後清空欄位再次展開。重複展開測試只收到兩次查詢且兩次都重新填妥，表單未送出。
- 上述操作使用測試副本、假資料、攔截回應的範例 HTTPS 網頁及模擬原生回覆。副本額外授予範例站與本機測試回報權限，送件檔沒有這些權限。未在使用者的 Firefox 設定檔、個人資料庫或真實 Cloudflare 帳號上填入或登入。
- 建置版、交付目錄及重新解壓縮的程式共啟動五次，均確認視窗版本及正常結束。主程式壓縮檔解壓後逐檔核對 44 份檔案，SHA-256 全部一致。Firefox 擴充套件獨立提供。

## Mozilla 不公開簽署與本機切換

- Mozilla 0.1.3 版本紀錄。送件 ZIP 只有 7 份檔案，沿用 basefirefox@basekeepass.local，權限為 activeTab、scripting、nativeMessaging，未公開上架。
- 下載的 XPI 附有 5 份 META-INF 簽章相關檔案，原始檔案的 SHA-256 一致，僅 manifest.json 由 Mozilla 重排，完整 JSON 相同。在獨立 Firefox 設定檔正式安裝 0.1.2，原地更新到 0.1.3 並重新啟動。兩次均確認 signedState 為 2、已啟用且安裝檔與下載內容相同。
- 目前使用者的 FirefoxBridge 已切換至 `baseKeepass\dist\0.11.5\FirefoxBridge`。核對登錄值、程式路徑、stdio 與唯一允許的擴充套件識別碼。保留 0.11.4 的設定檔與執行中的程式。不同通訊版本的管道分開，仍檢查登入工作階段及雙端路徑。
- 切換後在隔離 Firefox 只送出兩次原生狀態查詢，均得到 offline。當時新版主程式及外掛未啟用，舊版仍開啟。尚未透過使用者的已解鎖資料庫驗證整條連線。

| 檔案 | SHA-256 |
| --- | --- |
| BaseFirefox-0.1.3.zip | `acac4f1e66cd1e42e78339f3ada948733cacd71d185234063ebf165a4d35978e` |
| BaseFirefox-0.1.3.xpi | `caedc96d35ed923af06210c9c1c6b31aebf50afbe170677498b5b5af55e82690` |
| basekeepass-0.11.5.zip | `cc5f06b9763c94afed3bcf8efa332faa53fa1c4d2494b729b71983d18aa855c6` |

## 本機空間

主專案由 5,451.63 MiB 增至 6,420.34 MiB，含共用建置快取 5,329.01 MiB。外掛專案 708.23 MiB，含快取 703.74 MiB。D 槽本次變動快取約 1,036.14 MiB，初估 460 MiB，因 Rust 版本及測試設定需重建，調整為 1,536 MiB。C 槽隔離測試目錄 `%LOCALAPPDATA%\Temp\direct-390f0cef6c7c` 約 161.48 MiB，軟上限 306 MiB。未清除其他測試檔或先前快取。

---

# Firefox 下拉面板 0.1.2、0.1.1 與 baseKeepass 0.11.4 驗收

2026-12-22，Windows 桌面版 Firefox 162.0.1。只更新瀏覽器擴充套件，主程式、Rust 外掛與 FirefoxBridge 沿用原版。

- FirefoxBridge 已為目前的 Windows 使用者登記至 0.11.4 目錄。連線測試只要求狀態，連續兩次回報唯讀，未讀取個人登入項目。
- 0.1.1 的 10 項及 0.1.2 的 12 項 Node 測試均通過，web-ext lint 與 AMO 自動驗證無錯誤或警告。獨立複驗確認切換分頁不會中斷另一頁的核准，逾時與失效時不得將密碼填入表單。
- 0.1.1 於面板關閉 32 秒、Firefox 回收背景程序後，舊結果已失效，但核准記號仍留在工具列。0.1.2 以同一測試重現背景程序回收，確認重新展開前記號就已清除，展開後沒有舊結果。若背景程序突然中斷，下一次開啟原分頁面板時補清。
- 無頭 Firefox 可暫時載入原封 ZIP。面板流程使用測試副本，自動開啟實際工具列下拉面板，模擬原生程式核准回覆及範例 HTTPS 表單。查詢後收起再開、保留中文搜尋詞、整列填入、略過驗證碼、產生密碼後復原編輯、儲存後查看結果及徽章清除通過。查詢、產生、儲存各收到一次要求。
- 測試副本加入範例站及本機測試回報權限。無頭模式的快捷鍵未能啟動工具列，單靠程式展開面板也無法穩定取得 activeTab。送件 ZIP 沒有新增這些測試權限，沿用 activeTab、scripting、nativeMessaging。未以日常設定檔點擊新版工具列，未在真實登入頁或 WebDAV 庫填入、更新或儲存。關閉瀏覽器或背景程序被回收會清除未取回的結果。

## 簽署檔與升級

兩版均已透過 Mozilla 開發者中心自行託管管道送件，審查通過並下載 XPI。每份 XPI 含 5 個簽章相關檔案。原有 6 個非 manifest 檔案逐一比對 SHA-256 相同，manifest.json 僅有縮排及 Unicode 逸出差異。識別碼皆為 `basefirefox@basekeepass.local`，沒有增加權限。

以兩個隔離的 Firefox 設定檔分別從 0.1.0 正式升級至 0.1.1、0.1.2。兩版安裝後、重新啟動後都確認 signedState 為 2、active 為 true，且設定檔中安裝的 XPI 與下載檔完全一致。

| 檔案 | SHA-256 |
| --- | --- |
| BaseFirefox-0.1.2.xpi | `E7313CC2E928DFD7641FC932BA8AE3DBE3100BC42DBA2F4EED0287BD759928FD` |
| BaseFirefox-0.1.2.zip | `BF3E1ED9B02DB14E098027FEB6484329BDE1FAEE834A502F5C8392D66355D341` |
| BaseFirefox-0.1.1.xpi | `DDB18B528F54137510FDBAAC925B20892AAE40E0F6A70D40056E76BCD4C2AE94` |
| BaseFirefox-0.1.1.zip | `A8B025C6FC0EC241283D3AF9A68A22FD249BED89DA15D017997F257CEFB540F4` |

## 磁碟使用

主專案約 5,451.63 MiB（含既有快取 4,469.35 MiB），外掛專案約 708.21 MiB（含既有快取 703.74 MiB）。D 槽未增加建置暫存。本次未重建 Rust 程式。C 槽暫存觀測峰值約 245.04 MiB。初估 198 MiB，增加第二份簽署版隔離升級驗證及保留前次測試檔後，額度調為 270 MiB。

自動審核以政策限制拒絕遞迴清除本次的三個連線測試目錄，未再嘗試刪除。這三個目錄與本次面板驗證目錄均可重建，共約 245 MiB。

- `%LOCALAPPDATA%\Temp\basekeepass-status-ki1fkxxy`
- `%LOCALAPPDATA%\Temp\basekeepass-status-lzp3v6qy`
- `%LOCALAPPDATA%\Temp\basekeepass-status-v7jztc2j`
- `%LOCALAPPDATA%\Temp\popup-test-db1f7da48408`

---

# BaseFirefox 0.1.0 與 baseKeepass 0.11.4 驗收

2026-12-22，Windows 桌面版 Firefox 162.0.1。

## Mozilla 自行分發版

- Mozilla 驗證時要求名稱不能包含 Firefox 商標。擴充套件改名為「baseKeepass 連線助手」，外掛管理仍顯示 BaseFirefox。原識別碼 `basefirefox@basekeepass.local`、版本與權限均保留。
- 表單測試 3 項通過，web-ext lint 與 AMO 驗證均無錯誤或警告。透過 AMO 開發者中心提交桌面版 ZIP，已審查通過，下載後只變更檔名，沒有重新封裝。未上架公開清單，持有 XPI 的人仍可安裝。
- 簽署檔內含 5 個 META-INF 簽章相關檔案。原有 7 檔中，6 檔 SHA-256 相同。`manifest.json` 重新縮排並改用 Unicode 逸出，重現格式後逐位元相同，內容和權限相符。
- 以一般版 Firefox 的隔離設定檔正式安裝 XPI，安裝及重啟後均確認版本 0.1.0、signedState 2、active true、appDisabled 及 userDisabled 均為 false。安裝後的 XPI 與下載檔完全相同。未停用簽章檢查。
- 本次測試沒有在個人設定檔安裝，也沒有在真實網站填入帳密或使用個人 WebDAV 資料庫。下方 0.11.3 的測試副本結果與限制另列。

## 主程式與套件

- 格式、Clippy 及 134 項測試通過，另以正式套件驗證 8 個外掛可重新選取。12 個隨附外掛通過安裝、啟動、顯示、重啟及移除測試。KeePassRPC 已移出隨附清單，舊版資料保留。
- 主程式 ZIP 共 44 檔，逐檔比對 SHA-256。送簽後只更新 4 份說明文件，主程式、原生通訊程式與 DLL 均未改變。XPI 獨立提供。

| 檔案 | SHA-256 |
| --- | --- |
| BaseFirefox-0.1.0.xpi | `82D110892BD3C8ED044940132DEADABC12F78A10386B557435F3AA50AEC38750` |
| BaseFirefox-0.1.0.zip | `2BBAA4177057645090F9E637B7F62614923AB28FB72E46BD33E2CBD20A4E8627` |
| basekeepass-0.11.4.zip | `58878CFE47D9293BC6513A41258E9BEB60E998DBFADF68A8D9D94A2ED2278AB7` |

獨立複驗確認送件 ZIP 的 7 個檔案與來源相同、兩份簽章清單的 SHA-256 摘要與 CMS 簽章有效。離線檢查未另行驗證信任鏈與 COSE 簽章，實際安裝由 Firefox 執行簽章檢查。

## 磁碟使用

主專案約 5,451.52 MiB，含建置快取 4,469.35 MiB。外掛專案約 708.19 MiB，含快取 703.74 MiB。原有快取分別約 4,226.75 與 703.74 MiB。沿用共用建置目錄，D 槽本次變動暫存觀測峰值約 434.17 MiB，軟上限 1,832 MiB。C 槽隔離測試目錄 `%LOCALAPPDATA%\Temp\catalog-14ab54575e10c8` 約 158.50 MiB，可於驗收後清理，軟上限 701 MiB。未清除既有快取。

---

# BaseFirefox 0.1.0 與 baseKeepass 0.11.3 驗收

日期為 2026-12-22，平台為 Windows、Firefox 162.0.1。所有登入、密碼及資料庫均為合成測試資料。

## 驗收結果

| 項目 | 結果 |
| --- | --- |
| 主程式 | 格式、Clippy、偵錯與最佳化建置測試通過。兩種模式各 133 項，另有 1 項需正式包的測試獨立通過。 |
| 外掛管理 | 主視窗與外掛管理可回覆同一請求，具有按鈕延遲、失焦防誤觸與逾時。涵蓋唯讀資料庫及其他工具並行。 |
| KeePassRPC | 21 項通過，含加密本機連線、舊配對遭拒後正常結束、新配對、重連、Windows 記住與撤銷、分享及停止分享搜尋清單、單筆讀取核准。依 Firefox Kee 4.0.7 程式碼核對格式，沒有在使用者的 Kee 設定檔配對。 |
| BaseFirefox | Rust 6 項、Node 表單 3 項、另行模擬 17 個表單案例通過，含舊工作階段失效、跨來源、唯讀帳號、驗證碼與動態表單。 |
| Firefox | 原封 ZIP 可用暫時安裝載入。web-ext lint 無錯誤、警告或通知。以隔離設定檔、攔截建立的 HTTPS 表單、測試版主程式與正式 DLL 和本機通訊程式實測。 |
| 原生傳輸 | 實際 Firefox 呼叫本機程式，逐次核准、同來源篩選、帳密填入且驗證碼欄空白、產生 24 碼密碼、新增、更新、讀回、拒絕及重新連線通過。測後已撤銷暫時登記，無須調整簽章設定。 |
| 打包 | 13 個 DLL 全部通過安裝、載入、顯示、重啟及移除測試。8 個分享外掛另測重新選取。主程式與外掛入口 EXE 啟動和正常離開通過。主程式 47 檔及擴充套件 7 檔逐一核對 SHA-256。 |

## 測試限制

無頭 Firefox 以快捷鍵觸發工具列按鈕未成功。完整流程另以測試副本自動開啟擴充套件視窗，僅在測試副本加上範例網站及本機測試回報權限，並在測試主程式模擬核准按鈕。未驗證正式工具列點擊、使用者真實網站、實際 WebDAV 帳號、Mozilla 送簽及簽署後跨重啟保留。Firefox 正式工具列請在一般 HTTPS 登入頁以測試庫驗收。原版 Kee 的工具列彈窗切換焦點後可能關閉，無法保證收到手動搜尋的詳細資料。實機橘鎖原因未確認。

## 本機交付檔

- `basekeepass-0.11.3.zip` SHA-256 `07D380BE9D6E5498090AAC7688F5A09E81C60955F6C21CB7DDDFF36A91529024`
- `BaseFirefox-0.1.0.zip` SHA-256 `F7EF6B70F75F8517A3BEDD390A2B8C3291E4E0B26327AA086A69E89F525BDC32`

原始碼均放在 baseKeepassPlugin 的對應外掛目錄，共用介面與主程式畫面在 baseKeepass。SamUGet 僅唯讀比對，沒有帶入其簽署身分、上傳紀錄或憑證。送簽見 [SIGNING.md](SIGNING.md)。

## 磁碟使用

主專案約 5,099.90 MiB（含建置快取 4,226.75 MiB），外掛專案約 708.19 MiB（含快取 703.74 MiB）。工作開始前兩邊快取約 3,017.80 和 703.74 MiB。D 槽本次變動暫存觀測峰值約 1,465.54 MiB，新增 Windows 相依功能與測試建置，採共用 target，軟上限 1,536 MiB。C 槽測試目錄峰值約 560.84 MiB，上限 1,024 MiB。既有共用快取未清除。

自動審核阻擋遞迴清除這次建立的暫存，原因只顯示政策封鎖。下列兩個測試目錄仍占用約 588.64 MiB，與正式交付檔分開。

- `%LOCALAPPDATA%\Temp\keeui-c0305c05559f48379b24ff06caa5a935` 約 560.84 MiB
- `baseKeepass\target\basefirefox-pipe-qa` 約 27.80 MiB
