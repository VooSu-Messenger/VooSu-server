use anyhow::{Context, Result, bail};
use serde::Deserialize;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Deserialize)]
pub struct Config {
    #[serde(default = "default_listen")]
    pub listen: String,
    pub apikey: String,
    #[serde(default)]
    pub tls: TlsConfig,
    pub limits: Limits,
    #[serde(default)]
    pub log: LogConfig,
    #[serde(default)]
    pub auth: AuthConfig,
    pub postgres: PostgresConfig,
    pub redis: RedisConfig,
    #[serde(default)]
    pub nats: NatsConfig,
    #[serde(default)]
    pub push: PushConfig,
    #[serde(default)]
    pub search: SearchConfig,
    #[serde(default)]
    pub media: MediaConfig,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MediaConfig {
    #[serde(default = "default_media_root")]
    pub root_dir: String,
    #[serde(default = "default_media_ttl")]
    pub staging_ttl_seconds: i64,
    #[serde(default = "default_media_max_part")]
    pub max_part_size: i32,
    #[serde(default = "default_media_part")]
    pub default_part_size: i32,
    #[serde(default = "default_media_parallel")]
    pub max_parallel_parts: i32,
}

impl Default for MediaConfig {
    fn default() -> Self {
        Self {
            root_dir: default_media_root(),
            staging_ttl_seconds: default_media_ttl(),
            max_part_size: default_media_max_part(),
            default_part_size: default_media_part(),
            max_parallel_parts: default_media_parallel(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct SearchConfig {
    #[serde(default = "default_search_rate_limit")]
    pub rate_limit_per_minute: i64,
    #[serde(default = "default_search_limit")]
    pub default_limit: i32,
    #[serde(default = "default_search_max_limit")]
    pub max_limit: i32,
}

impl Default for SearchConfig {
    fn default() -> Self {
        Self {
            rate_limit_per_minute: default_search_rate_limit(),
            default_limit: default_search_limit(),
            max_limit: default_search_max_limit(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct NatsConfig {
    #[serde(default = "default_nats_url")]
    pub url: String,
}

impl Default for NatsConfig {
    fn default() -> Self {
        Self {
            url: default_nats_url(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct PushConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub fcm_project_id: String,
    #[serde(default)]
    pub fcm_credentials_file: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct TlsConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub allow_insecure: bool,
    #[serde(default)]
    pub cert_file: String,
    #[serde(default)]
    pub key_file: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Limits {
    pub max_file_upload_size: i64,
    #[serde(default = "default_pub_rate_limit")]
    pub pub_rate_limit_per_minute: i64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LogConfig {
    #[serde(default = "default_log_level")]
    pub level: String,
}

impl Default for LogConfig {
    fn default() -> Self {
        Self {
            level: default_log_level(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct AuthConfig {
    #[serde(default = "default_otp_ttl")]
    pub otp_ttl_seconds: i64,
    #[serde(default = "default_otp_length")]
    pub otp_length: usize,
    #[serde(default = "default_rate_limit")]
    pub rate_limit_seconds: i64,
    #[serde(default)]
    pub smtp: SmtpConfig,
}

impl Default for AuthConfig {
    fn default() -> Self {
        Self {
            otp_ttl_seconds: default_otp_ttl(),
            otp_length: default_otp_length(),
            rate_limit_seconds: default_rate_limit(),
            smtp: SmtpConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct SmtpConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub host: String,
    #[serde(default = "default_smtp_port")]
    pub port: u16,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: String,
    #[serde(default = "default_smtp_from")]
    pub from: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PostgresConfig {
    pub host: String,
    #[serde(default = "default_pg_port")]
    pub port: u16,
    pub user: String,
    #[serde(default)]
    pub password: String,
    pub database: String,
    #[serde(default = "default_pg_sslmode")]
    pub sslmode: String,
}

impl PostgresConfig {
    pub fn dsn(&self) -> String {
        format!(
            "postgres://{}:{}@{}:{}/{}?sslmode={}",
            urlencoding_user(&self.user),
            urlencoding_user(&self.password),
            self.host,
            self.port,
            self.database,
            self.sslmode,
        )
    }
}

fn urlencoding_user(s: &str) -> String {
    s.replace('%', "%25")
        .replace(':', "%3A")
        .replace('@', "%40")
        .replace('/', "%2F")
}

#[derive(Debug, Clone, Deserialize)]
pub struct RedisConfig {
    pub addr: String,
    #[serde(default)]
    pub password: String,
    #[serde(default)]
    pub db: i64,
}

fn default_listen() -> String {
    ":8000".into()
}
fn default_log_level() -> String {
    "info".into()
}
fn default_otp_ttl() -> i64 {
    300
}
fn default_otp_length() -> usize {
    6
}
fn default_rate_limit() -> i64 {
    30
}
fn default_smtp_port() -> u16 {
    587
}
fn default_smtp_from() -> String {
    "VooSu <noreply@voo.su>".into()
}
fn default_pg_port() -> u16 {
    5432
}
fn default_pg_sslmode() -> String {
    "disable".into()
}
fn default_nats_url() -> String {
    "nats://127.0.0.1:4222".into()
}
fn default_pub_rate_limit() -> i64 {
    120
}

fn default_search_rate_limit() -> i64 {
    30
}
fn default_search_limit() -> i32 {
    20
}
fn default_search_max_limit() -> i32 {
    50
}

fn default_media_root() -> String {
    "data/media".into()
}
fn default_media_ttl() -> i64 {
    86400
}
fn default_media_max_part() -> i32 {
    524288
}
fn default_media_part() -> i32 {
    262144
}
fn default_media_parallel() -> i32 {
    4
}

impl Config {
    pub fn load(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let raw = fs::read_to_string(path)
            .with_context(|| format!("чтение конфига {}", path.display()))?;
        let mut cfg: Config = toml::from_str(&raw).context("разбор TOML конфига")?;

        if cfg.listen.is_empty() {
            cfg.listen = default_listen();
        }
        if cfg.apikey.is_empty() {
            bail!("apikey не должен быть пустым");
        }
        if cfg.postgres.host.is_empty()
            || cfg.postgres.database.is_empty()
            || cfg.postgres.user.is_empty()
        {
            bail!("postgres.host, postgres.user и postgres.database обязательны");
        }
        if cfg.redis.addr.is_empty() {
            bail!("redis.addr обязателен");
        }
        if cfg.nats.url.is_empty() {
            cfg.nats.url = default_nats_url();
        }
        if cfg.auth.otp_ttl_seconds <= 0 {
            cfg.auth.otp_ttl_seconds = default_otp_ttl();
        }
        if cfg.auth.otp_length == 0 {
            cfg.auth.otp_length = default_otp_length();
        }
        if cfg.auth.rate_limit_seconds <= 0 {
            cfg.auth.rate_limit_seconds = default_rate_limit();
        }
        if cfg.auth.smtp.enabled && (cfg.auth.smtp.host.is_empty() || cfg.auth.smtp.from.is_empty())
        {
            bail!("auth.smtp.host и auth.smtp.from обязательны при smtp.enabled");
        }
        if cfg.tls.enabled && (cfg.tls.cert_file.is_empty() || cfg.tls.key_file.is_empty()) {
            bail!("tls.cert_file и tls.key_file обязательны при tls.enabled");
        }
        if !cfg.tls.enabled && !cfg.tls.allow_insecure {
            bail!("без TLS сервер не стартует (tls.enabled или tls.allow_insecure)");
        }
        if cfg.push.enabled && cfg.push.fcm_credentials_file.is_empty() {
            bail!("push.fcm_credentials_file обязателен при push.enabled");
        }
        if cfg.search.rate_limit_per_minute <= 0 {
            cfg.search.rate_limit_per_minute = default_search_rate_limit();
        }
        if cfg.search.default_limit <= 0 {
            cfg.search.default_limit = default_search_limit();
        }
        if cfg.search.max_limit <= 0 {
            cfg.search.max_limit = default_search_max_limit();
        }
        if cfg.search.default_limit > cfg.search.max_limit {
            cfg.search.default_limit = cfg.search.max_limit;
        }

        if cfg.media.root_dir.trim().is_empty() {
            cfg.media.root_dir = default_media_root();
        }
        if cfg.media.staging_ttl_seconds <= 0 {
            cfg.media.staging_ttl_seconds = default_media_ttl();
        }
        if cfg.media.max_part_size < crate::domain::MIN_PART_SIZE {
            cfg.media.max_part_size = default_media_max_part();
        }
        if cfg.media.default_part_size < crate::domain::MIN_PART_SIZE {
            cfg.media.default_part_size = default_media_part();
        }
        if cfg.media.default_part_size > cfg.media.max_part_size {
            cfg.media.default_part_size = cfg.media.max_part_size;
        }
        if cfg.media.max_parallel_parts <= 0 {
            cfg.media.max_parallel_parts = default_media_parallel();
        }

        Ok(cfg)
    }

    pub fn listen_addr(&self) -> String {
        if self.listen.starts_with(':') {
            format!("0.0.0.0{}", self.listen)
        } else {
            self.listen.clone()
        }
    }
}
