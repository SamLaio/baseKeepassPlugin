use crate::rpc::{self, APPROVAL, Request};
use basekeepass::{GenerateRequest, RpcGroup};
use rand::distr::{Alphanumeric, SampleString};
use serde_json::{Value, json};
use std::{
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    time::{Duration, Instant},
};

const PROFILE: &str = "baseKeepass 24";

#[derive(Default)]
pub(crate) struct Extras {
    pub(crate) search: Mutex<Vec<basekeepass::RpcSummary>>,
    pub(crate) refresh: AtomicBool,
    sharing: AtomicBool,
    groups: Mutex<Option<Sender<Option<RpcGroup>>>>,
    generator: Mutex<Option<GenerateRequest>>,
}

fn wait<T>(response: Receiver<T>, stop: &AtomicBool, deadline: Instant) -> Option<T> {
    while !stop.load(Ordering::Acquire) && Instant::now() < deadline {
        match response.recv_timeout(Duration::from_millis(35)) {
            Ok(value) if Instant::now() < deadline => return Some(value),
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            _ => break,
        }
    }
    None
}

fn branch(group: RpcGroup, parent: &str) -> Value {
    let path = if parent.is_empty() {
        group.title.clone()
    } else {
        format!("{parent}/{}", group.title)
    };
    let children = group
        .children
        .into_iter()
        .map(|child| branch(child, &path))
        .collect::<Vec<_>>();
    json!({"title":group.title, "uniqueID":group.uuid,"path":path,
        "icon":{"index":"49"}, "iconImageData":"", "childGroups":children,
        "childLightEntries":[], "childEntries":[]})
}

pub(crate) fn summaries(items: &[basekeepass::RpcSummary], legacy: bool) -> Value {
    Value::Array(items.iter().map(|item| {
        let mut row = json!({"uniqueID":item.id, "title":item.title, "usernameValue":"", "usernameName":""});
        if legacy {
            row["uRLs"]=json!([item.origin]);
            row["iconImageData"]=json!("");
        } else {
            row["urls"]=json!([item.origin]);
            row["icon"]=json!({"index":"0"});
        }
        row
    }).collect())
}

impl Extras {
    pub fn sharing(&self) -> bool {
        self.sharing.load(Ordering::Acquire)
    }

    pub fn enable(&self, enabled: bool) {
        self.sharing.store(enabled, Ordering::Release);
        if !enabled {
            self.take_groups();
        }
    }

    pub fn take_groups(&self) -> Option<Sender<Option<RpcGroup>>> {
        self.groups.lock().ok()?.take()
    }

    pub fn take_generator(&self) -> Option<GenerateRequest> {
        self.generator.lock().ok()?.take()
    }

    fn tree(&self, stop: &AtomicBool) -> Option<Value> {
        if !self.sharing() {
            return None;
        }
        let (tx, rx) = mpsc::channel();
        *self.groups.lock().ok()? = Some(tx);
        let group = wait(rx, stop, Instant::now() + Duration::from_secs(5))??;
        let root = branch(group, "");
        if !self.sharing() || serde_json::to_vec(&root).ok()?.len() > 400 * 1024 {
            return None;
        }
        Some(root)
    }

    fn generate(&self, params: &Value, stop: &AtomicBool) -> Option<Value> {
        let [profile, url] = params.as_array()?.as_slice() else {
            return None;
        };
        if profile != PROFILE {
            return None;
        }
        let origin = rpc::site(url.as_str()?)?.origin().ascii_serialization();
        let (reply, rx) = mpsc::channel();
        let deadline = Instant::now() + APPROVAL;
        *self.generator.lock().ok()? = Some(GenerateRequest {
            origin,
            deadline,
            reply,
        });
        wait(rx, stop, deadline)?
            .then(|| Value::String(Alphanumeric.sample_string(&mut rand::rng(), 24)))
    }

    pub fn respond(
        &self,
        call: Value,
        requests: &Sender<Request>,
        stop: &AtomicBool,
    ) -> Option<Value> {
        let id = call["id"].as_u64()?;
        let result = match call["method"].as_str()? {
            "GetPasswordProfiles" => json!([PROFILE]),
            "GeneratePassword" => self.generate(&call["params"], stop).unwrap_or(Value::Null),
            "GetAllDatabases" | "AllDatabasesAndIcons" => {
                let legacy = call["method"] == "GetAllDatabases";
                let mut answer = rpc::respond(call, requests, stop)?;
                let first = &mut answer["result"][0];
                let db = if legacy {
                    first
                } else {
                    &mut first["database"]
                };
                let tree = self.tree(stop);
                let entries = summaries(&self.search.lock().ok()?, legacy);
                // 保留加密與編碼空間。超過傳輸上限時只省略選用的群組樹。
                if let Some(root) = tree
                    && serde_json::to_vec(&root).ok()?.len()
                        + serde_json::to_vec(&entries).ok()?.len()
                        <= 370 * 1024
                {
                    db["root"] = root;
                }
                db["root"]["childLightEntries"] = entries;
                return Some(answer);
            }
            _ => {
                return rpc::respond_with_index(call, requests, stop, |id| {
                    self.search
                        .lock()
                        .ok()?
                        .iter()
                        .find(|e| e.id == id)
                        .map(|e| e.origin.clone())
                });
            }
        };
        Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
    }
}
