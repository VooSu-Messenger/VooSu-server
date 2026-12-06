use crate::domain::{Contact, Message, Store, User};
use crate::protocol::{DATA, META, PRES, acs, chatid};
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
    pub ts: DateTime<Utc>,
    pub params: Option<Value>,
    pub follow_up: Vec<WireMsg>,
    pub me_pres_users: Vec<String>,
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
            return fail(&id, "", ts, 401);
        }

        let mut chat_id = str_field(body, "topic");
        if chat_id == chatid::FND {
            return ChatReply {
                id,
                chat_id: chatid::FND.into(),
                code: 200,
                ts,
                params: Some(serde_json::json!({ "acs": acs::acs_map(acs::OWNER_BITS) })),
                follow_up: Vec::new(),
                me_pres_users: Vec::new(),
            };
        }
        if chat_id.is_empty() {
            chat_id = chatid::NEW.into();
        }

        if chat_id == chatid::ME {
            let user = match self.store.user_by_id(user_id).await {
                Ok(u) => u,
                Err(_) => return fail(&id, chatid::ME, ts, 500),
            };
            let contacts = self.store.contacts(user_id).await.unwrap_or_default();
            return ChatReply {
                id: id.clone(),
                chat_id: chatid::ME.into(),
                code: 200,
                ts,
                params: Some(serde_json::json!({ "acs": acs::acs_map(acs::OWNER_BITS) })),
                follow_up: vec![me_meta(&id, ts, &user, &contacts)],
                me_pres_users: Vec::new(),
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
                Err(_) => return fail(&id, "", ts, 500),
            }
        } else if chatid::is_user_topic(&chat_id) {
            if chat_id == user_id {
                return fail(&id, &chat_id, ts, 400);
            }
            let peer = match self.store.user_by_id(&chat_id).await {
                Ok(u) => u,
                Err(crate::domain::DomainError::UserNotFound) => {
                    return fail(&id, &chat_id, ts, 404);
                }
                Err(_) => return fail(&id, &chat_id, ts, 500),
            };
            let _ = peer;
            chatid::p2p_id(user_id, &chat_id)
        } else {
            chat_id
        };

        if self.store.ensure_chat(&resolved).await.is_err() {
            return fail(&id, &resolved, ts, 500);
        }
        if self.store.add_subscriber(&resolved, user_id).await.is_err() {
            return fail(&id, &resolved, ts, 500);
        }

        let chat = match self.store.chat_by_id(&resolved).await {
            Ok(Some(r)) => r,
            Ok(None) => return fail(&id, &resolved, ts, 404),
            Err(_) => return fail(&id, &resolved, ts, 500),
        };

        let kind = chatid::kind(&resolved);
        if kind == chatid::GRP {
            if self
                .store
                .add_contact(
                    user_id,
                    Contact {
                        chat_id: resolved.clone(),
                        user: String::new(),
                        acs_mode: acs::owner_mode(),
                        title: if chat.title.is_empty() {
                            resolved.clone()
                        } else {
                            chat.title.clone()
                        },
                        seq: chat.seq,
                        read: 0,
                        recv: 0,
                        last_message: None,
                        updated_at: ts,
                        touched_at: ts,
                    },
                )
                .await
                .is_err()
            {
                return fail(&id, &resolved, ts, 500);
            }
        } else if kind == "p2p" {
            if let Err(code) = self.ensure_p2p_contacts(user_id, &resolved, &chat, ts).await {
                return fail(&id, &resolved, ts, code);
            }
        }

        let mut reply = ChatReply {
            id: id.clone(),
            chat_id: resolved.clone(),
            code: 200,
            ts,
            params: Some(serde_json::json!({ "acs": acs::acs_map(acs::OWNER_BITS) })),
            follow_up: Vec::new(),
            me_pres_users: Vec::new(),
        };
        if kind == chatid::GRP {
            reply.follow_up.push(grp_meta(&id, ts, &chat));
        }
        reply
    }

    async fn ensure_p2p_contacts(
        &self,
        user_id: &str,
        chat_id: &str,
        chat: &crate::domain::ChatRecord,
        ts: DateTime<Utc>,
    ) -> Result<(), i32> {
        let peer_id = match p2p_peer_of(chat_id, user_id) {
            Some(p) => p,
            None => return Err(400),
        };
        if self.store.add_subscriber(chat_id, &peer_id).await.is_err() {
            return Err(500);
        }

        let me = match self.store.user_by_id(user_id).await {
            Ok(u) => u,
            Err(_) => return Err(500),
        };
        let peer = match self.store.user_by_id(&peer_id).await {
            Ok(u) => u,
            Err(crate::domain::DomainError::UserNotFound) => return Err(404),
            Err(_) => return Err(500),
        };

        let touched = if chat.seq > 0 { chat.updated_at } else { ts };
        for (owner, other) in [(&me, &peer), (&peer, &me)] {
            if self
                .store
                .add_contact(
                    &owner.id,
                    Contact {
                        chat_id: chat_id.to_string(),
                        user: other.id.clone(),
                        acs_mode: acs::owner_mode(),
                        title: user_title(other),
                        seq: chat.seq,
                        read: 0,
                        recv: 0,
                        last_message: None,
                        updated_at: ts,
                        touched_at: touched,
                    },
                )
                .await
                .is_err()
            {
                return Err(500);
            }
        }
        Ok(())
    }

    pub async fn handle_pub(&self, user_id: &str, body: &Map<String, Value>) -> ChatReply {
        let id = str_field(body, "id");
        let ts = Utc::now();
        if user_id.is_empty() {
            return fail(&id, "", ts, 401);
        }
        let chat_id = str_field(body, "topic");
        if chat_id.is_empty() {
            return fail(&id, "", ts, 400);
        }
        if chat_id == chatid::ME || chat_id == chatid::FND {
            return fail(&id, &chat_id, ts, 403);
        }

        let rec = match self.store.chat_by_id(&chat_id).await {
            Ok(Some(r)) => r,
            Ok(None) => return fail(&id, &chat_id, ts, 404),
            Err(_) => return fail(&id, &chat_id, ts, 500),
        };
        if !rec.subscribers.get(user_id).copied().unwrap_or(false) {
            return fail(&id, &chat_id, ts, 403);
        }

        let text = content_text(body.get("content"));
        let (seq, msg) = match self.store.append_message(&chat_id, user_id, &text).await {
            Ok(v) => v,
            Err(_) => return fail(&id, &chat_id, ts, 500),
        };

        let mut me_pres_users: Vec<String> = rec.subscribers.keys().cloned().collect();
        me_pres_users.sort();

        ChatReply {
            id,
            chat_id: chat_id.clone(),
            code: 200,
            ts,
            params: Some(serde_json::json!({ "seq": seq })),
            follow_up: vec![
                WireMsg {
                    msg_type: DATA.into(),
                    body: message_data_body(&msg),
                },
                WireMsg {
                    msg_type: PRES.into(),
                    body: serde_json::json!({
                        "topic": chatid::ME,
                        "src": chat_id,
                        "what": "msg",
                        "seq": seq,
                        "ts": msg.ts.to_rfc3339(),
                    }),
                },
            ],
            me_pres_users,
        }
    }

    pub async fn handle_get(&self, user_id: &str, body: &Map<String, Value>) -> ChatReply {
        let id = str_field(body, "id");
        let ts = Utc::now();
        if user_id.is_empty() {
            return fail(&id, "", ts, 401);
        }
        let chat_id = str_field(body, "topic");
        if chat_id.is_empty() {
            return fail(&id, "", ts, 400);
        }
        let what = str_field(body, "what");
        if !what.contains("data") {
            return fail(&id, &chat_id, ts, 501);
        }

        let rec = match self.store.chat_by_id(&chat_id).await {
            Ok(Some(r)) => r,
            Ok(None) => return fail(&id, &chat_id, ts, 404),
            Err(_) => return fail(&id, &chat_id, ts, 500),
        };
        if !rec.subscribers.get(user_id).copied().unwrap_or(false) {
            return fail(&id, &chat_id, ts, 403);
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
            ts,
            params: Some(serde_json::json!({ "what": "data", "count": count })),
            follow_up,
            me_pres_users: Vec::new(),
        }
    }

    pub async fn handle_leave(&self, user_id: &str, body: &Map<String, Value>) -> ChatReply {
        let id = str_field(body, "id");
        let ts = Utc::now();
        if user_id.is_empty() {
            return fail(&id, "", ts, 401);
        }
        let chat_id = str_field(body, "topic");
        if chat_id.is_empty() {
            return fail(&id, "", ts, 400);
        }

        let rec = match self.store.chat_by_id(&chat_id).await {
            Ok(Some(r)) => r,
            Ok(None) => return fail(&id, &chat_id, ts, 404),
            Err(_) => return fail(&id, &chat_id, ts, 500),
        };
        if !rec.subscribers.get(user_id).copied().unwrap_or(false) {
            return fail(&id, &chat_id, ts, 403);
        }

        let unsub = body.get("unsub").and_then(|v| v.as_bool()).unwrap_or(false);
        if unsub
            && self
                .store
                .remove_subscriber(&chat_id, user_id)
                .await
                .is_err()
        {
            return fail(&id, &chat_id, ts, 500);
        }

        ChatReply {
            id,
            chat_id,
            code: 200,
            ts,
            params: None,
            follow_up: Vec::new(),
            me_pres_users: Vec::new(),
        }
    }

    pub async fn handle_note(&self, user_id: &str, body: &Map<String, Value>) -> ChatReply {
        let id = str_field(body, "id");
        let ts = Utc::now();
        if user_id.is_empty() {
            return fail(&id, "", ts, 401);
        }
        let chat_id = str_field(body, "topic");
        if chat_id.is_empty() {
            return fail(&id, "", ts, 400);
        }
        let what = str_field(body, "what");
        if what != "read" && what != "recv" {
            return fail(&id, &chat_id, ts, 400);
        }
        let seq = body.get("seq").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
        if seq <= 0 {
            return fail(&id, &chat_id, ts, 400);
        }

        let rec = match self.store.chat_by_id(&chat_id).await {
            Ok(Some(r)) => r,
            Ok(None) => return fail(&id, &chat_id, ts, 404),
            Err(_) => return fail(&id, &chat_id, ts, 500),
        };
        if !rec.subscribers.get(user_id).copied().unwrap_or(false) {
            return fail(&id, &chat_id, ts, 403);
        }
        if seq > rec.seq {
            return fail(&id, &chat_id, ts, 400);
        }

        match self
            .store
            .update_contact_note(user_id, &chat_id, &what, seq)
            .await
        {
            Ok(()) => ChatReply {
                id,
                chat_id,
                code: 200,
                ts,
                params: None,
                follow_up: Vec::new(),
                me_pres_users: Vec::new(),
            },
            Err(_) => fail(&id, &chat_id, ts, 500),
        }
    }

    pub async fn handle_set(&self, user_id: &str, body: &Map<String, Value>) -> ChatReply {
        let id = str_field(body, "id");
        let ts = Utc::now();
        if user_id.is_empty() {
            return fail(&id, "", ts, 401);
        }
        let chat_id = str_field(body, "topic");

        if chat_id == chatid::ME {
            return self.handle_set_me(user_id, &id, ts, body).await;
        }

        if chat_id != chatid::FND {
            return fail(&id, &chat_id, ts, 501);
        }

        let query = search_query_from_set(body);
        let users = self
            .store
            .search_users(&query, 20, user_id)
            .await
            .unwrap_or_default();
        let groups = self
            .store
            .search_groups(&query, 20)
            .await
            .unwrap_or_default();

        ChatReply {
            id: id.clone(),
            chat_id: chatid::FND.into(),
            code: 200,
            ts,
            params: None,
            follow_up: vec![fnd_search_meta(&id, ts, &users, &groups)],
            me_pres_users: Vec::new(),
        }
    }

    async fn handle_set_me(
        &self,
        user_id: &str,
        id: &str,
        ts: DateTime<Utc>,
        body: &Map<String, Value>,
    ) -> ChatReply {
        let patch = desc_public_patch(body);
        if patch.first_name.is_none() && patch.username.is_none() {
            return fail(id, chatid::ME, ts, 400);
        }

        let user = if let Some(username) = patch.username.as_deref() {
            if !is_valid_username(username) {
                return fail(id, chatid::ME, ts, 400);
            }
            match self.store.update_username(user_id, username).await {
                Ok(u) => u,
                Err(crate::domain::DomainError::UserExists) => {
                    return fail(id, chatid::ME, ts, 400);
                }
                Err(crate::domain::DomainError::UserNotFound) => {
                    return fail(id, chatid::ME, ts, 404);
                }
                Err(_) => return fail(id, chatid::ME, ts, 500),
            }
        } else {
            let first_name = patch.first_name.unwrap_or_default();
            let last_name = patch.last_name.unwrap_or_default();
            if first_name.is_empty()
                || first_name.chars().count() > 64
                || last_name.chars().count() > 64
            {
                return fail(id, chatid::ME, ts, 400);
            }
            match self
                .store
                .update_user_profile(user_id, &first_name, &last_name)
                .await
            {
                Ok(u) => u,
                Err(crate::domain::DomainError::UserNotFound) => {
                    return fail(id, chatid::ME, ts, 404);
                }
                Err(_) => return fail(id, chatid::ME, ts, 500),
            }
        };

        let contacts = self.store.contacts(user_id).await.unwrap_or_default();
        ChatReply {
            id: id.to_string(),
            chat_id: chatid::ME.into(),
            code: 200,
            ts,
            params: None,
            follow_up: vec![me_meta(id, ts, &user, &contacts)],
            me_pres_users: Vec::new(),
        }
    }
}

