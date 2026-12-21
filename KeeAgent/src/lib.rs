use base64::{
    Engine,
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD},
};
use basekeepass::{Plugin, PluginDescriptor, Record, egui::Ui};
use sha2::{Digest, Sha256};
use std::os::windows::fs::MetadataExt;
use std::{
    path::{Path, PathBuf},
    process::Stdio,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
};
use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;

basekeepass::export_plugin!(DESCRIPTOR);

pub const DESCRIPTOR: PluginDescriptor = PluginDescriptor {
    name: "KeeAgent",
    start: || Ok(Box::new(Agent::default())),
};
const MISSING: &str = "無法啟動 Windows 系統內建的 OpenSSH ssh-add。";
const FAILED: &str = "操作失敗。請確認代理程式已執行、支援限時加入，且金鑰不需互動輸入。";

use std::time::Duration;
use tokio::{
    runtime::{Builder, Runtime},
    sync::oneshot,
};

struct Job<T> {
    runtime: Option<Runtime>,
    reply: oneshot::Receiver<Result<T, &'static str>>,
}
impl<T: Send + 'static> Job<T> {
    fn start(
        work: impl Future<Output = Result<T, &'static str>> + Send + 'static,
    ) -> Result<Self, &'static str> {
        let runtime = Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .map_err(|_| "無法啟動背景查詢。")?;
        let (tx, reply) = oneshot::channel();
        runtime.spawn(async move {
            let result = tokio::time::timeout(Duration::from_secs(12), work)
                .await
                .unwrap_or(Err("查詢逾時。"));
            let _ = tx.send(result);
        });
        Ok(Self {
            runtime: Some(runtime),
            reply,
        })
    }
    fn result(&mut self) -> Option<Result<T, &'static str>> {
        match self.reply.try_recv() {
            Ok(value) => Some(value),
            Err(oneshot::error::TryRecvError::Closed) => Some(Err("查詢中斷。")),
            Err(oneshot::error::TryRecvError::Empty) => None,
        }
    }
}
impl<T> Drop for Job<T> {
    fn drop(&mut self) {
        if let Some(rt) = self.runtime.take() {
            rt.shutdown_background();
        }
    }
}
fn local(path: &Path, new_file: bool) -> bool {
    use std::path::{Component, Prefix};
    use windows_sys::Win32::{
        Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT, GetDriveTypeW},
        System::WindowsProgramming::{DRIVE_FIXED, DRIVE_REMOVABLE},
    };
    let mut parts = path.components();
    let Some(Component::Prefix(prefix)) = parts.next() else {
        return false;
    };
    let Prefix::Disk(letter) = prefix.kind() else {
        return false;
    };
    if !matches!(parts.next(), Some(Component::RootDir)) {
        return false;
    }
    let root = [letter as u16, 58, 92, 0];
    // SAFETY: 這是以 NUL 結尾的 UTF-16 磁碟根路徑。
    if !matches!(
        unsafe { GetDriveTypeW(root.as_ptr()) },
        DRIVE_FIXED | DRIVE_REMOVABLE
    ) {
        return false;
    }
    for part in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        if let Some(name) = part.file_name()
            && name.to_string_lossy().contains(':')
        {
            return false;
        }
        if matches!(part.components().next_back(), Some(Component::ParentDir)) {
            return false;
        }
        match part.symlink_metadata() {
            Ok(m) if m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0 => {
                if part == path {
                    return !new_file && m.is_file();
                }
                if !m.is_dir() {
                    return false;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && part == path => return new_file,
            _ => return false,
        }
    }
    false
}

