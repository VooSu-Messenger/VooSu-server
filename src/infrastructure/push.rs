use crate::config::PushConfig;
use anyhow::{Context, Result, bail};
use chrono::{Duration, Utc};
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::fs;
use std::sync::Arc;
use tokio::sync::Mutex;

const FCM_SCOPE: &str = "https://www.googleapis.com/auth/firebase.messaging";
const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const ANDROID_CHANNEL_ID: &str = "voosu_messages";

#[derive(Clone)]
pub struct PushService {
    inner: Arc<PushInner>,
}

struct PushInner {
    cfg: PushConfig,
    project_id: String,
    http: reqwest::Client,
    credentials: Option<ServiceAccount>,
    oauth: Mutex<Option<CachedToken>>,
}

#[derive(Debug, Clone, Deserialize)]
struct ServiceAccount {
    client_email: String,
    private_key: String,
    #[serde(default)]
    project_id: String,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PushSendResult {
    Ok,
    InvalidTarget,
    Failed,
}

struct SendOne<'a> {
    url: &'a str,
    access_token: &'a str,
    fid: &'a str,
    title: &'a str,
    body: &'a str,
    topic: &'a str,
    seq: i32,
}

impl PushService {
    pub fn new(cfg: PushConfig) -> Result<Self> {
        if !cfg.enabled {
            tracing::info!("push disabled (FCM HTTP v1 off)");
            return Ok(Self {
                inner: Arc::new(PushInner {
                    cfg,
                    project_id: String::new(),
                    http: reqwest::Client::new(),
                    credentials: None,
                    oauth: Mutex::new(None),
                }),
            });
        }

        let sa = load_service_account(&cfg.fcm_credentials_file)
            .with_context(|| format!("FCM service account {}", cfg.fcm_credentials_file))?;
        let project_id = if !cfg.fcm_project_id.is_empty() {
            cfg.fcm_project_id.clone()
        } else {
            sa.project_id.clone()
        };
        if project_id.is_empty() {
            bail!("push.fcm_project_id пуст и project_id нет в service account JSON");
        }

        tracing::info!(
            project_id = %project_id,
            credentials = %cfg.fcm_credentials_file,
            "push FCM HTTP v1 ready (message.fid)"
        );

        Ok(Self {
            inner: Arc::new(PushInner {
                cfg,
                project_id,
                http: reqwest::Client::new(),
                credentials: Some(sa),
                oauth: Mutex::new(None),
            }),
        })
    }

    pub fn is_ready(&self) -> bool {
        self.inner.cfg.enabled
            && !self.inner.project_id.is_empty()
            && self.inner.credentials.is_some()
    }

    pub async fn notify_message(
        &self,
        fids: &[String],
        title: &str,
        body: &str,
        topic: &str,
        seq: i32,
    ) -> Result<Vec<String>> {
        let mut invalid = Vec::new();
        if fids.is_empty() {
            return Ok(invalid);
        }
        if !self.inner.cfg.enabled {
            tracing::info!(
                targets = fids.len(),
                topic,
                seq,
                title,
                "push skip (disabled)"
            );
            return Ok(invalid);
        }
        if !self.is_ready() {
            bail!("push enabled but FCM not ready");
        }

        let access_token = self
            .access_token()
            .await
            .map_err(|e| anyhow::anyhow!("fcm oauth: {e}"))?;

        let url = format!(
            "https://fcm.googleapis.com/v1/projects/{}/messages:send",
            self.inner.project_id
        );

        let mut transient = 0usize;
        for fid in fids {
            match self
                .send_one(SendOne {
                    url: &url,
                    access_token: &access_token,
                    fid,
                    title,
                    body,
                    topic,
                    seq,
                })
                .await
            {
                PushSendResult::Ok => {}
                PushSendResult::InvalidTarget => invalid.push(fid.clone()),
                PushSendResult::Failed => transient += 1,
            }
        }

        if transient > 0 {
            bail!("fcm transient failures: {transient}/{}", fids.len());
        }
        Ok(invalid)
    }

    async fn send_one(&self, req: SendOne<'_>) -> PushSendResult {
        let payload = json!({
            "message": {
                "fid": req.fid,
                "notification": {
                    "title": req.title,
                    "body": req.body,
                },
                "data": {
                    "topic": req.topic,
                    "seq": req.seq.to_string(),
                },
                "android": {
                    "priority": "HIGH",
                    "notification": {
                        "channel_id": ANDROID_CHANNEL_ID,
                    },
                },
                "apns": {
                    "headers": {
                        "apns-priority": "10",
                    },
                    "payload": {
                        "aps": {
                            "sound": "default",
                        }
                    }
                },
                "webpush": {
                    "headers": {
                        "Urgency": "high",
                    },
                    "notification": {
                        "title": req.title,
                        "body": req.body,
                    },
                    "fcm_options": {
                        "link": format!("/chat/{}", req.topic),
                    }
                }
            }
        });

        match self
            .inner
            .http
            .post(req.url)
            .bearer_auth(req.access_token)
            .json(&payload)
            .send()
            .await
        {
            Ok(resp) => {
                let status = resp.status();
                if status.is_success() {
                    return PushSendResult::Ok;
                }
                let text = resp.text().await.unwrap_or_default();
                tracing::warn!(%status, body = %text, fid = %req.fid, "fcm v1 push failed");
                if is_invalid_target(status.as_u16(), &text) {
                    PushSendResult::InvalidTarget
                } else {
                    PushSendResult::Failed
                }
            }
            Err(e) => {
                tracing::warn!(error = %e, fid = %req.fid, "fcm v1 request error");
                PushSendResult::Failed
            }
        }
    }

    async fn access_token(&self) -> Result<String, String> {
        {
            let guard = self.inner.oauth.lock().await;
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
        *self.inner.oauth.lock().await = Some(cached);
        Ok(parsed.access_token)
    }
}

fn is_invalid_target(status: u16, body: &str) -> bool {
    if status == 404 {
        return true;
    }
    let lower = body.to_ascii_lowercase();
    lower.contains("unregistered")
        || lower.contains("notfound")
        || lower.contains("\"not_found\"")
        || (lower.contains("invalid-argument") && lower.contains("fid"))
}

fn load_service_account(path: &str) -> Result<ServiceAccount> {
    if path.is_empty() {
        bail!("fcm_credentials_file empty");
    }
    let raw = fs::read_to_string(path).with_context(|| format!("read {path}"))?;
    let sa: ServiceAccount = serde_json::from_str(&raw).context("parse service account JSON")?;
    if sa.client_email.is_empty() || sa.private_key.is_empty() {
        bail!("service account: client_email/private_key required");
    }
    Ok(sa)
}
