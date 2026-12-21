use basekeepass::{Plugin, PluginDescriptor, Record, egui::Ui};
use keepass::{Database, config::DatabaseVersion};
use std::{
    fs::File,
    io::Write,
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::Stdio,
};
use tokio::{io::AsyncReadExt, process::Command};

basekeepass::export_plugin!(DESCRIPTOR);

pub const DESCRIPTOR: PluginDescriptor = PluginDescriptor {
    name: "KeeAnywhere",
    start: || Ok(Box::new(Cloud::default())),
};
const SIZE: u64 = 64 * 1024 * 1024;
const INVALID: &str = "只接受有 KDBX 3 或 4 檔頭、最大 64 MiB 的資料庫。";
const FAILED: &str = "複製失敗，請檢查 rclone、遠端設定和目的檔名。";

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
            .map_err(|_| "無法啟動背景複製。")?;
        let (tx, reply) = oneshot::channel();
        runtime.spawn(async move {
            let result = tokio::time::timeout(Duration::from_secs(120), work)
                .await
                .unwrap_or(Err("複製逾時。"));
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
            Err(oneshot::error::TryRecvError::Closed) => Some(Err("複製中斷。")),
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

fn remote(value: &str) -> bool {
    let Some((name, path)) = value.split_once(':') else {
        return false;
    };
    (2..=64).contains(&name.len())
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        && path.len() <= 512
        && path.to_ascii_lowercase().ends_with(".kdbx")
        && path.split('/').all(|segment| {
            segment.starts_with(|c: char| c.is_alphanumeric())
                && !segment.ends_with(['.', ' '])
                && segment
                    .chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | ' '))
        })
}

fn folder(value: &str) -> bool {
    (value.ends_with(':') || value.ends_with('/')) && remote(&format!("{value}a.kdbx"))
}

fn parent(folder: &str) -> Option<String> {
    let path = folder.strip_suffix('/')?;
    let sep = path.rfind([':', '/'])?;
    Some(path[..=sep].into())
}

fn listing(dir: &str, data: &[u8]) -> Result<Vec<String>, &'static str> {
    const BAD: &str = "遠端清單格式錯誤。";
    let mut names = Vec::new();
    if dir.is_empty() {
        names.extend(
            std::str::from_utf8(data)
                .map_err(|_| BAD)?
                .lines()
                .filter(|s| s.ends_with(':') && folder(s))
                .map(str::to_owned),
        );
    } else {
        if !folder(dir) {
            return Err(BAD);
        }
        let items: Vec<serde_json::Value> = serde_json::from_slice(data).map_err(|_| BAD)?;
        for item in items {
            let name = item["Name"].as_str().ok_or(BAD)?;
            if name.contains([':', '/', '\\']) || name.is_empty() {
                continue;
            }
            let path = format!("{dir}{name}");
            if item["IsDir"].as_bool().ok_or(BAD)? {
                let path = format!("{path}/");
                if folder(&path) {
                    names.push(path);
                }
            } else if remote(&path) {
                names.push(path);
            }
        }
    }
    names.sort_unstable();
    if names.windows(2).any(|v| v[0] == v[1]) {
        return Err("遠端有重名檔案，請先確認檔案名稱。");
    }
    Ok(names)
}

async fn browse(tool: PathBuf, dir: String) -> Result<Vec<String>, &'static str> {
    let mut cmd = rclone(&tool)?;
    if dir.is_empty() {
        cmd.arg("listremotes");
    } else if folder(&dir) {
        cmd.args(["lsjson", "--no-modtime", "--no-mimetype", "--", &dir]);
    } else {
        return Err("不支援的遠端位置。");
    }
    let mut child = cmd.stdout(Stdio::piped()).spawn().map_err(|_| FAILED)?;
    let mut data = Vec::new();
    child
        .stdout
        .take()
        .ok_or(FAILED)?
        .take(1024 * 1024 + 1)
        .read_to_end(&mut data)
        .await
        .map_err(|_| FAILED)?;
    if data.len() > 1024 * 1024 {
        return Err("目錄清單超過 1 MiB，請直接輸入檔案路徑。");
    }
    if !child.wait().await.map_err(|_| FAILED)?.success() {
        return Err("無法讀取遠端清單，請確認設定。");
    }
    listing(&dir, &data)
}

