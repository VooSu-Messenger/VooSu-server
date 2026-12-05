use crate::domain::{AuthToken, DomainError, DomainResult, EmailOtp};
use chrono::{DateTime, Utc};
use redis::aio::ConnectionManager;
use redis::AsyncCommands;
use serde::{Deserialize, Serialize};

const KEY_OTP: &str = "voosu:otp:";
const KEY_TOKEN: &str = "voosu:token:";

#[derive(Clone)]
pub struct RedisStore {
    conn: ConnectionManager,
}

#[derive(Serialize, Deserialize)]
struct OtpPayload {
    code: String,
    expires_at: DateTime<Utc>,
    sent_at: DateTime<Utc>,
}

#[derive(Serialize, Deserialize)]
struct TokenPayload {
    user_id: String,
    expires_at: DateTime<Utc>,
}

impl RedisStore {
    pub async fn connect(addr: &str, password: &str, db: i64) -> anyhow::Result<Self> {
        let url = if password.is_empty() {
            format!("redis://{addr}/{db}")
        } else {
            format!("redis://:{password}@{addr}/{db}")
        };
        let client = redis::Client::open(url)?;
        let conn = ConnectionManager::new(client).await?;
        Ok(Self { conn })
    }

    pub async fn save_email_otp(&self, otp: &EmailOtp) -> DomainResult<()> {
        let mut conn = self.conn.clone();
        let ttl = (otp.expires_at - Utc::now()).num_seconds().max(60) as u64;
        let body = serde_json::to_string(&OtpPayload {
            code: otp.code.clone(),
            expires_at: otp.expires_at,
            sent_at: otp.sent_at,
        })
        .map_err(|e| DomainError::other(e.to_string()))?;
        conn.set_ex::<_, _, ()>(format!("{KEY_OTP}{}", otp.email), body, ttl)
            .await
            .map_err(|e| DomainError::other(e.to_string()))
    }

    pub async fn email_otp_by_email(&self, email: &str) -> DomainResult<EmailOtp> {
        let mut conn = self.conn.clone();
        let raw: Option<String> = conn
            .get(format!("{KEY_OTP}{email}"))
            .await
            .map_err(|e| DomainError::other(e.to_string()))?;
        let Some(raw) = raw else {
            return Err(DomainError::UserNotFound);
        };
        let p: OtpPayload =
            serde_json::from_str(&raw).map_err(|e| DomainError::other(e.to_string()))?;
        Ok(EmailOtp {
            email: email.to_string(),
            code: p.code,
            expires_at: p.expires_at,
            sent_at: p.sent_at,
        })
    }

    pub async fn delete_email_otp(&self, email: &str) -> DomainResult<()> {
        let mut conn = self.conn.clone();
        let _: () = conn
            .del(format!("{KEY_OTP}{email}"))
            .await
            .map_err(|e| DomainError::other(e.to_string()))?;
        Ok(())
    }

    pub async fn save_token(&self, token: &AuthToken) -> DomainResult<()> {
        let mut conn = self.conn.clone();
        let ttl = (token.expires_at - Utc::now()).num_seconds();
        if ttl <= 0 {
            return Err(DomainError::TokenInvalid);
        }
        let body = serde_json::to_string(&TokenPayload {
            user_id: token.user_id.clone(),
            expires_at: token.expires_at,
        })
        .map_err(|e| DomainError::other(e.to_string()))?;
        conn.set_ex::<_, _, ()>(format!("{KEY_TOKEN}{}", token.token), body, ttl as u64)
            .await
            .map_err(|e| DomainError::other(e.to_string()))
    }

    pub async fn token_by_value(&self, token: &str) -> DomainResult<AuthToken> {
        let mut conn = self.conn.clone();
        let raw: Option<String> = conn
            .get(format!("{KEY_TOKEN}{token}"))
            .await
            .map_err(|e| DomainError::other(e.to_string()))?;
        let Some(raw) = raw else {
            return Err(DomainError::TokenInvalid);
        };
        let p: TokenPayload =
            serde_json::from_str(&raw).map_err(|e| DomainError::other(e.to_string()))?;
        if Utc::now() > p.expires_at {
            let _: () = conn
                .del(format!("{KEY_TOKEN}{token}"))
                .await
                .unwrap_or(());
            return Err(DomainError::TokenInvalid);
        }
        Ok(AuthToken {
            token: token.to_string(),
            user_id: p.user_id,
            expires_at: p.expires_at,
        })
    }
}
