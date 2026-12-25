use crate::domain::{
    DomainError, DomainResult, FileRecord, MediaStore, UploadSession, expected_part_len,
    mime_thumbable, part_count,
};
use crate::infrastructure::postgres::PostgresStore;
use crate::infrastructure::thumbs::make_thumb;
use async_trait::async_trait;
use chrono::{Duration, Utc};
use sqlx::{PgPool, Row};
use std::io::SeekFrom;
use std::path::{Path, PathBuf};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use uuid::Uuid;

const SESSION_COLUMNS: &str = "id, owner_user_id, mime, name, size, part_size, part_count, \
     fingerprint, received, staging_dir, expires_at, created_at";

#[derive(Clone)]
pub struct DiskMediaStore {
    pool: PgPool,
    root: PathBuf,
    staging_ttl: Duration,
}

impl DiskMediaStore {
    pub fn open(
        pg: &PostgresStore,
        root_dir: impl AsRef<Path>,
        staging_ttl_seconds: i64,
    ) -> anyhow::Result<Self> {
        let root = root_dir.as_ref().to_path_buf();
        std::fs::create_dir_all(root.join("staging"))?;
        std::fs::create_dir_all(root.join("files"))?;
        Ok(Self {
            pool: pg.pool.clone(),
            root,
            staging_ttl: Duration::seconds(staging_ttl_seconds.max(1)),
        })
    }

    fn staging_path(&self, upload_id: &str) -> PathBuf {
        self.root.join("staging").join(upload_id)
    }

    fn part_path(staging_dir: &Path, index: u32) -> PathBuf {
        staging_dir.join(format!("part_{index:06}"))
    }

    fn scan_session(row: &sqlx::postgres::PgRow) -> DomainResult<UploadSession> {
        let e = |e: sqlx::Error| DomainError::other(e.to_string());
        Ok(UploadSession {
            id: row.try_get("id").map_err(e)?,
            owner_user_id: row.try_get("owner_user_id").map_err(e)?,
            mime: row.try_get("mime").map_err(e)?,
            name: row.try_get("name").map_err(e)?,
            size: row.try_get("size").map_err(e)?,
            part_size: row.try_get("part_size").map_err(e)?,
            part_count: row.try_get("part_count").map_err(e)?,
            fingerprint: row.try_get("fingerprint").map_err(e)?,
            received: row.try_get("received").map_err(e)?,
            staging_dir: row.try_get("staging_dir").map_err(e)?,
            expires_at: row.try_get("expires_at").map_err(e)?,
            created_at: row.try_get("created_at").map_err(e)?,
        })
    }

    fn scan_file(row: &sqlx::postgres::PgRow) -> DomainResult<FileRecord> {
        let e = |e: sqlx::Error| DomainError::other(e.to_string());
        Ok(FileRecord {
            id: row.try_get("id").map_err(e)?,
            owner_user_id: row.try_get("owner_user_id").map_err(e)?,
            mime: row.try_get("mime").map_err(e)?,
            name: row.try_get("name").map_err(e)?,
            size: row.try_get("size").map_err(e)?,
            sha256: row.try_get("sha256").map_err(e)?,
            storage_path: row.try_get("storage_path").map_err(e)?,
            created_at: row.try_get("created_at").map_err(e)?,
        })
    }

    async fn drop_session(&self, session: &UploadSession) {
        let _ = sqlx::query("DELETE FROM upload_sessions WHERE id = $1")
            .bind(&session.id)
            .execute(&self.pool)
            .await;
        let _ = tokio::fs::remove_dir_all(&session.staging_dir).await;
    }

    fn thumb_index_path(&self, file_id: &str) -> PathBuf {
        self.root.join("files").join(format!("{file_id}.thumb"))
    }

    async fn read_all(&self, rec: &FileRecord) -> DomainResult<Vec<u8>> {
        tokio::fs::read(self.root.join(&rec.storage_path))
            .await
            .map_err(|e| DomainError::other(format!("read file: {e}")))
    }

