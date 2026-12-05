use crate::domain::ServerInfo;
use chrono::Utc;
use serde_json::Value;

#[derive(Debug, Clone)]
pub struct HelloResult {
    pub id: String,
    pub code: i32,
    pub text: String,
    pub ts: chrono::DateTime<Utc>,
    pub params: Value,
}

#[derive(Clone)]
pub struct HelloService {
    info: ServerInfo,
}

impl HelloService {
    pub fn new(info: ServerInfo) -> Self {
        Self { info }
    }

    pub fn handle(&self, id: &str) -> HelloResult {
        HelloResult {
            id: id.to_string(),
            code: 201,
            text: "создано".into(),
            ts: Utc::now(),
            params: self.info.params(),
        }
    }
}
