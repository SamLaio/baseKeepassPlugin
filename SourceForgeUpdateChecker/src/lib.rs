use basekeepass::{Plugin, PluginDescriptor, Record, egui::Ui};
use percent_encoding::percent_decode_str;
use reqwest::{Url, header::LOCATION};

basekeepass::export_plugin!(DESCRIPTOR);

pub const DESCRIPTOR: PluginDescriptor = PluginDescriptor {
    name: "SourceForgeUpdateChecker",
    start: || Ok(Box::new(Checker::default())),
};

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

const INVALID: &str = "無法從檔名辨識單一數字版號。";
fn project_url(project: &str) -> Result<Url, &'static str> {
    if !(1..=64).contains(&project.len())
        || !project.starts_with(|c: char| c.is_ascii_alphanumeric())
        || !project
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-')
    {
        return Err("請輸入 SourceForge 專案代號，只限英數及連字號。");
    }
    Url::parse(&format!(
        "https://sourceforge.net/projects/{project}/files/latest/download"
    ))
    .map_err(|_| "專案代號錯誤。")
}

fn version(filename: &str) -> Result<String, &'static str> {
    if filename.len() > 512 || filename.contains(['/', '\\', '?', '#']) {
        return Err(INVALID);
    }
    let mut versions = filename
        .split(|c: char| !c.is_ascii_digit() && c != '.')
        .map(|part| part.trim_matches('.'))
        .filter(|part| part.contains('.'));
    let v = versions.next().ok_or(INVALID)?;
    if versions.next().is_some()
        || v.split('.').count() > 4
        || !v.split('.').all(|n| n.parse::<u32>().is_ok())
    {
        return Err(INVALID);
    }
    Ok(v.to_owned())
}

fn release_path(project: &str, location: &str) -> Result<String, &'static str> {
    let url = project_url(project)?.join(location).map_err(|_| INVALID)?;
    if url.scheme() != "https"
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(INVALID);
    }
    let path = url.path().strip_suffix("/download").unwrap_or(url.path());
    let expected = match url.host_str() {
        Some("sourceforge.net") => format!("/projects/{project}/files/"),
        Some("downloads.sourceforge.net") => format!("/project/{project}/"),
        _ => return Err(INVALID),
    };
    let file = path
        .strip_prefix(&expected)
        .and_then(|p| p.rsplit('/').next())
        .ok_or(INVALID)?;
    Ok(percent_decode_str(file)
        .decode_utf8()
        .map_err(|_| INVALID)?
        .into_owned())
}

fn redirected_version(project: &str, location: &str) -> Result<String, &'static str> {
    version(&release_path(project, location)?)
}

struct Request {
    plugin: String,
    project: String,
    pattern: regex::Regex,
}

// .NET 會依序串接同一群組的所有擷取。對連續版號片段，把重複量詞移到
// 擷取範圍內，讓 Rust Regex 保留整段。跳過跳脫字元、字元類別和巢狀群組。
fn repeated_version_parts(expr: &str) -> std::borrow::Cow<'_, str> {
    use std::sync::LazyLock;
    static PARTS: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"\\.|\[(?:\\.|[^\\\]])*\]|\(((?:\\[d.]|\[0-9\]|\[\.\]|[0-9.+*?{},-])+)\)((?:[+*]|\{[0-9]+(?:,[0-9]*)?\})\??)").unwrap()
    });
    PARTS.replace_all(expr, |c: &regex::Captures| match (c.get(1), c.get(2)) {
        (Some(part), Some(n)) => format!("((?:{}){})", part.as_str(), n.as_str()),
        _ => c[0].to_owned(),
    })
}