    async fn put_bytes(
        &self,
        owner: i32,
        mime: &str,
        name: &str,
        bytes: &[u8],
    ) -> DomainResult<FileRecord> {
        let file_id = format!("f{}", Uuid::new_v4().simple());
        let rel_path = format!("files/{file_id}");
        let final_path = self.root.join(&rel_path);
        tokio::fs::write(&final_path, bytes)
            .await
            .map_err(|e| DomainError::other(format!("write file: {e}")))?;
        let row = sqlx::query(
            r#"
            INSERT INTO files (id, owner_user_id, mime, name, size, sha256, storage_path)
            VALUES ($1, $2, $3, $4, $5, '', $6)
            RETURNING id, owner_user_id, mime, name, size, sha256, storage_path, created_at
            "#,
        )
        .bind(&file_id)
        .bind(owner)
        .bind(mime)
        .bind(name)
        .bind(bytes.len() as i64)
        .bind(&rel_path)
        .fetch_one(&self.pool)
        .await;
        match row {
            Ok(r) => Self::scan_file(&r),
            Err(e) => {
                let _ = tokio::fs::remove_file(&final_path).await;
                Err(PostgresStore::map_sqlx(e))
            }
        }
    }
}

#[async_trait]
impl MediaStore for DiskMediaStore {
    async fn init_upload(
        &self,
        owner: i32,
        size: i64,
        mime: &str,
        name: &str,
        part_size: i32,
        fingerprint: &str,
    ) -> DomainResult<UploadSession> {
        let count = part_count(size, part_size);
        if count <= 0 {
            return Err(DomainError::bad_request("empty upload"));
        }

        if !fingerprint.is_empty() {
            let sql = format!(
                "SELECT {SESSION_COLUMNS} FROM upload_sessions \
                 WHERE owner_user_id = $1 AND fingerprint = $2 AND expires_at > NOW() \
                   AND size = $3 AND part_size = $4 AND mime = $5 \
                 ORDER BY created_at DESC LIMIT 1"
            );
            let row = sqlx::query(&sql)
                .bind(owner)
                .bind(fingerprint)
                .bind(size)
                .bind(part_size)
                .bind(mime)
                .fetch_optional(&self.pool)
                .await
                .map_err(PostgresStore::map_sqlx)?;
            if let Some(row) = row {
                let existing = Self::scan_session(&row)?;
                if tokio::fs::metadata(&existing.staging_dir).await.is_ok() {
                    return Ok(existing);
                }

                self.drop_session(&existing).await;
            }
        }

        let id = format!("u{}", Uuid::new_v4().simple());
        let dir = self.staging_path(&id);
        tokio::fs::create_dir_all(&dir)
            .await
            .map_err(|e| DomainError::other(format!("staging mkdir: {e}")))?;

        let received = vec![false; count as usize];
        let expires_at = Utc::now() + self.staging_ttl;
        let sql = format!(
            "INSERT INTO upload_sessions \
               (id, owner_user_id, mime, name, size, part_size, part_count, fingerprint, \
                received, staging_dir, expires_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11) \
             RETURNING {SESSION_COLUMNS}"
        );
        let row = sqlx::query(&sql)
            .bind(&id)
            .bind(owner)
            .bind(mime)
            .bind(name)
            .bind(size)
            .bind(part_size)
            .bind(count)
            .bind(fingerprint)
            .bind(&received)
            .bind(dir.to_string_lossy().as_ref())
            .bind(expires_at)
            .fetch_one(&self.pool)
            .await;
        match row {
            Ok(row) => Self::scan_session(&row),
            Err(e) => {
                let _ = tokio::fs::remove_dir_all(&dir).await;
                Err(PostgresStore::map_sqlx(e))
            }
        }
    }

    async fn get_upload(&self, upload_id: &str, owner: i32) -> DomainResult<UploadSession> {
        let sql = format!(
            "SELECT {SESSION_COLUMNS} FROM upload_sessions \
             WHERE id = $1 AND owner_user_id = $2"
        );
        let row = sqlx::query(&sql)
            .bind(upload_id)
            .bind(owner)
            .fetch_optional(&self.pool)
            .await
            .map_err(PostgresStore::map_sqlx)?;
        let Some(row) = row else {
            return Err(DomainError::NotFound);
        };
        let session = Self::scan_session(&row)?;
        if session.is_expired(Utc::now()) {
            self.drop_session(&session).await;
            return Err(DomainError::NotFound);
        }
        Ok(session)
    }

