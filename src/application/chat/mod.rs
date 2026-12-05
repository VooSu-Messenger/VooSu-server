use crate::domain::{Contact, Message, Store, User};
use crate::protocol::{acs, chatid, DATA, META};
use chrono::{DateTime, Utc};
use rand::RngCore;
use serde_json::{Map, Value};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct WireMsg {
    pub msg_type: String,
    pub body: Value,
}

#[derive(Debug, Clone)]
pub struct ChatReply {
    pub id: String,
    pub chat_id: String,
    pub code: i32,
    pub text: String,
    pub ts: DateTime<Utc>,
    pub params: Option<Value>,
    pub follow_up: Vec<WireMsg>,
}

#[derive(Clone)]
pub struct ChatService {
    store: Arc<dyn Store>,
}

impl ChatService {
    pub fn new(store: Arc<dyn Store>) -> Self {
        Self { store }
    }

    pub async fn handle_sub(&self, user_id: &str, body: &Map<String, Value>) -> ChatReply {
        let id = str_field(body, "id");
        let ts = Utc::now();
        if user_id.is_empty() {
            return fail(&id, "", ts, 401, "требуется аутентификация");
        }

        let mut chat_id = str_field(body, "topic");
        if chat_id == chatid::FND {
            return ChatReply {
                id,
                chat_id: chatid::FND.into(),
                code: 200,
                text: "ok".into(),
                ts,
                params: Some(serde_json::json!({ "acs": acs::acs_map(acs::OWNER_BITS) })),
                follow_up: Vec::new(),
            };
        }
        if chat_id.is_empty() {
            chat_id = chatid::NEW.into();
        }

        if chat_id == chatid::ME {
            let user = match self.store.user_by_id(user_id).await {
                Ok(u) => u,
                Err(e) => return fail(&id, chatid::ME, ts, 500, &e.to_string()),
            };
            let contacts = self.store.contacts(user_id).await.unwrap_or_default();
            return ChatReply {
                id: id.clone(),
                chat_id: chatid::ME.into(),
                code: 200,
                text: "ok".into(),
                ts,
                params: Some(serde_json::json!({ "acs": acs::acs_map(acs::OWNER_BITS) })),
                follow_up: vec![me_meta(&id, ts, &user, &contacts)],
            };
        }

        let resolved = if chat_id == chatid::NEW || chat_id == chatid::NEW_CHAN {
            let prefix = if chat_id == chatid::NEW_CHAN {
                chatid::CHAN
            } else {
                chatid::GRP
            };
            match new_chat_id(prefix) {
                Ok(v) => v,
                Err(e) => return fail(&id, "", ts, 500, &e),
            }
        } else {
            chat_id
        };

        if let Err(e) = self.store.ensure_chat(&resolved).await {
            return fail(&id, &resolved, ts, 500, &e.to_string());
        }
        if let Err(e) = self.store.add_subscriber(&resolved, user_id).await {
            return fail(&id, &resolved, ts, 500, &e.to_string());
        }

        if chatid::kind(&resolved) == chatid::GRP {
            if let Err(e) = self
                .store
                .add_contact(
                    user_id,
                    Contact {
                        chat_id: resolved.clone(),
                        user: String::new(),
                        acs: acs::acs_map(acs::OWNER_BITS),
                        public: serde_json::json!({ "fn": resolved }),
                        seq: 0,
                        read: 0,
                        recv: 0,
                        updated_at: ts,
                        touched_at: ts,
                    },
                )
                .await
            {
                return fail(&id, &resolved, ts, 500, &e.to_string());
            }
        }

        let mut reply = ChatReply {
            id: id.clone(),
            chat_id: resolved.clone(),
            code: 200,
            text: "ok".into(),
            ts,
            params: Some(serde_json::json!({ "acs": acs::acs_map(acs::OWNER_BITS) })),
            follow_up: Vec::new(),
        };
        if chatid::kind(&resolved) == chatid::GRP {
            reply.follow_up.push(grp_meta(&id, ts, &resolved));
        }
        reply
    }