fn backup_name(path: &str, seconds: u64) -> Option<String> {
    if !remote(path) {
        return None;
    }
    let backup = format!("{}-{seconds}.kdbx", &path[..path.len() - 5]);
    remote(&backup).then_some(backup)
}

fn history(base: &str, names: Vec<String>) -> Vec<String> {
    let mut items = names
        .into_iter()
        .filter_map(|name| {
            let (_, stamp) = name.strip_suffix(".kdbx")?.rsplit_once('-')?;
            let seconds = stamp.parse::<u64>().ok()?;
            (backup_name(base, seconds)? == name).then_some((seconds, name))
        })
        .collect::<Vec<_>>();
    items.sort_unstable_by_key(|(time, _)| std::cmp::Reverse(*time));
    items.into_iter().map(|(_, path)| path).collect()
}

fn database(file: &mut File) -> Result<(), &'static str> {
    let len = file.metadata().map_err(|_| FAILED)?.len();
    if !(128..=SIZE).contains(&len)
        || !matches!(
            Database::get_version(file),
            Ok(DatabaseVersion::KDB3(_) | DatabaseVersion::KDB4(_))
        )
    {
        return Err(INVALID);
    }
    Ok(())
}

#[derive(Clone)]
struct Transfer {
    tool: PathBuf,
    path: PathBuf,
    remote: String,
    upload: bool,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Mode {
    #[default]
    Copy,
    Cache,
    Compare,
}

fn baseline(path: &Path) -> PathBuf {
    path.with_extension("快取基準.kdbx")
}

fn snapshot(path: &Path) -> Result<File, &'static str> {
    const BAD: &str = "找不到可信的本機 KDBX 工作檔或快取基準。";
    if !local(path, false)
        || !path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("kdbx"))
    {
        return Err(BAD);
    }
    let mut source = File::options()
        .read(true)
        .share_mode(1)
        .open(path)
        .map_err(|_| BAD)?;
    database(&mut source)?;
    Ok(source)
}

fn compare(work: &mut File, base: &mut File, remote: &[u8]) -> Result<&'static str, &'static str> {
    use std::io::{Read, Seek};
    if !(128..=SIZE as usize).contains(&remote.len())
        || !matches!(
            Database::get_version(&mut &remote[..]),
            Ok(DatabaseVersion::KDB3(_) | DatabaseVersion::KDB4(_))
        )
    {
        return Err(INVALID);
    }
    if same_bytes(work, remote)? {
        return Ok("工作檔與遠端相同。");
    }
    if same_bytes(base, remote)? {
        return Ok("只有工作檔不同於快取基準。請先上傳為新備份。");
    }
    base.rewind().map_err(|_| FAILED)?;
    let mut original = Vec::new();
    base.take(SIZE + 1)
        .read_to_end(&mut original)
        .map_err(|_| FAILED)?;
    if same_bytes(work, &original)? {
        Ok("只有遠端不同於快取基準。請下載到新檔。")
    } else {
        Ok("偵測到衝突。兩端都不同於快取基準，請保留兩份副本。")
    }
}

fn rclone(tool: &Path) -> Result<Command, &'static str> {
    if !local(tool, false)
        || !tool
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("rclone.exe"))
    {
        return Err("請確認本機 rclone.exe 路徑。");
    }
    let mut cmd = Command::new(tool);
    cmd.stdin(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(0x08000000)
        .kill_on_drop(true)
        .args([
            "--ask-password=false",
            "--retries=1",
            "--low-level-retries=1",
            "--contimeout=10s",
            "--timeout=30s",
        ]);
    Ok(cmd)
}

impl Transfer {
    async fn execute(self, mode: Mode) -> Result<&'static str, &'static str> {
        if mode == Mode::Copy {
            self.run().await?;
            return Ok("複製完成。");
        }
        if self.upload || !remote(&self.remote) {
            return Err(INVALID);
        }
        let base = baseline(&self.path);
        if mode == Mode::Compare {
            let mut work = snapshot(&self.path)?;
            let mut original = snapshot(&base)?;
            let data = Self::receive(self.download()?).await?;
            return compare(&mut work, &mut original, &data);
        }
        if !local(&base, true) || !local(&self.path, true) {
            return Err("工作檔及快取基準都必須使用新檔名。");
        }
        let data = Self::receive(self.command()?).await?;
        save(&base, &data)?;
        save(&self.path, &data)
            .map_err(|_| "已建立快取基準，但未建立工作檔。請保留基準並選擇新檔名。")?;
        Ok("已建立加密工作檔與快取基準。請勿編輯基準檔。")
    }

