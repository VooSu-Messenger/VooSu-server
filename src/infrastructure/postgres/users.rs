use super::{scan_user_row, PostgresStore};
use crate::domain::{DomainError, DomainResult, User};

impl PostgresStore {
    pub async fn create_user(&self, user: &User) -> DomainResult<()> {
        let tags = serde_json::to_value(&user.tags).unwrap_or_else(|_| serde_json::json!([]));
        let email = if user.email.is_empty() {
            None
        } else {
            Some(user.email.as_str())
        };
        let username = if user.username.is_empty() {
            None
        } else {
            Some(user.username.as_str())
        };

        sqlx::query(
            r#"
            INSERT INTO users (id, email, username, public, private, tags, created_at, updated_at)
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
            "#,
        )
        .bind(&user.id)
        .bind(email)
        .bind(username)
        .bind(&user.public)
        .bind(&user.private)
        .bind(tags)
        .bind(user.created_at)
        .bind(user.updated_at)
        .execute(&self.pool)
        .await
        .map_err(Self::map_sqlx)?;
        Ok(())
    }

    pub async fn user_by_email(&self, email: &str) -> DomainResult<User> {
        let row = sqlx::query(
            r#"
            SELECT id, COALESCE(email, '') AS email, COALESCE(username, '') AS username,
                   public, private, tags, created_at, updated_at
            FROM users WHERE email = $1
            "#,
        )
        .bind(email)
        .fetch_optional(&self.pool)
        .await
        .map_err(Self::map_sqlx)?;

        match row {
            Some(r) => scan_user_row(r),
            None => Err(DomainError::UserNotFound),
        }
    }

    pub async fn user_by_id(&self, id: &str) -> DomainResult<User> {
        let row = sqlx::query(
            r#"
            SELECT id, COALESCE(email, '') AS email, COALESCE(username, '') AS username,
                   public, private, tags, created_at, updated_at
            FROM users WHERE id = $1
            "#,
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(Self::map_sqlx)?;

        match row {
            Some(r) => scan_user_row(r),
            None => Err(DomainError::UserNotFound),
        }
    }

    pub async fn update_user_display_name(
        &self,
        user_id: &str,
        display_name: &str,
    ) -> DomainResult<User> {
        let display_name = display_name.trim();
        if display_name.is_empty() {
            return Err(DomainError::other("empty display name"));
        }

        let row = sqlx::query(
            r#"
            UPDATE users
            SET username = $2,
                public = jsonb_set(COALESCE(public, '{}'::jsonb), '{fn}', to_jsonb($2::text), true),
                updated_at = NOW()
            WHERE id = $1
            RETURNING id, COALESCE(email, '') AS email, COALESCE(username, '') AS username,
                      public, private, tags, created_at, updated_at
            "#,
        )
        .bind(user_id)
        .bind(display_name)
        .fetch_optional(&self.pool)
        .await
        .map_err(Self::map_sqlx)?;

        match row {
            Some(r) => scan_user_row(r),
            None => Err(DomainError::UserNotFound),
        }
    }

    pub async fn search_users(
        &self,
        query: &str,
        limit: i32,
        exclude_user_id: &str,
    ) -> DomainResult<Vec<User>> {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return Ok(Vec::new());
        }
        let limit = if limit <= 0 { 20 } else { limit };

        let rows = sqlx::query(
            r#"
            SELECT id, COALESCE(email, '') AS email, COALESCE(username, '') AS username,
                   public, private, tags, created_at, updated_at
            FROM users
            WHERE id <> $1
              AND (
                (username IS NOT NULL AND lower(username) LIKE '%' || $2 || '%')
                OR lower(COALESCE(public->>'fn', '')) LIKE '%' || $2 || '%'
              )
            ORDER BY username NULLS LAST
            LIMIT $3
            "#,
        )
        .bind(exclude_user_id)
        .bind(&query)
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(Self::map_sqlx)?;

        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(scan_user_row(row)?);
        }
        Ok(out)
    }
}