    pub async fn handle_pub(&self, user_id: &str, body: &Map<String, Value>) -> ChatReply {
        let id = str_field(body, "id");
        let ts = Utc::now();
        if user_id.is_empty() {
            return fail(&id, "", ts, 401, "требуется аутентификация");
        }
        let chat_id = str_field(body, "topic");
        if chat_id.is_empty() {
            return fail(&id, "", ts, 400, "не указан чат");
        }
        if chat_id == chatid::ME || chat_id == chatid::FND {
            return fail(&id, &chat_id, ts, 403, "публикация запрещена");
        }

        let rec = match self.store.chat_by_id(&chat_id).await {
            Ok(Some(r)) => r,
            Ok(None) => return fail(&id, &chat_id, ts, 404, "чат не найден"),
            Err(e) => return fail(&id, &chat_id, ts, 500, &e.to_string()),
        };
        if !rec.subscribers.get(user_id).copied().unwrap_or(false) {
            return fail(&id, &chat_id, ts, 403, "нет доступа");
        }

        let content = body.get("content").cloned().unwrap_or(Value::Null);
        let (seq, msg) = match self.store.append_message(&chat_id, user_id, content).await {
            Ok(v) => v,
            Err(e) => return fail(&id, &chat_id, ts, 500, &e.to_string()),
        };

        ChatReply {
            id,
            chat_id: chat_id.clone(),
            code: 200,
            text: "ok".into(),
            ts,
            params: Some(serde_json::json!({ "seq": seq })),
            follow_up: vec![WireMsg {
                msg_type: DATA.into(),
                body: message_data_body(&msg),
            }],
        }
    }

    pub async fn handle_get(&self, user_id: &str, body: &Map<String, Value>) -> ChatReply {
        let id = str_field(body, "id");
        let ts = Utc::now();
        if user_id.is_empty() {
            return fail(&id, "", ts, 401, "требуется аутентификация");
        }
        let chat_id = str_field(body, "topic");
        if chat_id.is_empty() {
            return fail(&id, "", ts, 400, "не указан чат");
        }
        let what = str_field(body, "what");
        if !what.contains("data") {
            return fail(&id, &chat_id, ts, 501, "get what не поддерживается");
        }

        let rec = match self.store.chat_by_id(&chat_id).await {
            Ok(Some(r)) => r,
            Ok(None) => return fail(&id, &chat_id, ts, 404, "чат не найден"),
            Err(e) => return fail(&id, &chat_id, ts, 500, &e.to_string()),
        };
        if !rec.subscribers.get(user_id).copied().unwrap_or(false) {
            return fail(&id, &chat_id, ts, 403, "нет доступа");
        }

        let (since, before, limit) = parse_get_data_opts(body.get("data"));
        let msgs = self
            .store
            .query_messages(&chat_id, since, before, limit)
            .await
            .unwrap_or_default();

        let follow_up = msgs
            .iter()
            .map(|m| WireMsg {
                msg_type: DATA.into(),
                body: message_data_body(m),
            })
            .collect::<Vec<_>>();
        let count = follow_up.len();

        ChatReply {
            id,
            chat_id,
            code: 200,
            text: "ok".into(),
            ts,
            params: Some(serde_json::json!({ "what": "data", "count": count })),
            follow_up,
        }
    }

    pub async fn handle_leave(&self, user_id: &str, body: &Map<String, Value>) -> ChatReply {
        let id = str_field(body, "id");
        let ts = Utc::now();
        if user_id.is_empty() {
            return fail(&id, "", ts, 401, "требуется аутентификация");
        }
        let chat_id = str_field(body, "topic");
        if chat_id.is_empty() {
            return fail(&id, "", ts, 400, "не указан чат");
        }

        let rec = match self.store.chat_by_id(&chat_id).await {
            Ok(Some(r)) => r,
            Ok(None) => return fail(&id, &chat_id, ts, 404, "чат не найден"),
            Err(e) => return fail(&id, &chat_id, ts, 500, &e.to_string()),
        };
        if !rec.subscribers.get(user_id).copied().unwrap_or(false) {
            return fail(&id, &chat_id, ts, 403, "не подписан");
        }

        let unsub = body.get("unsub").and_then(|v| v.as_bool()).unwrap_or(false);
        if unsub {
            if let Err(e) = self.store.remove_subscriber(&chat_id, user_id).await {
                return fail(&id, &chat_id, ts, 500, &e.to_string());
            }
        }

        ChatReply {
            id,
            chat_id,
            code: 200,
            text: "ok".into(),
            ts,
            params: None,
            follow_up: Vec::new(),
        }
    }

    pub async fn handle_set(&self, user_id: &str, body: &Map<String, Value>) -> ChatReply {
        let id = str_field(body, "id");
        let ts = Utc::now();
        if user_id.is_empty() {
            return fail(&id, "", ts, 401, "требуется аутентификация");
        }
        let chat_id = str_field(body, "topic");
        if chat_id != chatid::FND {
            return fail(&id, &chat_id, ts, 501, "set для чата не поддерживается");
        }

        let query = search_query_from_set(body);
        let users = self
            .store
            .search_users(&query, 20, user_id)
            .await
            .unwrap_or_default();
        let groups = self.store.search_groups(&query, 20).await.unwrap_or_default();

        ChatReply {
            id: id.clone(),
            chat_id: chatid::FND.into(),
            code: 200,
            text: "ok".into(),
            ts,
            params: None,
            follow_up: vec![fnd_search_meta(&id, ts, &users, &groups)],
        }
    }
}

