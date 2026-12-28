use crate::config::SearchConfig;
use crate::domain::{
    Dialog, GroupChat, MediaStore, Message, Store, User, content_media_refs, content_preview,
};
use crate::protocol::{DATA, INFO, META, PRES, acs, chatid};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use chrono::{DateTime, Utc};
use serde_json::{Map, Value};
use std::sync::Arc;
use std::time::Instant;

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
    search: SearchConfig,
    media: Arc<dyn MediaStore>,
    pub_rate_limit_per_minute: i64,
}

impl ChatService {
    pub fn new(
        store: Arc<dyn Store>,
        search: SearchConfig,
        media: Arc<dyn MediaStore>,
        pub_rate_limit_per_minute: i64,
    ) -> Self {
        Self {
            store,
            search,
            media,
            pub_rate_limit_per_minute,
        }
    }

    async fn check_photo(&self, file_id: &str) -> Result<(), i32> {
        match self.media.get_file(file_id).await {
            Ok(rec) if rec.mime.starts_with("image/") => Ok(()),
            Ok(_) | Err(crate::domain::DomainError::NotFound) => Err(400),
            Err(_) => Err(500),
        }
    }

    fn parse_uid(user_wire: &str) -> Option<i32> {
        chatid::parse_user(user_wire)
    }

    pub async fn handle_sub(&self, user_wire: &str, body: &Map<String, Value>) -> ChatReply {
        let id = str_field(body, "id");
        let ts = Utc::now();
        let Some(user_id) = Self::parse_uid(user_wire) else {
            return fail(&id, "", ts, 401);
        };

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
            let dialogs = self.store.dialogs(user_id).await.unwrap_or_default();
            return ChatReply {
                id: id.clone(),
                chat_id: chatid::ME.into(),
                code: 200,
                ts,
                params: Some(serde_json::json!({ "acs": acs::acs_map(acs::OWNER_BITS) })),
                follow_up: vec![me_meta(&id, ts, &user, &dialogs)],
                me_pres_users: Vec::new(),
            };
        }

        if chat_id == chatid::NEW || chat_id == chatid::NEW_CHAN {
            let name = group_name_from_set(body);
            let discoverable = group_discoverable_from_set(body).unwrap_or(false);
            let (group, conv) = match self.store.create_group(user_id, &name, discoverable).await {
                Ok(v) => v,
                Err(_) => return fail(&id, "", ts, 500),
            };
            if self
                .store
                .ensure_dialog(user_id, conv.id, None)
                .await
                .is_err()
            {
                return fail(&id, &group.wire_id(), ts, 500);
            }
            let topic = group.wire_id();
            return ChatReply {
                id: id.clone(),
                chat_id: topic.clone(),
                code: 200,
                ts,
                params: Some(
                    serde_json::json!({ "acs": acs::acs_map(chatid::acs_for_role(chatid::ROLE_OWNER)) }),
                ),
                follow_up: vec![grp_meta(&id, ts, &group, &conv)],
                me_pres_users: Vec::new(),
            };
        }

        if chatid::is_user_topic(&chat_id) {
            let Some(peer_id) = chatid::parse_user(&chat_id) else {
                return fail(&id, &chat_id, ts, 400);
            };
            if peer_id == user_id {
                return fail(&id, &chat_id, ts, 400);
            }
            if self.store.user_by_id(peer_id).await.is_err() {
                return fail(&id, &chat_id, ts, 404);
            }
            let conv = match self.store.ensure_p2p(user_id, peer_id).await {
                Ok(c) => c,
                Err(_) => return fail(&id, &chat_id, ts, 500),
            };
            if self
                .store
                .ensure_dialog(user_id, conv.id, Some(peer_id))
                .await
                .is_err()
                || self
                    .store
                    .ensure_dialog(peer_id, conv.id, Some(user_id))
                    .await
                    .is_err()
            {
                return fail(&id, &conv.topic(), ts, 500);
            }
            return ChatReply {
                id,
                chat_id: conv.topic(),
                code: 200,
                ts,
                params: Some(serde_json::json!({ "acs": acs::acs_map(acs::OWNER_BITS) })),
                follow_up: Vec::new(),
                me_pres_users: Vec::new(),
            };
        }

        let mut conv = match self.store.conversation_by_topic(&chat_id).await {
            Ok(Some(c)) => c,
            Ok(None) => return fail(&id, &chat_id, ts, 404),
            Err(_) => return fail(&id, &chat_id, ts, 500),
        };

        if !conv.members.get(&user_id).copied().unwrap_or(false) {
            if conv.kind == chatid::KIND_GROUP
                && let Some(gid) = conv.group_id
            {
                let discoverable = self.store.group_is_discoverable(gid).await.unwrap_or(false);
                if !discoverable {
                    return fail(&id, &chat_id, ts, 403);
                }
                if self
                    .store
                    .add_group_member(gid, user_id, chatid::ROLE_MEMBER)
                    .await
                    .is_err()
                {
                    return fail(&id, &chat_id, ts, 500);
                }
                conv.members.insert(user_id, true);
            } else {
                return fail(&id, &chat_id, ts, 403);
            }
        }

        let peer = if conv.kind == chatid::KIND_P2P {
            chatid::p2p_peer(&conv.topic(), user_id)
        } else {
            None
        };
        if self
            .store
            .ensure_dialog(user_id, conv.id, peer)
            .await
            .is_err()
        {
            return fail(&id, &chat_id, ts, 500);
        }

