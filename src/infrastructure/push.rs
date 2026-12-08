use crate::config::PushConfig;
use chrono::{Duration, Utc};
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::fs;
use std::sync::Arc;
use tokio::sync::Mutex;

const FCM_SCOPE: &str = "https://www.googleapis.com/auth/firebase.messaging";
const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";

#[derive(Clone)]
pub struct PushService {
    inner: Arc<PushInner>,
}

struct PushInner {
    cfg: PushConfig,
    http: reqwest::Client,
    credentials: Option<ServiceAccount>,
    token: Mutex<Option<CachedToken>>,
}

#[derive(Debug, Clone, Deserialize)]
struct ServiceAccount {
    client_email: String,
    private_key: String,
    #[serde(default)]
    token_uri: String,
}

#[derive(Debug, Clone)]
struct CachedToken {
    access_token: String,
    expires_at: chrono::DateTime<Utc>,
}

#[derive(Debug, Serialize)]
struct ServiceAccountClaims {
    iss: String,
    scope: String,
    aud: String,
    iat: i64,
    exp: i64,
}

#[derive(Debug, Deserialize)]
struct TokenResponse {
    access_token: String,
    #[serde(default)]
    expires_in: i64,
}

impl PushService {
    pub fn new(cfg: PushConfig) -> Self {
        let credentials = if cfg.enabled && !cfg.fcm_credentials_file.is_empty() {
            match load_service_account(&cfg.fcm_credentials_file) {
                Ok(sa) => Some(sa),
                Err(e) => {
                    tracing::error!(
                        error = %e,
                        path = %cfg.fcm_credentials_file,
                        "не удалось загрузить FCM service account"
                    );
                    None
                }
            }
        } else {
            None
        };

        Self {
            inner: Arc::new(PushInner {
                cfg,
                http: reqwest::Client::new(),
                credentials,
                token: Mutex::new(None),
            }),
        }
    }

    pub async fn notify_message(
        &self,
        device_tokens: &[String],
        title: &str,
        body: &str,
        topic: &str,
        seq: i32,
    ) {
        if device_tokens.is_empty() {
            return;
        }
        if !self.inner.cfg.enabled
            || self.inner.cfg.fcm_project_id.is_empty()
            || self.inner.credentials.is_none()
        {
            tracing::info!(
                tokens = device_tokens.len(),
                topic,
                seq,
                title,
                "push skip (disabled or FCM HTTP v1 не настроен)"
            );
            return;
        }

        let access_token = match self.access_token().await {
            Ok(t) => t,
            Err(e) => {
                tracing::warn!(error = %e, "fcm oauth token failed");
                return;
            }
        };

        let url = format!(
            "https://fcm.googleapis.com/v1/projects/{}/messages:send",
            self.inner.cfg.fcm_project_id
        );

        for token in device_tokens {
            let payload = json!({
                "message": {
                    "token": token,
                    "notification": {
                        "title": title,
                        "body": body,
                    },
                    "data": {
                        "topic": topic,
                        "seq": seq.to_string(),
                    },
                    "android": {
                        "priority": "HIGH",
                    },
                }
            });

            match self
                .inner
                .http
                .post(&url)
                .bearer_auth(&access_token)
                .json(&payload)
                .send()
                .await
            {
                Ok(resp) => {
                    if !resp.status().is_success() {
                        let status = resp.status();
                        let text = resp.text().await.unwrap_or_default();
                        tracing::warn!(%status, body = %text, "fcm v1 push failed");
                    }
                }
                Err(e) => tracing::warn!(error = %e, "fcm v1 request error"),
            }
        }
    }

    async fn access_token(&self) -> Result<String, String> {
        {
            let guard = self.inner.token.lock().await;
            if let Some(cached) = guard.as_ref()
                && cached.expires_at > Utc::now() + Duration::seconds(60)
            {
                return Ok(cached.access_token.clone());
            }
        }

        let sa = self
            .inner
            .credentials
            .as_ref()
            .ok_or_else(|| "FCM credentials missing".to_string())?;

        let now = Utc::now();
        let claims = ServiceAccountClaims {
            iss: sa.client_email.clone(),
            scope: FCM_SCOPE.into(),
            aud: if sa.token_uri.is_empty() {
                TOKEN_URL.into()
            } else {
                sa.token_uri.clone()
            },
            iat: now.timestamp(),
            exp: (now + Duration::hours(1)).timestamp(),
        };

        let key = EncodingKey::from_rsa_pem(sa.private_key.as_bytes())
            .map_err(|e| format!("invalid private_key PEM: {e}"))?;
        let assertion = jsonwebtoken::encode(&Header::new(Algorithm::RS256), &claims, &key)
            .map_err(|e| format!("jwt encode: {e}"))?;

        let token_uri = if sa.token_uri.is_empty() {
            TOKEN_URL
        } else {
            sa.token_uri.as_str()
        };

        let resp = self
            .inner
            .http
            .post(token_uri)
            .form(&[
                ("grant_type", "urn:ietf:params:oauth:grant-type:jwt-bearer"),
                ("assertion", assertion.as_str()),
            ])
            .send()
            .await
            .map_err(|e| format!("token request: {e}"))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(format!("token http {status}: {text}"));
        }

        let parsed: TokenResponse = resp.json().await.map_err(|e| format!("token json: {e}"))?;
        let expires_in = if parsed.expires_in > 0 {
            parsed.expires_in
        } else {
            3600
        };
        let cached = CachedToken {
            access_token: parsed.access_token.clone(),
            expires_at: Utc::now() + Duration::seconds(expires_in),
        };
        *self.inner.token.lock().await = Some(cached);
        Ok(parsed.access_token)
    }
}

fn load_service_account(path: &str) -> Result<ServiceAccount, String> {
    let raw = fs::read_to_string(path).map_err(|e| format!("read {path}: {e}"))?;
    let sa: ServiceAccount =
        serde_json::from_str(&raw).map_err(|e| format!("parse service account: {e}"))?;
    if sa.client_email.is_empty() || sa.private_key.is_empty() {
        return Err("service account: client_email/private_key required".into());
    }
    Ok(sa)
}
