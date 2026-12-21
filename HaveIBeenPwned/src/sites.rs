use super::{Duration, INVALID, Job, Record, Ui, client, limited};
use std::collections::HashMap;

const BREACHES: &str = "https://haveibeenpwned.com/api/v3/breaches";
type Dates = HashMap<String, String>;

// 與原版 GetUrlDomain 相同，只移除 www.，不擴張至其他子網域。
fn domain(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let url = if raw.contains("://") {
        reqwest::Url::parse(raw)
    } else {
        reqwest::Url::parse(&format!("https://{raw}"))
    }
    .ok()?;
    let host = url.domain()?;
    Some(host.strip_prefix("www.").unwrap_or(host).into())
}

fn parse(bytes: &[u8]) -> Result<Dates, &'static str> {
    let rows: Vec<serde_json::Value> = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
    let mut dates = Dates::new();
    for row in rows {
        let name = row["Domain"].as_str().ok_or(INVALID)?;
        if name.trim().is_empty() {
            continue;
        }
        let Some(key) = domain(name) else { continue };
        let date = row["BreachDate"].as_str().ok_or(INVALID)?;
        if date.len() != 10
            || !date.bytes().enumerate().all(|(i, b)| {
                if matches!(i, 4 | 7) {
                    b == b'-'
                } else {
                    b.is_ascii_digit()
                }
            })
        {
            return Err(INVALID);
        }
        let latest = dates.entry(key).or_default();
        if date > latest.as_str() {
            date.clone_into(latest);
        }
    }
    if dates.is_empty() {
        return Err(INVALID);
    }
    Ok(dates)
}

// 不傳入項目資料。所有網站都使用同一個公開清單。
async fn download() -> Result<Dates, &'static str> {
    let response = client()?
        .get(BREACHES)
        .send()
        .await
        .map_err(|_| "無法下載網站清單。")?;
    parse(&limited(response, 8 * 1024 * 1024).await?)
}

#[derive(Default)]
pub(super) struct Sites {
    job: Option<Job<Dates>>,
    result: Option<Result<Dates, &'static str>>,
    hits_only: bool,
}

impl Sites {
    pub(super) fn show(&mut self, ui: &mut Ui, records: &[&Record]) {
        ui.label(
            "從 haveibeenpwned.com 下載整份公開清單。服務會看到你的 IP，不會取得所選網址或帳密。",
        );
        if let Some(result) = self.job.as_mut().and_then(Job::result) {
            self.job = None;
            self.result = Some(result);
        }
        if self.job.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(200));
            if ui.button("取消下載").clicked() {
                self.job = None;
            }
        } else if ui.button("同意下載網站外洩清單並在本機比對").clicked() {
            self.result = None;
            match Job::start(download()) {
                Ok(job) => self.job = Some(job),
                Err(error) => self.result = Some(Err(error)),
            }
        }
        let dates = match &self.result {
            Some(Ok(dates)) => dates,
            Some(Err(error)) => {
                ui.label(*error);
                return;
            }
            None => return,
        };
        ui.label("以下是該網站最近一次已知外洩日期，不代表這筆帳號曾外洩。");
        ui.checkbox(&mut self.hits_only, "只列出有紀錄的網站");
        for record in records {
            let host = domain(&record.url);
            let date = host.as_ref().and_then(|h| dates.get(h));
            if self.hits_only && date.is_none() {
                continue;
            }
            let result = date.map(String::as_str).unwrap_or(if host.is_some() {
                "查無紀錄"
            } else {
                "未提供有效網域"
            });
            ui.label(format!(
                "{}　{}　{result}",
                record.title,
                host.unwrap_or_default()
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn latest_exact_host_and_url_only_selection() {
        use basekeepass::Plugin;
        let mut checker = super::super::Checker {
            sites: Some(Sites::default()),
            ..Default::default()
        };
        assert_eq!(
            checker.selection_kind(),
            Some(basekeepass::SelectionKind::Urls)
        );
        let dates=parse(br#"[{"Domain":"Example.org","BreachDate":"2022-12-01"},{"Domain":"example.org","BreachDate":"2020-10-11"},{"Domain":""}]"#).unwrap();
        let mut record = Record::default();
        record.url = "https://WWW.Example.org/login?test=private".into();
        assert_eq!(dates[&domain(&record.url).unwrap()], "2022-12-01");
        assert!(!dates.contains_key(&domain("login.example.org").unwrap()));
        assert!(domain("").is_none() && parse(b"[]").is_err() && parse(b"{}").is_err());
        checker.sites.as_mut().unwrap().result = Some(Ok(dates));
        basekeepass::egui::__run_test_ui(|ui| {
            checker.show(ui, &[&record]);
        });
        assert!(checker.targets.is_empty());
    }

    #[test]
    #[ignore = "手動連線至 HIBP 公開清單，不傳輸個人資料"]
    fn public_breach_list() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let dates = runtime.block_on(download()).unwrap();
        assert!(dates.contains_key("000webhost.com"));
        println!("成功下載 {} 個外洩網域", dates.len());
    }
}
