use super::PostgresStore;
use crate::domain::DomainResult;
use sqlx::Row;

#[derive(Debug, Clone)]
pub struct DeviceE2eKey {
    pub user_id: i32,
    pub device_id: String,
    pub pubkey: String,
}

#[derive(Debug, Clone)]
pub struct E2eWrap {
    pub user_id: i32,
    pub device_id: String,
    pub wrap: String,
}

impl PostgresStore {
    pub async fn upsert_device_e2e_key(
        &self,
        user_id: i32,
        device_id: &str,
        pubkey: &str,
    ) -> DomainResult<()> {
        sqlx::query(
            r#"
            INSERT INTO device_e2e_keys (user_id, device_id, pubkey, updated_at)
            VALUES ($1, $2, $3, NOW())
            ON CONFLICT (user_id, device_id)
            DO UPDATE SET pubkey = EXCLUDED.pubkey, updated_at = NOW()
            "#,
        )
        .bind(user_id)
        .bind(device_id)
        .bind(pubkey)
        .execute(&self.pool)
        .await
        .map_err(Self::map_sqlx)?;
        Ok(())
    }

    pub async fn device_e2e_keys_for_users(
        &self,
        user_ids: &[i32],
    ) -> DomainResult<Vec<DeviceE2eKey>> {
        if user_ids.is_empty() {
            return Ok(Vec::new());
        }
        let rows = sqlx::query(
            r#"
            SELECT user_id, device_id, pubkey
            FROM device_e2e_keys
            WHERE user_id = ANY($1)
            ORDER BY user_id, device_id
            "#,
        )
        .bind(user_ids)
        .fetch_all(&self.pool)
        .await
        .map_err(Self::map_sqlx)?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(DeviceE2eKey {
                user_id: row.try_get("user_id").map_err(Self::map_sqlx)?,
                device_id: row.try_get("device_id").map_err(Self::map_sqlx)?,
                pubkey: row.try_get("pubkey").map_err(Self::map_sqlx)?,
            });
        }
        Ok(out)
    }

    pub async fn e2e_wrap_epoch(&self, topic: &str) -> DomainResult<i32> {
        let epoch: Option<i32> =
            sqlx::query_scalar("SELECT MAX(epoch) FROM e2e_key_wraps WHERE topic = $1")
                .bind(topic)
                .fetch_one(&self.pool)
                .await
                .map_err(Self::map_sqlx)?;
        Ok(epoch.unwrap_or(0))
    }

    pub async fn e2e_wraps_for_user(
        &self,
        topic: &str,
        epoch: i32,
        user_id: i32,
    ) -> DomainResult<Vec<E2eWrap>> {
        let rows = sqlx::query(
            r#"
            SELECT user_id, device_id, wrap
            FROM e2e_key_wraps
            WHERE topic = $1 AND epoch = $2 AND user_id = $3
            "#,
        )
        .bind(topic)
        .bind(epoch)
        .bind(user_id)
        .fetch_all(&self.pool)
        .await
        .map_err(Self::map_sqlx)?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(E2eWrap {
                user_id: row.try_get("user_id").map_err(Self::map_sqlx)?,
                device_id: row.try_get("device_id").map_err(Self::map_sqlx)?,
                wrap: row.try_get("wrap").map_err(Self::map_sqlx)?,
            });
        }
        Ok(out)
    }

    pub async fn upsert_e2e_wraps(
        &self,
        topic: &str,
        epoch: i32,
        wraps: &[E2eWrap],
    ) -> DomainResult<()> {
        let mut tx = self.pool.begin().await.map_err(Self::map_sqlx)?;
        for w in wraps {
            sqlx::query(
                r#"
                INSERT INTO e2e_key_wraps (topic, epoch, user_id, device_id, wrap, updated_at)
                VALUES ($1, $2, $3, $4, $5, NOW())
                ON CONFLICT (topic, epoch, user_id, device_id)
                DO UPDATE SET wrap = EXCLUDED.wrap, updated_at = NOW()
                "#,
            )
            .bind(topic)
            .bind(epoch)
            .bind(w.user_id)
            .bind(&w.device_id)
            .bind(&w.wrap)
            .execute(&mut *tx)
            .await
            .map_err(Self::map_sqlx)?;
        }
        tx.commit().await.map_err(Self::map_sqlx)?;
        Ok(())
    }

    pub async fn e2e_wrapped_devices(
        &self,
        topic: &str,
        epoch: i32,
    ) -> DomainResult<Vec<(i32, String)>> {
        let rows = sqlx::query(
            r#"
            SELECT user_id, device_id
            FROM e2e_key_wraps
            WHERE topic = $1 AND epoch = $2
            ORDER BY user_id, device_id
            "#,
        )
        .bind(topic)
        .bind(epoch)
        .fetch_all(&self.pool)
        .await
        .map_err(Self::map_sqlx)?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push((
                row.try_get("user_id").map_err(Self::map_sqlx)?,
                row.try_get("device_id").map_err(Self::map_sqlx)?,
            ));
        }
        Ok(out)
    }
}
