#[cfg(windows)]
pub mod pipe;

use basekeepass::{
    GenerateRequest, Login, LoginRequest, LoginWriter, Plugin, PluginDescriptor, WriteRequest,
    WriteStatus,
};
use rand::distr::{Alphanumeric, SampleString};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    time::{Duration, Instant},
};
use url::Url;
use zeroize::{Zeroize, Zeroizing};

basekeepass::export_plugin!(DESCRIPTOR);

pub const DESCRIPTOR: PluginDescriptor = PluginDescriptor {
    name: "BaseFirefox",
    start: || {
        #[cfg(windows)]
        {
            let queue = Arc::new(Queue::default());
            let handler = queue.clone();
            let worker = pipe::start(move |message| handler.handle(message))
                .map_err(|_| "無法啟用 BaseFirefox，請確認其他視窗是否已啟用此外掛。")?;
            Ok(Box::new(Firefox {
                queue,
                _worker: worker,
            }))
        }
        #[cfg(not(windows))]
        Err("BaseFirefox 僅支援 Windows。")
    },
};

struct Firefox {
    queue: Arc<Queue>,
    #[cfg(windows)]
    _worker: pipe::Worker,
}

impl Drop for Firefox {
    fn drop(&mut self) {
        // 先喚醒等待主視窗核准的請求，接著才由 Worker 結束執行緒。
        self.queue.stop.store(true, Ordering::Release);
    }
}

impl Plugin for Firefox {
    fn status(&self) -> &str {
        "BaseFirefox 已啟用，等待 Firefox 提出要求。"
    }

    fn ui(&mut self, ui: &mut basekeepass::egui::Ui, _: Option<&mut basekeepass::Record>) -> bool {
        ui.label("在 HTTPS 網站點選 Firefox 工具列的鎖頭即可查詢。只有一筆且允許自動填入時會直接填入，其他情況請點選帳號。");
        ui.label(
            "輸入關鍵字可跨站搜尋標題、帳號和網址。請先核對儲存的網站和目前網站，再確認填入。",
        );
        ui.label("唯讀資料庫可查詢登入資料。新增或更新請先允許寫入，再到 BaseFirefox 按「重新連線」。編輯時可按「產生密碼」。");
        false
    }

    fn login_writer(&mut self) -> Option<&mut dyn LoginWriter> {
        Some(self)
    }

    fn poll(&mut self) -> Option<Box<dyn LoginRequest>> {
        self.queue
            .searches
            .lock()
            .ok()?
            .retain(|s| s.until > Instant::now());
        Some(Box::new(self.queue.find.lock().ok()?.take()?))
    }
}

impl LoginWriter for Firefox {
    fn enable(&mut self, enabled: bool) {
        self.queue.write.store(enabled, Ordering::Release);
        if !enabled {
            self.poll_write();
        }
    }

    fn poll_write(&mut self) -> Option<WriteRequest> {
        self.queue.save.lock().ok()?.take()
    }

    fn poll_generator(&mut self) -> Option<GenerateRequest> {
        self.queue.generate.lock().ok()?.take()
    }
}

struct Find {
    origin: String,
    keyword: Option<Zeroizing<String>>,
    search_id: Option<String>,
    deadline: Instant,
    reply: Sender<Vec<(Login, bool)>>,
}

impl LoginRequest for Find {
    fn origin(&self) -> &str {
        &self.origin
    }

    fn keyword(&self) -> Option<&str> {
        self.keyword.as_ref().map(|s| s.as_str())
    }

    fn search_id(&self) -> Option<&str> {
        self.search_id.as_deref()
    }

    fn expired(&self) -> bool {
        Instant::now() >= self.deadline
    }

    fn respond(self: Box<Self>, logins: Vec<Login>) {
        // 主程式拒絕讀取時傳入空集合。讓回覆通道中斷，Queue::wait 會傳回 denied。
        if !logins.is_empty() {
            self.respond_with_fill_policy(logins.into_iter().map(|login| (login, true)).collect());
        }
    }

    fn respond_with_fill_policy(self: Box<Self>, mut logins: Vec<(Login, bool)>) {
        if !self.expired() {
            if self.keyword.is_none() {
                logins
                    .retain(|(login, _)| https_origin(&login.url).as_deref() == Some(&self.origin));
            }
            let _ = self.reply.send(logins);
        }
    }
}

