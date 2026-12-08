use super::PostgresStore;
use crate::domain::{AuthToken, DomainError, DomainResult};
use chrono::Utc;

impl PostgresStore {
    pub async fn save_token(&self, token: &AuthToken) -> DomainResult<()> {
        if token.expires_at <= Utc::now() {
            return Err(DomainError::TokenInvalid);
        }
        sqlx::query(
            r#"
            INSERT INTO user_sessions (user_id, access_token, expires_at, created_at)
            VALUES ($1, $2, $3, NOW())
            "#,
        )
        .bind(token.user_id)
        .bind(&token.token)
        .bind(token.expires_at)
        .execute(&self.pool)
        .await
        .map_err(Self::map_sqlx)?;
        Ok(())
    }

    pub async fn token_by_value(&self, token: &str) -> DomainResult<AuthToken> {
        let row = sqlx::query(
            r#"
            SELECT user_id, access_token, expires_at
            FROM user_sessions
            WHERE access_token = $1
            "#,
        )
        .bind(token)
        .fetch_optional(&self.pool)
        .await
        .map_err(Self::map_sqlx)?;

        let Some(row) = row else {
            return Err(DomainError::TokenInvalid);
        };

        use sqlx::Row;
        let expires_at: chrono::DateTime<Utc> = row
            .try_get("expires_at")
            .map_err(|e| DomainError::other(e.to_string()))?;
        if Utc::now() > expires_at {
            let _ = sqlx::query("DELETE FROM user_sessions WHERE access_token = $1")
                .bind(token)
                .execute(&self.pool)
                .await;
            return Err(DomainError::TokenInvalid);
        }

        Ok(AuthToken {
            token: row
                .try_get("access_token")
                .map_err(|e| DomainError::other(e.to_string()))?,
            user_id: row
                .try_get("user_id")
                .map_err(|e| DomainError::other(e.to_string()))?,
            expires_at,
        })
    }

    pub async fn upsert_device_token(
        &self,
        user_id: i32,
        token: &str,
        platform: &str,
    ) -> DomainResult<()> {
        if token.is_empty() {
            return Ok(());
        }
        sqlx::query(
            r#"
            INSERT INTO device_tokens (user_id, token, platform, updated_at)
            VALUES ($1, $2, $3, NOW())
            ON CONFLICT (user_id, token) DO UPDATE
            SET platform = EXCLUDED.platform, updated_at = NOW()
            "#,
        )
        .bind(user_id)
        .bind(token)
        .bind(platform)
        .execute(&self.pool)
        .await
        .map_err(Self::map_sqlx)?;
        Ok(())
    }

    pub async fn delete_device_token(&self, token: &str) -> DomainResult<()> {
        if token.is_empty() {
            return Ok(());
        }
        sqlx::query("DELETE FROM device_tokens WHERE token = $1")
            .bind(token)
            .execute(&self.pool)
            .await
            .map_err(Self::map_sqlx)?;
        Ok(())
    }

    pub async fn device_tokens_for_user(&self, user_id: i32) -> DomainResult<Vec<String>> {
        let rows = sqlx::query(
            r#"
            SELECT token FROM device_tokens WHERE user_id = $1
            "#,
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await
        .map_err(Self::map_sqlx)?;

        use sqlx::Row;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(
                row.try_get("token")
                    .map_err(|e| DomainError::other(e.to_string()))?,
            );
        }
        Ok(out)
    }
}
