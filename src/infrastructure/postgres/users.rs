use super::{scan_user_row, PostgresStore};
use crate::domain::{DomainError, DomainResult, User};

impl PostgresStore {
    pub async fn create_user(&self, user: &User) -> DomainResult<()> {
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
            INSERT INTO users (id, email, username, first_name, last_name, created_at, updated_at)
            VALUES ($1, $2, $3, $4, $5, $6, $7)
            "#,
        )
        .bind(&user.id)
        .bind(email)
        .bind(username)
        .bind(&user.first_name)
        .bind(&user.last_name)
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
                   first_name, last_name, created_at, updated_at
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
                   first_name, last_name, created_at, updated_at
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

    pub async fn update_user_profile(
        &self,
        user_id: &str,
        first_name: &str,
        last_name: &str,
    ) -> DomainResult<User> {
        let first_name = first_name.trim();
        let last_name = last_name.trim();
        if first_name.is_empty() {
            return Err(DomainError::other("empty first name"));
        }

        let row = sqlx::query(
            r#"
            UPDATE users
            SET first_name = $2,
                last_name = $3,
                updated_at = NOW()
            WHERE id = $1
            RETURNING id, COALESCE(email, '') AS email, COALESCE(username, '') AS username,
                      first_name, last_name, created_at, updated_at
            "#,
        )
        .bind(user_id)
        .bind(first_name)
        .bind(last_name)
        .fetch_optional(&self.pool)
        .await
        .map_err(Self::map_sqlx)?;

        match row {
            Some(r) => scan_user_row(r),
            None => Err(DomainError::UserNotFound),
        }
    }

    pub async fn update_username(&self, user_id: &str, username: &str) -> DomainResult<User> {
        let username = username.trim().to_lowercase();
        if username.is_empty() {
            return Err(DomainError::other("empty username"));
        }

        let row = sqlx::query(
            r#"
            UPDATE users
            SET username = $2,
                updated_at = NOW()
            WHERE id = $1
            RETURNING id, COALESCE(email, '') AS email, COALESCE(username, '') AS username,
                      first_name, last_name, created_at, updated_at
            "#,
        )
        .bind(user_id)
        .bind(&username)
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
                   first_name, last_name, created_at, updated_at
            FROM users
            WHERE id <> $1
              AND (
                (username IS NOT NULL AND lower(username) LIKE '%' || $2 || '%')
                OR lower(first_name) LIKE '%' || $2 || '%'
                OR lower(last_name) LIKE '%' || $2 || '%'
                OR lower(trim(both ' ' from concat_ws(' ', first_name, last_name)))
                    LIKE '%' || $2 || '%'
              )
            ORDER BY lower(first_name), lower(last_name)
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