    fn download(&self) -> Result<Command, &'static str> {
        let mut cmd = rclone(&self.tool)?;
        cmd.args(["cat", "--count", &(SIZE + 1).to_string(), "--"])
            .arg(&self.remote)
            .stdout(Stdio::piped());
        Ok(cmd)
    }

    fn command(&self) -> Result<Command, &'static str> {
        if !local(&self.path, !self.upload)
            || !self
                .path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("kdbx"))
            || !remote(&self.remote)
        {
            return Err("請確認本機資料庫與遠端路徑格式。");
        }
        if !self.upload {
            return self.download();
        }
        let mut cmd = rclone(&self.tool)?;
        cmd.args([
            "copyto",
            "--immutable",
            "--ignore-existing",
            "--error-on-no-transfer",
            "--",
        ])
        .arg(&self.path)
        .arg(&self.remote)
        .stdout(Stdio::null());
        Ok(cmd)
    }

    async fn run(self) -> Result<(), &'static str> {
        let mut cmd = self.command()?;
        if self.upload {
            // 驗證檔頭到上傳完成期間僅允許其他程式讀取來源。
            let mut source = snapshot(&self.path)?;
            let status = cmd.status().await.map_err(|_| FAILED)?;
            upload_result(status.code())?;
            let bytes = Self::receive(self.download()?)
                .await
                .map_err(|_| "上傳已送出，但無法讀回核對。請先確認遠端狀態。")?;
            return verify(&mut source, &bytes);
        }
        if self.path.try_exists().map_err(|_| FAILED)? {
            return Err("請選擇不存在的新檔名。");
        }
        save(&self.path, &Self::receive(cmd).await?)
    }

    async fn receive(mut cmd: Command) -> Result<Vec<u8>, &'static str> {
        let mut child = cmd.spawn().map_err(|_| FAILED)?;
        let mut data = Vec::new();
        child
            .stdout
            .take()
            .ok_or(FAILED)?
            .take(SIZE + 1)
            .read_to_end(&mut data)
            .await
            .map_err(|_| FAILED)?;
        if data.len() as u64 > SIZE {
            return Err(INVALID);
        }
        if !child.wait().await.map_err(|_| FAILED)?.success() {
            return Err(FAILED);
        }
        Ok(data)
    }
}

fn verify(file: &mut File, data: &[u8]) -> Result<(), &'static str> {
    if same_bytes(file, data)? {
        Ok(())
    } else {
        Err("遠端備份與本機檔案不符。請保留原檔並檢查遠端。")
    }
}
fn same_bytes(file: &mut File, data: &[u8]) -> Result<bool, &'static str> {
    use std::io::{Read, Seek};
    const DIFFERENT: &str = "讀取本機檔案失敗，未能核對。";
    file.rewind().map_err(|_| DIFFERENT)?;
    if file.metadata().map_err(|_| DIFFERENT)?.len() != data.len() as u64 {
        return Ok(false);
    }
    let mut buffer = [0u8; 16 * 1024];
    for chunk in data.chunks(buffer.len()) {
        let source = &mut buffer[..chunk.len()];
        file.read_exact(source).map_err(|_| DIFFERENT)?;
        if source != chunk {
            return Ok(false);
        }
    }
    Ok(true)
}

fn upload_result(code: Option<i32>) -> Result<(), &'static str> {
    match code {
        Some(0) => Ok(()),
        Some(9) => Err("未傳送檔案。請確認目的檔案未存在。"),
        _ => Err(FAILED),
    }
}

fn save(path: &Path, data: &[u8]) -> Result<(), &'static str> {
    use std::io::Seek;
    if !local(path, true) {
        return Err("目的檔案已存在或路徑不可信。");
    }
    let mut file =
        tempfile::NamedTempFile::new_in(path.parent().ok_or(FAILED)?).map_err(|_| FAILED)?;
    file.write_all(data)
        .and_then(|_| file.rewind())
        .map_err(|_| FAILED)?;
    database(file.as_file_mut())?;
    file.persist_noclobber(path)
        .map_err(|_| "未寫入。請使用新的檔名。")?;
    Ok(())
}

