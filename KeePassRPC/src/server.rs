use crate::{
    protocol::{self, Pairing},
    rpc::Request,
};
use rand::Rng;
use serde_json::Value;
use std::{
    io::{self, Read, Write},
    net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use tungstenite::{
    Error, Message, WebSocket, accept_hdr_with_config,
    handshake::server::{ErrorResponse, Request as Upgrade, Response},
    protocol::WebSocketConfig,
};
use zeroize::{Zeroize, Zeroizing};

const PRIMARY: u16 = 12546;
const FALLBACK: u16 = 12547;
const PAIR_TIME: Duration = Duration::from_secs(120);
const IDLE: Duration = Duration::from_secs(900);
const LIMIT: usize = 64 * 1024;
const CHROME: &str = "chrome-extension://mmhlniccooihdimnnjhamobppdhaolme";

#[cfg(windows)]
mod persistent;

#[derive(Default)]
struct State {
    #[cfg(windows)]
    store: std::sync::OnceLock<persistent::Store>,
    waiting: AtomicBool,
    stored: AtomicBool,
    storage_error: AtomicBool,
    reconnect: AtomicBool,
    paired: AtomicBool,
    reset: AtomicBool,
    writes: crate::write::Queue,
    stop: AtomicBool,
    interrupt: AtomicBool,
    connected: AtomicBool,
    socket: Mutex<Option<TcpStream>>,
}

impl State {
    fn may_resume(&self) -> bool {
        self.stored.load(Ordering::Acquire) || self.reconnect.load(Ordering::Acquire)
    }
}

impl basekeepass::LoginWriter for Server {
    fn set_search_index(
        &mut self,
        entries: Option<Vec<basekeepass::RpcSummary>>,
    ) -> Result<(), &'static str> {
        let extras = &self.state.writes.extras;
        let mut current = extras.search.lock().map_err(|_| "無法更新搜尋清單。")?;
        if let Some(entries) = entries {
            if !self.connected() || !self.active_grants() {
                return Err("請先連上 Kee，再啟用搜尋。");
            }
            if serde_json::to_vec(&crate::extras::summaries(&entries, false))
                .map_or(true, |data| data.len() > 300 * 1024)
            {
                return Err("搜尋清單過大，請縮小 Kee 瀏覽器根群組再試。");
            }
            *current = entries;
        } else {
            current.clear();
        }
        extras.refresh.store(true, Ordering::Release);
        Ok(())
    }

    #[cfg(windows)]
    fn bind_pairing(
        &mut self,
        scope: Option<([u8; 32], i64)>,
        remember: bool,
    ) -> Result<(), &'static str> {
        self.configure(scope, remember)
    }

    fn pairing_ui(&mut self, ui: &mut basekeepass::egui::Ui, reconnect: &mut bool) -> bool {
        let stored = self.stored();
        let finished = self.finished();
        let retry = stored
            || (!finished && self.state.paired.load(Ordering::Acquire) && self.state.may_resume());
        let mut restart = false;
        if retry && ui.button("重新連線").clicked() {
            if finished {
                restart = true;
            } else {
                self.interrupt_connection();
                ui.ctx().request_repaint();
            }
        }
        if retry && !finished && self.state.interrupt.load(Ordering::Acquire) {
            ui.label("已重新等待 Kee 連線，請確認瀏覽器中的 Kee 已啟用且連接埠相同。");
        }
        if !stored {
            #[cfg(windows)]
            if finished && self.scope.is_some() {
                ui.checkbox(
                    &mut self.remember,
                    "記住本次新增的 Kee 配對（Windows 使用者加密，限此庫）",
                );
            }
            let label = if self.connected() {
                "中斷連線並重新配對"
            } else {
                "重新配對"
            };
            if ui.push_id(label, |ui| ui.button(label).clicked()).inner {
                *reconnect = false;
                restart = true;
            }
        }
        if restart {
            let fallback = match self.port {
                PRIMARY => FALLBACK,
                FALLBACK => PRIMARY,
                _ => 0,
            };
            self.restart_error = self.restart(self.port, fallback).err();
            ui.ctx().request_repaint();
        }
        #[cfg(windows)]
        self.storage_controls(ui);
        if let Some(error) = self.restart_error {
            ui.label(error);
        }
        #[cfg(windows)]
        return self.state.store.get().is_some();
        #[cfg(not(windows))]
        false
    }

    fn reset_grants(&mut self) -> bool {
        self.state.reset.swap(false, Ordering::AcqRel)
    }

    fn allow_reconnect(&mut self, allow: bool) {
        if self.state.reconnect.swap(allow, Ordering::AcqRel) && !allow {
            self.shutdown();
        }
    }

    fn allow_groups(&mut self, allow: bool) {
        self.state
            .writes
            .extras
            .enable(allow && self.active_grants());
    }

    fn poll_groups(&mut self) -> Option<Sender<Option<basekeepass::RpcGroup>>> {
        self.state.writes.extras.take_groups()
    }

    fn poll_generator(&mut self) -> Option<basekeepass::GenerateRequest> {
        self.state.writes.extras.take_generator()
    }

    fn enable(&mut self, enabled: bool) {
        self.state.writes.enable(enabled && self.active_grants());
    }

    fn poll_write(&mut self) -> Option<basekeepass::WriteRequest> {
        self.connected().then(|| self.state.writes.take()).flatten()
    }
}

