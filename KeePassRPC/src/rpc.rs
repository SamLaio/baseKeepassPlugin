use basekeepass::Login;
use serde_json::{Value, json};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Sender},
    },
    time::{Duration, Instant},
};
use url::Url;

pub(crate) const DATABASE: &str = "baseKeepass.kdbx";
pub(crate) const ROOT: &str = "00000000000000000000000000000001";
pub(crate) const APPROVAL: Duration = Duration::from_secs(30);

struct Query {
    site: Url,
    origin: String,
    manual: bool,
    exact: bool,
    uuid: String,
    text: String,
    username: String,
}

pub struct Request {
    query: Query,
    reply: Sender<Vec<Login>>,
    deadline: Instant,
}

pub(crate) fn site(value: &str) -> Option<Url> {
    if !value.get(..8)?.eq_ignore_ascii_case("https://")
        || value.contains('\\')
        || value.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    let authority = value[8..].split(['/', '?', '#']).next()?;
    if authority.is_empty() || authority.contains('@') || authority.ends_with(':') {
        return None;
    }
    let url = Url::parse(value).ok()?;
    (url.scheme() == "https" && url.host().is_some()).then_some(url)
}

pub(crate) fn optional(value: &Value) -> Option<&str> {
    if value.is_null() {
        Some("")
    } else {
        value.as_str()
    }
}

impl Query {
    fn parse(params: &Value, legacy: bool) -> Option<Self> {
        let args = params.as_array()?;
        let [url] = args.first()?.as_array()?.as_slice() else {
            return None;
        };
        let site = site(url.as_str()?)?;
        let conditions = if legacy {
            if !optional(args.get(1)?)?.is_empty()
                || !optional(args.get(2)?)?.is_empty()
                || !matches!(args.get(3)?.as_str()?, "LSTnoForms" | "LSTall")
            {
                return None;
            }
            &args[4..]
        } else {
            &args[1..]
        };
        let [exact, uuid, database, text, username] = conditions else {
            return None;
        };
        if !matches!(optional(database)?, "" | DATABASE) {
            return None;
        }
        Some(Self {
            manual: false,
            origin: site.origin().ascii_serialization(),
            site,
            exact: exact.as_bool()?,
            uuid: optional(uuid)?.into(),
            text: optional(text)?.to_lowercase(),
            username: optional(username)?.into(),
        })
    }

    fn matches(&self, id: &str, url: &str, title: &str, username: &str) -> bool {
        site(url).is_some_and(|candidate| {
            candidate.origin() == self.site.origin() && (!self.exact || candidate == self.site)
        }) && (self.uuid.is_empty() || self.uuid.eq_ignore_ascii_case(id))
            && (self.username.is_empty() || self.username == username)
            && (self.text.is_empty()
                || [title, username]
                    .iter()
                    .any(|s| s.to_lowercase().contains(&self.text)))
    }
}

impl Request {
    pub fn search_id(&self) -> Option<&str> {
        self.query.manual.then_some(&self.query.uuid)
    }

    pub fn origin(&self) -> &str {
        &self.query.origin
    }

    pub fn expired(&self) -> bool {
        Instant::now() >= self.deadline
    }

    pub fn matches(&self, id: &str, url: &str, title: &str, username: &str) -> bool {
        self.query.matches(id, url, title, username)
    }

    pub fn allow(self, mut entries: Vec<Login>) {
        if !self.expired() {
            entries.retain(|e| self.matches(&e.id, &e.url, &e.title, &e.username));
            let _ = self.reply.send(entries);
        }
    }

    pub fn deny(self) {
        let _ = self.reply.send(vec![]);
    }
}

fn root() -> Value {
    json!({"title":"baseKeepass", "uniqueID":ROOT, "path":"baseKeepass", "icon":{"index":"49"},
        "iconImageData":"", "childGroups":[], "childLightEntries":[], "childEntries":[]})
}

fn database() -> Value {
    json!({"name":"baseKeepass","fileName":DATABASE,"active":true,"icon":null,"iconImageData":"","root":root()})
}