#[derive(Default)]
struct Cloud {
    tool: Option<PathBuf>,
    remote: String,
    pending: Option<Transfer>,
    mode: Mode,
    job: Option<Job<&'static str>>,
    status: &'static str,
    dir: String,
    list: Vec<String>,
    actions_height: f32,
    browsing: Option<Job<Vec<String>>>,
}
impl Plugin for Cloud {
    fn status(&self) -> &str {
        "透過 rclone 複製 KDBX"
    }
    fn ui(&mut self, ui: &mut Ui, _: Option<&mut Record>) -> bool {
        if let Some(outcome) = self.browsing.as_mut().and_then(Job::result) {
            self.browsing = None;
            match outcome {
                Ok(names) if !names.is_empty() => self.list = names,
                Ok(_) => self.status = "找不到支援的資料夾或 KDBX 檔案。",
                Err(message) => self.status = message,
            }
        }
        if self.browsing.is_some() {
            ui.label("正在讀取清單…");
            if ui.button("停止讀取").clicked() {
                self.browsing = None;
            }
            return false;
        }
        if let Some(outcome) = self.job.as_mut().and_then(Job::result) {
            self.job = None;
            self.status = match outcome {
                Ok(msg) => msg,
                Err(msg) => msg,
            };
        }
        if self.job.is_some() {
            if ui.button("中止複製").clicked() {
                self.job = None;
                self.status = "已要求中止，請確認目的端狀態。";
            }
            return false;
        }
        if let Some(transfer) = &self.pending {
            ui.label(format!(
                "執行 {} 以{}加密資料庫",
                transfer.tool.display(),
                match self.mode {
                    Mode::Cache => "下載並快取",
                    Mode::Compare => "比對",
                    _ if transfer.upload => "上傳",
                    _ => "下載",
                }
            ));
            ui.label(format!("本機檔案　{}", transfer.path.display()));
            ui.label(format!("遠端檔案　{}", transfer.remote));
            if transfer.upload {
                ui.label("上傳完成會重新下載同一檔案，逐位元組比對後才回報成功。");
            }
            ui.label("只可使用可信的工具與已設定的遠端。請勿同時操作目的檔案。");
            if self.mode != Mode::Copy {
                ui.label(format!("快取基準　{}", baseline(&transfer.path).display()));
                ui.label("請核對工作檔、基準與遠端屬於同一資料庫。僅比對位元組，不會修改遠端。");
            }
            if ui
                .button(if self.mode == Mode::Compare {
                    "確認連線，只比對不覆寫"
                } else {
                    "確認執行並連線複製"
                })
                .clicked()
            {
                let work = transfer.clone();
                self.pending = None;
                match Job::start(work.execute(self.mode)) {
                    Ok(job) => self.job = Some(job),
                    Err(e) => self.status = e,
                }
            }
            if ui.button("取消").clicked() {
                self.pending = None;
            }
            return false;
        }
        ui.label("遠端位置，例如 cloud:backup/sample.kdbx");
        if ui.text_edit_singleline(&mut self.remote).changed() {
            self.status = "";
        }
        if ui.button("選取可信的 rclone.exe").clicked() {
            self.list.clear();
            self.dir.clear();
            self.tool = rfd::FileDialog::new()
                .add_filter("rclone.exe", &["exe"])
                .pick_file();
            self.status = "";
        }
        if let Some(tool) = &self.tool {
            ui.label(tool.display().to_string());
            let mut target = None;
            ui.label("列出設定只讀取本機代號。點選代號或資料夾會連線列出內容。");
            if ui.button("執行 rclone 列出已設定的遠端").clicked() {
                target = Some(String::new());
            }
            if !self.dir.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.label(&self.dir);
                    if ui.button("上一層").clicked() {
                        target = Some(parent(&self.dir).unwrap_or_default());
                    }
                    if ui.button("重新整理").clicked() {
                        target = Some(self.dir.clone());
                    }
                });
            }
            if !self.list.is_empty() {
                basekeepass::egui::ScrollArea::vertical()
                    .max_height(
                        (basekeepass::list_height(ui, usize::from(!self.status.is_empty()))
                            - self.actions_height)
                            .max(0.),
                    )
                    .show(ui, |ui| {
                        for path in &self.list {
                            if ui
                                .button(path.strip_prefix(&self.dir).unwrap_or(path))
                                .clicked()
                            {
                                if folder(path) {
                                    target = Some(path.clone());
                                } else {
                                    self.remote.clone_from(path);
                                    self.status = "已選取，尚未傳輸檔案。";
                                }
                            }
                        }
                    });
            }
            if let Some(dir) = target {
                self.status = "";
                self.dir = dir;
                self.list.clear();
                self.remote.clear();
                match Job::start(browse(tool.clone(), self.dir.clone())) {
                    Ok(job) => self.browsing = Some(job),
                    Err(error) => self.status = error,
                }
                return false;
            }
            let actions_top = ui.next_widget_position().y;
            if remote(&self.remote) {
                if ui.button("連線列出此檔案的歷史備份").clicked() {
                    let path = self.remote.clone();
                    let end = path.rfind([':', '/']).unwrap() + 1;
                    self.dir = path[..end].to_owned();
                    self.list.clear();
                    self.status = "";
                    let request = browse(tool.clone(), self.dir.clone());
                    match Job::start(async move { Ok(history(&path, request.await?)) }) {
                        Ok(job) => self.browsing = Some(job),
                        Err(e) => self.status = e,
                    }
                    return false;
                }
                ui.horizontal_wrapped(|ui| {
                    for (label, upload, backup, mode) in [
                        ("選取來源以上傳", true, false, Mode::Copy),
                        ("選取新檔以下載", false, false, Mode::Copy),
                        ("上傳帶時間戳的備份", true, true, Mode::Copy),
                        ("建立離線工作檔與快取基準", false, false, Mode::Cache),
                        ("選取工作檔比對兩端差異", false, false, Mode::Compare),
                    ] {
                        if ui.button(label).clicked() {
                            let dialog = rfd::FileDialog::new().add_filter("KDBX", &["kdbx"]);
                            if let Some(path) = if upload || mode == Mode::Compare {
                                dialog.pick_file()
                            } else {
                                dialog.save_file()
                            } {
                                let mut remote = self.remote.clone();
                                if backup {
                                    let now = std::time::SystemTime::now()
                                        .duration_since(std::time::UNIX_EPOCH)
                                        .unwrap_or_default();
                                    let Some(name) = backup_name(&remote, now.as_secs()) else {
                                        self.status = "備份路徑過長。";
                                        return;
                                    };
                                    remote = name;
                                }
                                self.mode = mode;
                                self.pending = Some(Transfer {
                                    tool: tool.clone(),
                                    path,
                                    remote,
                                    upload,
                                });
                                self.status = "";
                            }
                        }
                    }
                });
            } else {
                ui.label("請輸入有效的遠端代號與 KDBX 檔案路徑。");
            }
            // 操作按鈕會隨視窗寬度換行，用實際高度保留下次繪製的空間。
            let height = (ui.next_widget_position().y - actions_top).ceil();
            if self.actions_height != height {
                self.actions_height = height;
                ui.ctx().request_repaint();
            }
        }
        if !self.status.is_empty() {
            ui.label(self.status);
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_exact_backup_names_are_shown_newest_first() {
        let names = [
            "qa:db-7.kdbx",
            "qa:db-55.kdbx",
            "qa:db-009.kdbx",
            "qa:db-backup.kdbx",
            "qa:db2-999.kdbx",
            "qa:other/db-50.kdbx",
            "qa:db.kdbx",
        ];
        assert_eq!(
            history("qa:db.kdbx", names.into_iter().map(str::to_owned).collect()),
            ["qa:db-55.kdbx", "qa:db-7.kdbx"]
        );
    }

    #[test]
    fn comparison_never_overwrites_working_file_or_baseline() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("qa.kdbx");
        let base = baseline(&path);
        let mut bytes = Vec::new();
        Database::new()
            .save(
                &mut bytes,
                keepass::DatabaseKey::new().with_password("fixture-only"),
            )
            .unwrap();
        save(&base, &bytes).unwrap();
        save(&path, &bytes).unwrap();
        let check = |data: &[u8]| compare(&mut snapshot(&path)?, &mut snapshot(&base)?, data);
        assert_eq!(check(b""), Err(INVALID));
        assert!(check(&bytes).unwrap().contains("相同"));
        let mut changed = bytes.clone();
        *changed.last_mut().unwrap() ^= 1;
        assert!(check(&changed).unwrap().starts_with("只有遠端"));
        let mut work = bytes.clone();
        *work.last_mut().unwrap() ^= 2;
        std::fs::write(&path, &work).unwrap();
        assert!(check(&bytes).unwrap().starts_with("只有工作檔"));
        assert!(check(&changed).unwrap().contains("衝突"));
        assert!(std::fs::read(path).unwrap() == work && std::fs::read(base).unwrap() == bytes);
    }
    #[test]
    fn browse_only_direct_children_and_reject_duplicates() {
        assert_eq!(
            listing("", b"cloud:\nC:\n:bad:\nother:\n").unwrap(),
            ["cloud:", "other:"]
        );
        let json=br#"[{"Name":"group","IsDir":true},{"Name":"x.KDBX","IsDir":false},{"Name":"../secret.kdbx","IsDir":false},{"Name":"ignore","IsDir":false}]"#;
        assert_eq!(
            listing("cloud:folder/", json).unwrap(),
            ["cloud:folder/group/", "cloud:folder/x.KDBX"]
        );
        assert_eq!(parent("cloud:folder/").unwrap(), "cloud:");
        assert_eq!(parent("cloud:folder/group/").unwrap(), "cloud:folder/");
        assert!(listing("cloud:../", json).is_err());
        assert!(
            listing(
                "cloud:",
                br#"[{"Name":"a.kdbx","IsDir":false},{"Name":"a.kdbx","IsDir":false}]"#
            )
            .is_err()
        );
        assert_eq!(
            backup_name("cloud:folder/sample.KDBX", 123).unwrap(),
            "cloud:folder/sample-123.kdbx"
        );
        assert!(backup_name("x", 123).is_none());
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
    fn controlled_remote_and_local_arguments() {
        let dir = tempfile::tempdir().unwrap();
        let mut t = Transfer {
            tool: dir.path().join("rclone.exe"),
            path: dir.path().join("sample file.kdbx"),
            remote: "cloud1:folder/備份 1.kdbx".into(),
            upload: true,
        };
        assert!(t.command().is_err());
        std::fs::write(&t.tool, b"dummy").unwrap();
        std::fs::write(&t.path, b"dummy").unwrap();
        let cmd = t.command().unwrap();
        let args = cmd.as_std().get_args().collect::<Vec<_>>();
        assert!(args.contains(&std::ffi::OsStr::new("--ignore-existing")));
        assert_eq!(args.last().unwrap(), &std::ffi::OsStr::new(&t.remote));
        t.upload = false;
        assert!(t.command().is_err());
        t.path = dir.path().join("new.kdbx");
        assert!(t.command().unwrap().as_std().get_args().any(|s| s == "cat"));
        for invalid in [
            "C:foo.kdbx",
            "cloud:../x.kdbx",
            "cloud:/x.kdbx",
            "cloud:--x.kdbx",
            ":http:foo.kdbx",
            "cloud:dir/*.kdbx",
            "cloud,x=y:x.kdbx",
            "cloud:x.txt",
        ] {
            assert!(!remote(invalid));
        }
        t.tool = "rclone.exe".into();
        assert!(t.command().is_err());
    }
    #[test]
    fn skipped_copy_is_not_success() {
        assert!(upload_result(Some(0)).is_ok());
        for code in [Some(9), Some(1), None] {
            assert!(upload_result(code).is_err());
        }
    }
    #[test]
    fn verify_reads_back_all_chunks_and_rejects_truncation_or_changed_bytes() {
        let mut file = tempfile::tempfile().unwrap();
        let mut bytes = vec![17; 33001];
        file.write_all(&bytes).unwrap();
        verify(&mut file, &bytes).unwrap();
        assert!(verify(&mut file, &bytes[..33000]).is_err());
        bytes[33000] ^= 1;
        assert!(verify(&mut file, &bytes).is_err());
    }
    #[test]
    fn refuses_unknown_data_and_existing_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fixture.kdbx");
        assert!(save(&path, b"not a database").is_err());
        assert!(!path.exists());
        let mut bytes = Vec::new();
        Database::new()
            .save(
                &mut bytes,
                keepass::DatabaseKey::new().with_password("fixture-only"),
            )
            .unwrap();
        save(&path, &bytes).unwrap();
        assert!(save(&path, &bytes).is_err());
        assert!(std::fs::read(path).unwrap() == bytes);
    }
}
