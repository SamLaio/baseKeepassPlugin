use basekeepass::{Plugin, PluginDescriptor, Record, egui::Ui};
use sha1::{Digest, Sha1};
use std::fmt::Write;
use zeroize::Zeroizing;

basekeepass::export_plugin!(DESCRIPTOR);

pub const DESCRIPTOR: PluginDescriptor = PluginDescriptor {
    name: "HaveIBeenPwned",
    start: || Ok(Box::new(Checker::default())),
};
const INVALID: &str = "伺服器回應格式不符，無法確認結果。";
mod sites;

fn hash(password: &str) -> Zeroizing<String> {
    let mut result = Zeroizing::new(String::with_capacity(40));
    for byte in Sha1::digest(password.as_bytes()) {
        write!(result, "{byte:02X}").unwrap();
    }
    result
}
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
async fn limited(mut response: reqwest::Response, max: usize) -> Result<Vec<u8>, &'static str> {
    if response.status() != reqwest::StatusCode::OK {
        return Err("伺服器未提供資料。");
    }
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| "回應中斷。")? {
        if chunk.len() > max - data.len() {
            return Err("回應超過大小限制。");
        }
        data.extend_from_slice(&chunk);
    }
    Ok(data)
}

fn matches(body: &[u8], suffix: &str) -> Result<u64, &'static str> {
    let text = std::str::from_utf8(body).map_err(|_| INVALID)?;
    if text.is_empty() {
        return Err(INVALID);
    }
    let mut result = 0;
    for line in text.lines() {
        let (key, count) = line.split_once(':').ok_or(INVALID)?;
        if key.len() != 35
            || !key.bytes().all(|b| b.is_ascii_hexdigit())
            || !count.bytes().all(|b| b.is_ascii_digit())
        {
            return Err(INVALID);
        }
        let n = count.parse::<u64>().map_err(|_| INVALID)?;
        if n > 0 && key.eq_ignore_ascii_case(suffix) {
            result = n;
        }
    }
    Ok(result)
}

fn request(client: &reqwest::Client, digest: &str) -> reqwest::RequestBuilder {
    client
        .get(format!(
            "https://api.pwnedpasswords.com/range/{}",
            &digest[..5]
        ))
        .header("Add-Padding", "true")
}
fn client() -> Result<reqwest::Client, &'static str> {
    reqwest::Client::builder()
        .user_agent("baseKeepass-HaveIBeenPwned")
        .redirect(reqwest::redirect::Policy::none())
        .https_only(true)
        .no_proxy()
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|_| "無法啟動網路服務。")
}
async fn query(prefix: Zeroizing<String>) -> Result<Vec<u8>, &'static str> {
    let client = client()?;
    let response = request(&client, &prefix)
        .send()
        .await
        .map_err(|_| "連線失敗。")?;
    limited(response, 256 * 1024).await
}

use basekeepass::{EntryTimes, SelectedEntry, SelectionKind};
use std::collections::VecDeque;

#[derive(Default)]
struct Checker {
    sites: Option<sites::Sites>,
    targets: Vec<Zeroizing<String>>,
    queue: VecDeque<Vec<usize>>,
    outcomes: Vec<Option<Result<u64, &'static str>>>,
    job: Option<Job<Vec<u8>>>,
    confirm: bool,
    running: bool,
    hits_only: bool,
}

impl Checker {
    fn prepare(&mut self) {
        self.outcomes = vec![None; self.targets.len()];
        self.prepare_pending();
    }
    fn prepare_pending(&mut self) {
        let mut indices = (0..self.targets.len())
            .filter(|&i| !self.targets[i].is_empty() && !matches!(self.outcomes[i], Some(Ok(_))))
            .collect::<Vec<_>>();
        indices.sort_unstable_by(|&a, &b| self.targets[a][..5].cmp(&self.targets[b][..5]));
        self.queue = indices
            .chunk_by(|&a, &b| self.targets[a][..5] == self.targets[b][..5])
            .map(<[_]>::to_vec)
            .collect();
        for &i in self.queue.iter().flatten() {
            self.outcomes[i] = None;
        }
        self.confirm = !self.queue.is_empty();
    }

