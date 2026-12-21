use super::*;
use sha2::{Digest, Sha256};
use std::{fs, path::PathBuf, ptr};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    },
};

pub(super) struct Store {
    path: PathBuf,
    entropy: [u8; 32],
}

impl Store {
    fn new(dir: PathBuf, (id, revision): ([u8; 32], i64)) -> Self {
        let entropy = Sha256::new()
            .chain_update(id)
            .chain_update(revision.to_le_bytes())
            .finalize()
            .into();
        let name = format!("{:x}.dpapi", crypto_bigint::U256::from_be_slice(&id));
        Self {
            path: dir.join(name),
            entropy,
        }
    }

    fn protect(&self, data: &mut [u8], seal: bool) -> io::Result<Zeroizing<Vec<u8>>> {
        let input = CRYPT_INTEGER_BLOB {
            cbData: data
                .len()
                .try_into()
                .map_err(|_| io::ErrorKind::InvalidInput)?,
            pbData: data.as_mut_ptr(),
        };
        let entropy = CRYPT_INTEGER_BLOB {
            cbData: 32,
            pbData: self.entropy.as_ptr().cast_mut(),
        };
        let mut output = CRYPT_INTEGER_BLOB::default();
        // DPAPI 預設限目前使用者。輸入只在同步呼叫期間借用，輸出須清除後以 LocalFree 釋放。
        unsafe {
            let ok = if seal {
                CryptProtectData(
                    &input,
                    ptr::null(),
                    &entropy,
                    ptr::null(),
                    ptr::null(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut output,
                )
            } else {
                CryptUnprotectData(
                    &input,
                    ptr::null_mut(),
                    &entropy,
                    ptr::null(),
                    ptr::null(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut output,
                )
            };
            if ok == 0 || output.pbData.is_null() {
                return Err(io::Error::last_os_error());
            }
            let bytes = std::slice::from_raw_parts_mut(output.pbData, output.cbData as usize);
            let result = Zeroizing::new(bytes.to_vec());
            bytes.zeroize();
            LocalFree(output.pbData.cast());
            Ok(result)
        }
    }

    pub(super) fn save(&self, paired: &Paired) -> io::Result<()> {
        // 目前 Kee 只會在等級 2 保存用戶端配對。等級 3 限記憶體。
        if paired.level != 2
            || !valid_origin(&paired.origin)
            || !(1..=256).contains(&paired.identity.len())
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut data = Zeroizing::new(Vec::with_capacity(
            37 + paired.origin.len() + paired.identity.len(),
        ));
        data.extend_from_slice(b"KP2\0");
        data.extend_from_slice(&paired.session.0);
        data.push(paired.origin.len() as u8);
        data.extend_from_slice(paired.origin.as_bytes());
        data.extend_from_slice(paired.identity.as_bytes());
        let sealed = self.protect(&mut data, true)?;
        let dir = self.path.parent().ok_or(io::ErrorKind::InvalidInput)?;
        fs::create_dir_all(dir)?;
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        file.write_all(&sealed)?;
        file.as_file().sync_all()?;
        file.persist_noclobber(&self.path)?;
        Ok(())
    }

    pub(super) fn load(&self) -> Option<Paired> {
        let meta = self.path.symlink_metadata().ok()?;
        if !meta.is_file() || meta.len() > 4096 {
            return None;
        }
        let mut bytes = Vec::new();
        fs::File::open(&self.path)
            .ok()?
            .take(4097)
            .read_to_end(&mut bytes)
            .ok()?;
        if bytes.len() > 4096 {
            return None;
        }
        let plain = self.protect(&mut bytes, false).ok()?;
        let contents = plain.strip_prefix(b"KP2\0")?;
        let len = usize::from(*contents.get(32)?);
        let origin = std::str::from_utf8(contents.get(33..33 + len)?).ok()?;
        let identity = std::str::from_utf8(contents.get(33 + len..)?).ok()?;
        if !valid_origin(origin) || !(1..=256).contains(&identity.len()) {
            return None;
        }
        Some(Paired {
            origin: origin.into(),
            level: 2,
            identity: Zeroizing::new(identity.into()),
            session: protocol::Session(contents[..32].try_into().ok()?),
        })
    }
}

impl Server {
    pub(super) fn configure(
        &mut self,
        scope: Option<([u8; 32], i64)>,
        remember: bool,
    ) -> Result<(), &'static str> {
        if !self.state.waiting.load(Ordering::Acquire) {
            return Err("此連線已指定資料庫。");
        }
        self.scope = scope;
        self.remember = remember;
        let dir = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute());
        if let Some((scope, dir)) = scope.zip(dir) {
            let store = Store::new(dir.join("baseKeepass/KeePassRPC"), scope);
            let exists = store.path.try_exists().map_err(|_| "無法檢查永久配對。")?;
            if exists || remember {
                if exists {
                    self.state.stored.store(true, Ordering::Release);
                    self.state.paired.store(true, Ordering::Release);
                    self.code.zeroize();
                    if store.load().is_none() {
                        self.state.storage_error.store(true, Ordering::Release);
                        self.shutdown();
                    }
                }
                self.state
                    .store
                    .set(store)
                    .map_err(|_| "此連線已指定資料庫。")?;
            }
        } else if remember {
            return Err("無法辨識資料庫位置或 Windows 使用者資料夾，請使用暫時配對。");
        }
        self.state.waiting.store(false, Ordering::Release);
        Ok(())
    }