fn ssh_add() -> Result<PathBuf, &'static str> {
    let mut buf = [0u16; 32768];
    // SAFETY: 由系統 API 寫入已配置的 UTF-16 緩衝區，不採用 PATH 或環境變數。
    let n = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if n == 0 || n >= buf.len() {
        return Err(MISSING);
    }
    let path = PathBuf::from(String::from_utf16(&buf[..n]).map_err(|_| MISSING)?)
        .join("OpenSSH")
        .join("ssh-add.exe");
    Ok(path)
}
fn system_command() -> Result<Command, &'static str> {
    let mut cmd = Command::new(ssh_add()?);
    cmd.env_remove("SSH_AUTH_SOCK")
        .env_remove("SSH_ASKPASS")
        .env_remove("DISPLAY")
        .env("SSH_ASKPASS_REQUIRE", "never")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(0x08000000)
        .kill_on_drop(true);
    Ok(cmd)
}
fn command(key: Option<&Path>, seconds: u32, confirm: bool) -> Result<Command, &'static str> {
    let mut cmd = system_command()?;
    if let Some(path) = key {
        if !local(path, false) {
            return Err("請選取本機金鑰檔。");
        }
        if !(1..=86400).contains(&seconds) {
            return Err("請設定 1 至 86400 秒的期限。");
        }
        if confirm {
            cmd.arg("-c");
        }
        cmd.arg("-t")
            .arg(seconds.to_string())
            .arg(path)
            .stdout(Stdio::null());
    } else {
        cmd.args(["-l", "-E", "sha256"]).stdout(Stdio::piped());
    }
    Ok(cmd)
}
fn fingerprints(data: &str) -> Result<String, &'static str> {
    let list: Vec<_> = data
        .lines()
        .filter_map(|line| line.split_whitespace().nth(1))
        .filter(|fp| {
            fp.strip_prefix("SHA256:").is_some_and(|value| {
                value.len() == 43
                    && value
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'/'))
            })
        })
        .collect();
    if list.is_empty() {
        return Err("未取得公開指紋。");
    }
    Ok(list.join("\n"))
}
async fn run(key: Option<PathBuf>, seconds: u32, confirm: bool) -> Result<String, &'static str> {
    let mut cmd = command(key.as_deref(), seconds, confirm)?;
    if !local(Path::new(cmd.as_std().get_program()), false) {
        return Err(MISSING);
    }
    let mut child = cmd.spawn().map_err(|_| MISSING)?;
    let mut data = Vec::new();
    if let Some(stdout) = child.stdout.take() {
        stdout
            .take(65537)
            .read_to_end(&mut data)
            .await
            .map_err(|_| FAILED)?;
        if data.len() > 65536 {
            return Err("代理程式傳回過多資料。");
        }
    }
    let status = child.wait().await.map_err(|_| FAILED)?;
    agent_result(status.success(), key.is_some(), &data).map(|result| {
        if key.is_some() {
            format!("{result} 要求期限 {seconds} 秒。")
        } else {
            result
        }
    })
}

fn agent_result(success: bool, adding: bool, data: &[u8]) -> Result<String, &'static str> {
    if !success {
        return Err(FAILED);
    }
    if adding {
        Ok("已向 OpenSSH 代理程式加入金鑰。".into())
    } else {
        fingerprints(&String::from_utf8_lossy(data))
    }
}

#[derive(Clone)]
struct PublicKey {
    line: String,
    fingerprint: String,
}

impl PublicKey {
    fn copy(&self, ctx: &basekeepass::egui::Context) {
        ctx.copy_text(self.line.trim_end().to_owned());
    }
}

fn compare_public(path: &Path, loaded: &[PublicKey]) -> Result<String, &'static str> {
    use std::io::Read;
    const INVALID: &str = "請選取本機單一 OpenSSH 公鑰 .pub 檔案。";
    if !local(path, false)
        || !path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("pub"))
    {
        return Err(INVALID);
    }
    let mut text = String::new();
    std::fs::File::open(path)
        .map_err(|_| INVALID)?
        .take(65537)
        .read_to_string(&mut text)
        .map_err(|_| INVALID)?;
    if text.len() > 65536 || text.lines().count() != 1 {
        return Err(INVALID);
    }
    let key = public_keys(&text)
        .map_err(|_| INVALID)?
        .pop()
        .ok_or(INVALID)?;
    let state = if loaded.iter().any(|k| k.line == key.line) {
        "清單內有相同公鑰"
    } else {
        "清單內無此公鑰"
    };
    Ok(format!("{state}　{}", key.fingerprint))
}

