use crate::application::packet::{Dispatcher, SessionCtx, needs_follow_up_before_ctrl};
use crate::domain::{PushEnqueue, PushNotify, RealtimeDispatcher, Store, content_preview};
use crate::infrastructure::ProcessMetrics;
use crate::protocol::{self, LEAVE, META, PRES, PUB, SET, SUB, chatid};
use async_trait::async_trait;
use axum::extract::ws::{Message, WebSocket};
use axum::extract::{Query, State, WebSocketUpgrade};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use chrono::{DateTime, Utc};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tokio::sync::{Mutex, RwLock, mpsc};

#[derive(Debug, Clone)]
pub enum WsOut {
    Binary(Vec<u8>),
}

#[derive(Clone)]
pub struct Hub {
    pub apikey: String,
    pub dispatcher: Dispatcher,
    pub store: Arc<dyn Store>,
    pub push: Arc<dyn PushEnqueue>,
    pub metrics: Arc<ProcessMetrics>,
    inner: Arc<HubInner>,
}

struct HubInner {
    chat_subs: RwLock<HashMap<String, HashSet<u64>>>,
    sessions: Mutex<HashMap<u64, mpsc::Sender<WsOut>>>,
    session_users: Mutex<HashMap<u64, String>>,
    session_device_tokens: Mutex<HashMap<u64, (String, String)>>,
    user_sessions: RwLock<HashMap<String, HashSet<u64>>>,
    next_id: Mutex<u64>,
}

#[derive(Default)]
struct PresenceChanges {
    online: Option<String>,
    offline: Option<String>,
}

impl Hub {
    pub fn new(
        apikey: String,
        dispatcher: Dispatcher,
        store: Arc<dyn Store>,
        push: Arc<dyn PushEnqueue>,
        metrics: Arc<ProcessMetrics>,
    ) -> Self {
        Self {
            apikey,
            dispatcher,
            store,
            push,
            metrics,
            inner: Arc::new(HubInner {
                chat_subs: RwLock::new(HashMap::new()),
                sessions: Mutex::new(HashMap::new()),
                session_users: Mutex::new(HashMap::new()),
                session_device_tokens: Mutex::new(HashMap::new()),
                user_sessions: RwLock::new(HashMap::new()),
                next_id: Mutex::new(1),
            }),
        }
    }

    async fn remember_device_token(&self, sid: u64, token: &str, platform: &str) {
        if token.is_empty() {
            return;
        }
        self.inner
            .session_device_tokens
            .lock()
            .await
            .insert(sid, (token.to_string(), platform.to_string()));
    }

    async fn persist_device_token_for_user(&self, sid: u64, user_wire: &str) {
        let Some(uid) = chatid::parse_user(user_wire) else {
            return;
        };
        let stored = self
            .inner
            .session_device_tokens
            .lock()
            .await
            .get(&sid)
            .cloned();
        let Some((token, platform)) = stored else {
            return;
        };
        if let Err(e) = self.store.upsert_device_token(uid, &token, &platform).await {
            tracing::warn!(error = %e, user = %user_wire, "device FID save failed");
        }
    }

    async fn is_online(&self, user_wire: &str) -> bool {
        let users = self.inner.user_sessions.read().await;
        users
            .get(user_wire)
            .map(|set| !set.is_empty())
            .unwrap_or(false)
    }

    async fn notify_offline_peers(
        &self,
        sender_wire: &str,
        peer_wires: &[String],
        topic: &str,
        preview: &str,
        seq: i32,
    ) {
        for peer in peer_wires {
            if peer == sender_wire {
                continue;
            }
            if self.is_online(peer).await {
                continue;
            }
            let Some(uid) = chatid::parse_user(peer) else {
                continue;
            };
            match self.store.dialog_muted(uid, topic).await {
                Ok(true) => continue,
                Ok(false) => {}
                Err(e) => tracing::warn!(
                    error = %e,
                    user = %peer,
                    topic,
                    "dialog_muted check failed, sending push"
                ),
            }
            let job = PushNotify {
                user_id: uid,
                title: "VooSu".into(),
                body: preview.to_string(),
                topic: topic.to_string(),
                seq,
            };
            if let Err(e) = self.push.enqueue_message_notify(&job).await {
                tracing::warn!(
                    error = %e,
                    user = %peer,
                    topic,
                    seq,
                    "push enqueue failed"
                );
            }
        }
    }