pub(crate) fn entry(login: &Login, legacy: bool) -> Value {
    if legacy {
        json!({"db":database(),"parent":root(),"iconImageData":"","uniqueID":login.id,
        "title":login.title,"uRLs":[login.url],"matchAccuracy":40,"hTTPRealm":"","priority":0,
        "alwaysAutoFill":false,"alwaysAutoSubmit":false,"neverAutoFill":false,"neverAutoSubmit":true,
        "formFieldList":[
            {"displayName":"帳號","name":"user","value":login.username,"id":"username","type":"FFTusername","page":1},
            {"displayName":"密碼","name":"pass","value":login.password,"id":"password","type":"FFTpassword","page":1}
        ]})
    } else {
        json!({"db":database(),"parent":root(),"icon":{"index":"0"},"uniqueID":login.id,
        "title":login.title,"urls":[login.url],"matchAccuracy":40,"behaviour":"NeverAutoSubmit",
        "authenticationMethods":["password"],"fields":[
            {"uuid":"00000000000000000000000000000002","valuePath":"UserName","resolvedValue":login.username,"page":1,"type":"Text",
             "matcherConfigs":[{"matcherType":"UsernameDefaultHeuristic"}]},
            {"uuid":"00000000000000000000000000000003","valuePath":"Password","resolvedValue":login.password,"page":1,"type":"Password",
             "matcherConfigs":[{"matcherType":"PasswordDefaultHeuristic"}]}
        ]})
    }
}

fn ask(query: Query, requests: &Sender<Request>, stop: &AtomicBool) -> Vec<Login> {
    let (reply, response) = mpsc::channel();
    let deadline = Instant::now() + APPROVAL;
    if requests
        .send(Request {
            query,
            reply,
            deadline,
        })
        .is_err()
    {
        return vec![];
    }
    while Instant::now() < deadline && !stop.load(Ordering::Acquire) {
        match response.recv_timeout(Duration::from_millis(35)) {
            Ok(entries) if Instant::now() < deadline => return entries,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            _ => break,
        }
    }
    vec![]
}

pub(crate) fn respond(call: Value, requests: &Sender<Request>, stop: &AtomicBool) -> Option<Value> {
    respond_with_index(call, requests, stop, |_| None)
}

