use crate::config::Config;
use crate::domain::Store;
use crate::infrastructure::postgres::PostgresStore;
use crate::infrastructure::redis::RedisStore;
use crate::infrastructure::{AppStore, PushQueue, PushService, run_push_worker};
use anyhow::{Context, Result};
use std::sync::Arc;

pub struct ServerRuntime {
    pub store: Arc<dyn Store>,
    pub push_queue: PushQueue,
}

pub async fn connect_server(cfg: &Config) -> Result<ServerRuntime> {
    let store = connect_store(cfg).await?;
    let push_queue = PushQueue::connect(&cfg.nats.url).await.context("nats")?;
    Ok(ServerRuntime { store, push_queue })
}

pub async fn run_push_only(cfg: &Config) -> Result<()> {
    let store = connect_store(cfg).await?;
    let push_queue = PushQueue::connect(&cfg.nats.url).await.context("nats")?;
    let push = PushService::new(cfg.push.clone()).context("push")?;
    tracing::info!("voosu-push worker starting");
    run_push_worker(push_queue, store, push).await
}

async fn connect_store(cfg: &Config) -> Result<Arc<dyn Store>> {
    let pg = PostgresStore::connect(&cfg.postgres.dsn())
        .await
        .context("postgres")?;
    let redis = RedisStore::connect(&cfg.redis.addr, &cfg.redis.password, cfg.redis.db)
        .await
        .context("redis")?;
    Ok(Arc::new(AppStore::new(pg, redis)))
}

pub fn init_tracing(level: &str) {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(level));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .json()
        .init();
}
