use crate::config::MediaConfig;
use crate::domain::{
    DomainError, MediaStore, UploadSession, clamp_part_size, is_e2e_content, mime_allowed,
    normalize_mime, part_count, sanitize_file_name,
};
use crate::protocol::binary;
use chrono::{DateTime, Utc};
use serde_json::{Map, Value};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct MediaReply {
    pub id: String,
    pub code: i32,
    pub ts: DateTime<Utc>,
    pub params: Option<Value>,
    pub binary: Vec<Vec<u8>>,
}

#[derive(Clone)]
pub struct MediaService {
    store: Arc<dyn MediaStore>,
    cfg: MediaConfig,
    max_file_upload_size: i64,
}

impl MediaService {
    pub fn new(store: Arc<dyn MediaStore>, cfg: MediaConfig, max_file_upload_size: i64) -> Self {
        Self {
            store,
            cfg,
            max_file_upload_size,
        }
    }

    pub async fn handle_up(&self, user_wire: &str, body: &Map<String, Value>) -> MediaReply {
        let id = str_field(body, "id");
        let Some(user_id) = crate::protocol::chatid::parse_user(user_wire) else {
            return reply(&id, 401, None);
        };
        match str_field(body, "what").as_str() {
            "init" => self.init(user_id, &id, body).await,
            "status" => self.status(user_id, &id, body).await,
            "done" => self.done(user_id, &id, body).await,
            "get" => self.get(&id, body).await,
            _ => reply(&id, 400, None),
        }
    }

    pub async fn handle_part(&self, user_wire: &str, raw: &[u8]) -> MediaReply {
        let Some(user_id) = crate::protocol::chatid::parse_user(user_wire) else {
            return reply("", 401, None);
        };
        let part = match binary::decode_up_part(raw) {
            Ok(p) => p,
            Err(e) => {
                tracing::warn!(error = %e, "плохой upload-фрейм");
                return reply("", 400, Some(serde_json::json!({ "what": "part" })));
            }
        };
        let meta = |extra: Option<Value>| {
            let mut m = serde_json::json!({
                "what": "part",
                "uploadId": part.upload_id,
                "part": part.part_index,
            });
            if let (Some(Value::Object(e)), Some(obj)) = (extra, m.as_object_mut()) {
                obj.extend(e);
            }
            m
        };

        if part.payload.len() > self.cfg.max_part_size as usize {
            return reply("", 400, Some(meta(None)));
        }
        match self
            .store
            .put_part(
                &part.upload_id,
                user_id,
                part.part_index,
                part.payload,
                part.crc32,
            )
            .await
        {
            Ok(_) => reply("", 200, Some(meta(None))),
            Err(e) => reply("", code_for(&e), Some(meta(None))),
        }
    }

    async fn init(&self, user_id: i32, id: &str, body: &Map<String, Value>) -> MediaReply {
        let size = body.get("size").and_then(|v| v.as_i64()).unwrap_or(0);
        if size <= 0 || size > self.max_file_upload_size {
            return reply(id, 400, None);
        }
        let mime = normalize_mime(&str_field(body, "mime"));
        if !mime_allowed(&mime) {
            return reply(id, 400, None);
        }
        let name = sanitize_file_name(&str_field(body, "name"));
        let part_size = clamp_part_size(
            body.get("partSize").and_then(|v| v.as_i64()),
            self.cfg.default_part_size,
            self.cfg.max_part_size,
        );
        let fingerprint: String = str_field(body, "fingerprint")
            .trim()
            .chars()
            .take(128)
            .collect();

        if part_count(size, part_size) <= 0 {
            return reply(id, 400, None);
        }

        match self
            .store
            .init_upload(user_id, size, &mime, &name, part_size, &fingerprint)
            .await
        {
            Ok(s) => reply(id, 200, Some(session_params(&s))),
            Err(e) => reply(id, code_for(&e), None),
        }
    }

    async fn status(&self, user_id: i32, id: &str, body: &Map<String, Value>) -> MediaReply {
        let upload_id = str_field(body, "uploadId");
        if upload_id.is_empty() {
            return reply(id, 400, None);
        }
        match self.store.get_upload(&upload_id, user_id).await {
            Ok(s) => reply(
                id,
                200,
                Some(serde_json::json!({
                    "uploadId": s.id,
                    "received": s.received,
                    "expiresAt": s.expires_at.to_rfc3339(),
                })),
            ),
            Err(e) => reply(id, code_for(&e), None),
        }
    }