pub(crate) fn respond_with_index(
    mut call: Value,
    requests: &Sender<Request>,
    stop: &AtomicBool,
    origin_for: impl FnOnce(&str) -> Option<String>,
) -> Option<Value> {
    let id = call.get("id")?.as_u64()?;
    let method = call.get("method")?.as_str()?;
    let result = match method {
        "GetAllDatabases" => json!([database()]),
        "AllDatabasesAndIcons" => {
            json!([{"database":database(),"icons":{"databaseIcon":null,"custom":[],"standard":[]}}])
        }
        "FindLogins" | "FindEntries" => {
            let legacy = method == "FindLogins";
            // Kee 從搜尋結果讀取詳情時只有識別碼，沒有目前網頁網址。
            let params = &mut call["params"];
            let manual = params[0].as_array().is_some_and(Vec::is_empty);
            if manual {
                let start = if legacy { 4 } else { 1 };
                if params[start] == false
                    && params[start + 2] == DATABASE
                    && optional(&params[start + 3]) == Some("")
                    && optional(&params[start + 4]) == Some("")
                    && let Some(origin) = params[start + 1].as_str().and_then(origin_for)
                {
                    params[0] = json!([origin]);
                }
            }
            let entries = Query::parse(params, legacy)
                .map(|mut query| {
                    query.manual = manual;
                    ask(query, requests, stop)
                })
                .unwrap_or_default();
            Value::Array(entries.iter().map(|e| entry(e, legacy)).collect())
        }
        _ => {
            return Some(
                json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"不支援此操作。"}}),
            );
        }
    };
    Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_origin_and_all_filters_required() {
        let q = Query::parse(
            &json!([
                ["https://example.org/login"],
                false,
                "abc",
                DATABASE,
                "Shop",
                "Alice"
            ]),
            false,
        )
        .unwrap();
        assert!(q.matches("ABC", "https://EXAMPLE.org:443/", "shop", "Alice"));
        for value in [
            "",
            "http://example.org",
            "https://x.example.org",
            "https://example.org.evil.com",
            "https://example.org:444",
            "https://evil.test@example.org",
            "https:\\\\example.org",
            "https://example.org@evil.com",
        ] {
            assert!(!q.matches("abc", value, "shop", "Alice"));
        }
        assert!(!q.matches("def", "https://example.org", "shop", "Alice"));
        assert!(!q.matches("abc", "https://example.org", "home", "Alice"));
        assert!(!q.matches("abc", "https://example.org", "shop", "alice"));
        let old = Query::parse(
            &json!([
                ["https://example.org/login"],
                null,
                "",
                "LSTnoForms",
                true,
                null,
                "",
                null,
                null
            ]),
            true,
        )
        .unwrap();
        assert!(old.matches("a", "https://example.org/login", "", ""));
        assert!(!old.matches("a", "https://example.org/other", "", ""));
    }

    #[test]
    fn host_approval_is_one_shot_and_results_remain_scoped() {
        let (tx, rx) = mpsc::channel();
        std::thread::scope(|scope| {
            let handle = scope.spawn(move || {
                for method in ["FindEntries", "FindLogins"] {
                    let params = if method == "FindEntries" {
                        json!([["https://shop.example/signin"], false, null, "", null, null])
                    } else {
                        json!([
                            ["https://shop.example/signin"],
                            null,
                            null,
                            "LSTnoForms",
                            false,
                            null,
                            "",
                            null,
                            null
                        ])
                    };
                    for allow in [false, true] {
                        let packet = respond(
                            json!({"id":2,"method":method,"params":params}),
                            &tx,
                            &AtomicBool::new(false),
                        )
                        .unwrap();
                        let result = packet["result"].as_array().unwrap();
                        assert_eq!(result.len(), usize::from(allow));
                        if allow {
                            assert_eq!(result[0]["title"], "sample");
                            assert!(result[0].get("notes").is_none());
                        }
                    }
                }
            });
            for _ in 0..2 {
                rx.recv_timeout(Duration::from_secs(2)).unwrap().deny();
                let request = rx.recv_timeout(Duration::from_secs(2)).unwrap();
                assert_eq!(request.origin(), "https://shop.example");
                let login = |url: &str| Login {
                    id: "demo".into(),
                    url: url.into(),
                    title: "sample".into(),
                    username: "test".into(),
                    password: "fiction".into(),
                };
                basekeepass::LoginRequest::respond(
                    Box::new(request),
                    vec![
                        login("https://shop.example/login"),
                        login("https://not-shop.example/login"),
                    ],
                );
            }
            handle.join().unwrap();
        });
    }

    #[test]
    fn no_unscoped_results_or_writes() {
        let (sender, receiver) = mpsc::channel();
        let stop = AtomicBool::new(true);
        let run = |method, params: Value| {
            respond(
                json!({"method":method,"params":params,"id":3}),
                &sender,
                &stop,
            )
            .unwrap()
        };
        for urls in [
            json!([]),
            json!(["http://example.org"]),
            json!(["https:///example.org"]),
            json!(["https://example.org:"]),
            json!(["https://example.org/login test"]),
            json!(["https://example.org", "https://evil.test"]),
        ] {
            assert_eq!(
                run("FindEntries", json!([urls, false, "abc", "", "", ""]))["result"],
                json!([])
            );
        }
        assert!(receiver.try_recv().is_err());
        assert_eq!(
            run("AllDatabasesAndIcons", json!([false]))["result"][0]["database"]["root"]["childLightEntries"],
            json!([])
        );
        assert_eq!(
            run("GetAllDatabases", Value::Null)["result"][0]["root"]["childEntries"],
            json!([])
        );
        assert_eq!(run("AddLogin", Value::Null)["error"]["code"], -32601);
    }
}
