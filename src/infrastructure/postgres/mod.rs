mod conversations;
mod e2e;
mod sessions;
mod users;

pub use e2e::{DeviceE2eKey, E2eWrap};

use crate::domain::{DomainError, DomainResult, User};
use chrono::{DateTime, Utc};
use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;

#[derive(Clone)]
pub struct PostgresStore {
    pub(crate) pool: PgPool,
}

impl PostgresStore {
    pub async fn connect(dsn: &str) -> anyhow::Result<Self> {
        let pool = PgPoolOptions::new()
            .max_connections(16)
            .acquire_timeout(std::time::Duration::from_secs(5))
            .idle_timeout(std::time::Duration::from_secs(60))
            .connect(dsn)
            .await?;
        let store = Self { pool };
        store.migrate().await?;
        Ok(store)
    }

    async fn migrate(&self) -> anyhow::Result<()> {
        sqlx::query(
            r#"
            CREATE TABLE IF NOT EXISTS schema_migrations (
                version TEXT PRIMARY KEY,
                applied_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
            )
            "#,
        )
        .execute(&self.pool)
        .await?;

        const MIGRATIONS: &[(&str, &str)] = &[(
            "001_messenger",
            include_str!("../../../migrations/001_init.sql"),
        )];

        for (version, sql) in MIGRATIONS {
            let already: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM schema_migrations WHERE version = $1)",
            )
            .bind(version)
            .fetch_one(&self.pool)
            .await?;

            if already {
                continue;
            }

            let mut tx = self.pool.begin().await?;
            sqlx::raw_sql(sql).execute(&mut *tx).await?;
            sqlx::query("INSERT INTO schema_migrations (version) VALUES ($1)")
                .bind(version)
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
            tracing::info!(version, "applied migration");
        }

        Ok(())
    }

    pub(crate) fn map_sqlx(err: sqlx::Error) -> DomainError {
        if let sqlx::Error::Database(db) = &err
            && db.code().as_deref() == Some("23505")
        {
            return DomainError::UserExists;
        }
        DomainError::other(err.to_string())
    }
}

pub(crate) fn scan_user_row(row: sqlx::postgres::PgRow) -> DomainResult<User> {
    use sqlx::Row;
    Ok(User {
        id: row
            .try_get("id")
            .map_err(|e| DomainError::other(e.to_string()))?,
        email: row
            .try_get("email")
            .map_err(|e| DomainError::other(e.to_string()))?,
        username: row
            .try_get("username")
            .map_err(|e| DomainError::other(e.to_string()))?,
        name: row
            .try_get("name")
            .map_err(|e| DomainError::other(e.to_string()))?,
        surname: row
            .try_get("surname")
            .map_err(|e| DomainError::other(e.to_string()))?,
        photo_file_id: row
            .try_get::<Option<String>, _>("photo_file_id")
            .map_err(|e| DomainError::other(e.to_string()))?,
        last_seen_at: row
            .try_get::<Option<DateTime<Utc>>, _>("last_seen_at")
            .map_err(|e| DomainError::other(e.to_string()))?,
        created_at: row
            .try_get("created_at")
            .map_err(|e| DomainError::other(e.to_string()))?,
        updated_at: row
            .try_get("updated_at")
            .map_err(|e| DomainError::other(e.to_string()))?,
    })
}
