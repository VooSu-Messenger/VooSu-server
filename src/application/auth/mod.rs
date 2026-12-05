mod email;

use crate::config::AuthConfig;
use crate::domain::{AuthToken, DomainError, Store, User};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use chrono::{Duration, Utc};
use rand::RngCore;
use serde_json::{Map, Value};
use std::sync::Arc;

pub use email::{decode_email_secret, normalize_email};

pub const SCHEME_TOKEN: &str = "token";
pub const SCHEME_EMAIL: &str = "email";

#[derive(Debug, Clone)]
pub struct AuthResponse {
    pub id: String,
    pub code: i32,
    pub text: String,
    pub ts: chrono::DateTime<Utc>,
    pub params: Option<Value>,
}

#[derive(Clone)]
pub struct AuthService {
    store: Arc<dyn Store>,
    cfg: AuthConfig,
}

impl AuthService {
    pub fn new(store: Arc<dyn Store>, cfg: AuthConfig) -> Self {
        Self { store, cfg }
    }

    pub async fn handle_login(&self, body: &Map<String, Value>) -> AuthResponse {
        let id = str_field(body, "id");
        let ts = Utc::now();
        let scheme = str_field(body, "scheme");
        let secret = str_field(body, "secret");

        match scheme.as_str() {
            SCHEME_TOKEN => match self.store.token_by_value(&secret).await {
                Ok(tok) => AuthResponse {
                    id,
                    code: 200,
                    text: "ok".into(),
                    ts,
                    params: Some(serde_json::json!({
                        "user": tok.user_id,
                        "token": tok.token,
                        "expires": tok.expires_at.to_rfc3339(),
                    })),
                },
                Err(_) => fail(id, ts, 401, "недействительный токен"),
            },
            SCHEME_EMAIL => match decode_email_secret(&secret) {
                Ok((email, code, request_only)) => {
                    let email = normalize_email(&email);
                    if !is_valid_email(&email) {
                        return fail(id, ts, 400, "некорректный email");
                    }
                    if request_only {
                        self.handle_email_request_code(id, ts, &email).await
                    } else if code.trim().is_empty() {
                        fail(id, ts, 400, "код обязателен")
                    } else {
                        self.handle_email_verify(id, ts, &email, &code).await
                    }
                }
                Err(e) => fail(id, ts, 400, &e),
            },
            _ => fail(id, ts, 501, "схема login не поддерживается"),
        }
    }

    async fn handle_email_request_code(
        &self,
        id: String,
        ts: chrono::DateTime<Utc>,
        email: &str,
    ) -> AuthResponse {
        if let Ok(existing) = self.store.email_otp_by_email(email).await {
            let since = ts - existing.sent_at;
            if since < Duration::seconds(self.cfg.rate_limit_seconds) {
                return fail(id, ts, 429, "код уже отправлен, подождите");
            }
        }

        let code = match self.generate_otp() {
            Ok(c) => c,
            Err(_) => return fail(id, ts, 500, "ошибка генерации кода"),
        };

        let otp = crate::domain::EmailOtp {
            email: email.to_string(),
            code: code.clone(),
            expires_at: ts + Duration::seconds(self.cfg.otp_ttl_seconds),
            sent_at: ts,
        };
        if let Err(e) = self.store.save_email_otp(&otp).await {
            return fail(id, ts, 500, &e.to_string());
        }

        tracing::info!(email = %email, code = %code, "email OTP (dev)");

        AuthResponse {
            id,
            code: 200,
            text: "code sent".into(),
            ts,
            params: Some(serde_json::json!({
                "expires": otp.expires_at.to_rfc3339(),
            })),
        }
    }

    async fn handle_email_verify(
        &self,
        id: String,
        ts: chrono::DateTime<Utc>,
        email: &str,
        code: &str,
    ) -> AuthResponse {
        let otp = match self.store.email_otp_by_email(email).await {
            Ok(o) => o,
            Err(DomainError::UserNotFound) => {
                return fail(id, ts, 401, "код не запрошен или истёк");
            }
            Err(e) => return fail(id, ts, 500, &e.to_string()),
        };

        if ts > otp.expires_at {
            let _ = self.store.delete_email_otp(email).await;
            return fail(id, ts, 401, "код истёк");
        }

        if !constant_time_eq(code.trim().as_bytes(), otp.code.as_bytes()) {
            return fail(id, ts, 401, "неверный код");
        }

        let _ = self.store.delete_email_otp(email).await;

        let (user, created) = match self.store.user_by_email(email).await {
            Ok(u) => (u, false),
            Err(DomainError::UserNotFound) => match self.create_user_by_email(email, ts).await {
                Ok(u) => (u, true),
                Err(e) => return fail(id, ts, 500, &e.to_string()),
            },
            Err(e) => return fail(id, ts, 500, &e.to_string()),
        };

        let params = match self.issue_token(&user.id).await {
            Ok(p) => p,
            Err(e) => return fail(id, ts, 500, &e.to_string()),
        };

        AuthResponse {
            id,
            code: if created { 201 } else { 200 },
            text: if created { "created".into() } else { "ok".into() },
            ts,
            params: Some(params),
        }
    }

    async fn create_user_by_email(
        &self,
        email: &str,
        ts: chrono::DateTime<Utc>,
    ) -> Result<User, DomainError> {
        let user_id = new_user_id()?;
        let fn_name = display_name_from_email(email);
        let user = User {
            id: user_id,
            email: email.to_string(),
            username: email.to_string(),
            public: serde_json::json!({ "fn": fn_name }),
            private: serde_json::json!({}),
            tags: Vec::new(),
            created_at: ts,
            updated_at: ts,
        };
        self.store.create_user(&user).await?;
        Ok(user)
    }

    async fn issue_token(&self, user_id: &str) -> Result<Value, DomainError> {
        let token = new_token()?;
        let expires = Utc::now() + Duration::hours(24);
        self.store
            .save_token(&AuthToken {
                token: token.clone(),
                user_id: user_id.to_string(),
                expires_at: expires,
            })
            .await?;
        Ok(serde_json::json!({
            "user": user_id,
            "token": token,
            "expires": expires.to_rfc3339(),
        }))
    }

    fn generate_otp(&self) -> Result<String, DomainError> {
        if !self.cfg.dev_fixed_code.is_empty() {
            return Ok(self.cfg.dev_fixed_code.clone());
        }
        let length = if self.cfg.otp_length == 0 {
            6
        } else {
            self.cfg.otp_length
        };
        let max = 10u64.pow(length as u32);
        let n = rand::random::<u64>() % max;
        Ok(format!("{:0width$}", n, width = length))
    }
}

fn fail(id: String, ts: chrono::DateTime<Utc>, code: i32, text: &str) -> AuthResponse {
    AuthResponse {
        id,
        code,
        text: text.into(),
        ts,
        params: None,
    }
}

fn str_field(body: &Map<String, Value>, key: &str) -> String {
    body.get(key)
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string()
}

fn is_valid_email(email: &str) -> bool {
    !email.is_empty() && email.contains('@') && email.contains('.')
}

fn display_name_from_email(email: &str) -> &str {
    email.split('@').next().filter(|s| !s.is_empty()).unwrap_or(email)
}

fn new_token() -> Result<String, DomainError> {
    let mut buf = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut buf);
    Ok(URL_SAFE_NO_PAD.encode(buf))
}

fn new_user_id() -> Result<String, DomainError> {
    let mut buf = [0u8; 6];
    rand::thread_rng().fill_bytes(&mut buf);
    Ok(format!("usr{}", hex::encode(buf)))
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}
