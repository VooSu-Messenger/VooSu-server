use anyhow::Context;
use voosu_server::bootstrap::{init_tracing, run_push_only};
use voosu_server::config::Config;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let config_path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "configs/config.toml".into());

    let cfg = Config::load(&config_path).context("config")?;
    init_tracing(&cfg.log.level);

    tracing::info!(
        nats = %cfg.nats.url,
        push_enabled = cfg.push.enabled,
        "запуск voosu-push"
    );

    run_push_only(&cfg).await.context("push worker")
}
