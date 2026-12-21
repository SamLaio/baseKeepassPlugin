use crate::rpc::{self, APPROVAL, DATABASE, ROOT, Request, optional, site};
use basekeepass::{Login, WriteRequest, WriteStatus};
use serde_json::{Value, json};
use std::{
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Sender},
    },
    time::{Duration, Instant},
};
use zeroize::Zeroize;

pub(crate) fn wipe(value: &mut Value) {
    match value {
        Value::String(value) => value.zeroize(),
        Value::Array(items) => items.iter_mut().for_each(wipe),
        Value::Object(map) => map.values_mut().for_each(wipe),
        _ => {}
    }
}

fn only(value: &Value, keys: &[&str]) -> bool {
    value
        .as_object()
        .is_some_and(|obj| obj.keys().all(|k| keys.contains(&k.as_str())))
}

// 僅接受官方用戶端預設欄位或單一表單的 DOM 提示。提示不會執行或保存。
fn simple_matchers(value: &Value, role: &str) -> bool {
    let Some(matchers) = value.as_array() else {
        return value.is_null();
    };
    let [matcher] = matchers.as_slice() else {
        return matchers.is_empty();
    };
    if only(matcher, &["matcherType"]) {
        return matcher["matcherType"] == role;
    }
    let hints = &matcher["customMatcher"];
    only(matcher, &["customMatcher"])
        && only(
            hints,
            &[
                "ids",
                "names",
                "types",
                "labels",
                "autocompleteValues",
                "queries",
            ],
        )
        && hints.as_object().is_some_and(|map| {
            map.iter().all(|(key, values)| {
                values.as_array().is_some_and(|items| {
                    (if matches!(key.as_str(), "labels" | "autocompleteValues") {
                        items.len() <= 16
                    } else {
                        items.len() <= 1
                    }) && items.iter().all(|s| s.as_str().is_some_and(safe_text))
                })
            })
        })
}

fn credentials(fields: &Value, legacy: bool) -> Option<(&str, &str)> {
    let mut user = None;
    let mut secret = None;
    for field in fields.as_array()? {
        let kind = field["type"].as_str()?;
        let is_user = if legacy {
            if !only(
                field,
                &["type", "value", "id", "name", "displayName", "page"],
            ) || !(field["page"].is_null() || matches!(field["page"].as_i64(), Some(-1 | 1)))
                || !["id", "name", "displayName"]
                    .iter()
                    .all(|key| optional(&field[*key]).is_some_and(safe_text))
            {
                return None;
            }
            match kind {
                "FFTusername" => true,
                "FFTpassword" => false,
                _ => return None,
            }
        } else {
            if !only(
                field,
                &[
                    "type",
                    "value",
                    "name",
                    "valuePath",
                    "page",
                    "uuid",
                    "matcherConfigs",
                ],
            ) || !optional(&field["name"])?.is_empty()
                || !(field["page"].is_null() || field["page"] == 1)
                || !safe_text(optional(&field["uuid"])?)
            {
                return None;
            }
            let (is_user, role) = match (kind, field["valuePath"].as_str()?) {
                ("Text", "UserName") => (true, "UsernameDefaultHeuristic"),
                ("Password", "Password") => (false, "PasswordDefaultHeuristic"),
                _ => return None,
            };
            if !simple_matchers(&field["matcherConfigs"], role) {
                return None;
            }
            is_user
        };
        let value = field["value"].as_str()?;
        if is_user {
            if user.replace(value).is_some() || !safe_text(value) {
                return None;
            }
        } else if secret.replace(value).is_some()
            || value.is_empty()
            || value.len() > 8192
            || value
                .chars()
                .any(|c| c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}'))
        {
            return None;
        }
    }
    Some((user.unwrap_or_default(), secret?))
}

