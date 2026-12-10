use crate::config::Config;
use crate::domain::{MediaStore, Store};
use crate::infrastructure::postgres::PostgresStore;
use crate::infrastructure::redis::RedisStore;
use crate::infrastructure::{
    AppStore, DiskMediaStore, PushQueue, PushService, run_push_worker,
};
use anyhow::{Context, Result};
use std::sync::Arc;

pub struct ServerRuntime {
    pub store: Arc<dyn Store>,
    pub media: Arc<dyn MediaStore>,
    pub push_queue: PushQueue,
}

pub async fn connect_server(cfg: &Config) -> Result<ServerRuntime> {
    let (store, pg) = connect_store_with_pg(cfg).await?;

    let media: Arc<dyn MediaStore> = Arc::new(
        DiskMediaStore::open(&pg, &cfg.media.root_dir, cfg.media.staging_ttl_seconds)
            .with_context(|| format!("media root {}", cfg.media.root_dir))?,
    );
    let push_queue = PushQueue::connect(&cfg.nats.url).await.context("nats")?;
    Ok(ServerRuntime {
        store,
        media,
        push_queue,
    })
}

pub async fn run_push_only(cfg: &Config) -> Result<()> {
    let store = connect_store(cfg).await?;
    let push_queue = PushQueue::connect(&cfg.nats.url).await.context("nats")?;
    let push = PushService::new(cfg.push.clone()).context("push")?;
    tracing::info!("voosu-push worker starting");
    run_push_worker(push_queue, store, push).await
}

async fn connect_store(cfg: &Config) -> Result<Arc<dyn Store>> {
    Ok(connect_store_with_pg(cfg).await?.0)
}

async fn connect_store_with_pg(cfg: &Config) -> Result<(Arc<dyn Store>, PostgresStore)> {
    let pg = PostgresStore::connect(&cfg.postgres.dsn())
        .await
        .context("postgres")?;
    let redis = RedisStore::connect(&cfg.redis.addr, &cfg.redis.password, cfg.redis.db)
        .await
        .context("redis")?;
    Ok((Arc::new(AppStore::new(pg.clone(), redis)), pg))
}

pub fn init_tracing(level: &str) {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(level));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .json()
        .init();
}
