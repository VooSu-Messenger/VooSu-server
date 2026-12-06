use super::PostgresStore;
use crate::domain::{ChatRecord, Contact, DomainError, DomainResult, Message};
use crate::protocol::chatid;
use chrono::Utc;
use sqlx::Row;
use std::collections::HashMap;

impl PostgresStore {
    pub async fn ensure_chat(&self, chat_id: &str) -> DomainResult<()> {
        let now = Utc::now();
        sqlx::query(
            r#"
            INSERT INTO chats (id, seq, title, created_at, updated_at)
            VALUES ($1, 0, '', $2, $2)
            ON CONFLICT (id) DO NOTHING
            "#,
        )
        .bind(chat_id)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(Self::map_sqlx)?;
        Ok(())
    }

    async fn load_subscribers(&self, chat_id: &str) -> DomainResult<HashMap<String, bool>> {
        let rows = sqlx::query("SELECT user_id FROM chat_subscribers WHERE chat_id = $1")
            .bind(chat_id)
            .fetch_all(&self.pool)
            .await
            .map_err(Self::map_sqlx)?;
        let mut out = HashMap::new();
        for row in rows {
            let uid: String = row
                .try_get(0)
                .map_err(|e| DomainError::other(e.to_string()))?;
            out.insert(uid, true);
        }
        Ok(out)
    }

    pub async fn chat_by_id(&self, chat_id: &str) -> DomainResult<Option<ChatRecord>> {
        let row = sqlx::query(
            r#"
            SELECT id, seq, title, created_at, updated_at
            FROM chats WHERE id = $1
            "#,
        )
        .bind(chat_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(Self::map_sqlx)?;

        let Some(row) = row else {
            return Ok(None);
        };

        let mut rec = ChatRecord {
            id: row
                .try_get("id")
                .map_err(|e| DomainError::other(e.to_string()))?,
            seq: row
                .try_get("seq")
                .map_err(|e| DomainError::other(e.to_string()))?,
            subscribers: HashMap::new(),
            title: row
                .try_get("title")
                .map_err(|e| DomainError::other(e.to_string()))?,
            created_at: row
                .try_get("created_at")
                .map_err(|e| DomainError::other(e.to_string()))?,
            updated_at: row
                .try_get("updated_at")
                .map_err(|e| DomainError::other(e.to_string()))?,
        };
        rec.subscribers = self.load_subscribers(chat_id).await?;
        Ok(Some(rec))
    }

    pub async fn add_subscriber(&self, chat_id: &str, user_id: &str) -> DomainResult<()> {
        let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM chats WHERE id = $1)")
            .bind(chat_id)
            .fetch_one(&self.pool)
            .await
            .map_err(Self::map_sqlx)?;
        if !exists {
            return Err(DomainError::other("чат не найден"));
        }

        sqlx::query(
            r#"
            INSERT INTO chat_subscribers (chat_id, user_id)
            VALUES ($1, $2)
            ON CONFLICT DO NOTHING
            "#,
        )
        .bind(chat_id)
        .bind(user_id)
        .execute(&self.pool)
        .await
        .map_err(Self::map_sqlx)?;

        let _ = sqlx::query("UPDATE chats SET updated_at = $2 WHERE id = $1")
            .bind(chat_id)
            .bind(Utc::now())
            .execute(&self.pool)
            .await;
        Ok(())
    }

    pub async fn remove_subscriber(&self, chat_id: &str, user_id: &str) -> DomainResult<()> {
        let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM chats WHERE id = $1)")
            .bind(chat_id)
            .fetch_one(&self.pool)
            .await
            .map_err(Self::map_sqlx)?;
        if !exists {
            return Err(DomainError::other("чат не найден"));
        }

        sqlx::query("DELETE FROM chat_subscribers WHERE chat_id = $1 AND user_id = $2")
            .bind(chat_id)
            .bind(user_id)
            .execute(&self.pool)
            .await
            .map_err(Self::map_sqlx)?;