pub struct Server {
    #[cfg(windows)]
    scope: Option<([u8; 32], i64)>,
    #[cfg(windows)]
    remember: bool,
    restart_error: Option<&'static str>,
    port: u16,
    state: Arc<State>,
    code: Zeroizing<String>,
    expires: Instant,
    requests: Receiver<Request>,
    worker: Option<JoinHandle<()>>,
}

impl Server {
    pub(crate) fn reconnecting(&self) -> bool {
        self.state.paired.load(Ordering::Acquire) && !self.connected() && !self.finished()
    }

    fn active_grants(&self) -> bool {
        !self.finished() && !self.reconnecting() && !self.state.reset.load(Ordering::Acquire)
    }
    pub fn start() -> io::Result<Self> {
        let listener = Self::bind(PRIMARY, FALLBACK)?;
        Self::listen(listener)
    }

    pub(crate) fn for_host() -> io::Result<Self> {
        Self::spawn(Self::bind(PRIMARY, FALLBACK)?, cfg!(windows))
    }

    pub(crate) fn stored(&self) -> bool {
        self.state.stored.load(Ordering::Acquire)
    }

    fn restart(&mut self, primary: u16, fallback: u16) -> Result<(), &'static str> {
        self.shutdown();
        let listener = Self::bind(primary, fallback)
            .map_err(|_| "無法監聽本機連接埠 12546 或 12547，請稍後重試。")?;
        let next = Self::spawn(listener, cfg!(windows))
            .map_err(|_| "無法啟動 KeePassRPC，請稍後重試。")?;
        #[cfg(windows)]
        let mut next = next;
        #[cfg(windows)]
        next.configure(self.scope, self.remember)?;
        if self.stored() && !next.stored() {
            return Err("找不到原有的永久配對。請先撤銷，再重新配對。");
        }
        next.state.reset.store(true, Ordering::Release);
        *self = next;
        Ok(())
    }

    fn bind(primary: u16, fallback: u16) -> io::Result<TcpListener> {
        match TcpListener::bind((Ipv4Addr::LOCALHOST, primary)) {
            Err(e) if e.kind() == io::ErrorKind::AddrInUse => {
                TcpListener::bind((Ipv4Addr::LOCALHOST, fallback))
            }
            result => result,
        }
    }

    fn listen(listener: TcpListener) -> io::Result<Self> {
        Self::spawn(listener, false)
    }

    fn spawn(listener: TcpListener, waiting: bool) -> io::Result<Self> {
        let port = listener.local_addr()?.port();
        listener.set_nonblocking(true)?;
        let alphabet = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
        let mut rng = rand::rng();
        let code = Zeroizing::new(
            (0..10)
                .map(|_| alphabet[rng.random_range(0..alphabet.len())] as char)
                .collect::<String>(),
        );
        let expires = Instant::now() + PAIR_TIME;
        let state = Arc::new(State::default());
        state.waiting.store(waiting, Ordering::Release);
        let (tx, requests) = mpsc::channel();
        let worker = {
            let shared = state.clone();
            let secret = code.clone();
            thread::Builder::new().spawn(move || serve(listener, shared, secret, expires, tx))?
        };
        Ok(Self {
            #[cfg(windows)]
            scope: None,
            #[cfg(windows)]
            remember: false,
            restart_error: None,
            port,
            state,
            code,
            expires,
            requests,
            worker: Some(worker),
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn connected(&self) -> bool {
        !self.finished() && self.state.connected.load(Ordering::Acquire)
    }

    pub fn finished(&self) -> bool {
        self.worker.as_ref().is_none_or(JoinHandle::is_finished)
    }

    pub fn pairing_code(&self) -> Option<&str> {
        (!self.finished()
            && !self.state.paired.load(Ordering::Acquire)
            && Instant::now() < self.expires)
            .then_some(self.code.as_str())
    }

    pub fn next_request(&mut self) -> Option<Request> {
        if self.pairing_code().is_none() {
            self.code.zeroize();
        }
        if !self.connected() {
            return None;
        }
        self.requests.try_iter().find(|q| !q.expired())
    }
}

impl Server {
    fn shutdown(&mut self) {
        self.state.stop.store(true, Ordering::Release);
        self.interrupt_connection();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        self.code.zeroize();
        self.state.reset.store(true, Ordering::Release);
    }

    fn interrupt_connection(&self) {
        if let Ok(socket) = self.state.socket.lock() {
            self.state.interrupt.store(true, Ordering::Release);
            if let Some(socket) = socket.as_ref() {
                let _ = socket.shutdown(Shutdown::Both);
            }
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn valid_origin(origin: &str) -> bool {
    if origin == CHROME {
        return true;
    }
    let Some(id) = origin.strip_prefix("moz-extension://") else {
        return false;
    };
    id.len() == 36
        && id.bytes().enumerate().all(|(i, ch)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                ch == b'-'
            } else {
                ch.is_ascii_hexdigit()
            }
        })
}

#[allow(clippy::result_large_err)]
fn verify(
    addr: SocketAddr,
    request: &Upgrade,
    response: Response,
) -> Result<Response, ErrorResponse> {
    let headers = request.headers();
    if request
        .uri()
        .path_and_query()
        .is_some_and(|p| p.as_str() == "/")
        && headers.get_all("host").iter().count() == 1
        && headers.get("host").is_some_and(|v| v == &addr.to_string())
        && headers.get_all("origin").iter().count() == 1
        && headers
            .get("origin")
            .and_then(|v| v.to_str().ok())
            .is_some_and(valid_origin)
    {
        Ok(response)
    } else {
        let mut error = ErrorResponse::new(None);
        *error.status_mut() = tungstenite::http::StatusCode::FORBIDDEN;
        Err(error)
    }
}

fn upgrade(mut stream: TcpStream) -> Option<(WebSocket<TcpStream>, String)> {
    let addr = stream.local_addr().ok()?;
    stream.set_nonblocking(false).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    stream
        .set_write_timeout(Some(Duration::from_secs(2)))
        .ok()?;
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut header = [0u8; 8192];
    loop {
        let n = stream.peek(&mut header).ok()?;
        if n == 0 || Instant::now() >= deadline {
            return None;
        }
        if header[..n].windows(4).any(|s| s == b"\r\n\r\n") {
            if header[..n].starts_with(b"GET /pingAvailabilityTest HTTP/1.") {
                stream.read_exact(&mut header[..n]).ok()?;
                stream
                    .write_all(
                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    )
                    .ok()?;
                return None;
            }
            break;
        }
        if n == header.len() {
            return None;
        }
        thread::sleep(Duration::from_millis(5));
    }
    let config = WebSocketConfig::default()
        .max_frame_size(Some(LIMIT))
        .max_message_size(Some(LIMIT));
    let mut origin = String::new();
    #[allow(clippy::result_large_err)]
    let check = |req: &Upgrade, response| {
        let verified = verify(addr, req, response)?;
        origin = req.headers()["origin"]
            .to_str()
            .unwrap_or_default()
            .to_owned();
        Ok(verified)
    };
    let ws = accept_hdr_with_config(stream, check, Some(config)).ok()?;
    Some((ws, origin))
}

fn read(ws: &mut WebSocket<TcpStream>, until: Instant, state: &State) -> Option<Value> {
    read_message(ws, until, state, None)
}

fn read_message(
    ws: &mut WebSocket<TcpStream>,
    until: Instant,
    state: &State,
    session: Option<&protocol::Session>,
) -> Option<Value> {
    while !state.stop.load(Ordering::Acquire) && Instant::now() < until {
        if let Some(session) = session
            && state.writes.extras.refresh.swap(false, Ordering::AcqRel)
        {
            let signal = serde_json::json!({"jsonrpc":"2.0","method":"KPRPCListener","params":[8],"id":"search"});
            send(ws, session.encrypt(&signal)?)?;
        }
        match ws.read() {
            Ok(Message::Text(data)) if Instant::now() < until => {
                return serde_json::from_str(&data).ok();
            }
            Ok(Message::Ping(_) | Message::Pong(_)) => continue,
            Err(Error::Io(err))
                if matches!(
                    err.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                continue;
            }
            _ => break,
        }
    }
    None
}

fn send(ws: &mut WebSocket<TcpStream>, value: Value) -> Option<()> {
    let text = serde_json::to_string(&value).ok()?;
    if text.len() > 512 * 1024 {
        return None;
    }
    ws.send(Message::text(text)).ok()
}

fn serve(
    listener: TcpListener,
    state: Arc<State>,
    mut code: Zeroizing<String>,
    mut expires: Instant,
    tx: Sender<Request>,
) {
    let mut paired: Option<Paired> = None;
    while !state.stop.load(Ordering::Acquire) {
        let stored = state.stored.load(Ordering::Acquire);
        if !stored && Instant::now() >= expires {
            break;
        }
        // Host 綁定此資料庫之前不接受瀏覽器，避免誤報找不到原配對。
        if state.waiting.load(Ordering::Acquire) {
            thread::sleep(Duration::from_millis(10));
            continue;
        }
        let stream = match listener.accept() {
            Ok((stream, _)) => stream,
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(30));
                continue;
            }
            Err(_) => return,
        };
        let Ok(handle) = stream.try_clone() else {
            return;
        };
        {
            let mut socket = state.socket.lock().unwrap();
            state.interrupt.store(false, Ordering::Release);
            *socket = Some(handle);
        }
        if state.stop.load(Ordering::Acquire) {
            return;
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        if let Some((mut ws, origin)) = upgrade(stream)
            && let Some(hello) = read(
                &mut ws,
                if stored {
                    deadline
                } else {
                    expires.min(deadline)
                },
                &state,
            )
        {
            #[cfg(windows)]
            if state.stored.load(Ordering::Acquire) {
                // 每次挑戰都重讀，避免另一個程序已撤銷仍可沿用舊金鑰。
                paired = state.store.get().and_then(|store| store.load());
                if paired.is_none() {
                    state.storage_error.store(true, Ordering::Release);
                    break;
                }
            }
            if let Some(saved) = &paired {
                if !state.may_resume() {
                    break;
                }
                if saved.origin != origin || saved.resume(&mut ws, &hello, &state).is_none() {
                    if stored || state.interrupt.load(Ordering::Acquire) {
                        if stored {
                            paired = None;
                        }
                        state.socket.lock().unwrap().take();
                        continue;
                    }
                    break;
                }
            } else if hello["protocol"] == "setup" && hello["key"]["username"].is_string() {
                let _ = send(&mut ws, protocol::no_key());
                let _ = ws.close(None);
            } else {
                paired = pair(&mut ws, hello, &mut code, expires, &state, origin);
                if paired.is_none() {
                    break;
                }
                state.paired.store(true, Ordering::Release);
            }
            if let Some(saved) = &paired {
                state.connected.store(true, Ordering::Release);
                let _ = respond(&mut ws, &saved.session, &state, &tx);
                state.connected.store(false, Ordering::Release);
                if let Ok(mut search) = state.writes.extras.search.lock() {
                    search.clear();
                }
                state.writes.extras.refresh.store(false, Ordering::Release);
                state.reset.store(true, Ordering::Release);
                state.writes.enable(false);
                state.writes.extras.enable(false);
                state.writes.extras.take_generator();
                if !state.may_resume() {
                    break;
                }
                if state.stored.load(Ordering::Acquire) {
                    paired = None;
                }
                expires = Instant::now() + IDLE;
            }
        }
        state.socket.lock().unwrap().take();
    }
    state.socket.lock().unwrap().take();
}

struct Paired {
    session: protocol::Session,
    identity: Zeroizing<String>,
    origin: String,
    level: u64,
}

impl Paired {
    fn resume(&self, ws: &mut WebSocket<TcpStream>, hello: &Value, state: &State) -> Option<()> {
        let (challenge, mut message) =
            protocol::Challenge::begin(hello, &self.identity, self.level)?;
        let stored = state.stored.load(Ordering::Acquire);
        if stored {
            message["key"]["securityLevel"] = 2.into();
        }
        send(ws, message)?;
        let proof = read(ws, Instant::now() + Duration::from_secs(5), state)?;
        let mut answer = challenge.finish(&proof, &self.session)?;
        if !state.may_resume() || state.stop.load(Ordering::Acquire) {
            return None;
        }
        if stored {
            answer["key"]["securityLevel"] = 2.into();
        }
        send(ws, answer)
    }
}

fn pair(
    ws: &mut WebSocket<TcpStream>,
    hello: Value,
    code: &mut String,
    expires: Instant,
    state: &State,
    origin: String,
) -> Option<Paired> {
    let (pair, mut challenge) = Pairing::begin(&hello, code)?;
    #[cfg(windows)]
    let remember = state.store.get().is_some();
    #[cfg(not(windows))]
    let remember = false;
    let level = hello["srp"]["securityLevel"].as_u64()?;
    if remember {
        // Kee 的等級 3 不保存用戶端金鑰，不可逕自降級。
        if level != 2 {
            state.storage_error.store(true, Ordering::Release);
            return None;
        }
        challenge["srp"]["securityLevel"] = 2.into();
    }
    code.zeroize();
    send(ws, challenge)?;
    let proof = read(ws, expires, state)?;
    let (session, mut answer) = pair.finish(&proof)?;
    if proof["srp"]["securityLevel"] != level
        || Instant::now() >= expires
        || state.stop.load(Ordering::Acquire)
    {
        return None;
    }
    let saved = Paired {
        session,
        origin,
        identity: Zeroizing::new(hello["srp"]["I"].as_str()?.to_owned()),
        level,
    };
    if remember {
        answer["srp"]["securityLevel"] = 2.into();
        #[cfg(windows)]
        if state.store.get()?.save(&saved).is_err() {
            state.storage_error.store(true, Ordering::Release);
            return None;
        }
        state.stored.store(true, Ordering::Release);
    }
    send(ws, answer)?;
    Some(saved)
}

fn respond(
    ws: &mut WebSocket<TcpStream>,
    session: &protocol::Session,
    state: &State,
    requests: &Sender<Request>,
) -> Option<()> {
    loop {
        let envelope = read_message(ws, Instant::now() + IDLE, state, Some(session))?;
        let call = session.decrypt(&envelope)?;
        let mut response = state.writes.respond(call, requests, &state.interrupt)?;
        if state.interrupt.load(Ordering::Acquire) {
            return None;
        }
        let encrypted = session.encrypt(&response);
        crate::write::wipe(&mut response);
        send(ws, encrypted?)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use basekeepass::{LoginWriter, Plugin};
    use serde_json::json;

    pub(super) fn wait_for(mut done: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(3);
        while !done() {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn connect(server: &Server) -> WebSocket<TcpStream> {
        connect_from(server, CHROME)
    }

    fn connect_from(server: &Server, origin: &str) -> WebSocket<TcpStream> {
        use tungstenite::client::IntoClientRequest;
        let addr = (Ipv4Addr::LOCALHOST, server.port());
        let mut req = format!("ws://127.0.0.1:{}/", addr.1)
            .into_client_request()
            .unwrap();
        req.headers_mut().insert("origin", origin.parse().unwrap());
        let stream = TcpStream::connect(addr).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        tungstenite::client(req, stream).unwrap().0
    }

    fn recv(ws: &mut WebSocket<TcpStream>) -> Value {
        serde_json::from_str(ws.read().unwrap().to_text().unwrap()).unwrap()
    }

    pub(super) fn click(server: &mut Server, label: &str, reconnect: &mut bool) {
        use basekeepass::egui::{Context, Event, Modifiers, PointerButton, RawInput, Shape};
        let ctx = Context::default();
        let mut render = |events| {
            let mut output = ctx.run_ui(
                RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    server.pairing_ui(ui, reconnect);
                },
            );
            output.textures_delta.clear();
            output
        };
        let pos = render(vec![])
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text() == label => {
                    Some(t.visual_bounding_rect().center())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("未顯示 {label}"));
        let button = |pressed| Event::PointerButton {
            pos,
            pressed,
            button: PointerButton::Primary,
            modifiers: Modifiers::NONE,
        };
        let _ = render(vec![Event::PointerMoved(pos), button(true)]);
        let _ = render(vec![button(false)]);
    }

    fn attempt(server: &Server, code: &str) -> (WebSocket<TcpStream>, protocol::Session) {
        let mut ws = connect(server);
        send(&mut ws, protocol::tests::identify()).unwrap();
        let (proof, session) = protocol::tests::client_proof(&recv(&mut ws), code);
        send(&mut ws, proof).unwrap();
        (ws, session)
    }

    #[test]
    fn firefox_old_key_then_pair_and_reconnect() {
        use sha2::{Digest, Sha256};
        const FIREFOX: &str = "moz-extension://00000000-1234-1234-1234-123456789abc";
        let mut server = Server::listen(Server::bind(0, 0).unwrap()).unwrap();
        let mut reconnect = true;
        server.allow_reconnect(true);
        let code = server.pairing_code().unwrap().to_owned();
        let hello = json!({"protocol":"setup","srp":null,"key":{"username":"test-client","securityLevel":2},
            "features":protocol::tests::identify()["features"]});
        let mut old = connect_from(&server, FIREFOX);
        send(&mut old, hello.clone()).unwrap();
        assert_eq!(recv(&mut old)["error"]["code"], "AUTH_FAILED");
        assert!(matches!(old.read(), Ok(Message::Close(_))));
        assert_eq!(server.pairing_code(), Some(code.as_str()));

        let mut ws = connect_from(&server, FIREFOX);
        send(&mut ws, protocol::tests::identify()).unwrap();
        let (proof, session) = protocol::tests::client_proof(&recv(&mut ws), &code);
        send(&mut ws, proof).unwrap();
        assert_eq!(recv(&mut ws)["srp"]["stage"], "proofToClient");
        wait_for(|| server.connected());
        server.allow_groups(true);
        let generate = json!({"id":1,"method":"GeneratePassword","params":["baseKeepass 24","https://example.org/"]});
        send(&mut ws, session.encrypt(&generate).unwrap()).unwrap();
        let mut pending = None;
        wait_for(|| {
            pending = server.poll_generator();
            pending.is_some()
        });
        click(&mut server, "重新連線", &mut reconnect);
        wait_for(|| server.reconnecting() && !server.state.writes.extras.sharing());
        assert!(pending.unwrap().reply.send(true).is_err() && ws.read().is_err());
        assert!(reconnect && server.reset_grants() && !server.state.writes.extras.sharing());
        click(&mut server, "重新連線", &mut reconnect);
        assert!(server.pairing_code().is_none());
        let mut ws = connect_from(&server, FIREFOX);
        send(&mut ws, hello).unwrap();
        let challenge = recv(&mut ws);
        let sc = challenge["key"]["sc"].as_str().unwrap();
        let cc = "ab".repeat(32);
        let key = format!("{:x}", crypto_bigint::U256::from_be_slice(&session.0));
        let digest = |prefix| {
            format!(
                "{:x}",
                crypto_bigint::U256::from_be_slice(&Sha256::digest(format!(
                    "{prefix}{key}{sc}{cc}"
                )))
            )
        };
        send(
            &mut ws,
            json!({"protocol":"setup","key":{"cc":cc,"cr":digest(1),"securityLevel":2}}),
        )
        .unwrap();
        assert_eq!(recv(&mut ws)["key"]["sr"], digest(0));
        let query = json!({"jsonrpc":"2.0","method":"GetAllDatabases","params":null,"id":2});
        send(&mut ws, session.encrypt(&query).unwrap()).unwrap();
        let reply = session.decrypt(&recv(&mut ws)).unwrap();
        assert_eq!(reply["result"][0]["active"], true);
        assert_eq!(reply["result"][0]["root"]["childGroups"], json!([]));
    }

    #[test]
    fn kee_search_refreshes_in_place_and_only_resolves_shared_ids() {
        let mut server = Server::listen(Server::bind(0, 0).unwrap()).unwrap();
        let (mut ws, session) = attempt(&server, server.pairing_code().unwrap());
        assert_eq!(recv(&mut ws)["srp"]["stage"], "proofToClient");
        wait_for(|| server.connected());
        let call = |ws: &mut WebSocket<TcpStream>, method: &str, params: Value| {
            send(
                ws,
                session
                    .encrypt(&json!({"id":4,"method":method,"params":params}))
                    .unwrap(),
            )
            .unwrap();
        };
        let receive = |ws: &mut WebSocket<TcpStream>| session.decrypt(&recv(ws)).unwrap();
        let id = "0123456789abcdef0123456789abcdef";
        let params = json!([
            [],
            null,
            null,
            "LSTnoForms",
            false,
            id,
            crate::rpc::DATABASE,
            null,
            null
        ]);
        call(&mut ws, "FindLogins", params.clone());
        assert_eq!(receive(&mut ws)["result"], json!([]));
        server
            .set_search_index(Some(vec![basekeepass::RpcSummary {
                id: id.into(),
                title: "測試".into(),
                origin: "https://example.org".into(),
            }]))
            .unwrap();
        assert_eq!(receive(&mut ws)["method"], "KPRPCListener");
        call(&mut ws, "GetAllDatabases", json!([false]));
        let db = receive(&mut ws);
        let list = &db["result"][0]["root"]["childLightEntries"];
        assert_eq!(
            list[0],
            json!({"title":"測試","uniqueID":id,"uRLs":["https://example.org"],"iconImageData":"","usernameValue":"","usernameName":""})
        );
        let mut unknown = params.clone();
        unknown[5] = json!("ffffffffffffffffffffffffffffffff");
        call(&mut ws, "FindLogins", unknown);
        assert_eq!(receive(&mut ws)["result"], json!([]));
        for allow in [false, true] {
            call(&mut ws, "FindLogins", params.clone());
            let mut request = None;
            wait_for(|| {
                request = server.next_request();
                request.is_some()
            });
            let request = request.unwrap();
            assert_eq!(request.search_id(), Some(id));
            assert_eq!(request.origin(), "https://example.org");
            if allow {
                request.allow(vec![crate::Login {
                    id: id.into(),
                    url: "https://example.org/login".into(),
                    title: "測試".into(),
                    username: "sample".into(),
                    password: "dummy".into(),
                }]);
            } else {
                request.deny();
            }
            assert_eq!(
                receive(&mut ws)["result"].as_array().unwrap().len(),
                usize::from(allow)
            );
        }
        server.set_search_index(None).unwrap();
        assert_eq!(receive(&mut ws)["method"], "KPRPCListener");
        call(&mut ws, "FindLogins", params);
        assert_eq!(receive(&mut ws)["result"], json!([]));
    }

    #[test]
    fn explicit_re_pair_closes_live_connection_and_discards_grants() {
        let mut server = Server::listen(Server::bind(0, 0).unwrap()).unwrap();
        let old = server.pairing_code().unwrap().to_owned();
        let (mut ws, _) = attempt(&server, &old);
        assert_eq!(recv(&mut ws)["srp"]["stage"], "proofToClient");
        wait_for(|| server.connected());
        server.allow_reconnect(true);
        server.allow_groups(true);
        server.enable(true);
        let mut reconnect = true;
        click(&mut server, "中斷連線並重新配對", &mut reconnect);
        assert!(ws.read().is_err() && !server.connected());
        assert!(!reconnect && !server.state.may_resume() && server.reset_grants());
        assert!(!server.state.writes.extras.sharing());
        let code = server.pairing_code().unwrap();
        assert!(code != old);
        let (mut new_ws, _) = attempt(&server, code);
        assert_eq!(recv(&mut new_ws)["srp"]["stage"], "proofToClient");
    }

    #[test]
    fn re_pair_after_disconnect_failed_attempt_and_busy_ports() {
        let mut server = Server::listen(Server::bind(0, 0).unwrap()).unwrap();
        let old = server.pairing_code().unwrap().to_owned();
        server.allow_reconnect(true);
        server.enable(true);
        server.allow_groups(true);
        let (mut ws, _) = attempt(&server, &old);
        assert_eq!(recv(&mut ws)["srp"]["stage"], "proofToClient");
        wait_for(|| server.connected());
        assert!(server.state.writes.extras.sharing());
        drop(ws);
        wait_for(|| server.reconnecting());
        let mut reconnect = true;
        click(&mut server, "重新配對", &mut reconnect);
        assert!(!reconnect && !server.state.may_resume() && server.reset_grants());
        assert!(server.pairing_code().is_some_and(|code| code != old));
        let (mut ws, _) = attempt(&server, &old);
        assert!(ws.read().is_err());
        wait_for(|| server.finished());
        assert!(server.pairing_code().is_none());
        assert!(server.status().contains("重新配對"));
        let busy = Server::bind(0, 0).unwrap();
        let port = busy.local_addr().unwrap().port();
        assert!(server.restart(port, port).is_err());
        assert!(server.finished() && server.code.is_empty());
        click(&mut server, "重新配對", &mut reconnect);
        let (mut ws, session) = attempt(&server, server.pairing_code().unwrap());
        assert_eq!(recv(&mut ws)["srp"]["stage"], "proofToClient");
        assert!(server.reset_grants() && !server.state.writes.extras.sharing());
        let add = json!({"id":1,"method":"AddLogin","params":[
            {"uRLs":["https://example.org"],"formFieldList":[{"type":"FFTpassword","value":"test"}]},
            null, null]});
        send(&mut ws, session.encrypt(&add).unwrap()).unwrap();
        assert_eq!(
            session.decrypt(&recv(&mut ws)).unwrap()["error"]["code"],
            -32601
        );
        drop(ws);
        wait_for(|| server.finished());
        click(&mut server, "重新配對", &mut reconnect);
        assert!(server.pairing_code().is_some());
    }

    #[test]
    fn resume_on_loopback_and_encrypted_rpc_then_revoke() {
        use sha2::{Digest, Sha256};
        use tungstenite::client::IntoClientRequest;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let state = Arc::new(State::default());
        state.paired.store(true, Ordering::Release);
        let (tx, requests) = mpsc::channel();
        let worker = {
            let state = state.clone();
            thread::spawn(move || {
                let (stream, _) = listener.accept().unwrap();
                *state.socket.lock().unwrap() = Some(stream.try_clone().unwrap());
                let (mut ws, origin) = upgrade(stream).unwrap();
                let saved = Paired {
                    session: protocol::Session::fixture(),
                    identity: Zeroizing::new("demo".into()),
                    origin: CHROME.into(),
                    level: 2,
                };
                assert_eq!(origin, saved.origin);
                let hello = read(&mut ws, Instant::now() + Duration::from_secs(4), &state).unwrap();
                saved.resume(&mut ws, &hello, &state).unwrap();
                state.connected.store(true, Ordering::Release);
                respond(&mut ws, &saved.session, &state, &tx);
            })
        };
        let mut server = Server {
            #[cfg(windows)]
            scope: None,
            #[cfg(windows)]
            remember: false,
            restart_error: None,
            port: addr.port(),
            state,
            code: Zeroizing::new(String::new()),
            expires: Instant::now() + PAIR_TIME,
            requests,
            worker: Some(worker),
        };
        assert!(server.pairing_code().is_none());
        server.allow_reconnect(true);
        let mut req = format!("ws://{addr}/").into_client_request().unwrap();
        req.headers_mut().insert("origin", CHROME.parse().unwrap());
        let stream = TcpStream::connect(addr).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(4)))
            .unwrap();
        let (mut ws, _) = tungstenite::client(req, stream).unwrap();
        send(&mut ws,json!({"protocol":"setup","key":{"username":"demo","securityLevel":2},
            "features":["KPRPC_FEATURE_VERSION_1_6","KPRPC_FEATURE_WARN_USER_WHEN_FEATURE_MISSING"]})).unwrap();
        let msg = recv(&mut ws);
        let sc = msg["key"]["sc"].as_str().unwrap();
        let cc = "d3".repeat(32);
        let input = format!("1{}{}{}", "07".repeat(32), sc, cc);
        let cr: String = Sha256::digest(input)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        send(
            &mut ws,
            json!({"protocol":"setup","key":{"cc":cc,"cr":cr,"securityLevel":2}}),
        )
        .unwrap();
        assert!(recv(&mut ws)["key"]["sr"].is_string());
        let session = protocol::Session::fixture();
        send(
            &mut ws,
            session
                .encrypt(&json!({"id":17,"method":"GetPasswordProfiles","params":null}))
                .unwrap(),
        )
        .unwrap();
        let profiles = session.decrypt(&recv(&mut ws)).unwrap();
        assert_eq!(profiles["result"], json!(["baseKeepass 24"]));
        for method in ["GetAllDatabases", "AllDatabasesAndIcons"] {
            let query = json!({"id":55,"method":method,"params":[false]});
            let root = |mut reply: Value| {
                if method == "GetAllDatabases" {
                    reply["result"][0]["root"].take()
                } else {
                    reply["result"][0]["database"]["root"].take()
                }
            };
            send(&mut ws, session.encrypt(&query).unwrap()).unwrap();
            let private = root(session.decrypt(&recv(&mut ws)).unwrap());
            assert_eq!(private["childGroups"], json!([]));
            server.allow_groups(true);
            send(&mut ws, session.encrypt(&query).unwrap()).unwrap();
            let deadline = Instant::now() + Duration::from_secs(3);
            let reply = loop {
                if let Some(tx) = server.poll_groups() {
                    break tx;
                }
                assert!(Instant::now() < deadline);
                thread::sleep(Duration::from_millis(5));
            };
            assert!(
                reply
                    .send(Some(basekeepass::RpcGroup {
                        uuid: "f".repeat(32),
                        title: "測試".into(),
                        children: vec![basekeepass::RpcGroup {
                            uuid: "a".repeat(32),
                            title: "子群組".into(),
                            children: vec![]
                        }],
                    }))
                    .is_ok()
            );
            let tree = root(session.decrypt(&recv(&mut ws)).unwrap());
            assert_eq!(tree["childGroups"][0]["path"], "測試/子群組");
            assert_eq!(tree["childGroups"][0]["childLightEntries"], json!([]));
            server.allow_groups(false);
        }
        let call = json!({"id":18,"method":"GeneratePassword","params":["baseKeepass 24","https://example.org/login"]});
        for allow in [false, true] {
            send(&mut ws, session.encrypt(&call).unwrap()).unwrap();
            let deadline = Instant::now() + Duration::from_secs(3);
            let request = loop {
                if let Some(q) = server.poll_generator() {
                    break q;
                }
                assert!(Instant::now() < deadline);
                thread::sleep(Duration::from_millis(5));
            };
            assert_eq!(request.origin, "https://example.org");
            request.reply.send(allow).unwrap();
            let answer = session.decrypt(&recv(&mut ws)).unwrap();
            if allow {
                assert_eq!(answer["result"].as_str().unwrap().len(), 24);
            } else {
                assert!(answer["result"].is_null());
            }
        }
        server.allow_reconnect(false);
        assert!(server.finished() && ws.read().is_err());
    }

    #[test]
    fn only_extension_origins() {
        assert!(valid_origin(CHROME));
        assert!(valid_origin(
            "moz-extension://12345678-1111-2222-aaaa-0123456789ab"
        ));
        for invalid in [
            "null",
            "https://example.org",
            "moz-extension://not-a-uuid",
            "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "chrome-extension://mmhlniccooihdimnnjhamobppdhaolme.evil",
        ] {
            assert!(!valid_origin(invalid));
        }
    }

    #[test]
    fn fallback_validates_actual_host_and_shutdown_interrupts_handshake() {
        use tungstenite::client::IntoClientRequest;
        let busy = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let primary = busy.local_addr().unwrap().port();
        let server = Server::listen(Server::bind(primary, 0).unwrap()).unwrap();
        let addr = (Ipv4Addr::LOCALHOST, server.port());
        assert_ne!(primary, server.port());
        assert!(server.pairing_code().is_some());
        let connect = |port| {
            let mut req = format!("ws://127.0.0.1:{port}/")
                .into_client_request()
                .unwrap();
            req.headers_mut().insert("origin", CHROME.parse().unwrap());
            let stream = TcpStream::connect(addr).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            tungstenite::client(req, stream).ok()
        };
        assert!(connect(primary).is_none());
        let (mut ws, _) = connect(server.port()).unwrap();
        drop(server);
        let error = ws.read().unwrap_err();
        if let Error::Io(err) = error {
            assert!(!matches!(
                err.kind(),
                io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
            ));
        }
    }

    #[test]
    fn expired_handshake_does_not_accept_input() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let client = TcpStream::connect(addr).unwrap();
        let (stream, _) = listener.accept().unwrap();
        let mut ws = WebSocket::from_raw_socket(stream, tungstenite::protocol::Role::Server, None);
        let state = State::default();
        assert!(read(&mut ws, Instant::now(), &state).is_none());
        drop(client);
    }

    #[test]
    fn ping_and_untrusted_upgrade() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = thread::spawn(move || {
            for _ in 0..2 {
                assert!(upgrade(listener.accept().unwrap().0).is_none());
            }
        });
        let mut stream = TcpStream::connect(addr).unwrap();
        stream
            .write_all(b"GET /pingAvailabilityTest HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
            .unwrap();
        let mut reply = String::new();
        stream.read_to_string(&mut reply).unwrap();
        assert!(reply.starts_with("HTTP/1.1 404"));
        assert!(
            tungstenite::client(format!("ws://{addr}/"), TcpStream::connect(addr).unwrap())
                .is_err()
        );
        handle.join().unwrap();
    }
}
