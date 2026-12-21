# SourceForgeUpdateChecker

參考 [SourceForgeUpdateChecker](https://sourceforge.net/p/kpsfupdatechecker/code/HEAD/tree/) 的檔名判讀方式。

- 線上查詢時輸入專案代號，例如 `keepass`，按「傳送代號至 SourceForge 查最新版本」。程式僅送出 HTTPS HEAD，從回應的下載位置解析檔名，不跟隨轉址。服務會知道你的 IP 和代號。
- 也可以輸入 `KeePass-2.62-Setup.exe` 之類的發行檔名，按「離線判讀檔名」，不會連線。

在「已安裝版本」填入 2 至 4 段數字版號後，可用查詢或離線解析的結果比較版本。各段須介於 0 至 65535，省略的尾段視為零。此功能不會下載或安裝更新。

直接輸入檔名時，只辨識單一的二至四段數字版本。顯示的是預設下載檔所含的數字，不判斷測試版或不同平台的發布次序。

也可在代號欄填入原版的更新網址，例如 `sourceforge-version://SourceForgeUpdateChecker/kpsfupdatechecker?-v%28%5Cd%5C.%5Cd%2B%29`。線上模式只將專案代號送給 SourceForge。離線模式可在檔名欄貼上下載轉址的網址，再按「以原版規則離線判讀下載網址」。確認轉址指向同一專案後，程式比對完整 Location，依群組順序串接擷取值，沒有群組時採用完整匹配，顯示原版更新資訊格式。

使用 Rust 正規表示式。常見連續數字版號片段如 `(\d+)(\.\d+)*` 會保留所有擷取，按 .NET 群組順序先串接未命名群組再串接命名群組。更新網址的加號需編碼成 %2B。未支援 .NET 的回溯參照、前後查核或任意巢狀重複群組的多次擷取。不會自動註冊系統網址協定或替其他外掛安裝更新。