impl Request {
    fn parse(input: &str) -> Result<Self, &'static str> {
        const BAD: &str = "請輸入有效的 sourceforge-version 更新網址。";
        if input.len() > 4096 || input.chars().any(char::is_control) || input.contains('#') {
            return Err(BAD);
        }
        let (scheme, rest) = input.split_once("://").ok_or(BAD)?;
        let (plugin, tail) = rest.split_once('/').ok_or(BAD)?;
        let (project, encoded) = tail.split_once('?').ok_or(BAD)?;
        if !scheme.eq_ignore_ascii_case("sourceforge-version")
            || !(1..=128).contains(&plugin.len())
            || !plugin
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_'))
            || encoded.is_empty()
        {
            return Err(BAD);
        }
        project_url(project)?;
        let query = encoded.replace('+', " ");
        let expr = percent_decode_str(&query).decode_utf8().map_err(|_| BAD)?;
        let pattern = regex::RegexBuilder::new(&repeated_version_parts(&expr))
            .size_limit(1 << 20)
            .nest_limit(48)
            .build()
            .map_err(|_| "無法解析版本正規表示式。")?;
        Ok(Self {
            plugin: plugin.into(),
            project: project.into(),
            pattern,
        })
    }
    fn response(&self, location: &str) -> Result<String, &'static str> {
        release_path(&self.project, location)?;
        let matched = self.pattern.captures(location).ok_or(INVALID)?;
        let start = usize::from(matched.len() > 1);
        // .NET 先編未命名群組，再依出現順序編命名群組。
        let mut value = String::new();
        for named in [false, true] {
            for (name, part) in self.pattern.capture_names().zip(matched.iter()).skip(start) {
                if name.is_some() == named
                    && let Some(part) = part
                {
                    if value.len() + part.len() > 128 {
                        return Err(INVALID);
                    }
                    value.push_str(part.as_str());
                }
            }
        }
        if value.is_empty()
            || value.len() > 128
            || value.contains(':')
            || value.chars().any(char::is_control)
        {
            return Err(INVALID);
        }
        Ok(format!(":\n{}:{}\n:", self.plugin, value))
    }
}

async fn latest(project: String) -> Result<String, &'static str> {
    let rule = if project.contains("://") {
        Some(Request::parse(&project)?)
    } else {
        None
    };
    let code = rule
        .as_ref()
        .map_or(project.as_str(), |r| r.project.as_str());
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .https_only(true)
        .no_proxy()
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|_| "無法建立連線。")?;
    let response = client
        .head(project_url(code)?)
        .send()
        .await
        .map_err(|_| "無法連線至 SourceForge。")?;
    if !response.status().is_redirection() {
        return Err("未收到下載位置，請改用檔名判讀。");
    }
    let location = response
        .headers()
        .get(LOCATION)
        .and_then(|value| value.to_str().ok())
        .ok_or(INVALID)?;
    match rule {
        Some(r) => r.response(location),
        None => redirected_version(&project, location),
    }
}

