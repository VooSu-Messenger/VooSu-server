mod chats;
mod users;

use crate::domain::{DomainError, DomainResult, User};
use sqlx::postgres::PgPoolOptions;
use sqlx::PgPool;

#[derive(Clone)]
pub struct PostgresStore {
    pub(crate) pool: PgPool,
}

impl PostgresStore {
    pub async fn connect(dsn: &str) -> anyhow::Result<Self> {
        let pool = PgPoolOptions::new()
            .max_connections(16)
            .connect(dsn)
            .await?;
        let store = Self { pool };
        store.migrate().await?;
        Ok(store)
    }

    async fn migrate(&self) -> anyhow::Result<()> {
        let sql = include_str!("../../../migrations/001_init.sql");
        sqlx::raw_sql(sql).execute(&self.pool).await?;
        Ok(())
    }

    pub(crate) fn map_sqlx(err: sqlx::Error) -> DomainError {
        if let sqlx::Error::Database(db) = &err {
            if db.code().as_deref() == Some("23505") {
                return DomainError::UserExists;
            }
        }
        DomainError::other(err.to_string())
    }
}

pub(crate) fn scan_user_row(row: sqlx::postgres::PgRow) -> DomainResult<User> {
    use sqlx::Row;
    let public: serde_json::Value = row.try_get("public").map_err(|e| DomainError::other(e.to_string()))?;
    let private: serde_json::Value = row.try_get("private").map_err(|e| DomainError::other(e.to_string()))?;
    let tags: serde_json::Value = row.try_get("tags").map_err(|e| DomainError::other(e.to_string()))?;
    let tags_vec = match tags {
        serde_json::Value::Array(arr) => arr
            .into_iter()
            .filter_map(|v| v.as_str().map(|s| s.to_string()))
            .collect(),
        _ => Vec::new(),
    };
    Ok(User {
        id: row.try_get("id").map_err(|e| DomainError::other(e.to_string()))?,
        email: row.try_get("email").map_err(|e| DomainError::other(e.to_string()))?,
        username: row.try_get("username").map_err(|e| DomainError::other(e.to_string()))?,
        public,
        private,
        tags: tags_vec,
        created_at: row.try_get("created_at").map_err(|e| DomainError::other(e.to_string()))?,
        updated_at: row.try_get("updated_at").map_err(|e| DomainError::other(e.to_string()))?,
    })
}