    async fn register_session(&self, tx: mpsc::Sender<WsOut>) -> u64 {
        let mut next = self.inner.next_id.lock().await;
        let id = *next;
        *next += 1;
        self.inner.sessions.lock().await.insert(id, tx);
        id
    }

    async fn set_session_user(&self, sid: u64, user_id: &str) -> PresenceChanges {
        let mut changes = PresenceChanges::default();
        if user_id.is_empty() {
            return changes;
        }
        let previous = {
            let mut map = self.inner.session_users.lock().await;
            map.insert(sid, user_id.to_string())
        };
        let mut users = self.inner.user_sessions.write().await;
        if let Some(prev) = previous
            && prev != user_id
            && let Some(set) = users.get_mut(&prev)
        {
            set.remove(&sid);
            if set.is_empty() {
                users.remove(&prev);
                changes.offline = Some(prev);
            }
        }
        let entry = users.entry(user_id.to_string()).or_default();
        let went_online = entry.is_empty();
        entry.insert(sid);
        if went_online {
            changes.online = Some(user_id.to_string());
        }
        changes
    }

    async fn remove_session(&self, sid: u64) -> PresenceChanges {
        let mut changes = PresenceChanges::default();
        self.inner.sessions.lock().await.remove(&sid);
        self.inner.session_device_tokens.lock().await.remove(&sid);
        let user_id = self.inner.session_users.lock().await.remove(&sid);
        if let Some(uid) = user_id {
            let mut users = self.inner.user_sessions.write().await;
            if let Some(set) = users.get_mut(&uid) {
                set.remove(&sid);
                if set.is_empty() {
                    users.remove(&uid);
                    changes.offline = Some(uid);
                }
            }
        }
        let mut subs = self.inner.chat_subs.write().await;
        for set in subs.values_mut() {
            set.remove(&sid);
        }
        subs.retain(|_, v| !v.is_empty());
        changes
    }

    async fn session_count(&self, user_wire: &str) -> usize {
        let users = self.inner.user_sessions.read().await;
        users.get(user_wire).map(|s| s.len()).unwrap_or(0)
    }

    async fn subscribe_chat(&self, sid: u64, chat_id: &str) {
        if chat_id.is_empty() {
            return;
        }
        let mut subs = self.inner.chat_subs.write().await;
        subs.entry(chat_id.to_string()).or_default().insert(sid);
    }

    async fn unsubscribe_chat(&self, sid: u64, chat_id: &str) {
        if chat_id.is_empty() {
            return;
        }
        let mut subs = self.inner.chat_subs.write().await;
        if let Some(set) = subs.get_mut(chat_id) {
            set.remove(&sid);
            if set.is_empty() {
                subs.remove(chat_id);
            }
        }
    }

    async fn broadcast(&self, chat_id: &str, raw: Vec<u8>, except: u64) {
        let targets: Vec<u64> = {
            let subs = self.inner.chat_subs.read().await;
            subs.get(chat_id)
                .map(|s| s.iter().copied().filter(|id| *id != except).collect())
                .unwrap_or_default()
        };
        let sessions = self.inner.sessions.lock().await;
        for id in targets {
            if let Some(tx) = sessions.get(&id) {
                let _ = tx.try_send(WsOut::Binary(raw.clone()));
            }
        }
    }

    async fn deliver_me_pres(&self, user_ids: &[String], raw: Vec<u8>, except: u64) {
        let me_subs = {
            let subs = self.inner.chat_subs.read().await;
            subs.get(chatid::ME).cloned().unwrap_or_default()
        };
        if me_subs.is_empty() {
            return;
        }
        let users = self.inner.user_sessions.read().await;
        let mut targets = HashSet::new();
        for uid in user_ids {
            if let Some(sids) = users.get(uid) {
                for sid in sids {
                    if *sid != except && me_subs.contains(sid) {
                        targets.insert(*sid);
                    }
                }
            }
        }
        drop(users);
        let sessions = self.inner.sessions.lock().await;
        for id in targets {
            if let Some(tx) = sessions.get(&id) {
                let _ = tx.try_send(WsOut::Binary(raw.clone()));
            }
        }
    }

    async fn send_to_session(&self, sid: u64, raw: Vec<u8>) {
        let sessions = self.inner.sessions.lock().await;
        if let Some(tx) = sessions.get(&sid) {
            let _ = tx.try_send(WsOut::Binary(raw));
        }
    }

    fn encode_me_pres(topic: &str, what: &str) -> Option<Vec<u8>> {
        Self::encode_me_pres_at(topic, what, Utc::now())
    }