fn public_keys(text: &str) -> Result<Vec<PublicKey>, &'static str> {
    if text.is_empty() {
        return Err("沒有可顯示的公鑰。");
    }
    text.lines()
        .map(|line| {
            let mut words = line.split_ascii_whitespace();
            let kind = words.next().ok_or(FAILED)?;
            let data = words.next().ok_or(FAILED)?;
            if kind.len() > 100
                || !["ssh-", "ecdsa-", "sk-"]
                    .iter()
                    .any(|p| kind.starts_with(p))
                || !kind
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'.' | b'@'))
            {
                return Err(FAILED);
            }
            let raw = STANDARD.decode(data).map_err(|_| FAILED)?;
            // 只接受一個與封包內演算法相符的公鑰，捨棄註解與檔名。
            if !raw.starts_with(&(kind.len() as u32).to_be_bytes())
                || !raw[4..].starts_with(kind.as_bytes())
                || raw.len() <= 4 + kind.len()
            {
                return Err(FAILED);
            }
            let fingerprint = format!(
                "{}  SHA256:{}",
                kind,
                STANDARD_NO_PAD.encode(Sha256::digest(&raw))
            );
            Ok(PublicKey {
                line: format!("{kind} {data}\n"),
                fingerprint,
            })
        })
        .collect()
}

fn manage_command(remove: bool) -> Result<Command, &'static str> {
    let mut cmd = system_command()?;
    if remove {
        // 固定 "-"，不接受檔案參數，也無法退回移除全部或預設金鑰。
        cmd.args(["-d", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null());
    } else {
        cmd.arg("-L").stdout(Stdio::piped());
    }
    Ok(cmd)
}

async fn manage(remove: Option<PublicKey>) -> Result<Vec<PublicKey>, &'static str> {
    let mut cmd = manage_command(remove.is_some())?;
    if !local(Path::new(cmd.as_std().get_program()), false) {
        return Err(MISSING);
    }
    let mut child = cmd.spawn().map_err(|_| MISSING)?;
    if let Some(key) = remove {
        child
            .stdin
            .take()
            .ok_or(FAILED)?
            .write_all(key.line.as_bytes())
            .await
            .map_err(|_| FAILED)?;
        if !child.wait().await.map_err(|_| FAILED)?.success() {
            return Err("未移除金鑰。請確認系統版本支援以標準輸入移除指定公鑰。");
        }
        return Ok(Vec::new());
    }
    let mut data = Vec::new();
    child
        .stdout
        .take()
        .ok_or(FAILED)?
        .take(65537)
        .read_to_end(&mut data)
        .await
        .map_err(|_| FAILED)?;
    if data.len() > 65536 || !child.wait().await.map_err(|_| FAILED)?.success() {
        return Err("沒有可顯示的公鑰或代理程式未啟動。");
    }
    public_keys(&String::from_utf8_lossy(&data))
}