fn https_origin(value: &str) -> Option<String> {
    if !value.get(..8)?.eq_ignore_ascii_case("https://")
        || value.contains('\\')
        || value.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    let host = value[8..].split(['/', '?', '#']).next()?;
    if host.is_empty() || host.contains('@') || host.ends_with(':') {
        return None;
    }
    Some(Url::parse(value).ok()?.origin().ascii_serialization())
}

struct Search {
    origin: String,
    keyword: Zeroizing<String>,
    until: Instant,
    summaries: HashMap<String, Login>,
}

struct Queue {
    session: String,
    stop: AtomicBool,
    write: AtomicBool,
    find: Mutex<Option<Find>>,
    searches: Mutex<VecDeque<Search>>,
    generate: Mutex<Option<GenerateRequest>>,
    save: Mutex<Option<WriteRequest>>,
}

impl Default for Queue {
    fn default() -> Self {
        Self {
            session: format!("{:032x}", rand::random::<u128>()),
            stop: AtomicBool::new(false),
            write: AtomicBool::new(false),
            find: Mutex::default(),
            searches: Mutex::default(),
            generate: Mutex::default(),
            save: Mutex::default(),
        }
    }
}

fn wipe(value: &mut Value) {
    match value {
        Value::String(s) => s.zeroize(),
        Value::Array(items) => items.iter_mut().for_each(wipe),
        Value::Object(map) => map.values_mut().for_each(wipe),
        _ => {}
    }
}

fn login(input: &Value, origin: &str) -> Option<Login> {
    let id = input["id"].as_str()?;
    let title = input["title"].as_str()?;
    let username = input["username"].as_str()?;
    let password = input["password"].as_str()?;
    if (!id.is_empty() && (id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit())))
        || title.len() > 1024
        || username.len() > 1024
        || password.is_empty()
        || password.len() > 8192
        || [title, username, password].iter().any(|s| {
            s.chars()
                .any(|c| c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}'))
        })
        || [title, username].iter().any(|s| {
            s.chars()
                .any(|c| matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        })
    {
        return None;
    }
    Some(Login {
        id: id.into(),
        url: origin.into(),
        title: if title.trim().is_empty() {
            origin
        } else {
            title
        }
        .into(),
        username: username.into(),
        password: password.into(),
    })
}