    fn forget(&mut self) -> io::Result<()> {
        self.shutdown();
        if let Some(store) = self.state.store.get()
            && let Err(e) = fs::remove_file(&store.path)
            && e.kind() != io::ErrorKind::NotFound
        {
            return Err(e);
        }
        self.state.stored.store(false, Ordering::Release);
        self.state.storage_error.store(false, Ordering::Release);
        self.remember = false;
        self.restart_error = None;
        Ok(())
    }

    pub(super) fn storage_controls(&mut self, ui: &mut basekeepass::egui::Ui) {
        if self.state.store.get().is_none() {
            return;
        }
        if self.state.storage_error.load(Ordering::Acquire) {
            ui.label("永久配對失敗。請檢查主金鑰是否變更、Windows 權限及 Kee 的儲存設定。");
        }
        if self.state.stored.load(Ordering::Acquire) {
            ui.label("此庫已有 Windows 加密配對。每次連線仍須重新授權群組及寫入。");
            ui.label("若要重新配對，請先撤銷此庫的永久配對。");
            if ui.button("撤銷此庫永久配對並斷線").clicked() && self.forget().is_err() {
                self.state.storage_error.store(true, Ordering::Release);
                ui.label("已斷線，無法刪除配對，請重試。");
            }
        } else if !self.finished() {
            ui.label("配對成功後會記住此 Kee。請確認用戶端允許保存金鑰。");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::tests::{click, wait_for};

    fn fixture() -> Paired {
        Paired {
            session: protocol::Session::fixture(),
            level: 2,
            identity: Zeroizing::new("private-client-id".into()),
            origin: CHROME.into(),
        }
    }

    #[test]
    fn dpapi_storage_requires_original_scope_and_revision() {
        let dir = tempfile::tempdir().unwrap();
        let store = |id, date| Store::new(dir.path().to_owned(), ([id; 32], date));
        let first = store(1, 1);
        let mut pair = fixture();
        pair.level = 3;
        assert!(first.save(&pair).is_err());
        assert!(!first.path.exists());
        first.save(&fixture()).unwrap();
        assert!(first.save(&fixture()).is_err());
        let file = fs::read(&first.path).unwrap();
        for value in [&[7u8; 32][..], b"private-client-id", CHROME.as_bytes()] {
            assert!(!file.windows(value.len()).any(|v| v == value));
        }
        assert!(store(1, 2).load().is_none());
        let other = store(2, 1);
        fs::write(&other.path, &file).unwrap();
        assert!(other.load().is_none());
        assert!(first.load().is_some());
        fs::write(&first.path, &file[..file.len() / 2]).unwrap();
        assert!(first.load().is_none());
    }

    #[test]
    fn dpapi_restart_challenge_and_deletion() {
        const CHILD: &str = "BASEKEEPASS_RPC_RESTART_TEST";
        if std::env::var_os(CHILD).is_none() {
            let dir = tempfile::tempdir().unwrap();
            for phase in [
                "default",
                "save",
                "wrong-key",
                "other-origin",
                "other-client",
                "restart",
                "revoked",
            ] {
                let result = std::process::Command::new(std::env::current_exe().unwrap())
                    .env("LOCALAPPDATA", dir.path())
                    .env(CHILD, phase)
                    .args([
                        "--exact",
                        "server::persistent::tests::dpapi_restart_challenge_and_deletion",
                    ])
                    .output()
                    .unwrap();
                assert!(
                    result.status.success()
                        && String::from_utf8_lossy(&result.stdout).contains("1 passed"),
                    "{phase} {} {}",
                    String::from_utf8_lossy(&result.stdout),
                    String::from_utf8_lossy(&result.stderr)
                );
            }
            return;
        }
        use tungstenite::client::IntoClientRequest;
        let phase = std::env::var(CHILD).unwrap();
        let mut server =
            Server::spawn(TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap(), true).unwrap();
        server
            .configure(
                Some(([6; 32], if phase == "wrong-key" { 4 } else { 3 })),
                phase == "save",
            )
            .unwrap();
        match phase.as_str() {
            "default" | "revoked" => {
                assert!(server.state.store.get().is_none() && server.pairing_code().is_some());
                return;
            }
            "save" => {
                server.state.store.get().unwrap().save(&fixture()).unwrap();
                return;
            }
            "wrong-key" => {
                assert!(server.finished() && server.state.storage_error.load(Ordering::Acquire));
                click(&mut server, "重新連線", &mut false);
                assert!(server.stored() && server.finished() && server.pairing_code().is_none());
                return;
            }
            _ => {}
        }
        assert!(server.pairing_code().is_none());
        click(&mut server, "重新連線", &mut false);
        assert!(server.stored() && server.reconnecting() && server.pairing_code().is_none());
        let addr = (Ipv4Addr::LOCALHOST, server.port());
        let mut req = format!("ws://127.0.0.1:{}/", addr.1)
            .into_client_request()
            .unwrap();
        let origin = if phase == "other-origin" {
            "moz-extension://00000000-1234-1234-1234-123456789abc"
        } else {
            CHROME
        };
        req.headers_mut().insert("origin", origin.parse().unwrap());
        let stream = TcpStream::connect(addr).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(4)))
            .unwrap();
        let (mut ws, _) = tungstenite::client(req, stream).unwrap();
        let identity = if phase == "other-client" {
            "other"
        } else {
            "private-client-id"
        };
        send(&mut ws,serde_json::json!({"protocol":"setup","key":{"username":identity,"securityLevel":2},
            "features":["KPRPC_FEATURE_VERSION_1_6","KPRPC_FEATURE_WARN_USER_WHEN_FEATURE_MISSING"]})).unwrap();
        if phase != "restart" {
            assert!(ws.read().is_err() && !server.connected());
            return;
        }
        let recv = |ws: &mut WebSocket<TcpStream>| {
            serde_json::from_str::<Value>(ws.read().unwrap().to_text().unwrap()).unwrap()
        };
        let msg = recv(&mut ws);
        assert_eq!(msg["key"]["securityLevel"], 2);
        let sc = msg["key"]["sc"].as_str().unwrap();
        let cc = "fd".repeat(32);
        let digest = |prefix: &str| {
            let input = format!("{}{}{}{}", prefix, "07".repeat(32), sc, cc);
            Sha256::digest(input)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        };
        send(&mut ws,serde_json::json!({"protocol":"setup","key":{"cc":cc,"cr":digest("1"),"securityLevel":2}})).unwrap();
        let response = recv(&mut ws);
        assert_eq!(response["key"]["securityLevel"], 2);
        assert_eq!(response["key"]["sr"], digest("0"));
        let session = protocol::Session::fixture();
        for (method, id) in [("GetAllDatabases", 1), ("AddLogin", 2)] {
            send(
                &mut ws,
                session
                    .encrypt(&serde_json::json!({"id":id,"method":method,"params":[]}))
                    .unwrap(),
            )
            .unwrap();
            let reply = session.decrypt(&recv(&mut ws)).unwrap();
            if id == 1 {
                assert_eq!(
                    reply["result"][0]["root"]["childGroups"],
                    serde_json::json!([])
                );
            } else {
                assert_eq!(reply["error"]["code"], -32601);
            }
        }
        click(&mut server, "重新連線", &mut false);
        wait_for(|| server.reconnecting());
        assert!(ws.read().is_err() && !server.connected());
        assert!(server.stored() && server.pairing_code().is_none());
        click(&mut server, "撤銷此庫永久配對並斷線", &mut false);
        assert!(!server.stored() && !server.remember);
        click(&mut server, "重新配對", &mut false);
        assert!(server.pairing_code().is_some() && server.state.store.get().is_none());
        assert_eq!(server.scope, Some(([6; 32], 3)));
    }
}
