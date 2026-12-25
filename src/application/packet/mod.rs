use crate::application::auth::AuthService;
use crate::application::chat::{ChatReply, ChatService};
use crate::application::hello::{HelloResult, HelloService};
use crate::application::media::{MediaReply, MediaService};
use crate::domain::client_outdated;
use crate::protocol::{self, DEL, GET, HI, LEAVE, LOGIN, NOTE, PUB, SET, SUB, UP};
use chrono::{DateTime, Utc};
use serde_json::{Map, Value};

#[derive(Debug, Clone)]
pub struct Outbound {
    pub msg_type: String,
    pub body: Value,
}

#[derive(Debug, Clone)]
pub struct Ctrl {
    pub id: String,
    pub chat_id: String,
    pub code: i32,
    pub ts: DateTime<Utc>,
    pub params: Option<Value>,
}

impl Ctrl {
    pub fn to_value(&self) -> Value {
        let mut m = serde_json::Map::new();
        m.insert("code".into(), Value::from(self.code));
        m.insert("ts".into(), Value::String(self.ts.to_rfc3339()));
        if !self.id.is_empty() {
            m.insert("id".into(), Value::String(self.id.clone()));
        }
        if !self.chat_id.is_empty() {
            m.insert("topic".into(), Value::String(self.chat_id.clone()));
        }
        if let Some(params) = &self.params {
            m.insert("params".into(), params.clone());
        }
        Value::Object(m)
    }
}

#[derive(Debug, Clone)]
pub struct PacketResult {
    pub ctrl: Ctrl,
    pub follow_up: Vec<Outbound>,
    pub user_id: Option<String>,
    pub me_pres_users: Vec<String>,
    pub device_token: Option<String>,
    pub device_platform: Option<String>,
    pub binary: Vec<Vec<u8>>,
}

#[derive(Debug, Clone)]
pub struct SessionCtx {
    pub user_id: String,
    pub client_build: i32,
}

#[derive(Clone)]
pub struct Dispatcher {
    hello: HelloService,
    auth: AuthService,
    chat: ChatService,
    media: MediaService,
}

impl Dispatcher {
    pub fn new(
        hello: HelloService,
        auth: AuthService,
        chat: ChatService,
        media: MediaService,
    ) -> Self {
        Self {
            hello,
            auth,
            chat,
            media,
        }
    }

    pub async fn handle_binary(&self, ctx: SessionCtx, raw: &[u8]) -> PacketResult {
        media_reply(self.media.handle_part(&ctx.user_id, raw).await)
    }

    pub async fn handle(
        &self,
        ctx: SessionCtx,
        pkt_type: &str,
        body: &Map<String, Value>,
    ) -> PacketResult {
        let id = body
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let ts = Utc::now();

        match pkt_type {
            HI => {
                let device_token = body
                    .get("dev")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                let device_platform = body
                    .get("platf")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                hello_packet(
                    self.hello.handle(&id, ctx.client_build),
                    device_token,
                    device_platform,
                )
            }
            LOGIN => {
                if client_outdated(ctx.client_build) {
                    return hello_packet(self.hello.upgrade_required(&id), None, None);
                }
                let r = self.auth.handle_login_ctx(&ctx.user_id, body).await;
                let user_id = r
                    .params
                    .as_ref()
                    .and_then(|p| p.get("user"))
                    .and_then(|v| v.as_str())
                    .filter(|_| (200..300).contains(&r.code))
                    .map(|s| s.to_string());
                PacketResult {
                    ctrl: Ctrl {
                        id: r.id,
                        chat_id: String::new(),
                        code: r.code,
                        ts: r.ts,
                        params: r.params,
                    },
                    follow_up: Vec::new(),
                    user_id,
                    me_pres_users: Vec::new(),
                    device_token: None,
                    device_platform: None,
                    binary: Vec::new(),
                }
            }
            SUB => chat_reply(self.chat.handle_sub(&ctx.user_id, body).await),
            PUB => {
                let mut body = body.clone();
                if let Some(Value::Object(content)) = body.get("content").cloned() {
                    let mut content = Value::Object(content);
                    self.media.fill_content_thumbs(&mut content).await;
                    body.insert("content".into(), content);
                }
                chat_reply(self.chat.handle_pub(&ctx.user_id, &body).await)
            }
            GET => chat_reply(self.chat.handle_get(&ctx.user_id, body).await),
            LEAVE => chat_reply(self.chat.handle_leave(&ctx.user_id, body).await),
            SET => chat_reply(self.chat.handle_set(&ctx.user_id, body).await),
            DEL => chat_reply(self.chat.handle_del(&ctx.user_id, body).await),
            NOTE => chat_reply(self.chat.handle_note(&ctx.user_id, body).await),
            UP => media_reply(self.media.handle_up(&ctx.user_id, body).await),
            _ => PacketResult {
                ctrl: Ctrl {
                    id,
                    chat_id: String::new(),
                    code: 501,
                    ts,
                    params: None,
                },
                follow_up: Vec::new(),
                user_id: None,
                me_pres_users: Vec::new(),
                device_token: None,
                device_platform: None,
                binary: Vec::new(),
            },
        }
    }
}

fn chat_reply(r: ChatReply) -> PacketResult {
    PacketResult {
        ctrl: Ctrl {
            id: r.id,
            chat_id: r.chat_id,
            code: r.code,
            ts: r.ts,
            params: r.params,
        },
        follow_up: r
            .follow_up
            .into_iter()
            .map(|m| Outbound {
                msg_type: m.msg_type,
                body: m.body,
            })
            .collect(),
        user_id: None,
        me_pres_users: r.me_pres_users,
        device_token: None,
        device_platform: None,
        binary: Vec::new(),
    }
}

fn media_reply(r: MediaReply) -> PacketResult {
    PacketResult {
        ctrl: Ctrl {
            id: r.id,
            chat_id: String::new(),
            code: r.code,
            ts: r.ts,
            params: r.params,
        },
        follow_up: Vec::new(),
        user_id: None,
        me_pres_users: Vec::new(),
        device_token: None,
        device_platform: None,
        binary: r.binary,
    }
}

fn hello_packet(
    r: HelloResult,
    device_token: Option<String>,
    device_platform: Option<String>,
) -> PacketResult {
    PacketResult {
        ctrl: Ctrl {
            id: r.id,
            chat_id: String::new(),
            code: r.code,
            ts: r.ts,
            params: Some(r.params),
        },
        follow_up: Vec::new(),
        user_id: None,
        me_pres_users: Vec::new(),
        device_token,
        device_platform,
        binary: Vec::new(),
    }
}

pub fn needs_follow_up_before_ctrl(pkt_type: &str, follow_up: &[Outbound]) -> bool {
    if pkt_type == GET && !follow_up.is_empty() {
        return true;
    }
    if pkt_type == SET {
        return follow_up.iter().any(|m| m.msg_type == protocol::META);
    }
    false
}
