use chrono::{DateTime, Utc};
use serde_json::Value;
use std::collections::HashMap;

#[derive(Debug, Clone)]
pub struct EmailOtp {
    pub email: String,
    pub code: String,
    pub expires_at: DateTime<Utc>,
    pub sent_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct User {
    pub id: String,
    pub email: String,
    pub username: String,
    pub public: Value,
    pub private: Value,
    pub tags: Vec<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct AuthToken {
    pub token: String,
    pub user_id: String,
    pub expires_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct Message {
    pub chat_id: String,
    pub from: String,
    pub seq: i32,
    pub ts: DateTime<Utc>,
    pub head: Option<Value>,
    pub content: Value,
}

#[derive(Debug, Clone)]
pub struct ChatRecord {
    pub id: String,
    pub seq: i32,
    pub subscribers: HashMap<String, bool>,
    pub public: Value,
    pub private: Value,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct Contact {
    pub chat_id: String,
    pub user: String,
    pub acs: Value,
    pub public: Value,
    pub seq: i32,
    pub read: i32,
    pub recv: i32,
    pub updated_at: DateTime<Utc>,
    pub touched_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct ServerInfo {
    pub ver: String,
    pub build: String,
    pub max_file_upload_size: i64,
    pub max_message_size: i64,
    pub max_subscriber_count: i32,
    pub max_tag_count: i32,
    pub max_tag_length: i32,
    pub min_tag_length: i32,
}

impl ServerInfo {
    pub fn params(&self) -> Value {
        serde_json::json!({
            "ver": self.ver,
            "build": self.build,
            "maxFileUploadSize": self.max_file_upload_size,
            "maxMessageSize": self.max_message_size,
            "maxSubscriberCount": self.max_subscriber_count,
            "maxTagCount": self.max_tag_count,
            "maxTagLength": self.max_tag_length,
            "minTagLength": self.min_tag_length,
        })
    }
}
