mod application;
mod config;
mod delivery;
mod domain;
mod infrastructure;
mod protocol;

use crate::application::auth::AuthService;
use crate::application::chat::ChatService;
use crate::application::hello::HelloService;
use crate::application::packet::Dispatcher;
use crate::config::Config;
use crate::delivery::http::router;
use crate::delivery::ws::Hub;
use crate::domain::{ServerInfo, Store};
use crate::infrastructure::build_mailer;
use crate::infrastructure::postgres::PostgresStore;
use crate::infrastructure::redis::RedisStore;
use crate::infrastructure::AppStore;
use anyhow::Context;
use std::sync::Arc;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let config_path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "configs/config.toml".into());

    let cfg = Config::load(&config_path)?;
    init_tracing(&cfg.log.level);

    tracing::info!(
        listen = %cfg.listen_addr(),
        tls = cfg.tls.enabled,
        redis = %cfg.redis.addr,
        ver = %cfg.limits.ver,
        build = %cfg.limits.build,
        "запуск voosu-server"
    );

    let pg = PostgresStore::connect(&cfg.postgres.dsn())
        .await
        .context("postgres")?;
    let redis = RedisStore::connect(&cfg.redis.addr, &cfg.redis.password, cfg.redis.db)
        .await
        .context("redis")?;
    let store: Arc<dyn Store> = Arc::new(AppStore::new(pg, redis));
    tracing::info!("store: postgres + redis");

    let hello = HelloService::new(ServerInfo {
        ver: cfg.limits.ver.clone(),
        build: cfg.limits.build.clone(),
        max_file_upload_size: cfg.limits.max_file_upload_size,
        max_message_size: cfg.limits.max_message_size,
        max_subscriber_count: cfg.limits.max_subscriber_count,
        max_tag_count: cfg.limits.max_tag_count,
        max_tag_length: cfg.limits.max_tag_length,
        min_tag_length: cfg.limits.min_tag_length,
    });
    let mailer = build_mailer(&cfg.auth).context("mailer")?;
    let auth = AuthService::new(store.clone(), cfg.auth.clone(), mailer);
    let chat = ChatService::new(store.clone());
    let dispatcher = Dispatcher::new(hello, auth, chat);
    let hub = Hub::new(cfg.apikey.clone(), dispatcher, store);

    let app = router(hub);
    let listener = tokio::net::TcpListener::bind(cfg.listen_addr())
        .await
        .with_context(|| format!("bind {}", cfg.listen_addr()))?;

    tracing::info!(addr = %cfg.listen_addr(), "listening");
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;

    tracing::info!("сервер остановлен");
    Ok(())
}

fn init_tracing(level: &str) {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new(level));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .json()
        .init();
}

async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
    tracing::info!("сигнал завершения");
}