    fn encode_me_pres_at(topic: &str, what: &str, ts: DateTime<Utc>) -> Option<Vec<u8>> {
        let mut body = serde_json::json!({
            "topic": chatid::ME,
            "src": topic,
            "what": what,
            "ts": ts.to_rfc3339(),
        });
        if what == "off" {
            body["ls"] = serde_json::Value::String(ts.to_rfc3339());
        }
        protocol::encode(PRES, &body).ok()
    }

    async fn emit_presence_changes(&self, changes: PresenceChanges) {
        if let Some(user_wire) = changes.online.as_deref() {
            self.broadcast_user_presence(user_wire, "on").await;
        }
        if let Some(user_wire) = changes.offline.as_deref() {
            self.mark_last_seen(user_wire).await;
            self.broadcast_user_presence(user_wire, "off").await;
        }
    }

    async fn mark_last_seen(&self, user_wire: &str) {
        let Some(uid) = chatid::parse_user(user_wire) else {
            return;
        };
        if let Err(e) = self.store.update_last_seen(uid, Utc::now()).await {
            tracing::warn!(error = %e, user = %user_wire, "last_seen update failed");
        }
    }

    async fn broadcast_user_presence(&self, user_wire: &str, what: &str) {
        let Some(peer_id) = chatid::parse_user(user_wire) else {
            return;
        };
        let viewers = self
            .store
            .p2p_viewers_of_peer(peer_id)
            .await
            .unwrap_or_default();
        for (viewer_id, topic) in viewers {
            let Some(raw) = Self::encode_me_pres(&topic, what) else {
                continue;
            };
            let viewer_wire = chatid::format_user(viewer_id);
            self.deliver_me_pres(&[viewer_wire], raw, 0).await;
        }
    }

    async fn notify_group_meta_upd(&self, gid: i32, group_topic: &str, except_user: &str) {
        let members = self.store.list_group_members(gid).await.unwrap_or_default();
        let wires: Vec<String> = members
            .into_iter()
            .map(|(uid, _)| chatid::format_user(uid))
            .filter(|w| w != except_user)
            .collect();
        if wires.is_empty() {
            return;
        }
        let Some(raw) = Self::encode_me_pres(group_topic, "upd") else {
            return;
        };
        self.deliver_me_pres(&wires, raw, 0).await;
    }

    async fn send_online_snapshot(&self, sid: u64, user_wire: &str) {
        let Some(user_id) = chatid::parse_user(user_wire) else {
            return;
        };
        let dialogs = self.store.dialogs(user_id).await.unwrap_or_default();
        for d in dialogs {
            let Some(peer) = d.peer_user_id else {
                continue;
            };
            let peer_wire = chatid::format_user(peer);
            if self.session_count(&peer_wire).await == 0 {
                continue;
            }
            if let Some(raw) = Self::encode_me_pres(&d.topic, "on") {
                self.send_to_session(sid, raw).await;
            }
        }
    }
}

#[async_trait]
impl RealtimeDispatcher for Hub {
    async fn broadcast_raw(&self, chat_id: &str, raw: Vec<u8>, except_session: u64) {
        self.broadcast(chat_id, raw, except_session).await;
    }

    async fn deliver_me_pres_raw(&self, user_wires: &[String], raw: Vec<u8>, except_session: u64) {
        self.deliver_me_pres(user_wires, raw, except_session).await;
    }
}

#[derive(Debug, Deserialize)]
pub struct ChannelQuery {
    apikey: Option<String>,
    auth: Option<String>,
    secret: Option<String>,
}

pub async fn channels_handler(
    ws: WebSocketUpgrade,
    Query(q): Query<ChannelQuery>,
    State(hub): State<Hub>,
) -> impl IntoResponse {
    let key = q.apikey.unwrap_or_default();
    if key.is_empty() || key != hub.apikey {
        tracing::warn!("websocket отклонён: неверный apikey");
        return StatusCode::UNAUTHORIZED.into_response();
    }

    let mut user_id = String::new();
    if q.auth.as_deref() == Some("token") {
        let secret = q.secret.unwrap_or_default();
        match hub.store.token_by_value(&secret).await {
            Ok(tok) => user_id = crate::protocol::chatid::format_user(tok.user_id),
            Err(_) => {
                tracing::warn!("websocket отклонён: неверный token");
                return StatusCode::UNAUTHORIZED.into_response();
            }
        }
    }

    ws.on_upgrade(move |socket| handle_socket(socket, hub, user_id))
        .into_response()
}