fn fail(id: &str, chat_id: &str, ts: DateTime<Utc>, code: i32) -> ChatReply {
    ChatReply {
        id: id.into(),
        chat_id: chat_id.into(),
        code,
        ts,
        params: None,
        follow_up: Vec::new(),
        me_pres_users: Vec::new(),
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
            if n == 0 { 24 } else { n }
        },
    )
}

fn int_from_value(v: Option<&Value>) -> i32 {
    match v {
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0) as i32,
        _ => 0,
    }
}

struct MePublicPatch {
    first_name: Option<String>,
    last_name: Option<String>,
    username: Option<String>,
}

fn desc_public_patch(body: &Map<String, Value>) -> MePublicPatch {
    let mut patch = MePublicPatch {
        first_name: None,
        last_name: None,
        username: None,
    };
    let Some(Value::Object(desc)) = body.get("desc") else {
        return patch;
    };
    let Some(Value::Object(pubv)) = desc.get("public") else {
        return patch;
    };
    if let Some(Value::String(s)) = pubv.get("fn") {
        patch.first_name = Some(s.trim().to_string());
        patch.last_name = match pubv.get("ln") {
            Some(Value::String(ln)) => Some(ln.trim().to_string()),
            _ => Some(String::new()),
        };
    }
    if let Some(Value::String(s)) = pubv.get("un") {
        patch.username = Some(s.trim().to_string());
    }
    patch
}

