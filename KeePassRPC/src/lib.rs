mod extras;
mod protocol;
mod rpc;
mod server;
mod write;

pub use basekeepass::Login;
use basekeepass::{LoginRequest, Plugin, PluginDescriptor};
pub use rpc::Request;
pub use server::Server;

basekeepass::export_plugin!(DESCRIPTOR);

pub const DESCRIPTOR: PluginDescriptor = PluginDescriptor {
    name: "KeePassRPC",
    start: || {
        let server = Server::for_host()
            .map_err(|_| "無法啟用 KeePassRPC，請確認本機連接埠 12546 或 12547 可用。")?;
        Ok(Box::new(server))
    },
};

impl Plugin for Server {
    fn login_writer(&mut self) -> Option<&mut dyn basekeepass::LoginWriter> {
        Some(self)
    }

    fn status(&self) -> &str {
        if self.finished() && self.stored() {
            "永久配對連線已結束，請按「重新連線」或撤銷配對。"
        } else if self.finished() {
            "連線已結束，請按「重新配對」取得新配對碼。"
        } else if self.connected() {
            if self.port() == 12546 {
                "Kee 已連線至 12546，讀取前會逐次詢問。"
            } else {
                "Kee 已連線至 12547，讀取前會逐次詢問。"
            }
        } else if self.reconnecting() {
            if self.port() == 12546 {
                "等待已配對的 Kee 自動連回 12546。重連後請重新授權群組與寫入。"
            } else {
                "等待已配對的 Kee 自動連回 12547。重連後請重新授權群組與寫入。"
            }
        } else {
            if self.port() == 12546 {
                "請在 Kee 設定 WebSocket 連接埠 12546，於兩分鐘內配對。"
            } else {
                "請在 Kee 設定 WebSocket 連接埠 12547，於兩分鐘內配對。"
            }
        }
    }

    fn pairing_code(&self) -> Option<&str> {
        self.pairing_code()
    }

    fn poll(&mut self) -> Option<Box<dyn LoginRequest>> {
        Some(Box::new(self.next_request()?))
    }
}

impl LoginRequest for Request {
    fn search_id(&self) -> Option<&str> {
        self.search_id()
    }

    fn origin(&self) -> &str {
        self.origin()
    }

    fn expired(&self) -> bool {
        self.expired()
    }

    fn respond(self: Box<Self>, logins: Vec<Login>) {
        self.allow(logins)
    }
}