fn fail(id: &str, chat_id: &str, ts: DateTime<Utc>, code: i32, text: &str) -> ChatReply {
    ChatReply {
        id: id.into(),
        chat_id: chat_id.into(),
        code,
        text: text.into(),
        ts,
        params: None,
        follow_up: Vec::new(),
    }
}

fn str_field(body: &Map<String, Value>, key: &str) -> String {
    body.get(key)
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string()
}

fn new_chat_id(prefix: &str) -> Result<String, String> {
    let mut buf = [0u8; 6];
    rand::thread_rng().fill_bytes(&mut buf);
    Ok(format!("{prefix}{}", hex::encode(buf)))
}

fn parse_get_data_opts(raw: Option<&Value>) -> (i32, i32, i32) {
    let Some(Value::Object(opts)) = raw else {
        return (0, 0, 24);
    };
    (
        int_from_value(opts.get("since")),
        int_from_value(opts.get("before")),
        {
            let n = int_from_value(opts.get("limit"));
            if n == 0 {
                24
            } else {
                n
            }
        },
    )
}

fn int_from_value(v: Option<&Value>) -> i32 {
    match v {
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0) as i32,
        _ => 0,
    }
}

fn search_query_from_set(body: &Map<String, Value>) -> String {
    let Some(Value::Object(desc)) = body.get("desc") else {
        return String::new();
    };
    let Some(Value::Object(pubv)) = desc.get("public") else {
        return String::new();
    };
    for key in ["fn", "search", "q"] {
        if let Some(Value::String(s)) = pubv.get(key) {
            return s.trim().to_string();
        }
    }
    String::new()
}

fn message_data_body(msg: &Message) -> Value {
    serde_json::json!({
        "topic": msg.chat_id,
        "from": msg.from,
        "seq": msg.seq,
        "ts": msg.ts.to_rfc3339(),
        "content": msg.content,
    })
}

fn me_meta(id: &str, ts: DateTime<Utc>, user: &User, contacts: &[Contact]) -> WireMsg {
    let subs: Vec<Value> = contacts
        .iter()
        .map(|c| {
            serde_json::json!({
                "topic": c.chat_id,
                "updated": c.updated_at.to_rfc3339(),
                "touched": c.touched_at.to_rfc3339(),
                "acs": c.acs,
                "public": c.public,
                "seq": c.seq,
                "read": c.read,
                "recv": c.recv,
            })
        })
        .collect();

    WireMsg {
        msg_type: META.into(),
        body: serde_json::json!({
            "id": id,
            "topic": chatid::ME,
            "ts": ts.to_rfc3339(),
            "desc": {
                "created": user.created_at.to_rfc3339(),
                "updated": user.updated_at.to_rfc3339(),
                "touched": ts.to_rfc3339(),
                "acs": acs::acs_map(acs::OWNER_BITS),
                "public": user.public,
                "seq": 0,
            },
            "sub": subs,
        }),
    }
}

fn grp_meta(id: &str, ts: DateTime<Utc>, chat_id: &str) -> WireMsg {
    WireMsg {
        msg_type: META.into(),
        body: serde_json::json!({
            "id": id,
            "topic": chat_id,
            "ts": ts.to_rfc3339(),
            "desc": {
                "created": ts.to_rfc3339(),
                "updated": ts.to_rfc3339(),
                "touched": ts.to_rfc3339(),
                "acs": acs::acs_map(acs::OWNER_BITS),
                "seq": 0,
            },
        }),
    }
}

fn fnd_search_meta(
    id: &str,
    ts: DateTime<Utc>,
    users: &[User],
    groups: &[crate::domain::ChatRecord],
) -> WireMsg {
    let mut subs = Vec::new();
    for u in users {
        let public = if u.public.is_null() {
            serde_json::json!({ "fn": u.username })
        } else {
            u.public.clone()
        };
        subs.push(serde_json::json!({
            "topic": u.id,
            "updated": u.updated_at.to_rfc3339(),
            "touched": u.updated_at.to_rfc3339(),
            "public": public,
        }));
    }
    for g in groups {
        let public = if g.public.is_null() {
            serde_json::json!({ "fn": g.id })
        } else {
            g.public.clone()
        };
        subs.push(serde_json::json!({
            "topic": g.id,
            "updated": g.updated_at.to_rfc3339(),
            "touched": g.updated_at.to_rfc3339(),
            "public": public,
        }));
    }

    WireMsg {
        msg_type: META.into(),
        body: serde_json::json!({
            "id": id,
            "topic": chatid::FND,
            "ts": ts.to_rfc3339(),
            "sub": subs,
        }),
    }
}