        sqlx::query("UPDATE chats SET updated_at = $2 WHERE id = $1")
            .bind(chat_id)
            .bind(Utc::now())
            .execute(&self.pool)
            .await
            .map_err(Self::map_sqlx)?;
        Ok(())
    }

    pub async fn add_contact(&self, user_id: &str, contact: Contact) -> DomainResult<()> {
        sqlx::query(
            r#"
            INSERT INTO contacts (
                user_id, chat_id, peer_user, acs_mode, title,
                seq, read_seq, recv_seq, updated_at, touched_at
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
            ON CONFLICT (user_id, chat_id) DO UPDATE SET
                peer_user = CASE
                    WHEN EXCLUDED.peer_user = '' THEN contacts.peer_user
                    ELSE EXCLUDED.peer_user
                END,
                acs_mode = EXCLUDED.acs_mode,
                title = CASE
                    WHEN EXCLUDED.title = '' THEN contacts.title
                    ELSE EXCLUDED.title
                END,
                seq = GREATEST(contacts.seq, EXCLUDED.seq),
                read_seq = GREATEST(contacts.read_seq, EXCLUDED.read_seq),
                recv_seq = GREATEST(contacts.recv_seq, EXCLUDED.recv_seq),
                updated_at = EXCLUDED.updated_at,
                touched_at = GREATEST(contacts.touched_at, EXCLUDED.touched_at)
            "#,
        )
        .bind(user_id)
        .bind(&contact.chat_id)
        .bind(&contact.user)
        .bind(&contact.acs_mode)
        .bind(&contact.title)
        .bind(contact.seq)
        .bind(contact.read)
        .bind(contact.recv)
        .bind(contact.updated_at)
        .bind(contact.touched_at)
        .execute(&self.pool)
        .await
        .map_err(Self::map_sqlx)?;
        Ok(())
    }

    pub async fn contacts(&self, user_id: &str) -> DomainResult<Vec<Contact>> {
        let rows = sqlx::query(
            r#"
            SELECT c.chat_id, c.peer_user, c.acs_mode, c.title, c.seq, c.read_seq, c.recv_seq,
                   c.updated_at, c.touched_at,
                   m.from_user AS msg_from, m.ts AS msg_ts, m.text AS msg_text
            FROM contacts c
            LEFT JOIN messages m
              ON m.chat_id = c.chat_id AND m.seq = c.seq AND c.seq > 0
            WHERE c.user_id = $1
            "#,
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await
        .map_err(Self::map_sqlx)?;

        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let chat_id: String = row
                .try_get("chat_id")
                .map_err(|e| DomainError::other(e.to_string()))?;
            let seq: i32 = row
                .try_get("seq")
                .map_err(|e| DomainError::other(e.to_string()))?;
            let msg_from: Option<String> = row.try_get("msg_from").ok().flatten();
            let last_message = match msg_from {
                Some(from) => Some(Message {
                    chat_id: chat_id.clone(),
                    from,
                    seq,
                    ts: row
                        .try_get("msg_ts")
                        .map_err(|e| DomainError::other(e.to_string()))?,
                    text: row
                        .try_get("msg_text")
                        .map_err(|e| DomainError::other(e.to_string()))?,
                }),
                None => None,
            };
            out.push(Contact {
                chat_id,
                user: row
                    .try_get("peer_user")
                    .map_err(|e| DomainError::other(e.to_string()))?,
                acs_mode: row
                    .try_get("acs_mode")
                    .map_err(|e| DomainError::other(e.to_string()))?,
                title: row
                    .try_get("title")
                    .map_err(|e| DomainError::other(e.to_string()))?,
                seq,
                read: row
                    .try_get("read_seq")
                    .map_err(|e| DomainError::other(e.to_string()))?,
                recv: row
                    .try_get("recv_seq")
                    .map_err(|e| DomainError::other(e.to_string()))?,
                last_message,
                updated_at: row
                    .try_get("updated_at")
                    .map_err(|e| DomainError::other(e.to_string()))?,
                touched_at: row
                    .try_get("touched_at")
                    .map_err(|e| DomainError::other(e.to_string()))?,
            });
        }
        Ok(out)
    }

    pub async fn append_message(
        &self,
        chat_id: &str,
        from: &str,
        text: &str,
    ) -> DomainResult<(i32, Message)> {
        let mut tx = self.pool.begin().await.map_err(Self::map_sqlx)?;
        let now = Utc::now();

        let seq: Option<i32> = sqlx::query_scalar(
            r#"
            UPDATE chats SET seq = seq + 1, updated_at = $2
            WHERE id = $1
            RETURNING seq
            "#,
        )
        .bind(chat_id)
        .bind(now)
        .fetch_optional(&mut *tx)
        .await
        .map_err(Self::map_sqlx)?;

        let Some(seq) = seq else {
            return Err(DomainError::other("чат не найден"));
        };

        sqlx::query(
            r#"
            INSERT INTO messages (chat_id, seq, from_user, ts, text)
            VALUES ($1, $2, $3, $4, $5)
            "#,
        )
        .bind(chat_id)
        .bind(seq)
        .bind(from)
        .bind(now)
        .bind(text)
        .execute(&mut *tx)
        .await
        .map_err(Self::map_sqlx)?;

        sqlx::query(
            r#"
            INSERT INTO contacts (
                user_id, chat_id, peer_user, acs_mode, title,
                seq, read_seq, recv_seq, updated_at, touched_at
            )
            SELECT
                s.user_id,
                $1,
                COALESCE(NULLIF(c.peer_user, ''), ''),
                COALESCE(NULLIF(c.acs_mode, ''), 'JRWPS'),
                COALESCE(c.title, ''),
                $2,
                COALESCE(c.read_seq, 0),
                CASE
                    WHEN s.user_id = $4 THEN GREATEST(COALESCE(c.recv_seq, 0), $2)
                    ELSE COALESCE(c.recv_seq, 0)
                END,
                $3,
                $3
            FROM chat_subscribers s
            LEFT JOIN contacts c
              ON c.user_id = s.user_id AND c.chat_id = $1
            WHERE s.chat_id = $1
            ON CONFLICT (user_id, chat_id) DO UPDATE SET
                seq = GREATEST(contacts.seq, EXCLUDED.seq),
                touched_at = GREATEST(contacts.touched_at, EXCLUDED.touched_at),
                updated_at = EXCLUDED.updated_at,
                recv_seq = CASE
                    WHEN contacts.user_id = $4 THEN GREATEST(contacts.recv_seq, EXCLUDED.recv_seq)
                    ELSE contacts.recv_seq
                END
            "#,
        )
        .bind(chat_id)
        .bind(seq)
        .bind(now)
        .bind(from)
        .execute(&mut *tx)
        .await
        .map_err(Self::map_sqlx)?;

        tx.commit().await.map_err(Self::map_sqlx)?;

        Ok((
            seq,
            Message {
                chat_id: chat_id.to_string(),
                from: from.to_string(),
                seq,
                ts: now,
                text: text.to_string(),
            },
        ))
    }

    pub async fn update_contact_note(
        &self,
        user_id: &str,
        chat_id: &str,
        what: &str,
        seq: i32,
    ) -> DomainResult<()> {
        let now = Utc::now();
        let result = match what {
            "read" => {
                sqlx::query(
                    r#"
                    UPDATE contacts
                    SET read_seq = GREATEST(read_seq, $3),
                        recv_seq = GREATEST(recv_seq, $3),
                        updated_at = $4
                    WHERE user_id = $1 AND chat_id = $2 AND $3 > 0
                    "#,
                )
                .bind(user_id)
                .bind(chat_id)
                .bind(seq)
                .bind(now)
                .execute(&self.pool)
                .await
                .map_err(Self::map_sqlx)?
            }
            "recv" => {
                sqlx::query(
                    r#"
                    UPDATE contacts
                    SET recv_seq = GREATEST(recv_seq, $3),
                        updated_at = $4
                    WHERE user_id = $1 AND chat_id = $2 AND $3 > 0
                    "#,
                )
                .bind(user_id)
                .bind(chat_id)
                .bind(seq)
                .bind(now)
                .execute(&self.pool)
                .await
                .map_err(Self::map_sqlx)?
            }
            _ => return Err(DomainError::other("неизвестный note.what")),
        };
        if result.rows_affected() == 0 {
            return Err(DomainError::other("контакт не найден"));
        }
        Ok(())
    }

    pub async fn query_messages(
        &self,
        chat_id: &str,
        since: i32,
        before: i32,
        limit: i32,
    ) -> DomainResult<Vec<Message>> {
        let limit = if limit <= 0 { 24 } else { limit };
        let rows = sqlx::query(
            r#"
            SELECT chat_id, seq, from_user, ts, text
            FROM (
                SELECT chat_id, seq, from_user, ts, text
                FROM messages
                WHERE chat_id = $1
                  AND ($2 = 0 OR seq > $2)
                  AND ($3 = 0 OR seq < $3)
                ORDER BY seq DESC
                LIMIT $4
            ) AS windowed
            ORDER BY seq ASC
            "#,
        )
        .bind(chat_id)
        .bind(since)
        .bind(before)
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(Self::map_sqlx)?;

        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(Message {
                chat_id: row
                    .try_get("chat_id")
                    .map_err(|e| DomainError::other(e.to_string()))?,
                from: row
                    .try_get("from_user")
                    .map_err(|e| DomainError::other(e.to_string()))?,
                seq: row
                    .try_get("seq")
                    .map_err(|e| DomainError::other(e.to_string()))?,
                ts: row
                    .try_get("ts")
                    .map_err(|e| DomainError::other(e.to_string()))?,
                text: row
                    .try_get("text")
                    .map_err(|e| DomainError::other(e.to_string()))?,
            });
        }
        Ok(out)
    }

    pub async fn search_groups(&self, query: &str, limit: i32) -> DomainResult<Vec<ChatRecord>> {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return Ok(Vec::new());
        }
        let limit = if limit <= 0 { 20 } else { limit };

        let rows = sqlx::query(
            r#"
            SELECT id, seq, title, created_at, updated_at
            FROM chats
            WHERE id LIKE $1 || '%'
              AND (
                lower(id) LIKE '%' || $2 || '%'
                OR lower(title) LIKE '%' || $2 || '%'
              )
            ORDER BY id
            LIMIT $3
            "#,
        )
        .bind(chatid::GRP)
        .bind(&query)
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(Self::map_sqlx)?;

        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(ChatRecord {
                id: row
                    .try_get("id")
                    .map_err(|e| DomainError::other(e.to_string()))?,
                seq: row
                    .try_get("seq")
                    .map_err(|e| DomainError::other(e.to_string()))?,
                subscribers: HashMap::new(),
                title: row
                    .try_get("title")
                    .map_err(|e| DomainError::other(e.to_string()))?,
                created_at: row
                    .try_get("created_at")
                    .map_err(|e| DomainError::other(e.to_string()))?,
                updated_at: row
                    .try_get("updated_at")
                    .map_err(|e| DomainError::other(e.to_string()))?,
            });
        }
        Ok(out)
    }
}