fn is_valid_username(username: &str) -> bool {
    let len = username.chars().count();
    if !(3..=32).contains(&len) {
        return false;
    }
    username
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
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

fn content_text(raw: Option<&Value>) -> String {
    match raw {
        Some(Value::Object(map)) => map
            .get("text")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        Some(Value::String(s)) => s.clone(),
        _ => String::new(),
    }
}

fn message_data_body(msg: &Message) -> Value {
    serde_json::json!({
        "topic": msg.chat_id,
        "from": msg.from,
        "seq": msg.seq,
        "ts": msg.ts.to_rfc3339(),
        "content": { "text": msg.text },
    })
}

fn contact_public(title: &str) -> Value {
    serde_json::json!({ "fn": title, "ln": "" })
}

fn user_title(u: &User) -> String {
    let full = format!("{} {}", u.first_name.trim(), u.last_name.trim())
        .trim()
        .to_string();
    if !full.is_empty() {
        full
    } else if !u.username.is_empty() {
        u.username.clone()
    } else {
        u.id.clone()
    }
}

fn p2p_peer_of(chat_id: &str, user_id: &str) -> Option<String> {
    let rest = chat_id.strip_prefix(chatid::P2P)?;
    let (a, b) = rest.split_once('_')?;
    if a == user_id {
        Some(b.to_string())
    } else if b == user_id {
        Some(a.to_string())
    } else {
        None
    }
}

fn me_meta(id: &str, ts: DateTime<Utc>, user: &User, contacts: &[Contact]) -> WireMsg {
    let subs: Vec<Value> = contacts
        .iter()
        .map(|c| {
            let mut sub = serde_json::json!({
                "topic": c.chat_id,
                "updated": c.updated_at.to_rfc3339(),
                "touched": c.touched_at.to_rfc3339(),
                "acs": acs::acs_map_from_mode(&c.acs_mode),
                "public": contact_public(&c.title),
                "seq": c.seq,
                "read": c.read,
                "recv": c.recv,
            });
            if !c.user.is_empty() {
                sub.as_object_mut()
                    .unwrap()
                    .insert("user".into(), Value::String(c.user.clone()));
            }

            if let Some(msg) = &c.last_message {
                sub.as_object_mut().unwrap().insert(
                    "msg".into(),
                    serde_json::json!({
                        "seq": msg.seq,
                        "from": msg.from,
                        "ts": msg.ts.to_rfc3339(),
                        "content": { "text": msg.text },
                    }),
                );
            }
            sub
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
                "public": user.public_wire(),
                "seq": 0,
            },
            "sub": subs,
        }),
    }
}