async fn handle_socket(socket: WebSocket, hub: Hub, mut user_id: String) {
    let mut client_build: i32 = 0;
    let (mut sink, mut stream) = socket.split();
    let (tx, mut rx) = mpsc::channel::<WsOut>(32);
    let sid = hub.register_session(tx.clone()).await;
    hub.metrics.inc_ws_connect();
    if !user_id.is_empty() {
        let changes = hub.set_session_user(sid, &user_id).await;
        hub.emit_presence_changes(changes).await;
    }
    tracing::info!(sid, user = %user_id, "websocket подключён");

    let writer = tokio::spawn(async move {
        while let Some(out) = rx.recv().await {
            let frame = match out {
                WsOut::Binary(raw) => Message::Binary(raw.into()),
            };
            if sink.send(frame).await.is_err() {
                break;
            }
        }
    });

    while let Some(Ok(msg)) = stream.next().await {
        let data = match msg {
            Message::Binary(d) => d,
            Message::Ping(_) | Message::Pong(_) => continue,
            Message::Close(_) => break,
            Message::Text(_) => {
                hub.metrics.inc_ws_bad_packet();
                tracing::warn!(sid, "текстовый кадр запрещён");
                break;
            }
        };
        if data.len() >= 4 && data[..4] == *protocol::binary::MAGIC_UP {
            let result = hub
                .dispatcher
                .handle_binary(
                    SessionCtx {
                        user_id: user_id.clone(),
                        client_build,
                    },
                    &data,
                )
                .await;
            send_ctrl_and_binary(&tx, &result, true).await;
            continue;
        }
        if data.len() >= 4 && data[..4] == *protocol::binary::MAGIC_DP {
            continue;
        }
        match protocol::decode(&data) {
            Ok((pkt_type, _)) if pkt_type == "ping" => {
                tracing::debug!(sid, kind = "ping", len = data.len(), "вх");
                if let Ok(raw) = protocol::encode("ping", &serde_json::json!({})) {
                    let _ = tx.send(WsOut::Binary(raw)).await;
                }
                continue;
            }
            Ok((pkt_type, body)) => {
                tracing::debug!(sid, kind = %pkt_type, len = data.len(), "вх");
                if pkt_type == protocol::HI {
                    client_build = crate::domain::parse_client_build(body.get("build"));
                }
                let result = hub
                    .dispatcher
                    .handle(
                        SessionCtx {
                            user_id: user_id.clone(),
                            client_build,
                        },
                        &pkt_type,
                        &body,
                    )
                    .await;

                if let Some(dev) = result.device_token.as_deref() {
                    let platf = result.device_platform.as_deref().unwrap_or("");
                    hub.remember_device_token(sid, dev, platf).await;
                    if !user_id.is_empty() {
                        hub.persist_device_token_for_user(sid, &user_id).await;
                    }
                }

                if let Some(uid) = result.user_id.clone() {
                    user_id = uid;
                    let changes = hub.set_session_user(sid, &user_id).await;
                    hub.emit_presence_changes(changes).await;
                    hub.persist_device_token_for_user(sid, &user_id).await;
                }

                let before = needs_follow_up_before_ctrl(&pkt_type, &result.follow_up);
                if before {
                    send_follow_up(
                        &hub,
                        &tx,
                        sid,
                        &pkt_type,
                        &result.follow_up,
                        &result.me_pres_users,
                    )
                    .await;
                }

                send_ctrl_and_binary(&tx, &result, pkt_type == protocol::UP).await;

                if result.ctrl.code >= 400 {
                    hub.metrics.inc_ws_ctrl_error();
                }
                if pkt_type == PUB {
                    if result.ctrl.code == 429 {
                        hub.metrics.inc_pub_rate_limited();
                    } else if (200..300).contains(&result.ctrl.code) {
                        hub.metrics.inc_pub_accepted();
                    }
                }

                if (200..300).contains(&result.ctrl.code) && pkt_type == SUB {
                    hub.subscribe_chat(sid, &result.ctrl.chat_id).await;
                    if result.ctrl.chat_id == chatid::ME && !user_id.is_empty() {
                        hub.send_online_snapshot(sid, &user_id).await;
                    }
                }
                if (200..300).contains(&result.ctrl.code) && pkt_type == LEAVE {
                    hub.unsubscribe_chat(sid, &result.ctrl.chat_id).await;
                }

                if (200..300).contains(&result.ctrl.code) && pkt_type == SET && !user_id.is_empty()
                {
                    if result.ctrl.chat_id == chatid::ME {
                        hub.broadcast_user_presence(&user_id, "upd").await;
                    } else if result
                        .follow_up
                        .iter()
                        .any(|m| m.msg_type == META && m.body.pointer("/desc/public").is_some())
                        && let Some(gid) = chatid::parse_group(&result.ctrl.chat_id)
                    {
                        hub.notify_group_meta_upd(gid, &result.ctrl.chat_id, &user_id)
                            .await;
                    }
                }

                if (200..300).contains(&result.ctrl.code)
                    && pkt_type == PUB
                    && !user_id.is_empty()
                    && !result.me_pres_users.is_empty()
                {
                    let topic = result.ctrl.chat_id.clone();
                    let seq = result
                        .ctrl
                        .params
                        .as_ref()
                        .and_then(|p| p.get("seq"))
                        .and_then(|v| v.as_i64())
                        .unwrap_or(0) as i32;
                    let preview = result
                        .follow_up
                        .iter()
                        .find(|m| m.msg_type == protocol::DATA)
                        .and_then(|m| m.body.get("content"))
                        .map(content_preview)
                        .unwrap_or_default();
                    hub.notify_offline_peers(
                        &user_id,
                        &result.me_pres_users,
                        &topic,
                        &preview,
                        seq,
                    )
                    .await;
                }

                if !before {
                    send_follow_up(
                        &hub,
                        &tx,
                        sid,
                        &pkt_type,
                        &result.follow_up,
                        &result.me_pres_users,
                    )
                    .await;
                }
            }
            Err(e) => {
                hub.metrics.inc_ws_bad_packet();
                tracing::warn!(sid, error = %e, "плохой пакет");
                break;
            }
        }
    }

    let changes = hub.remove_session(sid).await;
    hub.emit_presence_changes(changes).await;
    hub.metrics.inc_ws_disconnect();
    writer.abort();
    tracing::info!(sid, "websocket отключён");
}

