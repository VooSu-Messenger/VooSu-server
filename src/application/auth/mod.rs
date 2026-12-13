mod email;

use crate::config::AuthConfig;
use crate::domain::{AuthToken, DomainError, Mailer, Store, User};
use crate::protocol::chatid;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{Duration, Utc};
use rand::RngCore;
use serde_json::{Map, Value};
use std::sync::Arc;

pub use email::{decode_email_secret, normalize_email};

pub const SCHEME_TOKEN: &str = "token";
pub const SCHEME_EMAIL: &str = "email";
pub const SCHEME_CHANGE_EMAIL: &str = "changeemail";

#[derive(Debug, Clone)]
pub struct AuthResponse {
    pub id: String,
    pub code: i32,
    pub ts: chrono::DateTime<Utc>,
    pub params: Option<Value>,
}

#[derive(Clone)]
pub struct AuthService {
    store: Arc<dyn Store>,
    cfg: AuthConfig,
    mailer: Arc<dyn Mailer>,
}

impl AuthService {
    pub fn new(store: Arc<dyn Store>, cfg: AuthConfig, mailer: Arc<dyn Mailer>) -> Self {
        Self { store, cfg, mailer }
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
                    ts,
                    params: Some(serde_json::json!({
                        "user": chatid::format_user(tok.user_id),
                        "token": tok.token,
                        "expires": tok.expires_at.to_rfc3339(),
                    })),
                },
                Err(_) => fail(id, ts, 401, None),
            },
            SCHEME_EMAIL => match decode_email_secret(&secret) {
                Ok((email, code, request_only)) => {
                    let email = normalize_email(&email);
                    if !is_valid_email(&email) {
                        return fail(id, ts, 400, None);
                    }
                    if request_only {
                        self.handle_email_request_code(id, ts, &email).await
                    } else if code.trim().is_empty() {
                        fail(id, ts, 400, None)
                    } else {
                        self.handle_email_verify(id, ts, &email, &code).await
                    }
                }
                Err(_) => fail(id, ts, 400, None),
            },
            _ => fail(id, ts, 501, None),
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
            let limit = Duration::seconds(self.cfg.rate_limit_seconds);
            if since < limit {
                let wait = (limit - since).num_seconds().max(1);
                return fail(id, ts, 429, Some(serde_json::json!({ "wait": wait })));
            }
        }

        let code = match self.generate_otp() {
            Ok(c) => c,
            Err(_) => return fail(id, ts, 500, None),
        };

        let otp = crate::domain::EmailOtp {
            email: email.to_string(),
            code: code.clone(),
            expires_at: ts + Duration::seconds(self.cfg.otp_ttl_seconds),
            sent_at: ts,
        };
        if self.store.save_email_otp(&otp).await.is_err() {
            return fail(id, ts, 500, None);
        }

        if let Err(e) = self.mailer.send_otp(email, &code).await {
            let _ = self.store.delete_email_otp(email).await;
            tracing::error!(email = %email, error = %e, "не удалось доставить OTP");
            return fail(id, ts, 503, None);
        }

        AuthResponse {
            id,
            code: 200,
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
        if let Err(code) = self.consume_otp(ts, email, code).await {
            return fail(id, ts, code, None);
        }

        let (user, created) = match self.store.user_by_email(email).await {
            Ok(u) => (u, false),
            Err(DomainError::UserNotFound) => match self.create_user_by_email(email).await {
                Ok(u) => (u, true),
                Err(_) => return fail(id, ts, 500, None),
            },
            Err(_) => return fail(id, ts, 500, None),
        };

        let params = match self.issue_token(user.id).await {
            Ok(p) => p,
            Err(_) => return fail(id, ts, 500, None),
        };

        AuthResponse {
            id,
            code: if created { 201 } else { 200 },
            ts,
            params: Some(params),
        }
    }

    async fn consume_otp(
        &self,
        ts: chrono::DateTime<Utc>,
        email: &str,
        code: &str,
    ) -> Result<(), i32> {
        let otp = match self.store.email_otp_by_email(email).await {
            Ok(o) => o,
            Err(DomainError::UserNotFound) => return Err(401),
            Err(_) => return Err(500),
        };

        if ts > otp.expires_at {
            let _ = self.store.delete_email_otp(email).await;
            return Err(401);
        }

        if !constant_time_eq(code.trim().as_bytes(), otp.code.as_bytes()) {
            return Err(401);
        }

        let _ = self.store.delete_email_otp(email).await;
        Ok(())
    }

    pub async fn handle_login_ctx(
        &self,
        user_wire: &str,
        body: &Map<String, Value>,
    ) -> AuthResponse {
        if str_field(body, "scheme") == SCHEME_CHANGE_EMAIL {
            return self.handle_change_email(user_wire, body).await;
        }
        self.handle_login(body).await
    }

    async fn handle_change_email(
        &self,
        user_wire: &str,
        body: &Map<String, Value>,
    ) -> AuthResponse {
        let id = str_field(body, "id");
        let ts = Utc::now();
        let Some(user_id) = chatid::parse_user(user_wire) else {
            return fail(id, ts, 401, None);
        };
        let secret = str_field(body, "secret");
        let (email, code, request_only) = match decode_email_secret(&secret) {
            Ok(v) => v,
            Err(_) => return fail(id, ts, 400, None),
        };
        let email = normalize_email(&email);
        if !is_valid_email(&email) {
            return fail(id, ts, 400, None);
        }

        let current = match self.store.user_by_id(user_id).await {
            Ok(u) => u,
            Err(DomainError::UserNotFound) => return fail(id, ts, 401, None),
            Err(_) => return fail(id, ts, 500, None),
        };
        if normalize_email(&current.email) == email {
            return fail(id, ts, 400, None);
        }
        match self.store.user_by_email(&email).await {
            Ok(_) => return fail(id, ts, 409, None),
            Err(DomainError::UserNotFound) => {}
            Err(_) => return fail(id, ts, 500, None),
        }

        if request_only {
            return self.handle_email_request_code(id, ts, &email).await;
        }
        if code.trim().is_empty() {
            return fail(id, ts, 400, None);
        }
        if let Err(c) = self.consume_otp(ts, &email, &code).await {
            return fail(id, ts, c, None);
        }

        match self.store.update_user_email(user_id, &email).await {
            Ok(u) => AuthResponse {
                id,
                code: 200,
                ts,
                params: Some(serde_json::json!({ "email": u.email })),
            },
            Err(DomainError::UserExists) => fail(id, ts, 409, None),
            Err(DomainError::UserNotFound) => fail(id, ts, 401, None),
            Err(_) => fail(id, ts, 500, None),
        }
    }

    async fn create_user_by_email(&self, email: &str) -> Result<User, DomainError> {
        let fn_name = display_name_from_email(email);
        self.store.create_user(email, fn_name, "").await
    }

    async fn issue_token(&self, user_id: i32) -> Result<Value, DomainError> {
        let token = new_token()?;
        let expires = Utc::now() + Duration::hours(24);
        self.store
            .save_token(&AuthToken {
                token: token.clone(),
                user_id,
                expires_at: expires,
            })
            .await?;
        Ok(serde_json::json!({
            "user": chatid::format_user(user_id),
            "token": token,
            "expires": expires.to_rfc3339(),
        }))
    }

    fn generate_otp(&self) -> Result<String, DomainError> {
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

fn fail(id: String, ts: chrono::DateTime<Utc>, code: i32, params: Option<Value>) -> AuthResponse {
    AuthResponse {
        id,
        code,
        ts,
        params,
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
    email
        .split('@')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(email)
}

fn new_token() -> Result<String, DomainError> {
    let mut buf = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut buf);
    Ok(URL_SAFE_NO_PAD.encode(buf))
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