fn numeric_version(value: &str) -> Option<[u16; 4]> {
    let mut parts = [0; 4];
    let mut count = 0;
    for part in value.trim().split('.') {
        if !part.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        *parts.get_mut(count)? = part.parse().ok()?;
        count += 1;
    }
    (count >= 2).then_some(parts)
}
fn compare(installed: &str, latest: &str) -> &'static str {
    let remote = latest
        .lines()
        .nth(1)
        .and_then(|line| line.split_once(':'))
        .map_or(latest, |(_, v)| v);
    let (Some(current), Some(new)) = (numeric_version(installed), numeric_version(remote)) else {
        return "無法比較，請確認兩版都是 2 至 4 段數字版本。";
    };
    match current.cmp(&new) {
        std::cmp::Ordering::Greater => "已安裝的版本較新。",
        std::cmp::Ordering::Equal => "兩個版本相同。",
        std::cmp::Ordering::Less => "有較新版本可用。",
    }
}
#[derive(Default)]
struct Checker {
    installed: String,
    project: String,
    filename: String,
    job: Option<Job<String>>,
    message: String,
}
impl Plugin for Checker {
    fn status(&self) -> &str {
        "檢查 SourceForge 發行檔名，不下載或執行。"
    }
    fn ui(&mut self, ui: &mut Ui, _: Option<&mut Record>) -> bool {
        if let Some(result) = self.job.as_mut().and_then(Job::result) {
            self.job = None;
            self.message = match result {
                Ok(v) if self.project.contains("://") => v,
                Ok(v) => v,
                Err(e) => e.into(),
            };
        }
        if self.job.is_some() {
            if ui.button("取消查詢").clicked() {
                self.job = None;
            }
            return false;
        }
        ui.horizontal_wrapped(|ui| {
            ui.label("已安裝版本（選填）");
            ui.text_edit_singleline(&mut self.installed);
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("專案代號或 sourceforge-version 更新網址");
            if ui.text_edit_singleline(&mut self.project).changed() {
                self.message.clear();
            }
            if ui.button("傳送代號至 SourceForge 查最新版本").clicked() {
                self.message.clear();
                match Job::start(latest(self.project.clone())) {
                    Ok(job) => self.job = Some(job),
                    Err(e) => self.message = e.into(),
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("發行檔名");
            if ui.text_edit_singleline(&mut self.filename).changed() {
                self.message.clear();
            }
            if ui.button("離線判讀檔名").clicked() {
                self.message = match version(&self.filename) {
                    Ok(v) => v,
                    Err(e) => e.into(),
                };
            }
            if self.project.contains("://") && ui.button("以原版規則離線判讀下載網址").clicked()
            {
                self.message = Request::parse(&self.project)
                    .and_then(|r| r.response(&self.filename))
                    .unwrap_or_else(str::to_owned);
            }
        });
        if !self.message.is_empty() {
            ui.label(&self.message);
            if !self.installed.trim().is_empty()
                && (self.message.starts_with(":\n") || numeric_version(&self.message).is_some())
            {
                ui.label(compare(&self.installed, &self.message));
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repeated_and_named_captures_follow_dotnet_version_order() {
        let location = "https://downloads.sourceforge.net/project/demo/test-v13.23.17.3.zip";
        for pattern in [
            r"v(\d%2B)(\.\d%2B)*",
            r"v([0-9]%2B)([.][0-9]%2B){1,3}",
            r"v(\d)%2B(\.\d%2B)%2B",
        ] {
            let rule =
                Request::parse(&format!("sourceforge-version://Demo/demo?{pattern}")).unwrap();
            assert_eq!(rule.response(location).unwrap(), ":\nDemo:13.23.17.3\n:");
        }
        let named =
            Request::parse(r"sourceforge-version://Demo/demo?v(?<last>\d%2B)\.(\d%2B)").unwrap();
        assert_eq!(named.response(location).unwrap(), ":\nDemo:2313\n:");
        assert_eq!(
            repeated_version_parts(r"\(\d+\)[+](file)*"),
            r"\(\d+\)[+](file)*"
        );
    }
    #[test]
    fn compares_original_protocol_response_numerically() {
        let rule =
            Request::parse("sourceforge-version://Example/example?-v%28%5Cd%2B%5C.%5Cd%2B%29")
                .unwrap();
        let result = rule
            .response("https://sourceforge.net/projects/example/files/plugin-v2.10.zip/download")
            .unwrap();
        assert_eq!(compare("2.9", &result), "有較新版本可用。");
        assert_eq!(compare("2.10.0.0", &result), "兩個版本相同。");
        assert_eq!(compare("2.11", &result), "已安裝的版本較新。");
        assert!(numeric_version("2.3.4.5.6").is_none() && numeric_version("2.1beta").is_none());
    }
    #[test]
    fn official_update_uri_and_captures() {
        let location = "https://downloads.sourceforge.net/project/kpsfupdatechecker/file-v0.4.zip";
        for regex in [r"-v%28%5Cd%5C.%5Cd%2B%29", r"-v(\d)(\.)(\d)", r"0\.4"] {
            let r = Request::parse(&format!(
                "sourceforge-version://SourceForgeUpdateChecker/kpsfupdatechecker?{regex}"
            ))
            .unwrap();
            assert_eq!(
                r.response(location).unwrap(),
                ":\nSourceForgeUpdateChecker:0.4\n:"
            );
            assert!(r.response("https://other.org/file-v0.4.zip").is_err());
        }
        for bad in ["p/foo?", "p/../x?.", "p:99/foo?.", "p/foo?("] {
            assert!(Request::parse(&format!("sourceforge-version://{bad}")).is_err());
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
    fn only_reads_matching_release_locations() {
        let project = "keepass";
        assert_eq!(
            project_url(project).unwrap().as_str(),
            "https://sourceforge.net/projects/keepass/files/latest/download"
        );
        assert_eq!(redirected_version(project,"https://sourceforge.net/projects/keepass/files/KeePass%202.x/2.62/KeePass-2.62-Setup.exe/download?x=1").unwrap(),"2.62");
        assert_eq!(
            redirected_version(
                project,
                "https://downloads.sourceforge.net/project/keepass/KeePass-1.2.3-x64.zip"
            )
            .unwrap(),
            "1.2.3"
        );
        for invalid in ["", "-x", "../x", "foo?a=1", "https://example.org"] {
            assert!(project_url(invalid).is_err());
        }
        for invalid in [
            "https://example.org/KeePass-1.2.zip",
            "/projects/other/files/v1.2.zip",
            "/projects/keepass/files/versionless.zip",
        ] {
            assert!(redirected_version(project, invalid).is_err());
        }
        assert!(version("x-2.1-3.1.zip").is_err());
    }
}