fn parse(params: &Value, legacy: bool, update: bool) -> Option<Login> {
    let (dto, id, database) = match params.as_array()?.as_slice() {
        [dto, group, database] if !update && matches!(optional(group)?, "" | ROOT) => {
            (dto, "", database)
        }
        [dto, uuid, mode, database] if update && matches!(mode.as_u64(), Some(2 | 5)) => {
            let uuid = uuid.as_str()?;
            if uuid.len() != 32 || !uuid.bytes().all(|c| c.is_ascii_hexdigit()) {
                return None;
            }
            (dto, uuid, database)
        }
        _ => return None,
    };
    if !matches!(optional(database)?, "" | DATABASE) {
        return None;
    }
    let (urls, fields) = if legacy {
        if !only(
            dto,
            &[
                "title",
                "uRLs",
                "hTTPRealm",
                "iconImageData",
                "alwaysAutoFill",
                "alwaysAutoSubmit",
                "neverAutoFill",
                "neverAutoSubmit",
                "formFieldList",
            ],
        ) || !optional(&dto["hTTPRealm"])?.is_empty()
            || !["alwaysAutoFill", "alwaysAutoSubmit", "neverAutoFill"]
                .iter()
                .all(|key| dto[*key].is_null() || dto[*key] == false)
            || !(dto["neverAutoSubmit"].is_null() || dto["neverAutoSubmit"].is_boolean())
            || optional(&dto["iconImageData"]).is_none()
        {
            return None;
        }
        (&dto["uRLs"], &dto["formFieldList"])
    } else {
        if !only(
            dto,
            &[
                "title",
                "urls",
                "realm",
                "icon",
                "fields",
                "behaviour",
                "authenticationMethods",
            ],
        ) || !optional(&dto["realm"])?.is_empty()
            || !matches!(
                optional(&dto["behaviour"])?,
                "" | "Default" | "NeverAutoSubmit"
            )
            || !(dto["authenticationMethods"].is_null()
                || dto["authenticationMethods"] == json!(["password"]))
            || !(dto["icon"].is_null() || only(&dto["icon"], &["index", "refId", "base64"]))
        {
            return None;
        }
        (&dto["urls"], &dto["fields"])
    };
    let [url] = urls.as_array()?.as_slice() else {
        return None;
    };
    let url = url.as_str()?;
    let host = site(url)?;
    if url.len() > 4096 || host.fragment().is_some() || host.query().is_some() {
        return None;
    }
    let title = optional(&dto["title"])?;
    if !safe_text(title) {
        return None;
    }
    let (username, password) = credentials(fields, legacy)?;
    Some(Login {
        id: id.into(),
        url: url.into(),
        title: if title.trim().is_empty() {
            host.origin().ascii_serialization()
        } else {
            title.into()
        },
        username: username.into(),
        password: password.into(),
    })
}

#[derive(Default)]
pub(crate) struct Queue {
    pub extras: crate::extras::Extras,
    enabled: AtomicBool,
    request: Mutex<Option<WriteRequest>>,
}

impl Queue {
    pub fn enable(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::Release);
        if !enabled {
            self.take();
        }
    }

    pub fn take(&self) -> Option<WriteRequest> {
        self.request.lock().ok()?.take()
    }

    fn ask(&self, login: Login, group: Option<String>, stop: &AtomicBool) -> Option<Login> {
        let (reply, response) = mpsc::channel();
        let mut deadline = Instant::now() + APPROVAL;
        {
            let mut pending = self.request.lock().ok()?;
            if !self.enabled.load(Ordering::Acquire) {
                return None;
            }
            *pending = Some(WriteRequest {
                group,
                login,
                deadline,
                reply,
            });
        }
        let mut approved = false;
        while !stop.load(Ordering::Acquire) && Instant::now() < deadline {
            match response.recv_timeout(Duration::from_millis(35)) {
                Ok(WriteStatus::Approved) if !approved => {
                    approved = true;
                    // 核准期限與 WebDAV 寫回期限分開，避免先送出成功回覆。
                    deadline = Instant::now() + Duration::from_secs(180);
                }
                Ok(WriteStatus::Saved(login)) if approved => return Some(login),
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                _ => break,
            }
        }
        None
    }

    pub fn respond(
        &self,
        mut call: Value,
        requests: &Sender<Request>,
        stop: &AtomicBool,
    ) -> Option<Value> {
        let (legacy, update) = match call["method"].as_str()? {
            "AddLogin" => (true, false),
            "UpdateLogin" => (true, true),
            "AddEntry" => (false, false),
            "UpdateEntry" => (false, true),
            _ => return self.extras.respond(call, requests, stop),
        };
        let id = call["id"].as_u64();
        let group = (!update && self.extras.sharing())
            .then(|| {
                let id = call["params"][1].as_str()?;
                if id == ROOT || id.len() != 32 || !id.bytes().all(|c| c.is_ascii_hexdigit()) {
                    return None;
                }
                let group = id.to_owned();
                call["params"][1] = Value::Null;
                Some(group)
            })
            .flatten();
        let login = self
            .enabled
            .load(Ordering::Acquire)
            .then(|| parse(&call["params"], legacy, update))
            .flatten();
        wipe(&mut call);
        let id = id?;
        let Some(login) = login else {
            return Some(
                json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"不支援此操作。"}}),
            );
        };
        let result = self
            .ask(login, group, stop)
            .map(|login| rpc::entry(&login, legacy));
        Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
    }
}