    async fn put_part(
        &self,
        upload_id: &str,
        owner: i32,
        part_index: u32,
        data: &[u8],
        crc32: u32,
    ) -> DomainResult<UploadSession> {
        let session = self.get_upload(upload_id, owner).await?;

        let Some(want_len) = expected_part_len(session.size, session.part_size, part_index) else {
            return Err(DomainError::bad_request("part index out of range"));
        };
        if data.len() != want_len {
            return Err(DomainError::bad_request("unexpected part length"));
        }
        if crc32fast::hash(data) != crc32 {
            return Err(DomainError::bad_request("crc32 mismatch"));
        }

        let dir = PathBuf::from(&session.staging_dir);
        let final_path = Self::part_path(&dir, part_index);
        let tmp_path = dir.join(format!("part_{part_index:06}.tmp"));
        let write = async {
            let mut f = tokio::fs::File::create(&tmp_path).await?;
            f.write_all(data).await?;
            f.flush().await?;
            drop(f);
            tokio::fs::rename(&tmp_path, &final_path).await
        };
        if let Err(e) = write.await {
            let _ = tokio::fs::remove_file(&tmp_path).await;
            return Err(DomainError::other(format!("write part: {e}")));
        }

        let sql = format!(
            "UPDATE upload_sessions SET received[($2::int + 1)] = TRUE \
             WHERE id = $1 AND owner_user_id = $3 RETURNING {SESSION_COLUMNS}"
        );
        let row = sqlx::query(&sql)
            .bind(upload_id)
            .bind(part_index as i32)
            .bind(owner)
            .fetch_optional(&self.pool)
            .await
            .map_err(PostgresStore::map_sqlx)?;
        match row {
            Some(row) => Self::scan_session(&row),
            None => Err(DomainError::NotFound),
        }
    }

    async fn finalize(&self, upload_id: &str, owner: i32) -> DomainResult<FileRecord> {
        let session = self.get_upload(upload_id, owner).await?;
        if !session.is_complete() {
            return Err(DomainError::bad_request("upload incomplete"));
        }

        let file_id = format!("f{}", Uuid::new_v4().simple());
        let rel_path = format!("files/{file_id}");
        let final_path = self.root.join(&rel_path);
        let tmp_path = self.root.join("files").join(format!("{file_id}.tmp"));
        let staging = PathBuf::from(&session.staging_dir);

        let assemble = async {
            let mut out = tokio::fs::File::create(&tmp_path).await?;
            let mut total: i64 = 0;
            for idx in 0..session.part_count as u32 {
                let bytes = tokio::fs::read(Self::part_path(&staging, idx)).await?;
                total += bytes.len() as i64;
                out.write_all(&bytes).await?;
            }
            out.flush().await?;
            Ok::<i64, std::io::Error>(total)
        };
        let total = match assemble.await {
            Ok(t) => t,
            Err(e) => {
                let _ = tokio::fs::remove_file(&tmp_path).await;
                return Err(DomainError::other(format!("assemble: {e}")));
            }
        };
        if total != session.size {
            let _ = tokio::fs::remove_file(&tmp_path).await;
            return Err(DomainError::bad_request("assembled size mismatch"));
        }

        let mut tx = self.pool.begin().await.map_err(PostgresStore::map_sqlx)?;
        let row = sqlx::query(
            r#"
            INSERT INTO files (id, owner_user_id, mime, name, size, sha256, storage_path)
            VALUES ($1, $2, $3, $4, $5, '', $6)
            RETURNING id, owner_user_id, mime, name, size, sha256, storage_path, created_at
            "#,
        )
        .bind(&file_id)
        .bind(owner)
        .bind(&session.mime)
        .bind(&session.name)
        .bind(session.size)
        .bind(&rel_path)
        .fetch_one(&mut *tx)
        .await;
        let row = match row {
            Ok(r) => r,
            Err(e) => {
                let _ = tokio::fs::remove_file(&tmp_path).await;
                return Err(PostgresStore::map_sqlx(e));
            }
        };

        let deleted =
            sqlx::query("DELETE FROM upload_sessions WHERE id = $1 AND owner_user_id = $2")
                .bind(upload_id)
                .bind(owner)
                .execute(&mut *tx)
                .await;
        match deleted {
            Ok(r) if r.rows_affected() == 1 => {}
            Ok(_) => {
                let _ = tokio::fs::remove_file(&tmp_path).await;
                return Err(DomainError::NotFound);
            }
            Err(e) => {
                let _ = tokio::fs::remove_file(&tmp_path).await;
                return Err(PostgresStore::map_sqlx(e));
            }
        }

        if let Err(e) = tokio::fs::rename(&tmp_path, &final_path).await {
            let _ = tokio::fs::remove_file(&tmp_path).await;
            return Err(DomainError::other(format!("rename file: {e}")));
        }
        if let Err(e) = tx.commit().await {
            let _ = tokio::fs::remove_file(&final_path).await;
            return Err(PostgresStore::map_sqlx(e));
        }

        let _ = tokio::fs::remove_dir_all(&staging).await;
        Self::scan_file(&row)
    }