#[derive(Default)]
struct Agent {
    lifetime: Option<u32>,
    confirm: bool,
    key: Option<PathBuf>,
    job: Option<Job<String>>,
    message: String,
    loaded: Vec<PublicKey>,
    pending: Option<PublicKey>,
    management: Option<Job<Vec<PublicKey>>>,
}
impl Agent {
    fn start(&mut self, key: Option<PathBuf>) {
        self.loaded.clear();
        self.pending = None;
        self.message.clear();
        self.key = None;
        match Job::start(run(key, self.lifetime.unwrap_or(600), self.confirm)) {
            Ok(job) => self.job = Some(job),
            Err(e) => self.message = e.into(),
        }
    }
}
impl Plugin for Agent {
    fn status(&self) -> &str {
        "使用 Windows OpenSSH 代理程式"
    }
    fn ui(&mut self, ui: &mut Ui, _: Option<&mut Record>) -> bool {
        if let Some(outcome) = self.management.as_mut().and_then(Job::result) {
            self.management = None;
            self.loaded.clear();
            self.message = match outcome {
                Ok(keys) if keys.is_empty() => "已移除指定金鑰。請重新查詢清單。".into(),
                Ok(keys) => {
                    self.loaded = keys;
                    String::new()
                }
                Err(error) => error.into(),
            };
        }
        if let Some(result) = self.job.as_mut().and_then(Job::result) {
            self.job = None;
            self.message = result.unwrap_or_else(|e| e.into());
        }
        if self.job.is_some() || self.management.is_some() {
            ui.label("等待代理程式回覆…");
            return false;
        }
        if let Some(key) = self.pending.clone() {
            ui.label(format!(
                "確認從系統代理移除這一把金鑰？會影響使用這把金鑰的其他程式。\n{}",
                key.fingerprint
            ));
            if ui.button("只移除這一把金鑰").clicked() {
                self.pending = None;
                match Job::start(manage(Some(key))) {
                    Ok(job) => self.management = Some(job),
                    Err(error) => self.message = error.into(),
                }
            }
            if ui.button("取消移除").clicked() {
                self.pending = None;
            }
            return false;
        }
        ui.horizontal_wrapped(|ui| {
            if ui.button("管理已載入公鑰").clicked() {
                self.key = None;
                self.message.clear();
                self.loaded.clear();
                match Job::start(manage(None)) {
                    Ok(job) => self.management = Some(job),
                    Err(error) => self.message = error.into(),
                }
            }
            if ui.button("查詢公開指紋").clicked() {
                self.start(None);
            }
            if ui.button("選取本機金鑰檔").clicked() {
                self.loaded.clear();
                self.key = rfd::FileDialog::new().pick_file();
                self.message.clear();
            }
        });
        if !self.loaded.is_empty() {
            if ui.button("比對本機 .pub 與上次查詢清單").clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("OpenSSH", &["pub"])
                    .pick_file()
            {
                self.message = compare_public(&path, &self.loaded).unwrap_or_else(|err| err.into());
            }
            for k in &self.loaded {
                ui.horizontal_wrapped(|ui| {
                    ui.label(&k.fingerprint);
                    if ui.button("移除…").clicked() {
                        self.pending = Some(k.clone());
                    }
                });
                ui.push_id(&k.fingerprint, |ui| {
                    ui.collapsing("查看公鑰", |ui| {
                        ui.label(k.line.trim_end());
                        if ui.button("複製公鑰（保留在剪貼簿）").clicked() {
                            k.copy(ui.ctx());
                            self.message = "已要求複製公鑰，不含檔名及註解。".into();
                        }
                    });
                });
            }
        }
        if let Some(path) = &self.key {
            ui.label(path.display().to_string());
            ui.label("將由系統 ssh-add 讀取金鑰。停用外掛或鎖定資料庫不會移除已加入的金鑰。");
            let seconds = self.lifetime.get_or_insert(600);
            ui.horizontal(|ui| {
                ui.label("期限");
                ui.add(
                    basekeepass::egui::DragValue::new(seconds)
                        .range(1..=86400)
                        .suffix(" 秒"),
                );
            });
            ui.checkbox(
                &mut self.confirm,
                "要求代理程式每次使用前確認（若不支援則加入會失敗）",
            );
            if ui.button(format!("確認加入 {seconds} 秒")).clicked() {
                self.start(self.key.clone());
            }
            if ui.button("取消").clicked() {
                self.key = None;
            }
        }
        if !self.message.is_empty() {
            ui.label(&self.message);
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn public_key_match_and_copy_are_exact_and_comment_free() {
        use basekeepass::egui::{Context, OutputCommand};
        let raw = b"\0\0\0\x0bssh-ed25519\0\0\0\x20abcdefghijklmnopqrstuvwxyz123456";
        let line = format!("ssh-ed25519 {}", STANDARD.encode(raw));
        let keys = public_keys(&format!("{line} hidden")).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("qa.pub");
        std::fs::write(&path, format!("{line} other\n")).unwrap();
        assert!(compare_public(&path, &keys).unwrap().contains("有相同"));
        assert!(compare_public(&path, &[]).unwrap().contains("無此"));
        for invalid in [
            "bad".to_owned(),
            format!("{line}\n{line}"),
            "X".repeat(65537),
        ] {
            std::fs::write(&path, invalid).unwrap();
            assert!(compare_public(&path, &keys).is_err());
        }
        assert!(compare_public(&dir.path().join("qa"), &keys).is_err());
        let ctx = Context::default();
        ctx.begin_pass(Default::default());
        keys[0].copy(&ctx);
        let mut out = ctx.end_pass();
        out.textures_delta.clear();
        assert!(
            matches!(out.platform_output.commands.as_slice(),[OutputCommand::CopyText(s)] if s==&line)
        );
    }
    #[test]
    fn remove_one_public_key_without_comments_or_other_identities() {
        let raw = b"\0\0\0\x0bssh-ed25519\0\0\0\x20abcdefghijklmnopqrstuvwxyz123456";
        let blob = STANDARD.encode(raw);
        let line = format!("ssh-ed25519 {blob}");
        let keys = public_keys(&format!("{line} private comment\n{line} second")).unwrap();
        assert_eq!(keys.len(), 2);
        assert_eq!(keys[0].line, format!("{line}\n"));
        assert!(keys[0].fingerprint.starts_with("ssh-ed25519  SHA256:"));
        let cmd = manage_command(true).unwrap();
        assert_eq!(cmd.as_std().get_args().collect::<Vec<_>>(), ["-d", "-"]);
        let list = manage_command(false).unwrap();
        assert_eq!(list.as_std().get_args().collect::<Vec<_>>(), ["-L"]);
        for bad in [
            "ssh-ed25519 !!!",
            "-D abc",
            "ssh-ed25519 AAAA",
            &format!("ssh-rsa {blob}"),
        ] {
            assert!(public_keys(bad).is_err());
        }
    }
    #[test]
    fn local_paths_prevent_indirection() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mock");
        assert!(local(&path, true));
        assert!(!local(&path, false));
        assert!(!local(&dir.path().join("missing/new"), true));
        std::fs::write(&path, b"fixture").unwrap();
        assert!(!local(&path, true));
        assert!(local(&path, false));
        let link = dir.path().join("link");
        let sub = dir.path().join("sub");
        std::fs::create_dir(&sub).unwrap();
        if std::os::windows::fs::symlink_dir(&sub, &link).is_ok() {
            assert!(!local(&link.join("new"), true));
        }
    }
    #[test]
    fn host_lifecycle() {
        let mut plugin = (DESCRIPTOR.start)().unwrap();
        let mut record = Record::default();
        record.url = "https://example.org/login".into();
        record.password = "fixture-only".into();
        basekeepass::egui::__run_test_ui(|ui| {
            assert!(!plugin.ui(ui, None));
            assert!(!plugin.ui(ui, Some(&mut record)));
        });
        drop(plugin);
        assert!(record.password == "fixture-only");
    }
    #[test]
    fn constructs_system_calls_without_running_them() {
        let list = command(None, 600, false).unwrap();
        let cmd = list.as_std();
        assert!(
            cmd.get_program()
                .to_string_lossy()
                .ends_with(r"\OpenSSH\ssh-add.exe")
        );
        assert_eq!(cmd.get_args().collect::<Vec<_>>(), ["-l", "-E", "sha256"]);
        let dir = tempfile::tempdir().unwrap();
        let fake = &dir.path().join("mock key");
        assert!(command(Some(fake), 600, false).is_err());
        std::fs::write(fake, b"dummy").unwrap();
        let constrained = command(Some(fake), 90, true).unwrap();
        assert_eq!(
            constrained.as_std().get_args().collect::<Vec<_>>(),
            ["-c", "-t", "90", fake.to_str().unwrap()]
        );
        for value in [0, 86401] {
            assert!(command(Some(fake), value, false).is_err());
        }
        let add = command(Some(fake), 600, false).unwrap();
        assert_eq!(
            add.as_std().get_args().collect::<Vec<_>>(),
            ["-t", "600", fake.to_str().unwrap()]
        );
        for path in ["-l", r"\\host\share\key", r"C:\dir\..\file", r"C:\file:ads"] {
            assert!(command(Some(Path::new(path)), 600, false).is_err());
        }
    }
    #[test]
    fn detects_agent_failures() {
        assert_eq!(agent_result(false, true, b""), Err(FAILED));
        assert_eq!(agent_result(false, false, b""), Err(FAILED));
        assert!(agent_result(true, true, b"").is_ok());
        assert!(agent_result(true, false, b"").is_err());
    }
    #[test]
    fn never_shows_agent_comments() {
        let hash = format!("SHA256:{}", "a".repeat(43));
        assert_eq!(
            fingerprints(&format!("256 {hash} private-comment (ED25519)")).unwrap(),
            hash
        );
        assert!(fingerprints("not a fingerprint").is_err());
    }
}