        let mut reply = ChatReply {
            id: id.clone(),
            chat_id: conv.topic(),
            code: 200,
            ts,
            params: Some(serde_json::json!({ "acs": acs::acs_map(acs::OWNER_BITS) })),
            follow_up: Vec::new(),
            me_pres_users: Vec::new(),
        };
        if conv.kind == chatid::KIND_GROUP
            && let Some(gid) = conv.group_id
        {
            let dialogs = self.store.dialogs(user_id).await.unwrap_or_default();
            if let Some(d) = dialogs.iter().find(|d| d.conversation_id == conv.id) {
                let discoverable = self.store.group_is_discoverable(gid).await.unwrap_or(false);
                let g = GroupChat {
                    id: gid,
                    creator_id: 0,
                    name: d.title.clone(),
                    discoverable,
                    photo_file_id: d.photo_file_id.clone(),
                    created_at: conv.created_at,
                    updated_at: conv.updated_at,
                };
                reply.follow_up.push(grp_meta(&id, ts, &g, &conv));
            }
        }
        reply
    }

    pub async fn handle_pub(&self, user_wire: &str, body: &Map<String, Value>) -> ChatReply {
        let id = str_field(body, "id");
        let ts = Utc::now();
        let Some(user_id) = Self::parse_uid(user_wire) else {
            return fail(&id, "", ts, 401);
        };
        let chat_id = str_field(body, "topic");
        if chat_id.is_empty() {
            return fail(&id, "", ts, 400);
        }
        if chat_id == chatid::ME || chat_id == chatid::FND {
            return fail(&id, &chat_id, ts, 403);
        }

        match self
            .store
            .pub_rate_limit_allow(user_id, self.pub_rate_limit_per_minute)
            .await
        {
            Ok(true) => {}
            Ok(false) => return fail(&id, &chat_id, ts, 429),
            Err(_) => return fail(&id, &chat_id, ts, 500),
        }

        let conv = match self.store.conversation_by_topic(&chat_id).await {
            Ok(Some(r)) => r,
            Ok(None) => return fail(&id, &chat_id, ts, 404),
            Err(_) => return fail(&id, &chat_id, ts, 500),
        };
        if !conv.members.get(&user_id).copied().unwrap_or(false) {
            return fail(&id, &chat_id, ts, 403);
        }

        let Some(content) = normalize_content(body.get("content")) else {
            return fail(&id, &chat_id, ts, 400);
        };
        let Ok(refs) = content_media_refs(&content) else {
            return fail(&id, &chat_id, ts, 400);
        };

        for file_ref in &refs {
            match self.media.file_accessible(file_ref, user_id).await {
                Ok(true) => {}
                Ok(false) => return fail(&id, &chat_id, ts, 400),
                Err(_) => return fail(&id, &chat_id, ts, 500),
            }
        }
        let head = match head_from_body(body) {
            Ok(h) => h,
            Err(()) => return fail(&id, &chat_id, ts, 400),
        };
        let text = content_preview(&content);
        let (seq, msg) = match self
            .store
            .append_message(conv.id, user_id, &text, &content, head.as_ref())
            .await
        {
            Ok(v) => v,
            Err(_) => return fail(&id, &chat_id, ts, 500),
        };

        let mut me_pres_users: Vec<String> = conv
            .members
            .keys()
            .map(|uid| chatid::format_user(*uid))
            .collect();
        me_pres_users.sort();

        ChatReply {
            id,
            chat_id: msg.topic.clone(),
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
                        "src": msg.topic,
                        "what": "msg",
                        "seq": seq,
                        "ts": msg.ts.to_rfc3339(),
                    }),
                },
            ],
            me_pres_users,
        }
    }

    pub async fn handle_get(&self, user_wire: &str, body: &Map<String, Value>) -> ChatReply {
        let id = str_field(body, "id");
        let ts = Utc::now();
        let Some(user_id) = Self::parse_uid(user_wire) else {
            return fail(&id, "", ts, 401);
        };
        let chat_id = str_field(body, "topic");
        if chat_id.is_empty() {
            return fail(&id, "", ts, 400);
        }
        let what = str_field(body, "what");
        let want_data = what.contains("data");
        let want_sub = what.contains("sub");
        let want_desc = what.contains("desc");
        let want_find = what.contains("find");
        let want_e2e = what.contains("e2e");
        if !want_data && !want_sub && !want_find && !want_desc && !want_e2e {
            return fail(&id, &chat_id, ts, 501);
        }

        if want_find {
            return self.handle_get_find(user_id, &id, ts, &chat_id, body).await;
        }

        if chat_id == chatid::ME {
            return self
                .handle_get_me(user_id, &id, ts, body, want_desc, want_sub)
                .await;
        }

        let chat_id = match resolve_e2e_topic(user_id, &chat_id) {
            Ok(t) => t,
            Err(code) => return fail(&id, &chat_id, ts, code),
        };

        let conv = match self.store.conversation_by_topic(&chat_id).await {
            Ok(Some(r)) => r,
            Ok(None) => return fail(&id, &chat_id, ts, 404),
            Err(_) => return fail(&id, &chat_id, ts, 500),
        };
        if !conv.members.get(&user_id).copied().unwrap_or(false) {
            return fail(&id, &chat_id, ts, 403);
        }

        let mut follow_up = Vec::new();
        let mut count = 0usize;

        if want_sub
            && conv.kind == chatid::KIND_GROUP
            && let Some(gid) = conv.group_id
        {
            let members = self.store.list_group_members(gid).await.unwrap_or_default();
            let uids: Vec<i32> = members.iter().map(|(uid, _)| *uid).collect();
            let users = self.store.users_by_ids(&uids).await.unwrap_or_default();
            follow_up.push(group_members_meta(&id, &conv.topic(), ts, &members, &users));
        }

        if want_data {
            let (since, before, limit) = parse_get_data_opts(body.get("data"));
            let msgs = self
                .store
                .query_messages(conv.id, since, before, limit)
                .await
                .unwrap_or_default();
            count = msgs.len();
            follow_up.extend(msgs.iter().map(|m| WireMsg {
                msg_type: DATA.into(),
                body: message_data_body(m),
            }));
        }

        let mut params = serde_json::json!({
            "what": what,
            "count": count,
        });
        if want_e2e {
            match self.e2e_bundle(user_id, &conv).await {
                Ok(bundle) => {
                    params["e2e"] = bundle;
                }
                Err(code) => return fail(&id, &conv.topic(), ts, code),
            }
        }

        ChatReply {
            id,
            chat_id: conv.topic(),
            code: 200,
            ts,
            params: Some(params),
            follow_up,
            me_pres_users: Vec::new(),
        }
    }

    async fn handle_get_me(
        &self,
        user_id: i32,
        id: &str,
        ts: DateTime<Utc>,
        body: &Map<String, Value>,
        want_desc: bool,
        want_sub: bool,
    ) -> ChatReply {
        let user = match self.store.user_by_id(user_id).await {
            Ok(u) => u,
            Err(_) => return fail(id, chatid::ME, ts, 500),
        };

        let dialogs = if want_sub {
            let mut list = self.store.dialogs(user_id).await.unwrap_or_default();
            let filter = body
                .get("sub")
                .and_then(|s| s.get("topic"))
                .and_then(|t| t.as_str())
                .unwrap_or("");
            if !filter.is_empty() {
                list.retain(|d| d.topic == filter);
            }
            list
        } else {
            Vec::new()
        };

        if !want_desc && !want_sub {
            return fail(id, chatid::ME, ts, 501);
        }

        ChatReply {
            id: id.to_string(),
            chat_id: chatid::ME.into(),
            code: 200,
            ts,
            params: Some(serde_json::json!({ "what": if want_sub { "sub" } else { "desc" } })),
            follow_up: vec![me_meta(id, ts, &user, &dialogs)],
            me_pres_users: Vec::new(),
        }
    }

    async fn handle_get_find(
        &self,
        user_id: i32,
        id: &str,
        ts: DateTime<Utc>,
        chat_id: &str,
        body: &Map<String, Value>,
    ) -> ChatReply {
        let started = Instant::now();
        let (query, topic_filter, limit) = parse_find_opts(body.get("find"), &self.search);
        if query.is_empty() {
            return fail(id, chat_id, ts, 400);
        }

        let topic = if chat_id == chatid::ME {
            topic_filter
        } else if chat_id.is_empty() || chat_id == chatid::FND {
            return fail(id, chat_id, ts, 400);
        } else {
            Some(chat_id.to_string())
        };

        let msgs = self
            .store
            .search_messages(user_id, &query, topic.as_deref(), limit)
            .await
            .unwrap_or_default();
        let count = msgs.len();
        let empty = count == 0;
        tracing::info!(
            latency_ms = started.elapsed().as_millis() as u64,
            query_len = query.chars().count(),
            result_count = count,
            empty,
            "msg_search"
        );

        let hits: Vec<Value> = msgs.iter().map(message_data_body).collect();

        let topic_out = if chat_id.is_empty() {
            chatid::ME.into()
        } else {
            chat_id.to_string()
        };

        ChatReply {
            id: id.to_string(),
            chat_id: topic_out,
            code: 200,
            ts,
            params: Some(serde_json::json!({
                "what": "find",
                "count": count,
                "query": query,
                "hits": hits,
            })),
            follow_up: Vec::new(),
            me_pres_users: Vec::new(),
        }
    }

    pub async fn handle_leave(&self, user_wire: &str, body: &Map<String, Value>) -> ChatReply {
        let id = str_field(body, "id");
        let ts = Utc::now();
        let Some(user_id) = Self::parse_uid(user_wire) else {
            return fail(&id, "", ts, 401);
        };
        let chat_id = str_field(body, "topic");
        if chat_id.is_empty() {
            return fail(&id, "", ts, 400);
        }

        let conv = match self.store.conversation_by_topic(&chat_id).await {
            Ok(Some(r)) => r,
            Ok(None) => return fail(&id, &chat_id, ts, 404),
            Err(_) => return fail(&id, &chat_id, ts, 500),
        };
        if !conv.members.get(&user_id).copied().unwrap_or(false) {
            return fail(&id, &chat_id, ts, 403);
        }

        let unsub = body.get("unsub").and_then(|v| v.as_bool()).unwrap_or(false);
        if unsub {
            if conv.kind == chatid::KIND_GROUP
                && let Some(gid) = conv.group_id
                && self.store.remove_group_member(gid, user_id).await.is_err()
            {
                return fail(&id, &chat_id, ts, 500);
            }
            if self.store.delete_dialog(user_id, conv.id).await.is_err() {
                return fail(&id, &chat_id, ts, 500);
            }
        }

        ChatReply {
            id,
            chat_id: conv.topic(),
            code: 200,
            ts,
            params: None,
            follow_up: Vec::new(),
            me_pres_users: Vec::new(),
        }
    }

    pub async fn handle_note(&self, user_wire: &str, body: &Map<String, Value>) -> ChatReply {
        let id = str_field(body, "id");
        let ts = Utc::now();
        let Some(user_id) = Self::parse_uid(user_wire) else {
            return fail(&id, "", ts, 401);
        };
        let chat_id = str_field(body, "topic");
        if chat_id.is_empty() {
            return fail(&id, "", ts, 400);
        }
        let what = str_field(body, "what");
        if what != "read" && what != "recv" && what != "kp" {
            return fail(&id, &chat_id, ts, 400);
        }

        let conv = match self.store.conversation_by_topic(&chat_id).await {
            Ok(Some(r)) => r,
            Ok(None) => return fail(&id, &chat_id, ts, 404),
            Err(_) => return fail(&id, &chat_id, ts, 500),
        };
        if !conv.members.get(&user_id).copied().unwrap_or(false) {
            return fail(&id, &chat_id, ts, 403);
        }

        if what == "kp" {
            if chat_id == chatid::ME || chat_id == chatid::FND {
                return fail(&id, &chat_id, ts, 403);
            }
            return ChatReply {
                id,
                chat_id: conv.topic(),
                code: 200,
                ts,
                params: None,
                follow_up: vec![WireMsg {
                    msg_type: INFO.into(),
                    body: serde_json::json!({
                        "topic": conv.topic(),
                        "from": chatid::format_user(user_id),
                        "what": "kp",
                        "ts": ts.to_rfc3339(),
                    }),
                }],
                me_pres_users: Vec::new(),
            };
        }

        let seq = body.get("seq").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
        if seq <= 0 {
            return fail(&id, &chat_id, ts, 400);
        }
        if seq > conv.seq {
            return fail(&id, &chat_id, ts, 400);
        }

        match self
            .store
            .update_dialog_note(user_id, conv.id, &what, seq)
            .await
        {
            Ok(()) => ChatReply {
                id,
                chat_id: conv.topic(),
                code: 200,
                ts,
                params: None,
                follow_up: vec![WireMsg {
                    msg_type: INFO.into(),
                    body: serde_json::json!({
                        "topic": conv.topic(),
                        "from": chatid::format_user(user_id),
                        "what": what,
                        "seq": seq,
                        "ts": ts.to_rfc3339(),
                    }),
                }],
                me_pres_users: Vec::new(),
            },
            Err(_) => fail(&id, &chat_id, ts, 500),
        }
    }

    pub async fn handle_set(&self, user_wire: &str, body: &Map<String, Value>) -> ChatReply {
        let id = str_field(body, "id");
        let ts = Utc::now();
        let Some(user_id) = Self::parse_uid(user_wire) else {
            return fail(&id, "", ts, 401);
        };
        let chat_id = str_field(body, "topic");

        if chat_id == chatid::ME {
            return self.handle_set_me(user_id, &id, ts, body).await;
        }

        if chat_id == chatid::FND {
            return self.handle_set_fnd(user_id, &id, ts, body).await;
        }

        if e2e_wraps_from_set(body).is_some() {
            return self
                .handle_set_e2e_wraps(user_id, &id, ts, &chat_id, body)
                .await;
        }

        let prefs = prefs_patch_from_set(body);
        if !prefs.is_empty() {
            return self
                .handle_set_prefs(user_id, &id, ts, &chat_id, body, prefs)
                .await;
        }

        if chatid::parse_group(&chat_id).is_some() {
            return self
                .handle_set_group(user_id, &id, ts, &chat_id, body)
                .await;
        }

        fail(&id, &chat_id, ts, 501)
    }

    async fn handle_set_prefs(
        &self,
        user_id: i32,
        id: &str,
        ts: DateTime<Utc>,
        chat_id: &str,
        body: &Map<String, Value>,
        prefs: PrefsPatch,
    ) -> ChatReply {
        let mut base = if chatid::parse_group(chat_id).is_some() && group_set_has_changes(body) {
            let reply = self.handle_set_group(user_id, id, ts, chat_id, body).await;
            if !(200..300).contains(&reply.code) {
                return reply;
            }
            Some(reply)
        } else {
            None
        };

        let conv = match self.store.conversation_by_topic(chat_id).await {
            Ok(Some(c)) => c,
            Ok(None) => return fail(id, chat_id, ts, 404),
            Err(_) => return fail(id, chat_id, ts, 500),
        };
        if !conv.members.get(&user_id).copied().unwrap_or(false) {
            return fail(id, chat_id, ts, 403);
        }

        let updated = match self
            .store
            .update_dialog_prefs(user_id, conv.id, prefs.muted, prefs.pinned, prefs.archived)
            .await
        {
            Ok(p) => p,
            Err(crate::domain::DomainError::NotFound) => return fail(id, chat_id, ts, 404),
            Err(_) => return fail(id, chat_id, ts, 500),
        };

        let meta = WireMsg {
            msg_type: META.into(),
            body: serde_json::json!({
                "id": id,
                "topic": conv.topic(),
                "ts": ts.to_rfc3339(),
                "desc": { "private": updated.wire() },
            }),
        };
        match base.take() {
            Some(mut reply) => {
                reply.follow_up.push(meta);
                reply
            }
            None => ChatReply {
                id: id.to_string(),
                chat_id: conv.topic(),
                code: 200,
                ts,
                params: Some(serde_json::json!({ "private": updated.wire() })),
                follow_up: vec![meta],
                me_pres_users: Vec::new(),
            },
        }
    }

    async fn handle_set_fnd(
        &self,
        user_id: i32,
        id: &str,
        ts: DateTime<Utc>,
        body: &Map<String, Value>,
    ) -> ChatReply {
        let started = Instant::now();
        let allowed = match self
            .store
            .fnd_rate_limit_allow(user_id, self.search.rate_limit_per_minute)
            .await
        {
            Ok(v) => v,
            Err(_) => false,
        };
        if !allowed {
            tracing::info!(
                latency_ms = started.elapsed().as_millis() as u64,
                empty = true,
                rate_limited = true,
                "fnd_search"
            );
            return fail(id, chatid::FND, ts, 429);
        }

        let (query, limit, offset) = search_opts_from_set(body, &self.search);
        if query.is_empty() {
            return ChatReply {
                id: id.to_string(),
                chat_id: chatid::FND.into(),
                code: 200,
                ts,
                params: Some(serde_json::json!({
                    "count": 0,
                    "limit": limit,
                    "offset": offset,
                    "more": false,
                })),
                follow_up: vec![fnd_search_meta(id, ts, &[], &[])],
                me_pres_users: Vec::new(),
            };
        }

        let fetch = limit.saturating_add(1);
        let users = self
            .store
            .search_users(&query, fetch, offset, user_id)
            .await
            .unwrap_or_default();
        let groups = self
            .store
            .search_discoverable_groups(&query, fetch, offset)
            .await
            .unwrap_or_default();

        let users_more = users.len() as i32 > limit;
        let groups_more = groups.len() as i32 > limit;
        let users: Vec<_> = users.into_iter().take(limit as usize).collect();
        let groups: Vec<_> = groups.into_iter().take(limit as usize).collect();
        let count = users.len() + groups.len();
        let empty = count == 0;
        let more = users_more || groups_more;

        tracing::info!(
            latency_ms = started.elapsed().as_millis() as u64,
            query_len = query.chars().count(),
            result_count = count,
            users = users.len(),
            groups = groups.len(),
            empty,
            offset,
            limit,
            more,
            "fnd_search"
        );

        ChatReply {
            id: id.to_string(),
            chat_id: chatid::FND.into(),
            code: 200,
            ts,
            params: Some(serde_json::json!({
                "count": count,
                "limit": limit,
                "offset": offset,
                "more": more,
            })),
            follow_up: vec![fnd_search_meta(id, ts, &users, &groups)],
            me_pres_users: Vec::new(),
        }
    }

    async fn handle_set_group(
        &self,
        user_id: i32,
        id: &str,
        ts: DateTime<Utc>,
        chat_id: &str,
        body: &Map<String, Value>,
    ) -> ChatReply {
        let Some(gid) = chatid::parse_group(chat_id) else {
            return fail(id, chat_id, ts, 400);
        };
        let conv = match self.store.conversation_by_topic(chat_id).await {
            Ok(Some(c)) => c,
            Ok(None) => return fail(id, chat_id, ts, 404),
            Err(_) => return fail(id, chat_id, ts, 500),
        };
        if !conv.members.get(&user_id).copied().unwrap_or(false) {
            return fail(id, chat_id, ts, 403);
        }

        let my_role = self
            .store
            .group_member_role(gid, user_id)
            .await
            .ok()
            .flatten()
            .unwrap_or(chatid::ROLE_MEMBER);

        let mut follow_up = Vec::new();
        let mut me_pres_users = Vec::new();
        let invited = set_sub_user(body);

        if let Some(peer_wire) = invited.as_ref() {
            if !role_can_invite(my_role) {
                return fail(id, chat_id, ts, 403);
            }
            let Some(peer_id) = chatid::parse_user(peer_wire) else {
                return fail(id, chat_id, ts, 400);
            };
            if peer_id == user_id {
                return fail(id, chat_id, ts, 400);
            }
            if self.store.user_by_id(peer_id).await.is_err() {
                return fail(id, chat_id, ts, 404);
            }
            if self
                .store
                .add_group_member(gid, peer_id, chatid::ROLE_MEMBER)
                .await
                .is_err()
                || self
                    .store
                    .ensure_dialog(peer_id, conv.id, None)
                    .await
                    .is_err()
            {
                return fail(id, chat_id, ts, 500);
            }
            me_pres_users.push(chatid::format_user(peer_id));
            follow_up.push(me_pres_acs(chat_id, ts, chatid::ROLE_MEMBER));
        }

        let mut touched = false;
        if let Some(name) = group_name_from_set_opt(body) {
            if !role_can_invite(my_role) {
                return fail(id, chat_id, ts, 403);
            }
            let group = match self.store.update_group_name(gid, &name).await {
                Ok(g) => g,
                Err(_) => return fail(id, chat_id, ts, 500),
            };
            follow_up.push(grp_meta(id, ts, &group, &conv));
            touched = true;
        }
        if let Some(discoverable) = group_discoverable_from_set(body) {
            if my_role != chatid::ROLE_OWNER {
                return fail(id, chat_id, ts, 403);
            }
            let group = match self
                .store
                .update_group_discoverable(gid, discoverable)
                .await
            {
                Ok(g) => g,
                Err(_) => return fail(id, chat_id, ts, 500),
            };
            if !touched {
                follow_up.push(grp_meta(id, ts, &group, &conv));
            }
            touched = true;
        }
        match group_photo_from_set(body) {
            PhotoPatch::Absent => {}
            PhotoPatch::Invalid => return fail(id, chat_id, ts, 400),
            patch => {
                if !role_can_invite(my_role) {
                    return fail(id, chat_id, ts, 403);
                }
                let file_id = match &patch {
                    PhotoPatch::Set(f) => {
                        if let Err(code) = self.check_photo(f).await {
                            return fail(id, chat_id, ts, code);
                        }
                        Some(f.as_str())
                    }
                    _ => None,
                };
                let group = match self.store.update_group_photo(gid, file_id).await {
                    Ok(g) => g,
                    Err(_) => return fail(id, chat_id, ts, 500),
                };

                follow_up.push(grp_meta(id, ts, &group, &conv));
                touched = true;
            }
        }
        if !touched && invited.is_none() {
            return fail(id, chat_id, ts, 400);
        }

        ChatReply {
            id: id.to_string(),
            chat_id: chat_id.to_string(),
            code: 200,
            ts,
            params: None,
            follow_up,
            me_pres_users,
        }
    }

    pub async fn handle_del(&self, user_wire: &str, body: &Map<String, Value>) -> ChatReply {
        let id = str_field(body, "id");
        let ts = Utc::now();
        let Some(user_id) = Self::parse_uid(user_wire) else {
            return fail(&id, "", ts, 401);
        };
        let chat_id = str_field(body, "topic");
        let what = str_field(body, "what");
        if chat_id.is_empty() || what.is_empty() {
            return fail(&id, &chat_id, ts, 400);
        }

        match what.as_str() {
            "sub" => self.handle_del_sub(user_id, &id, ts, &chat_id, body).await,
            "topic" => self.handle_del_topic(user_id, &id, ts, &chat_id).await,
            "msg" => self.handle_del_msg(user_id, &id, ts, &chat_id, body).await,
            _ => fail(&id, &chat_id, ts, 501),
        }
    }

    async fn handle_del_msg(
        &self,
        user_id: i32,
        id: &str,
        ts: DateTime<Utc>,
        chat_id: &str,
        body: &Map<String, Value>,
    ) -> ChatReply {
        if chat_id == chatid::ME || chat_id == chatid::FND {
            return fail(id, chat_id, ts, 403);
        }
        let hard = body.get("hard").and_then(|v| v.as_bool()).unwrap_or(false);
        if !hard {
            return fail(id, chat_id, ts, 501);
        }

        let conv = match self.store.conversation_by_topic(chat_id).await {
            Ok(Some(c)) => c,
            Ok(None) => return fail(id, chat_id, ts, 404),
            Err(_) => return fail(id, chat_id, ts, 500),
        };
        if !conv.members.get(&user_id).copied().unwrap_or(false) {
            return fail(id, chat_id, ts, 403);
        }

        let ranges = parse_del_ranges(body);
        if ranges.is_empty() {
            return fail(id, chat_id, ts, 400);
        }
        let sequences = expand_del_ranges(&ranges, conv.seq);
        if sequences.is_empty() {
            return fail(id, chat_id, ts, 400);
        }

        let deleted = match self
            .store
            .hard_delete_messages(conv.id, user_id, &sequences)
            .await
        {
            Ok(v) => v,
            Err(_) => return fail(id, chat_id, ts, 500),
        };
        if deleted.is_empty() {
            return fail(id, chat_id, ts, 404);
        }

        let clear = *deleted.iter().max().unwrap_or(&0);
        let delseq = compact_delseq(&deleted);
        ChatReply {
            id: id.to_string(),
            chat_id: conv.topic(),
            code: 200,
            ts,
            params: Some(serde_json::json!({ "del": clear })),
            follow_up: vec![WireMsg {
                msg_type: PRES.into(),
                body: serde_json::json!({
                    "topic": conv.topic(),
                    "what": "del",
                    "clear": clear,
                    "delseq": delseq,
                    "ts": ts.to_rfc3339(),
                }),
            }],
            me_pres_users: Vec::new(),
        }
    }

    async fn handle_del_sub(
        &self,
        user_id: i32,
        id: &str,
        ts: DateTime<Utc>,
        chat_id: &str,
        body: &Map<String, Value>,
    ) -> ChatReply {
        let Some(gid) = chatid::parse_group(chat_id) else {
            return fail(id, chat_id, ts, 400);
        };
        let peer_wire = str_field(body, "user");
        let Some(peer_id) = chatid::parse_user(&peer_wire) else {
            return fail(id, chat_id, ts, 400);
        };
        if peer_id == user_id {
            return fail(id, chat_id, ts, 400);
        }

        let conv = match self.store.conversation_by_topic(chat_id).await {
            Ok(Some(c)) => c,
            Ok(None) => return fail(id, chat_id, ts, 404),
            Err(_) => return fail(id, chat_id, ts, 500),
        };
        if conv.kind != chatid::KIND_GROUP {
            return fail(id, chat_id, ts, 400);
        }
        if !conv.members.get(&user_id).copied().unwrap_or(false) {
            return fail(id, chat_id, ts, 403);
        }

        let my_role = self
            .store
            .group_member_role(gid, user_id)
            .await
            .ok()
            .flatten()
            .unwrap_or(chatid::ROLE_MEMBER);
        if !role_can_kick(my_role) {
            return fail(id, chat_id, ts, 403);
        }

        let peer_role = self
            .store
            .group_member_role(gid, peer_id)
            .await
            .ok()
            .flatten();
        let Some(peer_role) = peer_role else {
            return fail(id, chat_id, ts, 404);
        };
        if peer_role >= my_role {
            return fail(id, chat_id, ts, 403);
        }

        if self.store.remove_group_member(gid, peer_id).await.is_err()
            || self.store.delete_dialog(peer_id, conv.id).await.is_err()
        {
            return fail(id, chat_id, ts, 500);
        }

        ChatReply {
            id: id.to_string(),
            chat_id: chat_id.to_string(),
            code: 200,
            ts,
            params: None,
            follow_up: vec![me_pres_gone(chat_id, ts)],
            me_pres_users: vec![chatid::format_user(peer_id)],
        }
    }

    async fn handle_del_topic(
        &self,
        user_id: i32,
        id: &str,
        ts: DateTime<Utc>,
        chat_id: &str,
    ) -> ChatReply {
        let Some(gid) = chatid::parse_group(chat_id) else {
            return fail(id, chat_id, ts, 400);
        };
        let conv = match self.store.conversation_by_topic(chat_id).await {
            Ok(Some(c)) => c,
            Ok(None) => return fail(id, chat_id, ts, 404),
            Err(_) => return fail(id, chat_id, ts, 500),
        };
        if conv.kind != chatid::KIND_GROUP {
            return fail(id, chat_id, ts, 400);
        }
        if !conv.members.get(&user_id).copied().unwrap_or(false) {
            return fail(id, chat_id, ts, 403);
        }

        let my_role = self
            .store
            .group_member_role(gid, user_id)
            .await
            .ok()
            .flatten()
            .unwrap_or(chatid::ROLE_MEMBER);
        if !role_can_delete_topic(my_role) {
            return fail(id, chat_id, ts, 403);
        }

        let members = self.store.list_group_members(gid).await.unwrap_or_default();
        let mut me_pres_users: Vec<String> = members
            .iter()
            .map(|(uid, _)| chatid::format_user(*uid))
            .collect();
        me_pres_users.sort();

        if self.store.delete_group(gid).await.is_err() {
            return fail(id, chat_id, ts, 500);
        }

        ChatReply {
            id: id.to_string(),
            chat_id: chat_id.to_string(),
            code: 200,
            ts,
            params: None,
            follow_up: vec![me_pres_gone(chat_id, ts)],
            me_pres_users,
        }
    }

    async fn handle_set_me(
        &self,
        user_id: i32,
        id: &str,
        ts: DateTime<Utc>,
        body: &Map<String, Value>,
    ) -> ChatReply {
        if let Some((device_id, pubkey)) = e2e_identity_from_set(body) {
            if !valid_e2e_device_id(&device_id) || !valid_e2e_pubkey(&pubkey) {
                return fail(id, chatid::ME, ts, 400);
            }
            if self
                .store
                .upsert_device_e2e_key(user_id, &device_id, &pubkey)
                .await
                .is_err()
            {
                return fail(id, chatid::ME, ts, 500);
            }
            let patch = desc_public_patch(body);
            if patch.name.is_none()
                && patch.username.is_none()
                && matches!(patch.photo, PhotoPatch::Absent)
            {
                return ChatReply {
                    id: id.to_string(),
                    chat_id: chatid::ME.into(),
                    code: 200,
                    ts,
                    params: Some(serde_json::json!({
                        "e2eDev": device_id,
                    })),
                    follow_up: Vec::new(),
                    me_pres_users: Vec::new(),
                };
            }
        }

        let patch = desc_public_patch(body);
        if patch.name.is_none()
            && patch.username.is_none()
            && matches!(patch.photo, PhotoPatch::Absent)
        {
            return fail(id, chatid::ME, ts, 400);
        }
        if matches!(patch.photo, PhotoPatch::Invalid) {
            return fail(id, chatid::ME, ts, 400);
        }
        if let PhotoPatch::Set(file_id) = &patch.photo
            && let Err(code) = self.check_photo(file_id).await
        {
            return fail(id, chatid::ME, ts, code);
        }

        let mut user: Option<User> = None;
        if let Some(username) = patch.username.as_deref() {
            if !is_valid_username(username) {
                return fail(id, chatid::ME, ts, 400);
            }
            user = Some(match self.store.update_username(user_id, username).await {
                Ok(u) => u,
                Err(crate::domain::DomainError::UserExists) => {
                    return fail(id, chatid::ME, ts, 400);
                }
                Err(crate::domain::DomainError::UserNotFound) => {
                    return fail(id, chatid::ME, ts, 404);
                }
                Err(_) => return fail(id, chatid::ME, ts, 500),
            });
        } else if let Some(name) = patch.name {
            let surname = patch.surname.unwrap_or_default();
            if name.is_empty() || name.chars().count() > 64 || surname.chars().count() > 64 {
                return fail(id, chatid::ME, ts, 400);
            }
            user = Some(
                match self
                    .store
                    .update_user_profile(user_id, &name, &surname)
                    .await
                {
                    Ok(u) => u,
                    Err(crate::domain::DomainError::UserNotFound) => {
                        return fail(id, chatid::ME, ts, 404);
                    }
                    Err(_) => return fail(id, chatid::ME, ts, 500),
                },
            );
        }

        let photo_update: Option<Option<&str>> = match &patch.photo {
            PhotoPatch::Set(f) => Some(Some(f.as_str())),
            PhotoPatch::Clear => Some(None),
            _ => None,
        };
        if let Some(photo) = photo_update {
            user = Some(match self.store.update_user_photo(user_id, photo).await {
                Ok(u) => u,
                Err(crate::domain::DomainError::UserNotFound) => {
                    return fail(id, chatid::ME, ts, 404);
                }
                Err(_) => return fail(id, chatid::ME, ts, 500),
            });
        }
        let Some(user) = user else {
            return fail(id, chatid::ME, ts, 400);
        };

        let dialogs = self.store.dialogs(user_id).await.unwrap_or_default();
        ChatReply {
            id: id.to_string(),
            chat_id: chatid::ME.into(),
            code: 200,
            ts,
            params: None,
            follow_up: vec![me_meta(id, ts, &user, &dialogs)],
            me_pres_users: Vec::new(),
        }
    }

    async fn e2e_bundle(
        &self,
        user_id: i32,
        conv: &crate::domain::Conversation,
    ) -> Result<Value, i32> {
        let topic = conv.topic();
        let mut member_ids: Vec<i32> = conv.members.keys().copied().collect();
        member_ids.sort_unstable();
        let devices = self
            .store
            .device_e2e_keys_for_users(&member_ids)
            .await
            .map_err(|_| 500)?;
        let epoch = self.store.e2e_wrap_epoch(&topic).await.map_err(|_| 500)?;
        let wraps = if epoch > 0 {
            self.store
                .e2e_wraps_for_user(&topic, epoch, user_id)
                .await
                .map_err(|_| 500)?
        } else {
            Vec::new()
        };
        let wrapped = if epoch > 0 {
            self.store
                .e2e_wrapped_devices(&topic, epoch)
                .await
                .map_err(|_| 500)?
        } else {
            Vec::new()
        };
        let owner = if conv.kind == chatid::KIND_GROUP {
            if let Some(gid) = conv.group_id {
                let roles = self.store.list_group_members(gid).await.unwrap_or_default();
                roles
                    .into_iter()
                    .find(|(_, role)| *role == chatid::ROLE_OWNER)
                    .map(|(uid, _)| chatid::format_user(uid))
            } else {
                None
            }
        } else {
            member_ids.first().copied().map(chatid::format_user)
        };
        Ok(serde_json::json!({
            "epoch": epoch,
            "hasWraps": !wrapped.is_empty(),
            "owner": owner,
            "members": member_ids.iter().copied().map(chatid::format_user).collect::<Vec<_>>(),
            "devices": devices.iter().map(|(uid, dev, pk)| serde_json::json!({
                "user": chatid::format_user(*uid),
                "deviceId": dev,
                "pubkey": pk,
            })).collect::<Vec<_>>(),
            "wraps": wraps.iter().map(|(dev, wrap)| serde_json::json!({
                "deviceId": dev,
                "wrap": wrap,
            })).collect::<Vec<_>>(),
            "wrapped": wrapped.iter().map(|(uid, dev)| serde_json::json!({
                "user": chatid::format_user(*uid),
                "deviceId": dev,
            })).collect::<Vec<_>>(),
        }))
    }

    async fn handle_set_e2e_wraps(
        &self,
        user_id: i32,
        id: &str,
        ts: DateTime<Utc>,
        chat_id: &str,
        body: &Map<String, Value>,
    ) -> ChatReply {
        let topic = match resolve_e2e_topic(user_id, chat_id) {
            Ok(t) => t,
            Err(code) => return fail(id, chat_id, ts, code),
        };
        let conv = match self.store.conversation_by_topic(&topic).await {
            Ok(Some(c)) => c,
            Ok(None) => return fail(id, &topic, ts, 404),
            Err(_) => return fail(id, &topic, ts, 500),
        };
        if !conv.members.get(&user_id).copied().unwrap_or(false) {
            return fail(id, &conv.topic(), ts, 403);
        }
        let Some((epoch, wraps)) = e2e_wraps_from_set(body) else {
            return fail(id, &conv.topic(), ts, 400);
        };
        if epoch < 1 || wraps.is_empty() || wraps.len() > 128 {
            return fail(id, &conv.topic(), ts, 400);
        }
        let current = match self.store.e2e_wrap_epoch(&conv.topic()).await {
            Ok(v) => v,
            Err(_) => return fail(id, &conv.topic(), ts, 500),
        };
        if current == 0 {
            if epoch != 1 {
                return fail(id, &conv.topic(), ts, 400);
            }
        } else if epoch != current && epoch != current + 1 {
            return fail(id, &conv.topic(), ts, 409);
        }
        let mut rows = Vec::with_capacity(wraps.len());
        for (user_wire, device_id, wrap) in wraps {
            let Some(uid) = chatid::parse_user(&user_wire) else {
                return fail(id, &conv.topic(), ts, 400);
            };
            if !conv.members.get(&uid).copied().unwrap_or(false) {
                return fail(id, &conv.topic(), ts, 403);
            }
            if !valid_e2e_device_id(&device_id) || wrap.is_empty() || wrap.len() > 4096 {
                return fail(id, &conv.topic(), ts, 400);
            }
            rows.push((uid, device_id, wrap));
        }
        if self
            .store
            .upsert_e2e_wraps(&conv.topic(), epoch, &rows)
            .await
            .is_err()
        {
            return fail(id, &conv.topic(), ts, 500);
        }
        ChatReply {
            id: id.to_string(),
            chat_id: conv.topic(),
            code: 200,
            ts,
            params: Some(serde_json::json!({ "e2eEpoch": epoch })),
            follow_up: Vec::new(),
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

fn parse_del_ranges(body: &Map<String, Value>) -> Vec<(i32, i32)> {
    let Some(Value::Array(items)) = body.get("delseq") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in items {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let low = int_from_value(obj.get("low"));
        if low <= 0 {
            continue;
        }
        let hi = int_from_value(obj.get("hi"));
        out.push((low, hi));
    }
    out
}

fn expand_del_ranges(ranges: &[(i32, i32)], max_seq: i32) -> Vec<i32> {
    const MAX_SEQS: usize = 500;
    let mut seqs = Vec::new();
    for &(low, hi) in ranges {
        if seqs.len() >= MAX_SEQS {
            break;
        }
        if hi <= 0 {
            if low > 0 && low <= max_seq {
                seqs.push(low);
            }
            continue;
        }
        let end = hi.min(max_seq + 1);
        if end <= low {
            continue;
        }
        for seq in low..end {
            if seqs.len() >= MAX_SEQS {
                break;
            }
            seqs.push(seq);
        }
    }
    seqs.sort_unstable();
    seqs.dedup();
    seqs
}

fn compact_delseq(seqs: &[i32]) -> Vec<Value> {
    if seqs.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut start = seqs[0];
    let mut prev = seqs[0];
    for &seq in &seqs[1..] {
        if seq == prev + 1 {
            prev = seq;
            continue;
        }
        out.push(delseq_item(start, prev));
        start = seq;
        prev = seq;
    }
    out.push(delseq_item(start, prev));
    out
}

fn delseq_item(start: i32, end: i32) -> Value {
    if start == end {
        serde_json::json!({ "low": start })
    } else {
        serde_json::json!({ "low": start, "hi": end + 1 })
    }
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

enum PhotoPatch {
    Absent,
    Clear,
    Set(String),
    Invalid,
}

fn photo_patch(pubv: &Map<String, Value>) -> PhotoPatch {
    match pubv.get("photo") {
        None => PhotoPatch::Absent,
        Some(Value::Null) => PhotoPatch::Clear,
        Some(Value::String(s)) => {
            let s = s.trim();
            if s.is_empty() || s == "\u{2421}" {
                PhotoPatch::Clear
            } else {
                PhotoPatch::Set(s.to_string())
            }
        }
        Some(_) => PhotoPatch::Invalid,
    }
}

#[derive(Debug, Default)]
struct PrefsPatch {
    muted: Option<bool>,
    pinned: Option<bool>,
    archived: Option<bool>,
}

impl PrefsPatch {
    fn is_empty(&self) -> bool {
        self.muted.is_none() && self.pinned.is_none() && self.archived.is_none()
    }
}

fn bool_from_value(v: Option<&Value>) -> Option<bool> {
    match v? {
        Value::Bool(b) => Some(*b),
        Value::Number(n) => Some(n.as_i64().unwrap_or(0) != 0),
        _ => None,
    }
}

fn prefs_patch_from_set(body: &Map<String, Value>) -> PrefsPatch {
    let mut patch = PrefsPatch::default();
    let root = set_root(body);
    let Some(Value::Object(desc)) = root.get("desc") else {
        return patch;
    };
    for section in ["private", "public"] {
        let Some(Value::Object(m)) = desc.get(section) else {
            continue;
        };
        if patch.muted.is_none() {
            patch.muted = bool_from_value(m.get("muted"));
        }
        if patch.pinned.is_none() {
            patch.pinned = bool_from_value(m.get("pinned"));
        }
        if patch.archived.is_none() {
            patch.archived =
                bool_from_value(m.get("arch")).or_else(|| bool_from_value(m.get("archived")));
        }
    }
    patch
}

fn group_set_has_changes(body: &Map<String, Value>) -> bool {
    group_name_from_set_opt(body).is_some()
        || group_discoverable_from_set(body).is_some()
        || !matches!(group_photo_from_set(body), PhotoPatch::Absent)
        || set_sub_user(body).is_some()
}

fn group_photo_from_set(body: &Map<String, Value>) -> PhotoPatch {
    let root = set_root(body);
    let Some(Value::Object(desc)) = root.get("desc") else {
        return PhotoPatch::Absent;
    };
    let Some(Value::Object(pubv)) = desc.get("public") else {
        return PhotoPatch::Absent;
    };
    photo_patch(pubv)
}

struct MePublicPatch {
    name: Option<String>,
    surname: Option<String>,
    username: Option<String>,
    photo: PhotoPatch,
}

fn desc_public_patch(body: &Map<String, Value>) -> MePublicPatch {
    let mut patch = MePublicPatch {
        name: None,
        surname: None,
        username: None,
        photo: PhotoPatch::Absent,
    };
    let Some(Value::Object(desc)) = body.get("desc") else {
        return patch;
    };
    let Some(Value::Object(pubv)) = desc.get("public") else {
        return patch;
    };
    if let Some(Value::String(s)) = pubv.get("fn") {
        patch.name = Some(s.trim().to_string());
        patch.surname = match pubv.get("ln") {
            Some(Value::String(ln)) => Some(ln.trim().to_string()),
            _ => Some(String::new()),
        };
    }
    if let Some(Value::String(s)) = pubv.get("un") {
        patch.username = Some(s.trim().to_string());
    }
    patch.photo = photo_patch(pubv);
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

fn group_name_from_set(body: &Map<String, Value>) -> String {
    group_name_from_set_opt(body).unwrap_or_default()
}

fn set_root(body: &Map<String, Value>) -> &Map<String, Value> {
    match body.get("set") {
        Some(Value::Object(nested)) => nested,
        _ => body,
    }
}

fn resolve_e2e_topic(user_id: i32, chat_id: &str) -> Result<String, i32> {
    if let Some(peer) = chatid::parse_user(chat_id) {
        if peer == user_id {
            return Err(400);
        }
        return Ok(chatid::p2p_id(user_id, peer));
    }
    Ok(chat_id.to_string())
}

fn desc_private(body: &Map<String, Value>) -> Option<&Map<String, Value>> {
    let root = set_root(body);
    let Value::Object(desc) = root.get("desc")? else {
        return None;
    };
    match desc.get("private") {
        Some(Value::Object(m)) => Some(m),
        _ => None,
    }
}

fn e2e_identity_from_set(body: &Map<String, Value>) -> Option<(String, String)> {
    let privv = desc_private(body)?;
    let device_id = privv.get("e2eDev")?.as_str()?.trim().to_string();
    let pubkey = privv.get("e2ePub")?.as_str()?.trim().to_string();
    if device_id.is_empty() || pubkey.is_empty() {
        return None;
    }
    Some((device_id, pubkey))
}

type E2eWrapItem = (String, String, String);

fn e2e_wraps_from_set(body: &Map<String, Value>) -> Option<(i32, Vec<E2eWrapItem>)> {
    let privv = desc_private(body)?;
    let wraps_v = privv.get("e2eWraps")?;
    let epoch = match privv.get("e2eEpoch") {
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0) as i32,
        Some(Value::String(s)) => s.parse().unwrap_or(0),
        _ => 0,
    };
    let Value::Array(items) = wraps_v else {
        return Some((epoch, Vec::new()));
    };
    let mut wraps = Vec::new();
    for item in items {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let user = obj
            .get("user")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let device_id = obj
            .get("deviceId")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let wrap = obj
            .get("wrap")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        wraps.push((user, device_id, wrap));
    }
    Some((epoch, wraps))
}

fn valid_e2e_device_id(id: &str) -> bool {
    let n = id.len();
    (8..=64).contains(&n)
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn valid_e2e_pubkey(pubkey: &str) -> bool {
    match B64.decode(pubkey.as_bytes()) {
        Ok(bytes) => bytes.len() == 32,
        Err(_) => false,
    }
}

fn group_name_from_set_opt(body: &Map<String, Value>) -> Option<String> {
    let root = set_root(body);
    let Value::Object(desc) = root.get("desc")? else {
        return None;
    };
    let Value::Object(pubv) = desc.get("public")? else {
        return None;
    };
    let Value::String(s) = pubv.get("fn")? else {
        return None;
    };
    let name = s.trim().to_string();
    if name.is_empty() { None } else { Some(name) }
}

fn set_sub_user(body: &Map<String, Value>) -> Option<String> {
    let root = set_root(body);
    let Value::Object(sub) = root.get("sub")? else {
        return None;
    };
    match sub.get("user") {
        Some(Value::String(s)) => {
            let s = s.trim();
            if s.is_empty() {
                None
            } else {
                Some(s.to_string())
            }
        }
        _ => None,
    }
}

fn role_can_invite(role: i16) -> bool {
    role >= chatid::ROLE_ADMIN
}

fn role_can_kick(role: i16) -> bool {
    role >= chatid::ROLE_ADMIN
}

fn role_can_delete_topic(role: i16) -> bool {
    role == chatid::ROLE_OWNER
}

fn me_pres_acs(chat_id: &str, ts: DateTime<Utc>, role: i16) -> WireMsg {
    WireMsg {
        msg_type: PRES.into(),
        body: serde_json::json!({
            "topic": chatid::ME,
            "src": chat_id,
            "what": "acs",
            "dacs": acs::acs_map(chatid::acs_for_role(role)),
            "ts": ts.to_rfc3339(),
        }),
    }
}

fn me_pres_gone(chat_id: &str, ts: DateTime<Utc>) -> WireMsg {
    WireMsg {
        msg_type: PRES.into(),
        body: serde_json::json!({
            "topic": chatid::ME,
            "src": chat_id,
            "what": "gone",
            "ts": ts.to_rfc3339(),
        }),
    }
}

fn group_members_meta(
    id: &str,
    topic: &str,
    ts: DateTime<Utc>,
    members: &[(i32, i16)],
    users: &[User],
) -> WireMsg {
    let by_id: std::collections::HashMap<i32, &User> = users.iter().map(|u| (u.id, u)).collect();
    let subs: Vec<Value> = members
        .iter()
        .map(|(uid, role)| {
            let mut item = serde_json::json!({
                "user": chatid::format_user(*uid),
                "acs": acs::acs_map(chatid::acs_for_role(*role)),
                "updated": ts.to_rfc3339(),
            });
            if let Some(u) = by_id.get(uid)
                && let Some(obj) = item.as_object_mut()
            {
                obj.insert("public".into(), u.public_wire());
            }
            item
        })
        .collect();
    WireMsg {
        msg_type: META.into(),
        body: serde_json::json!({
            "id": id,
            "topic": topic,
            "ts": ts.to_rfc3339(),
            "sub": subs,
        }),
    }
}

fn search_opts_from_set(body: &Map<String, Value>, cfg: &SearchConfig) -> (String, i32, i32) {
    let root = set_root(body);
    let mut query = String::new();
    let mut limit = cfg.default_limit;
    let mut offset = 0;
    if let Some(Value::Object(desc)) = root.get("desc")
        && let Some(Value::Object(pubv)) = desc.get("public")
    {
        for key in ["fn", "search", "q"] {
            if let Some(Value::String(s)) = pubv.get(key) {
                query = s.trim().to_string();
                break;
            }
        }
        let raw_limit = int_from_value(pubv.get("limit"));
        if raw_limit > 0 {
            limit = raw_limit.min(cfg.max_limit);
        }
        offset = int_from_value(pubv.get("offset")).max(0);
    }
    (query, limit, offset)
}

fn parse_find_opts(raw: Option<&Value>, cfg: &SearchConfig) -> (String, Option<String>, i32) {
    let Some(Value::Object(opts)) = raw else {
        return (String::new(), None, cfg.default_limit);
    };
    let query = opts
        .get("query")
        .or_else(|| opts.get("q"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let topic = opts
        .get("topic")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let mut limit = int_from_value(opts.get("limit"));
    if limit <= 0 {
        limit = cfg.default_limit;
    }
    limit = limit.min(cfg.max_limit);
    (query, topic, limit)
}

fn group_discoverable_from_set(body: &Map<String, Value>) -> Option<bool> {
    let root = set_root(body);
    let Value::Object(desc) = root.get("desc")? else {
        return None;
    };
    let Value::Object(pubv) = desc.get("public")? else {
        return None;
    };
    match pubv.get("discoverable") {
        Some(Value::Bool(b)) => Some(*b),
        Some(Value::Number(n)) => Some(n.as_i64().unwrap_or(0) != 0),
        Some(Value::String(s)) => match s.trim().to_lowercase().as_str() {
            "1" | "true" | "yes" => Some(true),
            "0" | "false" | "no" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

fn normalize_content(raw: Option<&Value>) -> Option<Value> {
    match raw {
        Some(Value::Object(map)) => Some(Value::Object(map.clone())),
        Some(Value::String(s)) => Some(serde_json::json!({ "text": s })),
        None | Some(Value::Null) => Some(serde_json::json!({ "text": "" })),
        _ => None,
    }
}

const MAX_HEAD_BYTES: usize = 8 * 1024;
const MAX_FORWARD_NAME_CHARS: usize = 128;

fn head_from_body(body: &Map<String, Value>) -> Result<Option<Value>, ()> {
    match body.get("head") {
        Some(Value::Object(m)) if !m.is_empty() => {
            validate_head(m)?;
            let head = Value::Object(m.clone());
            let size = serde_json::to_vec(&head)
                .map(|v| v.len())
                .unwrap_or(usize::MAX);
            if size > MAX_HEAD_BYTES {
                return Err(());
            }
            Ok(Some(head))
        }
        _ => Ok(None),
    }
}

fn validate_head(head: &Map<String, Value>) -> Result<(), ()> {
    let Some(forward) = head.get("forward") else {
        return Ok(());
    };
    let Value::Object(obj) = forward else {
        return Err(());
    };
    let from = obj
        .get("from")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("");
    if ChatService::parse_uid(from).is_none() {
        return Err(());
    }
    match obj.get("name") {
        None | Some(Value::Null) => Ok(()),
        Some(Value::String(name)) if name.chars().count() <= MAX_FORWARD_NAME_CHARS => Ok(()),
        _ => Err(()),
    }
}

fn message_data_body(msg: &Message) -> Value {
    let mut body = serde_json::json!({
        "topic": msg.topic,
        "from": msg.wire_from(),
        "seq": msg.seq,
        "ts": msg.ts.to_rfc3339(),
        "content": msg.wire_content(),
    });
    if let Some(head) = &msg.head
        && let Some(obj) = body.as_object_mut()
    {
        obj.insert("head".into(), head.clone());
    }
    body
}

fn me_meta(id: &str, ts: DateTime<Utc>, user: &User, dialogs: &[Dialog]) -> WireMsg {
    let subs: Vec<Value> = dialogs
        .iter()
        .map(|d| {
            let mut public = serde_json::json!({ "fn": d.title, "ln": "" });
            if !d.username.is_empty() {
                public["un"] = Value::String(d.username.clone());
            }
            if let Some(photo) = &d.photo_file_id {
                if !photo.is_empty() {
                    public["photo"] = Value::String(photo.clone());
                }
            }
            if let Some(seen) = d.peer_last_seen_at {
                public["ls"] = Value::String(seen.to_rfc3339());
            }
            let mut sub = serde_json::json!({
                "topic": d.topic,
                "updated": d.updated_at.to_rfc3339(),
                "touched": d.touched_at.to_rfc3339(),
                "acs": acs::acs_map(chatid::acs_for_role(d.role)),
                "public": public,
                "private": d.prefs.wire(),
                "seq": d.seq,
                "read": d.read,
                "recv": d.recv,
            });
            if let Some(peer) = d.peer_user_id {
                sub.as_object_mut()
                    .unwrap()
                    .insert("user".into(), Value::String(chatid::format_user(peer)));
            }

            if let Some(msg) = &d.last_message {
                let mut last = serde_json::json!({
                    "seq": msg.seq,
                    "from": msg.wire_from(),
                    "ts": msg.ts.to_rfc3339(),
                    "content": msg.wire_content(),
                });
                if let Some(head) = &msg.head {
                    last["head"] = head.clone();
                }
                sub.as_object_mut().unwrap().insert("msg".into(), last);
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

fn grp_meta(
    id: &str,
    ts: DateTime<Utc>,
    group: &GroupChat,
    conv: &crate::domain::Conversation,
) -> WireMsg {
    let title = if group.name.is_empty() {
        group.wire_id()
    } else {
        group.name.clone()
    };
    let mut public = serde_json::json!({
        "fn": title,
        "ln": "",
        "discoverable": group.discoverable,
    });
    if let Some(photo) = &group.photo_file_id {
        if !photo.is_empty() {
            public["photo"] = Value::String(photo.clone());
        }
    }
    WireMsg {
        msg_type: META.into(),
        body: serde_json::json!({
            "id": id,
            "topic": group.wire_id(),
            "ts": ts.to_rfc3339(),
            "desc": {
                "created": group.created_at.to_rfc3339(),
                "updated": group.updated_at.to_rfc3339(),
                "touched": conv.updated_at.to_rfc3339(),
                "acs": acs::acs_map(acs::OWNER_BITS),
                "public": public,
                "seq": conv.seq,
            },
        }),
    }
}

fn fnd_search_meta(id: &str, ts: DateTime<Utc>, users: &[User], groups: &[GroupChat]) -> WireMsg {
    let mut subs = Vec::new();
    for u in users {
        subs.push(serde_json::json!({
            "topic": u.wire_id(),
            "updated": u.updated_at.to_rfc3339(),
            "touched": u.updated_at.to_rfc3339(),
            "public": u.public_wire(),
        }));
    }
    for g in groups {
        let title = if g.name.is_empty() {
            g.wire_id()
        } else {
            g.name.clone()
        };
        let mut public = serde_json::json!({
            "fn": title,
            "ln": "",
            "discoverable": true,
        });
        public["photo"] = match &g.photo_file_id {
            Some(photo) => Value::String(photo.clone()),
            None => Value::Null,
        };
        subs.push(serde_json::json!({
            "topic": g.wire_id(),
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn head_body(head: Value) -> Map<String, Value> {
        let mut body = Map::new();
        body.insert("head".into(), head);
        body
    }

    #[test]
    fn head_forward_ok() {
        let body = head_body(json!({
            "forward": { "from": "usr12", "name": "Иван" }
        }));
        let head = head_from_body(&body).expect("valid");
        assert!(head.is_some());
    }

    #[test]
    fn head_forward_rejects_bad_from() {
        let body = head_body(json!({ "forward": { "from": "p2p_1" } }));
        assert!(head_from_body(&body).is_err());
    }

    #[test]
    fn head_forward_rejects_non_object() {
        let body = head_body(json!({ "forward": "usr1" }));
        assert!(head_from_body(&body).is_err());
    }

    #[test]
    fn head_reply_still_ok() {
        let body = head_body(json!({ "reply": 7 }));
        let head = head_from_body(&body).expect("valid");
        assert!(head.is_some());
    }
}