fn safe_text(text: &str) -> bool {
    text.len() <= 1024 && !text.chars().any(|c| c.is_control() ||
        matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{fffe}' | '\u{ffff}'))
}

#[cfg(test)]
mod tests {
    use super::*;
    const UUID: &str = "123456789012345678901234567890ab";

    fn sample(legacy: bool) -> Value {
        if legacy {
            json!({"title":"測試","uRLs":["https://example.org/login"],"hTTPRealm":"",
                "formFieldList":[{"type":"FFTusername","value":"sample","page":-1},
                    {"type":"FFTpassword","value":"fiction","page":-1}]})
        } else {
            json!({"title":"測試","urls":["https://example.org/login"],"realm":"",
                "authenticationMethods":["password"],"behaviour":"Default","fields":[
                    {"type":"Text","valuePath":"UserName","value":"sample","page":1,
                        "matcherConfigs":[{"customMatcher":{"names":["account"],"types":["text"]}}]},
                    {"type":"Password","valuePath":"Password","value":"fiction","page":1,
                        "matcherConfigs":[{"matcherType":"PasswordDefaultHeuristic"}]}]})
        }
    }

    #[test]
    fn selected_group_requires_sharing_and_preserves_uuid() {
        let queue = Queue::default();
        queue.enable(true);
        let (tx, _) = mpsc::channel();
        let stop = AtomicBool::new(false);
        let run = || {
            queue
                .respond(
                    json!({"id":4,"method":"AddEntry","params":[sample(false),UUID,DATABASE]}),
                    &tx,
                    &stop,
                )
                .unwrap()
        };
        assert_eq!(run()["error"]["code"], -32601);
        queue.extras.enable(true);
        std::thread::scope(|scope| {
            let task = scope.spawn(run);
            let deadline = Instant::now() + Duration::from_secs(3);
            let request = loop {
                if let Some(request) = queue.take() {
                    break request;
                }
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(5));
            };
            assert_eq!(request.group.as_deref(), Some(UUID));
            drop(request);
            assert!(task.join().unwrap()["result"].is_null());
        });
    }

    #[test]
    fn dto2_omits_empty_username_on_password_only_forms() {
        let mut dto = sample(false);
        dto["fields"].as_array_mut().unwrap().remove(0);
        for (params, update) in [
            (json!([dto, ROOT, DATABASE]), false),
            (json!([dto, UUID, 2, DATABASE]), true),
        ] {
            let login = parse(&params, false, update).unwrap();
            assert!(login.username.is_empty());
            assert_eq!(login.password, "fiction");
        }
    }

    #[test]
    fn reject_multiple_sites_complex_forms_and_database_switches() {
        let valid = sample(false);
        let add = |dto: &Value| parse(&json!([dto, ROOT, DATABASE]), false, false);
        assert!(add(&valid).is_some());
        for urls in [
            json!(["https://example.org", "https://other.example"]),
            json!(["https://user@example.org"]),
            json!(["http://example.org"]),
            json!(["https://example.org/login?token=test"]),
        ] {
            let mut dto = valid.clone();
            dto["urls"] = urls;
            assert!(add(&dto).is_none());
        }
        let mut dto = valid.clone();
        dto["fields"][0]["matcherConfigs"][0]["actionOnMatch"] = json!("Reject");
        assert!(add(&dto).is_none());
        dto = valid.clone();
        dto["fields"][0]["valuePath"] = json!("Password");
        assert!(add(&dto).is_none());
        dto = valid.clone();
        dto["expiryTime"] = json!("");
        assert!(add(&dto).is_none());
        assert!(parse(&json!([valid, ROOT, "other"]), false, false).is_none());
        assert!(parse(&json!([valid, UUID, DATABASE]), false, false).is_none());
        assert!(parse(&json!([valid, "", 2, DATABASE]), false, true).is_none());
    }

    #[test]
    fn default_denied_and_both_dtos_wait_for_actual_storage() {
        let queue = Queue::default();
        let (tx, _) = mpsc::channel();
        let stop = AtomicBool::new(false);
        for (method, legacy, update) in [
            ("AddLogin", true, false),
            ("AddEntry", false, false),
            ("UpdateLogin", true, true),
            ("UpdateEntry", false, true),
        ] {
            let dto = sample(legacy);
            let params = if update {
                json!([dto, UUID, 2, DATABASE])
            } else {
                json!([dto, ROOT, DATABASE])
            };
            let run = |p: &Value| {
                queue
                    .respond(json!({"id":1,"method":method,"params":p}), &tx, &stop)
                    .unwrap()
            };
            assert_eq!(run(&params)["error"]["code"], -32601);
            queue.enable(true);
            assert_eq!(run(&json!([]))["error"]["code"], -32601);
            assert_eq!(run(&Value::Null)["error"]["code"], -32601);
            for allow in [false, true] {
                std::thread::scope(|scope| {
                    let handle = scope.spawn(|| run(&params));
                    let start = Instant::now();
                    let mut request = loop {
                        if let Some(req) = queue.take() {
                            break req;
                        }
                        assert!(start.elapsed() < Duration::from_secs(3));
                        std::thread::sleep(Duration::from_millis(5));
                    };
                    assert_eq!(request.login.id, if update { UUID } else { "" });
                    if allow {
                        request.reply.send(WriteStatus::Approved).unwrap();
                        assert!(!handle.is_finished());
                        request.login.id = UUID.into();
                        request
                            .reply
                            .send(WriteStatus::Saved(request.login))
                            .unwrap();
                    }
                    drop(request.reply);
                    let answer = handle.join().unwrap();
                    if allow {
                        assert_eq!(answer["result"]["uniqueID"], UUID);
                    } else {
                        assert!(answer["result"].is_null());
                    }
                });
            }
            queue.enable(false);
        }
    }
}