    fn complete(&mut self, body: Result<Vec<u8>, &'static str>) {
        if let Some(indices) = self.queue.pop_front() {
            for i in indices {
                self.outcomes[i] = Some(match &body {
                    Ok(bytes) => matches(bytes, &self.targets[i][5..]),
                    Err(error) => Err(*error),
                });
            }
        }
        self.running = !self.queue.is_empty();
    }

    fn cancel(&mut self) {
        self.job = None;
        self.confirm = false;
        self.running = false;
        for group in self.queue.drain(..) {
            for i in group {
                self.outcomes[i] = Some(Err("已取消。"));
            }
        }
    }

    fn show(&mut self, ui: &mut Ui, records: &[&Record]) {
        if let Some(sites) = &mut self.sites {
            sites.show(ui, records);
            return;
        }
        let targets = records
            .iter()
            .map(|r| {
                if r.password.is_empty() {
                    Zeroizing::default()
                } else {
                    hash(&r.password)
                }
            })
            .collect::<Vec<_>>();
        if targets != self.targets {
            *self = Self {
                targets,
                ..Default::default()
            };
        }
        if self.targets.iter().all(|t| t.is_empty()) {
            ui.label("未選取含密碼的項目。");
            return;
        }
        if let Some(outcome) = self.job.as_mut().and_then(Job::result) {
            self.job = None;
            self.complete(outcome);
        }
        if self.running {
            ui.ctx().request_repaint_after(Duration::from_millis(200));
            ui.label(format!("尚有 {} 個前綴待確認。", self.queue.len()));
            if ui.button("取消查詢").clicked() {
                self.cancel();
            } else if self.job.is_none()
                && let Some(group) = self.queue.front()
            {
                let prefix = Zeroizing::new(self.targets[group[0]][..5].to_owned());
                match Job::start(query(prefix)) {
                    Ok(job) => self.job = Some(job),
                    Err(err) => self.complete(Err(err)),
                }
            }
        } else if self.confirm {
            ui.label(format!("將逐一向 api.pwnedpasswords.com 傳送 {} 個不同的密碼 SHA-1 前綴（各 5 個十六進位字元）。服務會看到你的 IP 位址，已送出的查詢無法撤回。",self.queue.len()));
            if ui.button("確認傳送前綴").clicked() {
                self.confirm = false;
                self.running = true;
            }
            if ui.button("取消").clicked() {
                self.cancel();
            }
        } else if ui.button("檢查密碼").clicked() {
            self.prepare();
        } else if self.outcomes.iter().any(|r| matches!(r, Some(Err(_))))
            && ui.button("只重試失敗及已取消的項目").clicked()
        {
            self.prepare_pending();
        }
        if !self.outcomes.is_empty() {
            let hits = self
                .outcomes
                .iter()
                .filter(|r| matches!(r, Some(Ok(1..))))
                .count();
            let errors = self
                .outcomes
                .iter()
                .filter(|r| matches!(r, Some(Err(_))))
                .count();
            ui.label(format!("{hits} 筆密碼曾外洩，{errors} 筆無法確認。"));
            ui.checkbox(&mut self.hits_only, "只列出曾外洩的項目");
        }
        let mut seen = std::collections::HashMap::new();
        for (i, result) in self.outcomes.iter().enumerate() {
            if self.hits_only && !matches!(result, Some(Ok(1..))) {
                continue;
            }

            let status = match result {
                None if self.targets[i].is_empty() => "略過空密碼".into(),
                None if self.confirm => "等待授權".into(),
                None => "等待查詢".into(),
                Some(Ok(0)) => "此資料集查無紀錄".into(),
                Some(Ok(n)) => format!("已出現 {n} 次"),
                Some(Err(msg)) => (*msg).into(),
            };
            let duplicate = if self.targets[i].is_empty() {
                String::new()
            } else {
                let first = *seen.entry(self.targets[i].as_str()).or_insert(i);
                if i == first {
                    String::new()
                } else {
                    format!("，與第 {} 筆共用密碼", first + 1)
                }
            };
            ui.label(format!(
                "{} · {}　{status}{duplicate}",
                i + 1,
                records[i].title
            ));
        }
    }
}

