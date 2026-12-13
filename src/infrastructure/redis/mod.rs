use crate::domain::{DomainError, DomainResult, EmailOtp};
use chrono::{DateTime, Utc};
use redis::AsyncCommands;
use redis::aio::ConnectionManager;
use serde::{Deserialize, Serialize};

const KEY_OTP: &str = "voosu:otp:";
const KEY_FND_RATE: &str = "voosu:fnd:rate:";
const KEY_PUB_RATE: &str = "voosu:pub:rate:";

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

    pub async fn fnd_rate_limit_allow(
        &self,
        user_id: i32,
        limit_per_minute: i64,
    ) -> DomainResult<bool> {
        self.minute_rate_limit(KEY_FND_RATE, user_id, limit_per_minute)
            .await
    }

    pub async fn pub_rate_limit_allow(
        &self,
        user_id: i32,
        limit_per_minute: i64,
    ) -> DomainResult<bool> {
        self.minute_rate_limit(KEY_PUB_RATE, user_id, limit_per_minute)
            .await
    }

    async fn minute_rate_limit(
        &self,
        prefix: &str,
        user_id: i32,
        limit_per_minute: i64,
    ) -> DomainResult<bool> {
        if limit_per_minute <= 0 {
            return Ok(true);
        }
        let mut conn = self.conn.clone();
        let key = format!("{prefix}{user_id}");
        let count: i64 = conn
            .incr(&key, 1i64)
            .await
            .map_err(|e| DomainError::other(e.to_string()))?;
        if count == 1 {
            let _: () = conn
                .expire(&key, 60)
                .await
                .map_err(|e| DomainError::other(e.to_string()))?;
        }
        Ok(count <= limit_per_minute)
    }
}
