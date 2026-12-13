use crate::domain::{ServerInfo, client_outdated};
use chrono::Utc;
use serde_json::Value;

#[derive(Debug, Clone)]
pub struct HelloResult {
    pub id: String,
    pub code: i32,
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

    pub fn handle(&self, id: &str, client_build: i32) -> HelloResult {
        if client_outdated(client_build) {
            self.upgrade_required(id)
        } else {
            HelloResult {
                id: id.to_string(),
                code: 201,
                ts: Utc::now(),
                params: self.info.params(),
            }
        }
    }

    pub fn upgrade_required(&self, id: &str) -> HelloResult {
        HelloResult {
            id: id.to_string(),
            code: 426,
            ts: Utc::now(),
            params: self.info.params(),
        }
    }
}