    async fn done(&self, user_id: i32, id: &str, body: &Map<String, Value>) -> MediaReply {
        let upload_id = str_field(body, "uploadId");
        if upload_id.is_empty() {
            return reply(id, 400, None);
        }
        match self.store.finalize(&upload_id, user_id).await {
            Ok(f) => {
                let mut params = serde_json::json!({
                    "fileId": f.id,
                    "mime": f.mime,
                    "name": f.name,
                    "size": f.size,
                });
                if let Ok(Some(thumb)) = self.store.ensure_thumb(&f.id).await
                    && let Some(obj) = params.as_object_mut()
                {
                    obj.insert("thumb".into(), Value::String(thumb));
                }
                reply(id, 200, Some(params))
            }
            Err(e) => reply(id, code_for(&e), None),
        }
    }

    pub async fn fill_content_thumbs(&self, content: &mut Value) {
        if is_e2e_content(content) {
            return;
        }
        let Value::Object(map) = content else {
            return;
        };
        for key in ["image", "video"] {
            let Some(Value::Object(obj)) = map.get_mut(key) else {
                continue;
            };
            let has_thumb = obj
                .get("thumb")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .is_some();
            if has_thumb {
                continue;
            }
            let Some(file_ref) = obj
                .get("ref")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
            else {
                continue;
            };
            if let Ok(Some(thumb)) = self.store.ensure_thumb(&file_ref).await {
                obj.insert("thumb".into(), Value::String(thumb));
            }
        }
    }

    async fn get(&self, id: &str, body: &Map<String, Value>) -> MediaReply {
        let file_id = str_field(body, "fileId");
        if file_id.is_empty() {
            return reply(id, 400, None);
        }

        let (part_size, part_index) = if body.contains_key("part") {
            let Some(part) = body.get("part").and_then(|v| v.as_i64()) else {
                return reply(id, 400, None);
            };
            if part < 0 || part > u32::MAX as i64 {
                return reply(id, 400, None);
            }
            let ps = clamp_part_size(
                body.get("partSize").and_then(|v| v.as_i64()),
                self.cfg.default_part_size,
                self.cfg.max_part_size,
            );
            (ps as u32, part as u32)
        } else if body.contains_key("offset") {
            let offset = body.get("offset").and_then(|v| v.as_i64()).unwrap_or(-1);
            let ps = clamp_part_size(
                body.get("limit").and_then(|v| v.as_i64()),
                self.cfg.default_part_size,
                self.cfg.max_part_size,
            ) as i64;
            if offset < 0 || offset % ps != 0 || offset / ps > u32::MAX as i64 {
                return reply(id, 400, None);
            }
            (ps as u32, (offset / ps) as u32)
        } else {
            return reply(id, 400, None);
        };

        let rec = match self.store.get_file(&file_id).await {
            Ok(r) => r,
            Err(e) => return reply(id, code_for(&e), None),
        };
        let payload = match self
            .store
            .read_file_part(&file_id, part_index, part_size)
            .await
        {
            Ok(p) => p,
            Err(e) => return reply(id, code_for(&e), None),
        };
        let frame = match binary::encode_down_part(&file_id, part_index, &payload) {
            Ok(f) => f,
            Err(e) => {
                tracing::error!(error = %e, "encode download-фрейма");
                return reply(id, 500, None);
            }
        };

        let mut r = reply(
            id,
            200,
            Some(serde_json::json!({
                "fileId": rec.id,
                "part": part_index,
                "size": rec.size,
                "mime": rec.mime,
                "name": rec.name,
                "partSize": part_size,
                "partCount": part_count(rec.size, part_size as i32),
                "length": payload.len(),
            })),
        );
        r.binary.push(frame);
        r
    }
}

fn session_params(s: &UploadSession) -> Value {
    serde_json::json!({
        "uploadId": s.id,
        "partSize": s.part_size,
        "partCount": s.part_count,
        "received": s.received,
        "expiresAt": s.expires_at.to_rfc3339(),
    })
}

fn reply(id: &str, code: i32, params: Option<Value>) -> MediaReply {
    MediaReply {
        id: id.to_string(),
        code,
        ts: Utc::now(),
        params,
        binary: Vec::new(),
    }
}

fn code_for(e: &DomainError) -> i32 {
    match e {
        DomainError::NotFound => 404,
        DomainError::Forbidden => 403,
        DomainError::BadRequest(_) => 400,
        DomainError::TokenInvalid => 401,
        other => {
            tracing::error!(error = %other, "media store error");
            500
        }
    }
}

fn str_field(body: &Map<String, Value>, key: &str) -> String {
    body.get(key)
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string()
}
