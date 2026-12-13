use super::{PostgresStore, scan_user_row};
use crate::domain::{DomainError, DomainResult, User};
use chrono::{DateTime, Utc};

impl PostgresStore {
    pub async fn create_user(&self, email: &str, name: &str, surname: &str) -> DomainResult<User> {
        let email = if email.is_empty() { None } else { Some(email) };

        let row = sqlx::query(
            r#"
            INSERT INTO users (email, username, name, surname, created_at, updated_at)
            VALUES ($1, '', $2, $3, NOW(), NOW())
            RETURNING id, COALESCE(email, '') AS email, COALESCE(username, '') AS username,
                      name, surname, photo_file_id, last_seen_at, created_at, updated_at
            "#,
        )
        .bind(email)
        .bind(name)
        .bind(surname)
        .fetch_one(&self.pool)
        .await
        .map_err(Self::map_sqlx)?;
        scan_user_row(row)
    }

    pub async fn user_by_email(&self, email: &str) -> DomainResult<User> {
        let row = sqlx::query(
            r#"
            SELECT id, COALESCE(email, '') AS email, COALESCE(username, '') AS username,
                   name, surname, photo_file_id, last_seen_at, created_at, updated_at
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

    pub async fn users_by_ids(&self, ids: &[i32]) -> DomainResult<Vec<User>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let rows = sqlx::query(
            r#"
            SELECT id, COALESCE(email, '') AS email, COALESCE(username, '') AS username,
                   name, surname, photo_file_id, last_seen_at, created_at, updated_at
            FROM users WHERE id = ANY($1)
            "#,
        )
        .bind(ids)
        .fetch_all(&self.pool)
        .await
        .map_err(Self::map_sqlx)?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(scan_user_row(row)?);
        }
        Ok(out)
    }

    pub async fn user_by_id(&self, id: i32) -> DomainResult<User> {
        let row = sqlx::query(
            r#"
            SELECT id, COALESCE(email, '') AS email, COALESCE(username, '') AS username,
                   name, surname, photo_file_id, last_seen_at, created_at, updated_at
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
        user_id: i32,
        name: &str,
        surname: &str,
    ) -> DomainResult<User> {
        let name = name.trim();
        let surname = surname.trim();
        if name.is_empty() {
            return Err(DomainError::other("empty name"));
        }

        let row = sqlx::query(
            r#"
            UPDATE users
            SET name = $2,
                surname = $3,
                updated_at = NOW()
            WHERE id = $1
            RETURNING id, COALESCE(email, '') AS email, COALESCE(username, '') AS username,
                      name, surname, photo_file_id, last_seen_at, created_at, updated_at
            "#,
        )
        .bind(user_id)
        .bind(name)
        .bind(surname)
        .fetch_optional(&self.pool)
        .await
        .map_err(Self::map_sqlx)?;

        match row {
            Some(r) => scan_user_row(r),
            None => Err(DomainError::UserNotFound),
        }
    }

    pub async fn update_username(&self, user_id: i32, username: &str) -> DomainResult<User> {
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
                      name, surname, photo_file_id, last_seen_at, created_at, updated_at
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

    pub async fn update_user_photo(
        &self,
        user_id: i32,
        file_id: Option<&str>,
    ) -> DomainResult<User> {
        let row = sqlx::query(
            r#"
            UPDATE users
            SET photo_file_id = $2,
                updated_at = NOW()
            WHERE id = $1
            RETURNING id, COALESCE(email, '') AS email, COALESCE(username, '') AS username,
                      name, surname, photo_file_id, last_seen_at, created_at, updated_at
            "#,
        )
        .bind(user_id)
        .bind(file_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(Self::map_sqlx)?;

        match row {
            Some(r) => scan_user_row(r),
            None => Err(DomainError::UserNotFound),
        }
    }

    pub async fn update_user_email(&self, user_id: i32, email: &str) -> DomainResult<User> {
        let email = email.trim().to_lowercase();
        if email.is_empty() {
            return Err(DomainError::other("empty email"));
        }

        let row = sqlx::query(
            r#"
            UPDATE users
            SET email = $2,
                updated_at = NOW()
            WHERE id = $1
            RETURNING id, COALESCE(email, '') AS email, COALESCE(username, '') AS username,
                      name, surname, photo_file_id, last_seen_at, created_at, updated_at
            "#,
        )
        .bind(user_id)
        .bind(&email)
        .fetch_optional(&self.pool)
        .await
        .map_err(Self::map_sqlx)?;

        match row {
            Some(r) => scan_user_row(r),
            None => Err(DomainError::UserNotFound),
        }
    }

    pub async fn update_last_seen(&self, user_id: i32, at: DateTime<Utc>) -> DomainResult<()> {
        sqlx::query("UPDATE users SET last_seen_at = $2 WHERE id = $1")
            .bind(user_id)
            .bind(at)
            .execute(&self.pool)
            .await
            .map_err(Self::map_sqlx)?;
        Ok(())
    }

    pub async fn search_users(
        &self,
        query: &str,
        limit: i32,
        offset: i32,
        exclude_user_id: i32,
    ) -> DomainResult<Vec<User>> {
        let mut query = query.trim().to_lowercase();
        if let Some(rest) = query.strip_prefix('@') {
            query = rest.trim().to_string();
        }
        if query.is_empty() {
            return Ok(Vec::new());
        }
        let limit = if limit <= 0 { 20 } else { limit };
        let offset = if offset < 0 { 0 } else { offset };

        let rows = sqlx::query(
            r#"
            SELECT id, COALESCE(email, '') AS email, COALESCE(username, '') AS username,
                   name, surname, photo_file_id, last_seen_at, created_at, updated_at,
                   CASE
                     WHEN username <> '' AND lower(username) = $2 THEN 0
                     WHEN username <> '' AND lower(username) LIKE $2 || '%' THEN 1
                     WHEN username <> '' AND lower(username) LIKE '%' || $2 || '%' THEN 2
                     WHEN lower(name) LIKE $2 || '%'
                       OR lower(surname) LIKE $2 || '%'
                       OR lower(trim(both ' ' from concat_ws(' ', name, surname)))
                            LIKE $2 || '%' THEN 3
                     ELSE 4
                   END AS rank
            FROM users
            WHERE id <> $1
              AND (
                (username <> '' AND lower(username) LIKE '%' || $2 || '%')
                OR lower(name) LIKE '%' || $2 || '%'
                OR lower(surname) LIKE '%' || $2 || '%'
                OR lower(trim(both ' ' from concat_ws(' ', name, surname)))
                    LIKE '%' || $2 || '%'
              )
            ORDER BY rank, lower(username), lower(name), lower(surname)
            LIMIT $3 OFFSET $4
            "#,
        )
        .bind(exclude_user_id)
        .bind(&query)
        .bind(limit)
        .bind(offset)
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
