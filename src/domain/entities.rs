use chrono::{DateTime, Utc};
use serde_json::Value;
use std::collections::HashMap;

use crate::protocol::chatid;

#[derive(Debug, Clone)]
pub struct EmailOtp {
    pub email: String,
    pub code: String,
    pub expires_at: DateTime<Utc>,
    pub sent_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct User {
    pub id: i32,
    #[allow(dead_code)]
    pub email: String,
    pub username: String,
    pub name: String,
    pub surname: String,
    pub photo_file_id: Option<String>,
    pub last_seen_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl User {
    pub fn wire_id(&self) -> String {
        chatid::format_user(self.id)
    }

    pub fn public_wire(&self) -> Value {
        let mut v = serde_json::json!({
            "fn": self.name,
            "ln": self.surname,
            "un": self.username,
        });
        if let Some(obj) = v.as_object_mut() {
            obj.insert(
                "photo".into(),
                match &self.photo_file_id {
                    Some(photo) => Value::String(photo.clone()),
                    None => Value::Null,
                },
            );
            if let Some(seen) = self.last_seen_at {
                obj.insert("seen".into(), Value::String(seen.to_rfc3339()));
            }
        }
        v
    }

    pub fn display_title(&self) -> String {
        let full = format!("{} {}", self.name.trim(), self.surname.trim())
            .trim()
            .to_string();
        if !full.is_empty() {
            full
        } else if !self.username.is_empty() {
            self.username.clone()
        } else {
            self.wire_id()
        }
    }
}

#[derive(Debug, Clone)]
pub struct AuthToken {
    pub token: String,
    pub user_id: i32,
    pub expires_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct Message {
    #[allow(dead_code)]
    pub conversation_id: i64,
    pub topic: String,
    pub from_user_id: i32,
    pub seq: i32,
    pub ts: DateTime<Utc>,
    pub text: String,
    pub content: Value,
    pub head: Option<Value>,
}

impl Message {
    pub fn wire_content(&self) -> Value {
        let empty = match &self.content {
            Value::Null => true,
            Value::Object(m) => m.is_empty(),
            _ => false,
        };
        if empty {
            serde_json::json!({ "text": self.text })
        } else {
            self.content.clone()
        }
    }

    pub fn wire_from(&self) -> String {
        chatid::format_user(self.from_user_id)
    }
}

#[derive(Debug, Clone)]
pub struct Conversation {
    pub id: i64,
    pub kind: i16,
    pub user_lo: Option<i32>,
    pub user_hi: Option<i32>,
    pub group_id: Option<i32>,
    pub seq: i32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub members: HashMap<i32, bool>,
}

impl Conversation {
    pub fn topic(&self) -> String {
        chatid::topic_for_conversation(self.kind, self.user_lo, self.user_hi, self.group_id)
            .unwrap_or_default()
    }
}

#[derive(Debug, Clone)]
pub struct GroupChat {
    pub id: i32,
    #[allow(dead_code)]
    pub creator_id: i32,
    pub name: String,
    pub discoverable: bool,
    pub photo_file_id: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl GroupChat {
    pub fn wire_id(&self) -> String {
        chatid::format_group(self.id)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DialogPrefs {
    pub muted: bool,
    pub pinned: bool,
    pub archived: bool,
}

impl DialogPrefs {
    pub fn wire(&self) -> Value {
        serde_json::json!({
            "muted": self.muted,
            "pinned": self.pinned,
            "arch": self.archived,
        })
    }
}

#[derive(Debug, Clone)]
pub struct Dialog {
    #[allow(dead_code)]
    pub user_id: i32,
    pub conversation_id: i64,
    pub topic: String,
    pub peer_user_id: Option<i32>,
    pub title: String,
    pub username: String,
    pub photo_file_id: Option<String>,
    pub peer_last_seen_at: Option<DateTime<Utc>>,
    pub prefs: DialogPrefs,
    pub role: i16,
    pub seq: i32,
    pub read: i32,
    pub recv: i32,
    pub last_message: Option<Message>,
    pub updated_at: DateTime<Utc>,
    pub touched_at: DateTime<Utc>,
}

pub const PROTOCOL_VER: i32 = 1;

/// Максимальный размер текста {pub} (байты)
pub const MAX_MESSAGE_SIZE: i64 = 262_144;

/// Максимум участников группы
pub const MAX_SUBSCRIBER_COUNT: i32 = 128;

/// Клиентский build ниже - 426 на {hi}/{login}
pub const MIN_CLIENT_BUILD: i32 = 1;

/// Клиентский build ниже - мягкий баннер
pub const LATEST_CLIENT_BUILD: i32 = 1;


pub fn parse_client_build(value: Option<&Value>) -> i32 {
    value
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .clamp(0, i32::MAX as i64) as i32
}

pub fn client_outdated(client_build: i32) -> bool {
    client_build < MIN_CLIENT_BUILD
}

#[derive(Debug, Clone)]
pub struct ServerInfo {
    pub max_file_upload_size: i64,
    pub max_part_size: i32,
    pub max_parallel_parts: i32,
    pub staging_ttl_seconds: i64,
}

impl ServerInfo {
    pub fn params(&self) -> Value {
        serde_json::json!({
            "ver": PROTOCOL_VER,
            "maxFileUploadSize": self.max_file_upload_size,
            "maxMessageSize": MAX_MESSAGE_SIZE,
            "maxSubscriberCount": MAX_SUBSCRIBER_COUNT,
            "maxPartSize": self.max_part_size,
            "maxParallelParts": self.max_parallel_parts,
            "stagingTtlSeconds": self.staging_ttl_seconds,
            "minBuild": MIN_CLIENT_BUILD,
            "latestBuild": LATEST_CLIENT_BUILD,
        })
    }
}

#[cfg(test)]
mod client_build_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parse_number_only() {
        assert_eq!(parse_client_build(Some(&json!(12))), 12);
        assert_eq!(parse_client_build(Some(&json!("7"))), 0);
        assert_eq!(parse_client_build(None), 0);
    }

    #[test]
    fn outdated_is_strict_less() {
        assert!(client_outdated(MIN_CLIENT_BUILD - 1));
        assert!(!client_outdated(MIN_CLIENT_BUILD));
    }
}