impl Plugin for Checker {
    fn status(&self) -> &str {
        "Have I Been Pwned 密碼或網站外洩檢查"
    }
    fn uses_draft(&self) -> bool {
        true
    }
    fn selection_kind(&self) -> Option<SelectionKind> {
        Some(if self.sites.is_some() {
            SelectionKind::Urls
        } else {
            SelectionKind::Passwords
        })
    }
    fn restore_selection_kind(&mut self, kind: SelectionKind) {
        self.sites = (kind == SelectionKind::Urls).then(sites::Sites::default);
    }
    fn selection_ui(&mut self, ui: &mut Ui, rows: &[SelectedEntry]) -> Option<Vec<EntryTimes>> {
        self.show(ui, &rows.iter().map(|r| &r.record).collect::<Vec<_>>());
        None
    }
    fn ui(&mut self, ui: &mut Ui, draft: Option<&mut Record>) -> bool {
        if let Some(record) = draft {
            self.show(ui, &[record]);
        } else {
            let mut sites = self.sites.is_some();
            ui.checkbox(&mut sites, "改查網站外洩清單（只在本機比對網域）");
            *self = Self {
                sites: sites.then(sites::Sites::default),
                ..Default::default()
            };
            ui.label("請選取並分享一筆或多筆項目。");
        }
        false
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reselect_restores_the_chosen_scope_without_a_query() {
        for kind in [SelectionKind::Urls, SelectionKind::Passwords] {
            let mut checker = Checker::default();
            checker.restore_selection_kind(kind);
            assert_eq!(checker.selection_kind(), Some(kind));
            assert!(checker.targets.is_empty() && checker.job.is_none() && !checker.confirm);
        }
    }
    #[test]
    fn groups_prefixes_and_compares_mock_responses_without_network() {
        let mut checker = Checker::default();
        let suffix = "A".repeat(35);
        checker.targets = ["00000", "00000", "FFFFF"]
            .map(|p| Zeroizing::new(format!("{p}{suffix}")))
            .to_vec();
        checker
            .targets
            .push(Zeroizing::new(format!("00000{}", "B".repeat(35))));
        checker.targets.push(Zeroizing::default());
        checker.prepare();
        assert!(checker.confirm && !checker.running && checker.job.is_none());
        assert_eq!(checker.queue.len(), 2);
        checker.complete(Ok(format!("{suffix}:45\r\n").into_bytes()));
        assert_eq!(
            checker.outcomes,
            [Some(Ok(45)), Some(Ok(45)), None, Some(Ok(0)), None]
        );
        checker.cancel();
        assert!(checker.queue.is_empty() && !checker.running);
        assert_eq!(checker.outcomes[2], Some(Err("已取消。")));
        assert_eq!(checker.outcomes[0], Some(Ok(45)));
    }
    #[test]
    fn retry_keeps_completed_results_and_rechecks_consent() {
        let mut c = Checker {
            targets: vec![hash("test-a"), hash("test-b"), hash("test-a"), hash("")],
            outcomes: vec![Some(Ok(9)), Some(Err("中斷")), Some(Ok(9)), Some(Ok(0))],
            ..Default::default()
        };
        c.prepare_pending();
        assert_eq!(c.queue, VecDeque::from([vec![1usize]]));
        assert!(c.confirm && !c.running);
        c.complete(Ok(format!("{}:31\r\n", &c.targets[1][5..]).into_bytes()));
        assert_eq!(
            c.outcomes,
            [Some(Ok(9)), Some(Ok(31)), Some(Ok(9)), Some(Ok(0))]
        );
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
    fn only_prefix_leaves_and_padding_is_ignored() {
        let digest = hash("fixture-only");
        let req = request(&reqwest::Client::new(), &digest).build().unwrap();
        assert_eq!(req.method(), reqwest::Method::GET);
        assert_eq!(
            req.url().as_str(),
            format!("https://api.pwnedpasswords.com/range/{}", &digest[..5])
        );
        assert_eq!(req.headers()["Add-Padding"], "true");
        assert!(req.body().is_none());
        let suffix = &digest[5..];
        let body = format!("{suffix}:9\r\n{suffix}:0\r\n");
        assert_eq!(matches(body.as_bytes(), suffix), Ok(9));
        assert_eq!(matches(body.as_bytes(), &"B".repeat(35)), Ok(0));
        assert!(matches(b"bad:2", suffix).is_err());
        assert!(matches(b"", suffix).is_err());
    }
}
