use chrono::{DateTime, Utc};
use serde_json::Value;

pub const MIME_ALLOWLIST: &[&str] = &[
    "image/jpeg",
    "image/png",
    "image/webp",
    "image/gif",
    "video/mp4",
    "audio/mpeg",
    "audio/ogg",
    "audio/mp4",
    "application/pdf",
    "application/octet-stream",
];

pub const MIN_PART_SIZE: i32 = 4096;

pub const THUMB_MAX_EDGE: u32 = 320;

pub const MEDIA_CONTENT_KEYS: &[&str] = &["image", "video", "audio", "file"];

pub fn mime_thumbable(mime: &str) -> bool {
    let m = normalize_mime(mime);
    m.starts_with("image/") || m.starts_with("video/")
}

pub fn normalize_mime(raw: &str) -> String {
    raw.split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
}

pub fn mime_allowed(mime: &str) -> bool {
    MIME_ALLOWLIST.contains(&normalize_mime(mime).as_str())
}

pub fn clamp_part_size(requested: Option<i64>, default: i32, max: i32) -> i32 {
    let max = max.max(MIN_PART_SIZE);
    let want = requested.filter(|v| *v > 0).unwrap_or(default as i64);
    want.clamp(MIN_PART_SIZE as i64, max as i64) as i32
}

pub fn part_count(size: i64, part_size: i32) -> i32 {
    if size <= 0 || part_size <= 0 {
        return 0;
    }
    let ps = part_size as i64;
    ((size + ps - 1) / ps) as i32
}

pub fn expected_part_len(size: i64, part_size: i32, index: u32) -> Option<usize> {
    let count = part_count(size, part_size);
    if index as i64 >= count as i64 {
        return None;
    }
    let ps = part_size as i64;
    let start = index as i64 * ps;
    Some((size - start).min(ps) as usize)
}

pub fn sanitize_file_name(raw: &str) -> String {
    let last = raw.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = last.chars().filter(|c| !c.is_control()).collect();
    cleaned.trim().chars().take(255).collect()
}

#[derive(Debug, Clone)]
pub struct FileRecord {
    pub id: String,
    pub owner_user_id: i32,
    pub mime: String,
    pub name: String,
    pub size: i64,
    #[allow(dead_code)]
    pub sha256: String,
    pub storage_path: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct UploadSession {
    pub id: String,
    pub owner_user_id: i32,
    pub mime: String,
    pub name: String,
    pub size: i64,
    pub part_size: i32,
    pub part_count: i32,
    pub fingerprint: String,
    pub received: Vec<bool>,
    pub staging_dir: String,
    pub expires_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
}

impl UploadSession {
    pub fn is_complete(&self) -> bool {
        self.received.len() == self.part_count as usize && self.received.iter().all(|r| *r)
    }

    pub fn is_expired(&self, now: DateTime<Utc>) -> bool {
        self.expires_at <= now
    }
}

pub fn is_e2e_content(content: &Value) -> bool {
    content
        .as_object()
        .and_then(|m| m.get("e2e"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

pub fn content_media_refs(content: &Value) -> Result<Vec<String>, &'static str> {
    if is_e2e_content(content) {
        return Ok(Vec::new());
    }
    let Value::Object(map) = content else {
        return Ok(Vec::new());
    };
    let mut refs = Vec::new();
    for key in MEDIA_CONTENT_KEYS {
        let Some(v) = map.get(*key) else {
            continue;
        };
        let Value::Object(obj) = v else {
            return Err("media content must be an object");
        };
        match obj.get("ref") {
            Some(Value::String(s)) if !s.trim().is_empty() => refs.push(s.trim().to_string()),
            _ => return Err("media content requires ref"),
        }
        match obj.get("thumb") {
            None | Some(Value::Null) => {}
            Some(Value::String(s)) if !s.trim().is_empty() => refs.push(s.trim().to_string()),
            Some(_) => return Err("invalid thumb"),
        }
    }
    refs.sort();
    refs.dedup();
    Ok(refs)
}

pub fn content_preview(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Object(map) => {
            if is_e2e_content(content) {
                return "[Сообщение]".into();
            }
            if let Some(Value::String(t)) = map.get("text")
                && !t.is_empty()
            {
                return t.clone();
            }
            if map.contains_key("image") {
                "[Фото]".into()
            } else if map.contains_key("video") {
                "[Видео]".into()
            } else if map.contains_key("audio") {
                "[Аудио]".into()
            } else if map.contains_key("file") {
                "[Файл]".into()
            } else {
                String::new()
            }
        }
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn part_math() {
        assert_eq!(part_count(10, 4), 3);
        assert_eq!(expected_part_len(10, 4, 2), Some(2));
        assert_eq!(expected_part_len(10, 4, 3), None);
        assert_eq!(clamp_part_size(Some(1), 262144, 524288), MIN_PART_SIZE);
        assert_eq!(clamp_part_size(None, 262144, 524288), 262144);
        assert_eq!(clamp_part_size(Some(i64::MAX), 262144, 524288), 524288);
    }

    #[test]
    fn mime_and_refs() {
        assert!(mime_allowed("Image/JPEG; q=1"));
        assert!(!mime_allowed("text/html"));
        assert!(mime_thumbable("image/png"));
        assert!(mime_thumbable("video/mp4"));
        assert!(!mime_thumbable("application/pdf"));
        let c = serde_json::json!({"image": {"ref": "f1", "thumb": "f2"}, "text": "hi"});
        assert_eq!(content_media_refs(&c).unwrap(), vec!["f1", "f2"]);
        assert!(content_media_refs(&serde_json::json!({"image": {}})).is_err());
        assert_eq!(content_preview(&c), "hi");
        assert_eq!(
            content_preview(&serde_json::json!({"file": {"ref": "x"}})),
            "[Файл]"
        );
        assert_eq!(
            content_preview(&serde_json::json!({"e2e": true, "n": "a", "ct": "b", "mac": "c"})),
            "[Сообщение]"
        );
    }
}
