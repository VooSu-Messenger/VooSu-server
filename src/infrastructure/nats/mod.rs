use crate::domain::{PushEnqueue, PushNotify, Store};
use crate::infrastructure::PushService;
use anyhow::{Context, Result};
use async_nats::HeaderMap;
use async_nats::jetstream::{self, consumer::pull, stream};
use async_trait::async_trait;
use bytes::Bytes;
use futures_util::StreamExt;
use std::sync::Arc;
use std::time::Duration;

pub const SUBJECT_PUSH_NOTIFY: &str = "voosu.push.notify";
pub const STREAM_PUSH: &str = "PUSH";
pub const CONSUMER_PUSH_FCM: &str = "push-fcm";

#[derive(Clone)]
pub struct PushQueue {
    js: jetstream::Context,
}

impl PushQueue {
    pub async fn connect(url: &str) -> Result<Self> {
        let client = async_nats::connect(url)
            .await
            .with_context(|| format!("nats connect {url}"))?;
        let js = jetstream::new(client);
        ensure_stream(&js).await?;
        tracing::info!(%url, stream = STREAM_PUSH, "nats jetstream ready");
        Ok(Self { js })
    }

    pub async fn publish(&self, job: &PushNotify) -> Result<()> {
        let payload = serde_json::to_vec(job).context("encode PushNotify")?;
        let mut headers = HeaderMap::new();
        let msg_id = format!("{}:{}:{}", job.user_id, job.topic, job.seq);
        headers.insert(async_nats::header::NATS_MESSAGE_ID, msg_id.as_str());

        self.js
            .publish_with_headers(SUBJECT_PUSH_NOTIFY, headers, Bytes::from(payload))
            .await
            .context("nats publish")?
            .await
            .context("nats publish ack")?;
        Ok(())
    }
}

#[async_trait]
impl PushEnqueue for PushQueue {
    async fn enqueue_message_notify(&self, job: &PushNotify) -> Result<(), String> {
        self.publish(job).await.map_err(|e| e.to_string())
    }
}

async fn ensure_stream(js: &jetstream::Context) -> Result<()> {
    let config = stream::Config {
        name: STREAM_PUSH.into(),
        subjects: vec!["voosu.push.>".into()],
        max_age: Duration::from_secs(24 * 3600),
        retention: stream::RetentionPolicy::Limits,
        storage: stream::StorageType::File,
        ..Default::default()
    };
    match js.get_stream(STREAM_PUSH).await {
        Ok(mut existing) => {
            let info = existing.info().await.context("stream info")?;
            if info.config.subjects != config.subjects {
                js.update_stream(&config)
                    .await
                    .context("update PUSH stream")?;
            }
        }
        Err(_) => {
            js.create_stream(config)
                .await
                .context("create PUSH stream")?;
        }
    }
    Ok(())
}

pub async fn run_push_worker(
    queue: PushQueue,
    store: Arc<dyn Store>,
    push: PushService,
) -> Result<()> {
    let stream = queue
        .js
        .get_stream(STREAM_PUSH)
        .await
        .context("get PUSH stream")?;

    let consumer = stream
        .get_or_create_consumer(
            CONSUMER_PUSH_FCM,
            pull::Config {
                durable_name: Some(CONSUMER_PUSH_FCM.into()),
                ack_policy: jetstream::consumer::AckPolicy::Explicit,
                max_deliver: 5,
                ack_wait: Duration::from_secs(30),
                filter_subject: SUBJECT_PUSH_NOTIFY.into(),
                ..Default::default()
            },
        )
        .await
        .context("create push-fcm consumer")?;

    tracing::info!(consumer = CONSUMER_PUSH_FCM, "push worker started");

    let mut messages = consumer.messages().await.context("consumer messages")?;
    while let Some(next) = messages.next().await {
        let msg = match next {
            Ok(m) => m,
            Err(e) => {
                tracing::warn!(error = %e, "nats consumer message error");
                continue;
            }
        };

        let job: PushNotify = match serde_json::from_slice(&msg.payload) {
            Ok(j) => j,
            Err(e) => {
                tracing::warn!(error = %e, "invalid PushNotify payload; ack drop");
                let _ = msg.ack().await;
                continue;
            }
        };

        match process_job(&store, &push, &job).await {
            Ok(()) => {
                if let Err(e) = msg.ack().await {
                    tracing::warn!(error = %e, "nats ack failed");
                }
            }
            Err(e) => {
                tracing::warn!(
                    error = %e,
                    user_id = job.user_id,
                    topic = %job.topic,
                    seq = job.seq,
                    "push job failed; nak"
                );
                if let Err(nak_err) = msg
                    .ack_with(jetstream::AckKind::Nak(Some(Duration::from_secs(5))))
                    .await
                {
                    tracing::warn!(error = %nak_err, "nats nak failed");
                }
            }
        }
    }

    Ok(())
}

async fn process_job(store: &Arc<dyn Store>, push: &PushService, job: &PushNotify) -> Result<()> {
    let fids = store
        .device_tokens_for_user(job.user_id)
        .await
        .map_err(|e| anyhow::anyhow!("device tokens: {e}"))?;
    if fids.is_empty() {
        return Ok(());
    }

    let invalid = push
        .notify_message(&fids, &job.title, &job.body, &job.topic, job.seq)
        .await
        .context("fcm notify")?;

    for fid in invalid {
        if let Err(e) = store.delete_device_token(&fid).await {
            tracing::warn!(error = %e, %fid, "delete invalid device FID failed");
        }
    }
    Ok(())
}