async fn send_follow_up(
    hub: &Hub,
    tx: &mpsc::Sender<WsOut>,
    sid: u64,
    pkt_type: &str,
    follow_up: &[crate::application::packet::Outbound],
    me_pres_users: &[String],
) {
    for msg in follow_up {
        match protocol::encode(&msg.msg_type, &msg.body) {
            Ok(raw) => {
                if msg.msg_type == protocol::PRES && !me_pres_users.is_empty() {
                    RealtimeDispatcher::deliver_me_pres_raw(hub, me_pres_users, raw, 0).await;
                    continue;
                }
                if pkt_type == protocol::NOTE
                    && msg.msg_type == protocol::INFO
                    && let Some(chat_id) = msg.body.get("topic").and_then(|v| v.as_str())
                {
                    RealtimeDispatcher::broadcast_raw(hub, chat_id, raw, sid).await;
                    continue;
                }
                if pkt_type == protocol::DEL
                    && msg.msg_type == protocol::PRES
                    && msg.body.get("what").and_then(|v| v.as_str()) == Some("del")
                    && let Some(chat_id) = msg.body.get("topic").and_then(|v| v.as_str())
                {
                    RealtimeDispatcher::broadcast_raw(hub, chat_id, raw, sid).await;
                    continue;
                }
                if tx.try_send(WsOut::Binary(raw.clone())).is_err() {
                    tracing::warn!(sid, "ws outbound queue full; drop follow-up");
                }
                if pkt_type == PUB
                    && msg.msg_type == protocol::DATA
                    && let Some(chat_id) = msg.body.get("topic").and_then(|v| v.as_str())
                {
                    RealtimeDispatcher::broadcast_raw(hub, chat_id, raw, sid).await;
                }
            }
            Err(e) => tracing::error!(error = %e, "ошибка encode follow-up"),
        }
    }
}

async fn send_ctrl_and_binary(
    tx: &mpsc::Sender<WsOut>,
    result: &crate::application::packet::PacketResult,
    wait: bool,
) {
    if let Ok(ctrl_raw) = protocol::encode(protocol::CTRL, &result.ctrl.to_value()) {
        if wait {
            let _ = tx.send(WsOut::Binary(ctrl_raw)).await;
        } else {
            let _ = tx.try_send(WsOut::Binary(ctrl_raw));
        }
    }
    for frame in &result.binary {
        if tx.send(WsOut::Binary(frame.clone())).await.is_err() {
            break;
        }
    }
}
