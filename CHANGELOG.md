# 版本紀錄

## 0.11.9（2026-12-22）

### 新增

- 發行配合 baseKeepass 0.11.9 的 Windows 套件，含 12 個隨附外掛、選用的 KeePassUrlConverter、外掛入口與 FirefoxBridge。
- 隨附上游對照表及第三方授權。Firefox 擴充套件 BaseFirefox 0.1.5 由 Mozilla 簽署，另提供 XPI。

### 修改

- Rust 外掛 BaseFirefox 與 FirefoxBridge 更新為 0.1.4，依主程式版本、通訊程式版本與 Windows 登入工作階段區分連線，保留雙端程式路徑核對。
- 外掛寫回、另存額外網址副本及 KeeAnywhere 使用相同的 KDBX 讀寫套件，保留來源 4.0 或 4.1。原生外掛需使用與主程式相符的建置版本。

### 刪除

- 隨附清單移除舊版 KeePassRPC，改用 BaseFirefox。保留原版設定的相容讀取和移植原始碼。
