use anyhow::Context;
use axum_server::tls_rustls::RustlsConfig;
use std::net::SocketAddr;
use std::sync::Arc;
use voosu_server::application::auth::AuthService;
use voosu_server::application::chat::ChatService;
use voosu_server::application::hello::HelloService;
use voosu_server::application::media::MediaService;
use voosu_server::application::packet::Dispatcher;
use voosu_server::bootstrap::{connect_server, init_tracing};
use voosu_server::config::Config;
use voosu_server::delivery::http::router;
use voosu_server::delivery::ws::Hub;
use voosu_server::domain::{PushEnqueue, ServerInfo};
use voosu_server::infrastructure::{ProcessMetrics, build_mailer};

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
        nats = %cfg.nats.url,
        media_root = %cfg.media.root_dir,
        ver = %cfg.limits.ver,
        build = %cfg.limits.build,
        "запуск voosu-server (WS; push via voosu-push)"
    );

    let rt = connect_server(&cfg).await?;
    tracing::info!("store: postgres + redis; nats publish ready");

    let hello = HelloService::new(ServerInfo {
        ver: cfg.limits.ver.clone(),
        build: cfg.limits.build.clone(),
        max_file_upload_size: cfg.limits.max_file_upload_size,
        max_message_size: cfg.limits.max_message_size,
        max_subscriber_count: cfg.limits.max_subscriber_count,
        max_tag_count: cfg.limits.max_tag_count,
        max_tag_length: cfg.limits.max_tag_length,
        min_tag_length: cfg.limits.min_tag_length,
        max_part_size: cfg.media.max_part_size,
        max_parallel_parts: cfg.media.max_parallel_parts,
        staging_ttl_seconds: cfg.media.staging_ttl_seconds,
    });
    let mailer = build_mailer(&cfg.auth).context("mailer")?;
    let auth = AuthService::new(rt.store.clone(), cfg.auth.clone(), mailer);
    let chat = ChatService::new(
        rt.store.clone(),
        cfg.search.clone(),
        rt.media.clone(),
        cfg.limits.pub_rate_limit_per_minute,
    );
    let media = MediaService::new(
        rt.media.clone(),
        cfg.media.clone(),
        cfg.limits.max_file_upload_size,
    );
    let dispatcher = Dispatcher::new(hello, auth, chat, media);

    let purge_store = rt.media.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(600));
        loop {
            tick.tick().await;
            match purge_store.purge_expired().await {
                Ok(0) => {}
                Ok(n) => tracing::info!(purged = n, "media: просроченные upload-сессии удалены"),
                Err(e) => tracing::warn!(error = %e, "media: purge_expired failed"),
            }
        }
    });
    let push: Arc<dyn PushEnqueue> = Arc::new(rt.push_queue);
    let metrics = Arc::new(ProcessMetrics::default());
    let hub = Hub::new(cfg.apikey.clone(), dispatcher, rt.store, push, metrics);

    let app = router(hub);
    let addr: SocketAddr = cfg
        .listen_addr()
        .parse()
        .with_context(|| format!("parse listen {}", cfg.listen_addr()))?;

    if cfg.tls.enabled {
        let tls = RustlsConfig::from_pem_file(&cfg.tls.cert_file, &cfg.tls.key_file)
            .await
            .context("tls cert/key")?;
        tracing::info!(%addr, "listening (tls / wss)");
        axum_server::bind_rustls(addr, tls)
            .handle(axum_server::Handle::new())
            .serve(app.into_make_service())
            .await?;
    } else {
        let listener = tokio::net::TcpListener::bind(addr)
            .await
            .with_context(|| format!("bind {addr}"))?;
        tracing::info!(%addr, "listening");
        axum::serve(listener, app)
            .with_graceful_shutdown(shutdown_signal())
            .await?;
    }

    tracing::info!("сервер остановлен");
    Ok(())
}

async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
    tracing::info!("сигнал завершения");
}