    async fn get_file(&self, file_id: &str) -> DomainResult<FileRecord> {
        let row = sqlx::query(
            r#"
            SELECT id, owner_user_id, mime, name, size, sha256, storage_path, created_at
            FROM files WHERE id = $1
            "#,
        )
        .bind(file_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(PostgresStore::map_sqlx)?;
        match row {
            Some(r) => Self::scan_file(&r),
            None => Err(DomainError::NotFound),
        }
    }

    async fn read_file_part(
        &self,
        file_id: &str,
        part_index: u32,
        part_size: u32,
    ) -> DomainResult<Vec<u8>> {
        if part_size == 0 {
            return Err(DomainError::bad_request("part size"));
        }
        let rec = self.get_file(file_id).await?;
        let offset = part_index as u64 * part_size as u64;
        if offset >= rec.size.max(0) as u64 {
            return Err(DomainError::bad_request("part out of range"));
        }
        let want = (rec.size as u64 - offset).min(part_size as u64);

        let mut f = tokio::fs::File::open(self.root.join(&rec.storage_path))
            .await
            .map_err(|e| DomainError::other(format!("open file: {e}")))?;
        f.seek(SeekFrom::Start(offset))
            .await
            .map_err(|e| DomainError::other(format!("seek: {e}")))?;
        let mut buf = Vec::with_capacity(want as usize);
        f.take(want)
            .read_to_end(&mut buf)
            .await
            .map_err(|e| DomainError::other(format!("read: {e}")))?;
        if buf.len() as u64 != want {
            return Err(DomainError::other("short read"));
        }
        Ok(buf)
    }

    async fn file_accessible(&self, file_id: &str, _user_id: i32) -> DomainResult<bool> {
        let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM files WHERE id = $1)")
            .bind(file_id)
            .fetch_one(&self.pool)
            .await
            .map_err(PostgresStore::map_sqlx)?;
        Ok(exists)
    }

    async fn ensure_thumb(&self, file_id: &str) -> DomainResult<Option<String>> {
        let rec = self.get_file(file_id).await?;
        if !mime_thumbable(&rec.mime) {
            return Ok(None);
        }
        let index = self.thumb_index_path(&rec.id);
        if let Ok(existing) = tokio::fs::read_to_string(&index).await {
            let id = existing.trim().to_string();
            if !id.is_empty() && self.get_file(&id).await.is_ok() {
                return Ok(Some(id));
            }
        }
        let bytes = self.read_all(&rec).await?;
        let src = self.root.join(&rec.storage_path);
        let jpeg = match make_thumb(&rec.mime, &src, &bytes).await {
            Ok(v) if !v.is_empty() => v,
            Ok(_) => return Ok(None),
            Err(e) => {
                tracing::warn!(file_id = %rec.id, error = %e, "не удалось сделать превью");
                return Ok(None);
            }
        };
        let thumb = self
            .put_bytes(rec.owner_user_id, "image/jpeg", "thumb.jpg", &jpeg)
            .await?;
        let _ = tokio::fs::write(&index, thumb.id.as_bytes()).await;
        Ok(Some(thumb.id))
    }

    async fn purge_expired(&self) -> DomainResult<u64> {
        let rows = sqlx::query(
            "DELETE FROM upload_sessions WHERE expires_at <= NOW() RETURNING staging_dir",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(PostgresStore::map_sqlx)?;
        for row in &rows {
            if let Ok(dir) = row.try_get::<String, _>("staging_dir") {
                let _ = tokio::fs::remove_dir_all(dir).await;
            }
        }
        Ok(rows.len() as u64)
    }
}