impl Queue {
    fn search(&self, origin: &str, query: &str) -> Result<Value, &'static str> {
        if query.chars().any(char::is_control) || !(1..=512).contains(&query.trim().len()) {
            return Err("invalid");
        }
        let keyword = Zeroizing::new(query.trim().to_owned());
        let (rows, _) = self.ask(&self.find, |reply, deadline| Find {
            origin: origin.into(),
            keyword: Some(keyword.clone()),
            search_id: None,
            reply,
            deadline,
        })?;
        if rows.is_empty() {
            return Ok(json!({"status":"empty","noMatch":true}));
        }
        let truncated = rows.len() > 50;
        let mut entries = Vec::new();
        let mut summaries = HashMap::new();
        for (item, manual) in rows.into_iter().take(50) {
            if !manual
                || !item.password.is_empty()
                || item.id.len() != 32
                || !item.id.bytes().all(|b| b.is_ascii_hexdigit())
                || !Url::parse(&item.url).is_ok_and(|site| {
                    matches!(site.scheme(), "http" | "https")
                        && site.origin().ascii_serialization() == item.url
                })
            {
                return Err("denied");
            }
            let token = format!("{:032x}", rand::random::<u128>());
            entries.push(
                json!({"id":token,"title":item.title,"username":item.username,
                "site":item.url,"manualOnly":true}),
            );
            summaries.insert(token, item);
        }
        let mut searches = self.searches.lock().map_err(|_| "busy")?;
        // 不同分頁可各自核對，僅保留最近八批無密碼摘要。
        if searches.len() == 8 {
            searches.pop_front();
        }
        searches.push_back(Search {
            origin: origin.into(),
            keyword,
            until: Instant::now() + Duration::from_secs(30),
            summaries,
        });
        let mut response = json!({"status":"ok","truncated":truncated});
        response["entries"] = Value::Array(entries);
        Ok(response)
    }

    fn confirm(&self, origin: &str, token: &str) -> Result<Value, &'static str> {
        let (expected, keyword, until) = self
            .searches
            .lock()
            .map_err(|_| "busy")?
            .iter_mut()
            .filter(|s| s.origin == origin && s.until > Instant::now())
            .find_map(|s| Some((s.summaries.remove(token)?, s.keyword.clone(), s.until)))
            .ok_or("denied")?;
        let (rows, _) = self.ask(&self.find, |reply, deadline| Find {
            origin: origin.into(),
            keyword: Some(keyword),
            search_id: Some(expected.id.clone()),
            deadline: deadline.min(until),
            reply,
        })?;
        let [(item, true)] = rows.as_slice() else {
            return Err("denied");
        };
        if Instant::now() >= until
            || item.id != expected.id
            || item.url != expected.url
            || item.username != expected.username
            || item.title != expected.title
        {
            return Err("denied");
        }
        Ok(json!({"status":"ok","entry":{"username":item.username,"password":item.password}}))
    }

    fn wait<T>(&self, rx: &Receiver<T>, deadline: Instant) -> Result<T, &'static str> {
        loop {
            let reply = rx.recv_timeout(Duration::from_millis(30));
            if self.stop.load(Ordering::Acquire) {
                return Err("offline");
            }
            if Instant::now() >= deadline {
                return Err("timeout");
            }
            match reply {
                Ok(value) => return Ok(value),
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err("denied"),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
    }

    fn ask<T, R>(
        &self,
        slot: &Mutex<Option<T>>,
        request: impl FnOnce(Sender<R>, Instant) -> T,
    ) -> Result<(R, Receiver<R>), &'static str> {
        let deadline = Instant::now() + Duration::from_secs(30);
        let (tx, rx) = mpsc::channel();
        *slot.lock().map_err(|_| "busy")? = Some(request(tx, deadline));
        let result = self.wait(&rx, deadline);
        slot.lock().map_err(|_| "busy")?.take();
        Ok((result?, rx))
    }

    fn handle(&self, mut input: Value) -> Value {
        let result = self.dispatch(&mut input);
        wipe(&mut input);
        result.unwrap_or_else(|status| json!({"status": status}))
    }

    fn dispatch(&self, input: &mut Value) -> Result<Value, &'static str> {
        if self.stop.load(Ordering::Acquire) {
            return Err("offline");
        }
        let count = input.as_object().ok_or("invalid")?.len();
        let op = input["op"].as_str().ok_or("invalid")?;
        if op == "status" {
            if count != 1 {
                return Err("invalid");
            }
            return Ok(
                json!({"status":"ok","write":self.write.load(Ordering::Acquire),"session":self.session}),
            );
        }
        if input["session"].as_str() != Some(&self.session) {
            return Err("changed");
        }
        let origin = input["origin"].as_str().ok_or("invalid")?;
        if origin.len() > 4096 || https_origin(origin).as_deref() != Some(origin) {
            return Err("invalid");
        }
        match (op, count) {
            ("search", 4) => self.search(origin, input["query"].as_str().ok_or("invalid")?),
            ("confirm", 4) => self.confirm(origin, input["id"].as_str().ok_or("invalid")?),
            ("find", 3) => {
                let (logins, _) = self.ask(&self.find, |reply, deadline| Find {
                    origin: origin.into(),
                    keyword: None,
                    search_id: None,
                    reply,
                    deadline,
                })?;
                if logins.is_empty() {
                    return Ok(json!({"status":"empty", "noMatch":true}));
                }
                let entries = logins
                    .iter()
                    .map(|(entry, manual_only)| {
                        json!({
                            "id":entry.id, "title":entry.title,
                            "manualOnly":manual_only,
                            "username":entry.username, "password":entry.password
                        })
                    })
                    .collect();
                let mut response = json!({"status":"ok"});
                response["entries"] = Value::Array(entries);
                Ok(response)
            }
            ("generate", 3) => {
                let (allow, _) = self.ask(&self.generate, |reply, deadline| GenerateRequest {
                    origin: origin.into(),
                    reply,
                    deadline,
                })?;
                if !allow {
                    return Err("denied");
                }
                let mut response = json!({"status":"ok"});
                response["password"] =
                    Value::String(Alphanumeric.sample_string(&mut rand::rng(), 24));
                Ok(response)
            }
            ("save", 7) => {
                let login = login(input, origin).ok_or("invalid")?;
                wipe(input);
                if !self.write.load(Ordering::Acquire) {
                    return Err("readonly");
                }
                let (first, rx) = self.ask(&self.save, |reply, deadline| WriteRequest {
                    login,
                    group: None,
                    reply,
                    deadline,
                })?;
                if !matches!(first, WriteStatus::Approved) {
                    return Err("denied");
                }
                let saved = self.wait(&rx, Instant::now() + Duration::from_secs(180))?;
                if !matches!(saved, WriteStatus::Saved(_)) {
                    return Err("denied");
                }
                Ok(json!({"status":"ok"}))
            }
            _ => Err("invalid"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    const ORIGIN: &str = "https://example.org";
    const ID: &str = "1234567890abcdef1234567890abcdef";

    fn save(id: &str) -> Value {
        json!({"op":"save", "origin":ORIGIN, "id":id, "title":"測試",
            "username":"demo", "password":"test-only"})
    }

    fn request(queue: &Queue, mut input: Value) -> Value {
        input["session"] = queue.handle(json!({"op":"status"}))["session"].take();
        queue.handle(input)
    }

    #[test]
    fn stale_windows_cannot_request_another_session() {
        let old = Queue::default().handle(json!({"op":"status"}));
        let queue = Queue::default();
        let current = queue.handle(json!({"op":"status"}));
        assert_ne!(old["session"], current["session"]);
        assert_eq!(current["session"].as_str().unwrap().len(), 32);
        for mut input in [
            json!({"op":"find","origin":ORIGIN}),
            json!({"op":"search","origin":ORIGIN,"query":"example"}),
            json!({"op":"confirm","origin":ORIGIN,"id":ID}),
            json!({"op":"generate","origin":ORIGIN}),
            save(ID),
        ] {
            assert_eq!(queue.handle(input.clone()), json!({"status":"changed"}));
            input["session"] = old["session"].clone();
            assert_eq!(queue.handle(input), json!({"status":"changed"}));
        }
    }

    fn take<T>(slot: &Mutex<Option<T>>) -> T {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            if let Some(request) = slot.lock().unwrap().take() {
                return request;
            }
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn rejects_bad_origin_fields_and_readonly_writes() {
        let queue = Queue::default();
        assert_eq!(
            queue.handle(json!({"op":"status"})),
            json!({"status":"ok","write":false,"session":queue.session})
        );
        assert_eq!(request(&queue, save("")), json!({"status":"readonly"}));
        for origin in [
            "http://example.org",
            "https://example.org/",
            "https://example.org:443",
            "https://example.org#x",
            "https://example.org?x",
            "https://me@example.org",
            "https://EXAMPLE.org",
            "https://example.org\\evil",
            "https://example.org/path",
        ] {
            assert_eq!(
                request(&queue, json!({"op":"find","origin":origin})),
                json!({"status":"invalid"})
            );
        }
        let mut malformed = save("");
        malformed["password"] = Value::Null;
        for bad in [
            json!({"op":"status","x":false}),
            json!({"op":"generate","origin":ORIGIN,"x":1}),
            json!({"op":"search","origin":"http://example.org","query":"foo"}),
            json!({"op":"search","origin":ORIGIN,"query":" \u{3000} "}),
            json!({"op":"search","origin":ORIGIN,"query":"測試\n"}),
            json!({"op":"search","origin":ORIGIN,"query":"字".repeat(171)}),
            json!({"op":"search","origin":ORIGIN,"query":"a","id":ID}),
            json!({"op":"confirm","origin":ORIGIN,"id":ID,"query":"other"}),
            malformed,
            save("bad"),
            save(&"z".repeat(32)),
        ] {
            assert_eq!(request(&queue, bad), json!({"status":"invalid"}));
        }
    }

    const SOURCE: &str = "http://www07.example.org";
    const TARGET: &str = "https://www53.example.org";

    fn summary() -> Login {
        let mut row = login(&save(ID), SOURCE).unwrap();
        row.password.zeroize();
        row
    }

    fn search_rows(queue: &Queue, rows: Vec<Login>) -> Value {
        thread::scope(|s| {
            let job = s.spawn(|| {
                request(
                    queue,
                    json!({"op":"search","origin":TARGET,"query":" example "}),
                )
            });
            let find = Box::new(take(&queue.find));
            assert_eq!(find.origin(), TARGET);
            assert_eq!(find.keyword(), Some("example"));
            assert_eq!(find.search_id(), None);
            find.respond_with_fill_policy(rows.into_iter().map(|row| (row, true)).collect());
            job.join().unwrap()
        })
    }

    fn confirm_row(queue: &Queue, token: &Value, row: Login) -> Value {
        thread::scope(|s| {
            let job =
                s.spawn(|| request(queue, json!({"op":"confirm","origin":TARGET,"id":token})));
            let find = Box::new(take(&queue.find));
            assert_eq!(find.origin(), TARGET);
            assert_eq!(find.keyword(), Some("example"));
            assert_eq!(find.search_id(), Some(ID));
            find.respond_with_fill_policy(vec![(row, true)]);
            job.join().unwrap()
        })
    }

    #[test]
    fn manual_search_only_reveals_summaries_until_single_use_confirmation() {
        let queue = Queue::default();
        let reply = search_rows(&queue, vec![summary()]);
        let token = &reply["entries"][0]["id"];
        assert_eq!(token.as_str().unwrap().len(), 32);
        assert_ne!(token, ID);
        assert_eq!(
            reply,
            json!({"status":"ok","truncated":false,"entries":[{
                "id":token,"title":"測試","username":"demo","site":SOURCE,"manualOnly":true
            }]})
        );
        let other = search_rows(&queue, vec![summary()]);
        assert_ne!(&other["entries"][0]["id"], token);
        let confirm = json!({"op":"confirm","origin":TARGET,"id":token});
        let denied = json!({"status":"denied"});
        assert_eq!(
            request(&queue, json!({"op":"confirm","origin":ORIGIN,"id":token})),
            denied
        );
        assert_eq!(
            request(&queue, json!({"op":"confirm","origin":TARGET,"id":ID})),
            denied
        );
        assert_eq!(request(&Queue::default(), confirm.clone()), denied);
        assert_eq!(
            confirm_row(&queue, token, login(&save(ID), SOURCE).unwrap()),
            json!({"status":"ok","entry":{"username":"demo","password":"test-only"}})
        );
        assert_eq!(request(&queue, confirm), denied);
    }

    #[test]
    fn confirmation_rechecks_snapshot_and_denial_consumes_token() {
        let queue = Queue::default();
        for field in ["id", "site", "title", "username"] {
            let reply = search_rows(&queue, vec![summary()]);
            let token = &reply["entries"][0]["id"];
            let mut fresh = login(&save(ID), SOURCE).unwrap();
            match field {
                "id" => fresh.id = "a".repeat(32),
                "site" => fresh.url = ORIGIN.into(),
                "title" => fresh.title = "changed".into(),
                _ => fresh.username = "changed".into(),
            }
            assert_eq!(
                confirm_row(&queue, token, fresh),
                json!({"status":"denied"})
            );
            assert_eq!(
                request(&queue, json!({"op":"confirm","origin":TARGET,"id":token})),
                json!({"status":"denied"})
            );
        }
    }

    #[test]
    fn manual_search_limits_results_lifetime_and_disallows_secrets() {
        let queue = Queue::default();
        assert_eq!(
            search_rows(&queue, vec![]),
            json!({"status":"empty","noMatch":true})
        );
        assert_eq!(
            search_rows(&queue, vec![login(&save(ID), SOURCE).unwrap()]),
            json!({"status":"denied"})
        );
        let mut bad = summary();
        bad.url.push_str("/?secret=hidden");
        assert_eq!(search_rows(&queue, vec![bad]), json!({"status":"denied"}));
        let reply = search_rows(&queue, (0..51).map(|_| summary()).collect());
        assert_eq!(reply["truncated"], true);
        let entries = reply["entries"].as_array().unwrap();
        assert_eq!(entries.len(), 50);
        let mut latest = Value::Null;
        for _ in 0..8 {
            latest = search_rows(&queue, vec![summary()]);
        }
        assert_eq!(queue.searches.lock().unwrap().len(), 8);
        assert_eq!(
            request(
                &queue,
                json!({"op":"confirm","origin":TARGET,"id":entries[0]["id"]})
            ),
            json!({"status":"denied"})
        );
        queue.searches.lock().unwrap().back_mut().unwrap().until = Instant::now();
        assert_eq!(
            request(
                &queue,
                json!({"op":"confirm","origin":TARGET,"id":latest["entries"][0]["id"]})
            ),
            json!({"status":"denied"})
        );
    }

    #[test]
    fn find_preserves_each_fill_policy_when_filtering_other_origins() {
        let queue = Queue::default();
        thread::scope(|s| {
            let job = s.spawn(|| request(&queue, json!({"op":"find","origin":ORIGIN})));
            let find = Box::new(take(&queue.find));
            find.respond_with_fill_policy(vec![
                (login(&save(ID), "https://other.org").unwrap(), false),
                (login(&save(ID), ORIGIN).unwrap(), true),
                (
                    login(&save("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"), ORIGIN).unwrap(),
                    false,
                ),
            ]);
            let reply = job.join().unwrap();
            let entries = reply["entries"].as_array().unwrap();
            assert_eq!(entries.len(), 2);
            assert_eq!(entries[0]["id"], ID);
            assert_eq!(entries[0]["manualOnly"], true);
            assert_eq!(entries[1]["manualOnly"], false);
        });
    }

    #[test]
    fn find_distinguishes_no_match_from_denial_and_filters_origins() {
        let queue = Queue::default();
        thread::scope(|s| {
            for (allowed, expected) in [
                (false, json!({"status":"denied"})),
                (true, json!({"status":"empty", "noMatch":true})),
            ] {
                let job = s.spawn(|| request(&queue, json!({"op":"find","origin":ORIGIN})));
                let find = Box::new(take(&queue.find));
                assert_eq!(find.origin(), ORIGIN);
                if allowed {
                    find.respond_with_fill_policy(Vec::new());
                } else {
                    find.respond(Vec::new());
                }
                assert_eq!(job.join().unwrap(), expected);
            }
            let job = s.spawn(|| request(&queue, json!({"op":"find","origin":ORIGIN})));
            let find = Box::new(take(&queue.find));
            let entries = [
                "https://example.org/path",
                "https://example.org:444",
                "https://sub.example.org",
                "blob:https://example.org/abc",
                "https://user@example.org",
            ]
            .iter()
            .map(|url| (login(&save(ID), url).unwrap(), false))
            .collect();
            find.respond_with_fill_policy(entries);
            assert_eq!(
                job.join().unwrap(),
                json!({"status":"ok","entries":[{"id":ID,"title":"測試",
                "username":"demo","password":"test-only","manualOnly":false}]})
            );
        });
    }

    #[test]
    fn generate_and_shutdown() {
        let queue = Queue::default();
        thread::scope(|s| {
            for allow in [Some(false), Some(true), None] {
                let job = s.spawn(|| request(&queue, json!({"op":"generate","origin":ORIGIN})));
                let request = take(&queue.generate);
                assert_eq!(request.origin, ORIGIN);
                if let Some(allow) = allow {
                    request.reply.send(allow).unwrap();
                } else {
                    queue.stop.store(true, Ordering::Release);
                }
                let reply = job.join().unwrap();
                match allow {
                    Some(true) => {
                        assert_eq!(reply["status"], "ok");
                        assert_eq!(reply["password"].as_str().unwrap().len(), 24);
                    }
                    Some(false) => assert_eq!(reply, json!({"status":"denied"})),
                    None => assert_eq!(reply, json!({"status":"offline"})),
                }
            }
        });
    }

    #[test]
    fn save_needs_approval_then_persistence() {
        let queue = Queue::default();
        queue.write.store(true, Ordering::Release);
        thread::scope(|s| {
            for (id, approved, saved) in [
                ("", false, true),
                ("", true, false),
                ("", true, true),
                (ID, true, true),
            ] {
                let input = save(id);
                let job = s.spawn(|| request(&queue, input));
                let request = take(&queue.save);
                assert_eq!(request.login.id, id);
                assert_eq!(request.login.url, ORIGIN);
                assert!(request.group.is_none());
                if approved {
                    assert!(request.reply.send(WriteStatus::Approved).is_ok());
                }
                if saved {
                    assert!(
                        request
                            .reply
                            .send(WriteStatus::Saved(request.login))
                            .is_ok()
                    );
                }
                drop(request.reply);
                assert_eq!(
                    job.join().unwrap()["status"],
                    if approved && saved { "ok" } else { "denied" }
                );
            }
        });
    }
}