fn grp_meta(id: &str, ts: DateTime<Utc>, chat: &crate::domain::ChatRecord) -> WireMsg {
    let title = if chat.title.is_empty() {
        chat.id.as_str()
    } else {
        chat.title.as_str()
    };
    WireMsg {
        msg_type: META.into(),
        body: serde_json::json!({
            "id": id,
            "topic": chat.id,
            "ts": ts.to_rfc3339(),
            "desc": {
                "created": chat.created_at.to_rfc3339(),
                "updated": chat.updated_at.to_rfc3339(),
                "touched": chat.updated_at.to_rfc3339(),
                "acs": acs::acs_map(acs::OWNER_BITS),
                "public": { "fn": title, "ln": "" },
                "seq": chat.seq,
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
        subs.push(serde_json::json!({
            "topic": u.id,
            "updated": u.updated_at.to_rfc3339(),
            "touched": u.updated_at.to_rfc3339(),
            "public": u.public_wire(),
        }));
    }
    for g in groups {
        let title = if g.title.is_empty() {
            g.id.as_str()
        } else {
            g.title.as_str()
        };
        subs.push(serde_json::json!({
            "topic": g.id,
            "updated": g.updated_at.to_rfc3339(),
            "touched": g.updated_at.to_rfc3339(),
            "public": contact_public(title),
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
