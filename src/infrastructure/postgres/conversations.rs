use super::PostgresStore;
use crate::domain::{
    Conversation, Dialog, DialogPrefs, DomainError, DomainResult, GroupChat, Message,
};
use crate::protocol::chatid;
use chrono::Utc;
use serde_json::Value;
use sqlx::Row;
use std::collections::HashMap;

fn content_from_row(content: Option<Value>, text: &str) -> Value {
    match content {
        Some(Value::Object(m)) if !m.is_empty() => Value::Object(m),
        _ => serde_json::json!({ "text": text }),
    }
}

fn head_from_row(head: Option<Option<Value>>) -> Option<Value> {
    match head.flatten() {
        Some(Value::Object(m)) if !m.is_empty() => Some(Value::Object(m)),
        _ => None,
    }
}

impl PostgresStore {
    fn scan_conversation(row: &sqlx::postgres::PgRow) -> DomainResult<Conversation> {
        Ok(Conversation {
            id: row
                .try_get("id")
                .map_err(|e| DomainError::other(e.to_string()))?,
            kind: row
                .try_get("kind")
                .map_err(|e| DomainError::other(e.to_string()))?,
            user_lo: row.try_get("user_lo").ok(),
            user_hi: row.try_get("user_hi").ok(),
            group_id: row.try_get("group_id").ok(),
            seq: row
                .try_get("seq")
                .map_err(|e| DomainError::other(e.to_string()))?,
            created_at: row
                .try_get("created_at")
                .map_err(|e| DomainError::other(e.to_string()))?,
            updated_at: row
                .try_get("updated_at")
                .map_err(|e| DomainError::other(e.to_string()))?,
            members: HashMap::new(),
        })
    }

    async fn load_members(&self, conv: &mut Conversation) -> DomainResult<()> {
        let mut members = HashMap::new();
        if conv.kind == chatid::KIND_P2P {
            if let (Some(lo), Some(hi)) = (conv.user_lo, conv.user_hi) {
                members.insert(lo, true);
                members.insert(hi, true);
            }
        } else if let Some(group_id) = conv.group_id {
            let rows = sqlx::query("SELECT user_id FROM group_members WHERE group_id = $1")
                .bind(group_id)
                .fetch_all(&self.pool)
                .await
                .map_err(Self::map_sqlx)?;
            for row in rows {
                let uid: i32 = row
                    .try_get(0)
                    .map_err(|e| DomainError::other(e.to_string()))?;
                members.insert(uid, true);
            }
        }
        conv.members = members;
        Ok(())
    }

    pub async fn ensure_p2p(&self, user_a: i32, user_b: i32) -> DomainResult<Conversation> {
        if user_a == user_b {
            return Err(DomainError::other("invalid p2p"));
        }
        let (lo, hi) = if user_a < user_b {
            (user_a, user_b)
        } else {
            (user_b, user_a)
        };

        if let Some(existing) = self.p2p_by_users(lo, hi).await? {
            return Ok(existing);
        }

        let r = sqlx::query(
            r#"
            INSERT INTO conversations (kind, user_lo, user_hi, seq, created_at, updated_at)
            VALUES ($1, $2, $3, 0, NOW(), NOW())
            RETURNING id, kind, user_lo, user_hi, group_id, seq, created_at, updated_at
            "#,
        )
        .bind(chatid::KIND_P2P)
        .bind(lo)
        .bind(hi)
        .fetch_one(&self.pool)
        .await;

        let mut conv = match r {
            Ok(row) => Self::scan_conversation(&row)?,
            Err(e) => {
                if let Some(existing) = self.p2p_by_users(lo, hi).await? {
                    return Ok(existing);
                }
                return Err(Self::map_sqlx(e));
            }
        };
        self.load_members(&mut conv).await?;
        Ok(conv)
    }

    async fn p2p_by_users(&self, lo: i32, hi: i32) -> DomainResult<Option<Conversation>> {
        let row = sqlx::query(
            r#"
            SELECT id, kind, user_lo, user_hi, group_id, seq, created_at, updated_at
            FROM conversations
            WHERE kind = $1 AND user_lo = $2 AND user_hi = $3
            "#,
        )
        .bind(chatid::KIND_P2P)
        .bind(lo)
        .bind(hi)
        .fetch_optional(&self.pool)
        .await
        .map_err(Self::map_sqlx)?;
        match row {
            Some(r) => {
                let mut c = Self::scan_conversation(&r)?;
                self.load_members(&mut c).await?;
                Ok(Some(c))
            }
            None => Ok(None),
        }
    }

    pub async fn create_group(
        &self,
        creator_id: i32,
        name: &str,
        discoverable: bool,
    ) -> DomainResult<(GroupChat, Conversation)> {
        let mut tx = self.pool.begin().await.map_err(Self::map_sqlx)?;

        let group_row = sqlx::query(
            r#"
            INSERT INTO group_chats (creator_id, name, discoverable, created_at, updated_at)
            VALUES ($1, $2, $3, NOW(), NOW())
            RETURNING id, creator_id, name, discoverable, photo_file_id, created_at, updated_at
            "#,
        )
        .bind(creator_id)
        .bind(name)
        .bind(discoverable)
        .fetch_one(&mut *tx)
        .await
        .map_err(Self::map_sqlx)?;

        let group = Self::scan_group_row(&group_row)?;

        sqlx::query(
            r#"
            INSERT INTO group_members (group_id, user_id, role)
            VALUES ($1, $2, $3)
            "#,
        )
        .bind(group.id)
        .bind(creator_id)
        .bind(chatid::ROLE_OWNER)
        .execute(&mut *tx)
        .await
        .map_err(Self::map_sqlx)?;

        let conv_row = sqlx::query(
            r#"
            INSERT INTO conversations (kind, group_id, seq, created_at, updated_at)
            VALUES ($1, $2, 0, NOW(), NOW())
            RETURNING id, kind, user_lo, user_hi, group_id, seq, created_at, updated_at
            "#,
        )
        .bind(chatid::KIND_GROUP)
        .bind(group.id)
        .fetch_one(&mut *tx)
        .await
        .map_err(Self::map_sqlx)?;

        tx.commit().await.map_err(Self::map_sqlx)?;

        let mut conv = Self::scan_conversation(&conv_row)?;
        self.load_members(&mut conv).await?;
        Ok((group, conv))
    }

    pub async fn conversation_by_topic(&self, topic: &str) -> DomainResult<Option<Conversation>> {
        if let Some((lo, hi)) = chatid::parse_p2p(topic) {
            return self.p2p_by_users(lo, hi).await;
        }
        if let Some(gid) = chatid::parse_group(topic) {
            let row = sqlx::query(
                r#"
                SELECT id, kind, user_lo, user_hi, group_id, seq, created_at, updated_at
                FROM conversations
                WHERE kind = $1 AND group_id = $2
                "#,
            )
            .bind(chatid::KIND_GROUP)
            .bind(gid)
            .fetch_optional(&self.pool)
            .await
            .map_err(Self::map_sqlx)?;
            return match row {
                Some(r) => {
                    let mut c = Self::scan_conversation(&r)?;
                    self.load_members(&mut c).await?;
                    Ok(Some(c))
                }
                None => Ok(None),
            };
        }
        Ok(None)
    }

    pub async fn conversation_by_id(&self, id: i64) -> DomainResult<Option<Conversation>> {
        let row = sqlx::query(
            r#"
            SELECT id, kind, user_lo, user_hi, group_id, seq, created_at, updated_at
            FROM conversations WHERE id = $1
            "#,
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(Self::map_sqlx)?;
        match row {
            Some(r) => {
                let mut c = Self::scan_conversation(&r)?;
                self.load_members(&mut c).await?;
                Ok(Some(c))
            }
            None => Ok(None),
        }
    }

    pub async fn update_group_name(&self, group_id: i32, name: &str) -> DomainResult<GroupChat> {
        let name = name.trim();
        if name.is_empty() {
            return Err(DomainError::other("empty group name"));
        }
        let row = sqlx::query(
            r#"
            UPDATE group_chats
            SET name = $2, updated_at = NOW()
            WHERE id = $1
            RETURNING id, creator_id, name, discoverable, photo_file_id, created_at, updated_at
            "#,
        )
        .bind(group_id)
        .bind(name)
        .fetch_optional(&self.pool)
        .await
        .map_err(Self::map_sqlx)?;
        match row {
            Some(r) => Self::scan_group_row(&r),
            None => Err(DomainError::other("group not found")),
        }
    }

    pub async fn update_group_discoverable(
        &self,
        group_id: i32,
        discoverable: bool,
    ) -> DomainResult<GroupChat> {
        let row = sqlx::query(
            r#"
            UPDATE group_chats
            SET discoverable = $2, updated_at = NOW()
            WHERE id = $1
            RETURNING id, creator_id, name, discoverable, photo_file_id, created_at, updated_at
            "#,
        )
        .bind(group_id)
        .bind(discoverable)
        .fetch_optional(&self.pool)
        .await
        .map_err(Self::map_sqlx)?;
        match row {
            Some(r) => Self::scan_group_row(&r),
            None => Err(DomainError::other("group not found")),
        }
    }

    pub async fn update_group_photo(
        &self,
        group_id: i32,
        file_id: Option<&str>,
    ) -> DomainResult<GroupChat> {
        let row = sqlx::query(
            r#"
            UPDATE group_chats
            SET photo_file_id = $2, updated_at = NOW()
            WHERE id = $1
            RETURNING id, creator_id, name, discoverable, photo_file_id, created_at, updated_at
            "#,
        )
        .bind(group_id)
        .bind(file_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(Self::map_sqlx)?;
        match row {
            Some(r) => Self::scan_group_row(&r),
            None => Err(DomainError::other("group not found")),
        }
    }

    pub async fn group_is_discoverable(&self, group_id: i32) -> DomainResult<bool> {
        let row: Option<bool> =
            sqlx::query_scalar("SELECT discoverable FROM group_chats WHERE id = $1")
                .bind(group_id)
                .fetch_optional(&self.pool)
                .await
                .map_err(Self::map_sqlx)?;
        Ok(row.unwrap_or(false))
    }

    pub async fn search_discoverable_groups(
        &self,
        query: &str,
        limit: i32,
        offset: i32,
    ) -> DomainResult<Vec<GroupChat>> {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return Ok(Vec::new());
        }
        let limit = if limit <= 0 { 20 } else { limit };
        let offset = if offset < 0 { 0 } else { offset };

        let rows = sqlx::query(
            r#"
            SELECT id, creator_id, name, discoverable, photo_file_id, created_at, updated_at,
                   CASE
                     WHEN lower(name) = $1 THEN 0
                     WHEN lower(name) LIKE $1 || '%' THEN 1
                     ELSE 2
                   END AS rank
            FROM group_chats
            WHERE discoverable
              AND lower(name) LIKE '%' || $1 || '%'
            ORDER BY rank, lower(name)
            LIMIT $2 OFFSET $3
            "#,
        )
        .bind(&query)
        .bind(limit)
        .bind(offset)
        .fetch_all(&self.pool)
        .await
        .map_err(Self::map_sqlx)?;

        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(Self::scan_group_row(&row)?);
        }
        Ok(out)
    }

    fn scan_group_row(row: &sqlx::postgres::PgRow) -> DomainResult<GroupChat> {
        Ok(GroupChat {
            id: row
                .try_get("id")
                .map_err(|e| DomainError::other(e.to_string()))?,
            creator_id: row
                .try_get("creator_id")
                .map_err(|e| DomainError::other(e.to_string()))?,
            name: row
                .try_get("name")
                .map_err(|e| DomainError::other(e.to_string()))?,
            discoverable: row.try_get("discoverable").unwrap_or(false),
            photo_file_id: row
                .try_get::<Option<String>, _>("photo_file_id")
                .unwrap_or(None),
            created_at: row
                .try_get("created_at")
                .map_err(|e| DomainError::other(e.to_string()))?,
            updated_at: row
                .try_get("updated_at")
                .map_err(|e| DomainError::other(e.to_string()))?,
        })
    }

    pub async fn list_group_members(&self, group_id: i32) -> DomainResult<Vec<(i32, i16)>> {
        let rows = sqlx::query(
            "SELECT user_id, role FROM group_members WHERE group_id = $1 ORDER BY role DESC, user_id",
        )
        .bind(group_id)
        .fetch_all(&self.pool)
        .await
        .map_err(Self::map_sqlx)?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push((
                row.try_get(0)
                    .map_err(|e| DomainError::other(e.to_string()))?,
                row.try_get(1)
                    .map_err(|e| DomainError::other(e.to_string()))?,
            ));
        }
        Ok(out)
    }

    pub async fn group_member_role(
        &self,
        group_id: i32,
        user_id: i32,
    ) -> DomainResult<Option<i16>> {
        let row =
            sqlx::query("SELECT role FROM group_members WHERE group_id = $1 AND user_id = $2")
                .bind(group_id)
                .bind(user_id)
                .fetch_optional(&self.pool)
                .await
                .map_err(Self::map_sqlx)?;
        Ok(row.and_then(|r| r.try_get(0).ok()))
    }

    pub async fn delete_group(&self, group_id: i32) -> DomainResult<()> {
        let result = sqlx::query("DELETE FROM group_chats WHERE id = $1")
            .bind(group_id)
            .execute(&self.pool)
            .await
            .map_err(Self::map_sqlx)?;
        if result.rows_affected() == 0 {
            return Err(DomainError::other("group not found"));
        }
        Ok(())
    }

    pub async fn delete_dialog(&self, user_id: i32, conversation_id: i64) -> DomainResult<()> {
        sqlx::query("DELETE FROM dialogs WHERE user_id = $1 AND conversation_id = $2")
            .bind(user_id)
            .bind(conversation_id)
            .execute(&self.pool)
            .await
            .map_err(Self::map_sqlx)?;
        Ok(())
    }

    pub async fn add_group_member(
        &self,
        group_id: i32,
        user_id: i32,
        role: i16,
    ) -> DomainResult<()> {
        sqlx::query(
            r#"
            INSERT INTO group_members (group_id, user_id, role)
            VALUES ($1, $2, $3)
            ON CONFLICT (group_id, user_id) DO UPDATE SET role = EXCLUDED.role
            "#,
        )
        .bind(group_id)
        .bind(user_id)
        .bind(role)
        .execute(&self.pool)
        .await
        .map_err(Self::map_sqlx)?;
        Ok(())
    }

    pub async fn remove_group_member(&self, group_id: i32, user_id: i32) -> DomainResult<()> {
        sqlx::query("DELETE FROM group_members WHERE group_id = $1 AND user_id = $2")
            .bind(group_id)
            .bind(user_id)
            .execute(&self.pool)
            .await
            .map_err(Self::map_sqlx)?;
        Ok(())
    }

    pub async fn ensure_dialog(
        &self,
        user_id: i32,
        conversation_id: i64,
        peer_user_id: Option<i32>,
    ) -> DomainResult<()> {
        let now = Utc::now();
        sqlx::query(
            r#"
            INSERT INTO dialogs (
                user_id, conversation_id, peer_user_id,
                seq, read_seq, recv_seq, updated_at, touched_at
            )
            VALUES ($1, $2, $3, 0, 0, 0, $4, $4)
            ON CONFLICT (user_id, conversation_id) DO UPDATE SET
                peer_user_id = COALESCE(EXCLUDED.peer_user_id, dialogs.peer_user_id)
            "#,
        )
        .bind(user_id)
        .bind(conversation_id)
        .bind(peer_user_id)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(Self::map_sqlx)?;
        Ok(())
    }

    pub async fn p2p_viewers_of_peer(&self, peer_user_id: i32) -> DomainResult<Vec<(i32, String)>> {
        let rows = sqlx::query(
            r#"
            SELECT d.user_id, c.user_lo, c.user_hi
            FROM dialogs d
            JOIN conversations c ON c.id = d.conversation_id
            WHERE d.peer_user_id = $1 AND c.kind = $2
            "#,
        )
        .bind(peer_user_id)
        .bind(chatid::KIND_P2P)
        .fetch_all(&self.pool)
        .await
        .map_err(Self::map_sqlx)?;

        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let viewer: i32 = row
                .try_get("user_id")
                .map_err(|e| DomainError::other(e.to_string()))?;
            let lo: i32 = row
                .try_get("user_lo")
                .map_err(|e| DomainError::other(e.to_string()))?;
            let hi: i32 = row
                .try_get("user_hi")
                .map_err(|e| DomainError::other(e.to_string()))?;
            out.push((viewer, chatid::p2p_id(lo, hi)));
        }
        Ok(out)
    }

    pub async fn dialogs(&self, user_id: i32) -> DomainResult<Vec<Dialog>> {
        let rows = sqlx::query(
            r#"
            SELECT
                d.user_id, d.conversation_id, d.peer_user_id,
                d.seq, d.read_seq, d.recv_seq, d.updated_at, d.touched_at,
                d.muted, d.pinned, d.archived,
                c.kind, c.user_lo, c.user_hi, c.group_id,
                COALESCE(g.name, '') AS group_name,
                g.photo_file_id AS group_photo,
                COALESCE(gm.role, 0) AS member_role,
                m.sequence AS msg_seq, m.from_user_id AS msg_from,
                m.text AS msg_text, m.content AS msg_content, m.head AS msg_head,
                m.created_at AS msg_ts
            FROM dialogs d
            JOIN conversations c ON c.id = d.conversation_id
            LEFT JOIN group_chats g ON g.id = c.group_id
            LEFT JOIN group_members gm
                ON gm.group_id = c.group_id AND gm.user_id = d.user_id
            LEFT JOIN LATERAL (
                SELECT sequence, from_user_id, text, content, head, created_at
                FROM messages
                WHERE conversation_id = d.conversation_id
                ORDER BY sequence DESC
                LIMIT 1
            ) m ON TRUE
            WHERE d.user_id = $1
            ORDER BY d.touched_at DESC
            "#,
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await
        .map_err(Self::map_sqlx)?;

        let peer_ids: Vec<i32> = rows
            .iter()
            .filter_map(|row| {
                let kind: i16 = row.try_get("kind").ok()?;
                if kind != chatid::KIND_P2P {
                    return None;
                }
                row.try_get::<Option<i32>, _>("peer_user_id").ok().flatten()
            })
            .collect();
        let peer_info: std::collections::HashMap<i32, crate::domain::User> = self
            .users_by_ids(&peer_ids)
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|u| (u.id, u))
            .collect();

        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let kind: i16 = row
                .try_get("kind")
                .map_err(|e| DomainError::other(e.to_string()))?;
            let user_lo: Option<i32> = row.try_get("user_lo").ok();
            let user_hi: Option<i32> = row.try_get("user_hi").ok();
            let group_id: Option<i32> = row.try_get("group_id").ok();
            let topic = chatid::topic_for_conversation(kind, user_lo, user_hi, group_id)
                .unwrap_or_default();

            let peer_user_id: Option<i32> = row.try_get("peer_user_id").ok().flatten();
            let group_name: String = row.try_get("group_name").unwrap_or_default();
            let role: i16 = row.try_get("member_role").unwrap_or(0);

            let title = if kind == chatid::KIND_GROUP {
                if group_name.is_empty() {
                    topic.clone()
                } else {
                    group_name
                }
            } else if let Some(peer) = peer_user_id {
                peer_info
                    .get(&peer)
                    .map(|u| u.display_title())
                    .unwrap_or_else(|| chatid::format_user(peer))
            } else {
                topic.clone()
            };

            let conversation_id: i64 = row
                .try_get("conversation_id")
                .map_err(|e| DomainError::other(e.to_string()))?;

            let msg_text: String = row.try_get("msg_text").unwrap_or_default();
            let (username, photo_file_id): (String, Option<String>) = if kind == chatid::KIND_GROUP
            {
                (
                    String::new(),
                    row.try_get::<Option<String>, _>("group_photo")
                        .unwrap_or(None),
                )
            } else if let Some(peer) = peer_user_id {
                peer_info
                    .get(&peer)
                    .map(|u| (u.username.clone(), u.photo_file_id.clone()))
                    .unwrap_or_else(|| (String::new(), None))
            } else {
                (String::new(), None)
            };
            let peer_last_seen_at = if kind == chatid::KIND_P2P {
                peer_user_id
                    .and_then(|p| peer_info.get(&p))
                    .and_then(|u| u.last_seen_at)
            } else {
                None
            };
            let prefs = DialogPrefs {
                muted: row.try_get("muted").unwrap_or(false),
                pinned: row.try_get("pinned").unwrap_or(false),
                archived: row.try_get("archived").unwrap_or(false),
            };

            let last_message = match (
                row.try_get::<Option<i32>, _>("msg_seq").ok().flatten(),
                row.try_get::<Option<i32>, _>("msg_from").ok().flatten(),
            ) {
                (Some(seq), Some(from)) => Some(Message {
                    conversation_id,
                    topic: topic.clone(),
                    from_user_id: from,
                    seq,
                    ts: row
                        .try_get("msg_ts")
                        .map_err(|e| DomainError::other(e.to_string()))?,
                    text: msg_text.clone(),
                    content: content_from_row(row.try_get("msg_content").ok(), &msg_text),
                    head: head_from_row(row.try_get("msg_head").ok()),
                }),
                _ => None,
            };

            out.push(Dialog {
                user_id,
                conversation_id,
                topic,
                peer_user_id,
                title,
                username,
                photo_file_id,
                peer_last_seen_at,
                prefs,
                role: if kind == chatid::KIND_P2P {
                    chatid::ROLE_OWNER
                } else {
                    role
                },
                seq: row
                    .try_get("seq")
                    .map_err(|e| DomainError::other(e.to_string()))?,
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

    pub async fn update_dialog_note(
        &self,
        user_id: i32,
        conversation_id: i64,
        what: &str,
        seq: i32,
    ) -> DomainResult<()> {
        let sql = match what {
            "read" => {
                r#"
                UPDATE dialogs
                SET read_seq = GREATEST(read_seq, $3),
                    recv_seq = GREATEST(recv_seq, $3),
                    updated_at = NOW()
                WHERE user_id = $1 AND conversation_id = $2
                "#
            }
            "recv" => {
                r#"
                UPDATE dialogs
                SET recv_seq = GREATEST(recv_seq, $3),
                    updated_at = NOW()
                WHERE user_id = $1 AND conversation_id = $2
                "#
            }
            _ => return Err(DomainError::other("invalid note")),
        };
        let res = sqlx::query(sql)
            .bind(user_id)
            .bind(conversation_id)
            .bind(seq)
            .execute(&self.pool)
            .await
            .map_err(Self::map_sqlx)?;
        if res.rows_affected() == 0 {
            return Err(DomainError::other("dialog not found"));
        }
        Ok(())
    }

    pub async fn dialog_muted(&self, user_id: i32, topic: &str) -> DomainResult<bool> {
        let Some(conv) = self.conversation_by_topic(topic).await? else {
            return Ok(false);
        };
        let row =
            sqlx::query("SELECT muted FROM dialogs WHERE user_id = $1 AND conversation_id = $2")
                .bind(user_id)
                .bind(conv.id)
                .fetch_optional(&self.pool)
                .await
                .map_err(Self::map_sqlx)?;
        Ok(row
            .and_then(|r| r.try_get::<bool, _>("muted").ok())
            .unwrap_or(false))
    }

    pub async fn update_dialog_prefs(
        &self,
        user_id: i32,
        conversation_id: i64,
        muted: Option<bool>,
        pinned: Option<bool>,
        archived: Option<bool>,
    ) -> DomainResult<DialogPrefs> {
        let row = sqlx::query(
            r#"
            UPDATE dialogs
            SET muted = COALESCE($3, muted),
                pinned = COALESCE($4, pinned),
                archived = COALESCE($5, archived)
            WHERE user_id = $1 AND conversation_id = $2
            RETURNING muted, pinned, archived
            "#,
        )
        .bind(user_id)
        .bind(conversation_id)
        .bind(muted)
        .bind(pinned)
        .bind(archived)
        .fetch_optional(&self.pool)
        .await
        .map_err(Self::map_sqlx)?;

        let Some(row) = row else {
            return Err(DomainError::NotFound);
        };
        Ok(DialogPrefs {
            muted: row
                .try_get("muted")
                .map_err(|e| DomainError::other(e.to_string()))?,
            pinned: row
                .try_get("pinned")
                .map_err(|e| DomainError::other(e.to_string()))?,
            archived: row
                .try_get("archived")
                .map_err(|e| DomainError::other(e.to_string()))?,
        })
    }

    pub async fn append_message(
        &self,
        conversation_id: i64,
        from_user_id: i32,
        text: &str,
        content: &Value,
        head: Option<&Value>,
    ) -> DomainResult<(i32, Message)> {
        let mut tx = self.pool.begin().await.map_err(Self::map_sqlx)?;

        let seq: i32 = sqlx::query_scalar(
            r#"
            UPDATE conversations
            SET seq = seq + 1, updated_at = NOW()
            WHERE id = $1
            RETURNING seq
            "#,
        )
        .bind(conversation_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(Self::map_sqlx)?;

        let now = Utc::now();
        sqlx::query(
            r#"
            INSERT INTO messages (conversation_id, sequence, from_user_id, text, content, head, created_at)
            VALUES ($1, $2, $3, $4, $5, $6, $7)
            "#,
        )
        .bind(conversation_id)
        .bind(seq)
        .bind(from_user_id)
        .bind(text)
        .bind(content)
        .bind(head)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(Self::map_sqlx)?;

        sqlx::query(
            r#"
            UPDATE dialogs
            SET seq = $2, touched_at = $3, updated_at = $3
            WHERE conversation_id = $1
            "#,
        )
        .bind(conversation_id)
        .bind(seq)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(Self::map_sqlx)?;

        tx.commit().await.map_err(Self::map_sqlx)?;

        let conv = self
            .conversation_by_id(conversation_id)
            .await?
            .ok_or_else(|| DomainError::other("conversation missing"))?;

        let msg = Message {
            conversation_id,
            topic: conv.topic(),
            from_user_id,
            seq,
            ts: now,
            text: text.to_string(),
            content: content.clone(),
            head: head.cloned(),
        };
        Ok((seq, msg))
    }

    pub async fn query_messages(
        &self,
        conversation_id: i64,
        since: i32,
        before: i32,
        limit: i32,
    ) -> DomainResult<Vec<Message>> {
        let limit = if limit <= 0 { 24 } else { limit.min(100) };
        let conv = self
            .conversation_by_id(conversation_id)
            .await?
            .ok_or_else(|| DomainError::other("conversation missing"))?;
        let topic = conv.topic();

        let rows = if before > 0 {
            sqlx::query(
                r#"
                SELECT conversation_id, sequence, from_user_id, text, content, head, created_at
                FROM messages
                WHERE conversation_id = $1 AND sequence < $2
                  AND ($3 <= 0 OR sequence > $3)
                ORDER BY sequence DESC
                LIMIT $4
                "#,
            )
            .bind(conversation_id)
            .bind(before)
            .bind(since)
            .bind(limit)
            .fetch_all(&self.pool)
            .await
            .map_err(Self::map_sqlx)?
        } else {
            sqlx::query(
                r#"
                SELECT conversation_id, sequence, from_user_id, text, content, head, created_at
                FROM messages
                WHERE conversation_id = $1
                  AND ($2 <= 0 OR sequence > $2)
                ORDER BY sequence ASC
                LIMIT $3
                "#,
            )
            .bind(conversation_id)
            .bind(since)
            .bind(limit)
            .fetch_all(&self.pool)
            .await
            .map_err(Self::map_sqlx)?
        };

        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let text: String = row
                .try_get("text")
                .map_err(|e| DomainError::other(e.to_string()))?;
            out.push(Message {
                conversation_id: row
                    .try_get("conversation_id")
                    .map_err(|e| DomainError::other(e.to_string()))?,
                topic: topic.clone(),
                from_user_id: row
                    .try_get("from_user_id")
                    .map_err(|e| DomainError::other(e.to_string()))?,
                seq: row
                    .try_get("sequence")
                    .map_err(|e| DomainError::other(e.to_string()))?,
                ts: row
                    .try_get("created_at")
                    .map_err(|e| DomainError::other(e.to_string()))?,
                text: text.clone(),
                content: content_from_row(row.try_get("content").ok(), &text),
                head: head_from_row(row.try_get("head").ok()),
            });
        }
        if before > 0 {
            out.reverse();
        }
        Ok(out)
    }

    pub async fn search_messages(
        &self,
        user_id: i32,
        query: &str,
        topic: Option<&str>,
        limit: i32,
    ) -> DomainResult<Vec<Message>> {
        let query = query.trim();
        if query.is_empty() {
            return Ok(Vec::new());
        }
        let limit = if limit <= 0 { 20 } else { limit.min(50) };
        let pattern = format!("%{}%", query.to_lowercase());

        let rows = if let Some(topic) = topic.filter(|t| !t.is_empty()) {
            let Some(conv) = self.conversation_by_topic(topic).await? else {
                return Ok(Vec::new());
            };
            if !conv.members.get(&user_id).copied().unwrap_or(false) {
                return Ok(Vec::new());
            }
            sqlx::query(
                r#"
                SELECT m.conversation_id, m.sequence, m.from_user_id, m.text, m.content, m.head, m.created_at,
                       c.kind, c.user_lo, c.user_hi, c.group_id
                FROM messages m
                JOIN conversations c ON c.id = m.conversation_id
                WHERE m.conversation_id = $1
                  AND lower(m.text) LIKE $2
                ORDER BY m.created_at DESC
                LIMIT $3
                "#,
            )
            .bind(conv.id)
            .bind(&pattern)
            .bind(limit)
            .fetch_all(&self.pool)
            .await
            .map_err(Self::map_sqlx)?
        } else {
            sqlx::query(
                r#"
                SELECT m.conversation_id, m.sequence, m.from_user_id, m.text, m.content, m.head, m.created_at,
                       c.kind, c.user_lo, c.user_hi, c.group_id
                FROM messages m
                JOIN conversations c ON c.id = m.conversation_id
                JOIN dialogs d ON d.conversation_id = m.conversation_id AND d.user_id = $1
                WHERE lower(m.text) LIKE $2
                ORDER BY m.created_at DESC
                LIMIT $3
                "#,
            )
            .bind(user_id)
            .bind(&pattern)
            .bind(limit)
            .fetch_all(&self.pool)
            .await
            .map_err(Self::map_sqlx)?
        };

        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let kind: i16 = row
                .try_get("kind")
                .map_err(|e| DomainError::other(e.to_string()))?;
            let user_lo: Option<i32> = row.try_get("user_lo").ok();
            let user_hi: Option<i32> = row.try_get("user_hi").ok();
            let group_id: Option<i32> = row.try_get("group_id").ok();
            let topic = chatid::topic_for_conversation(kind, user_lo, user_hi, group_id)
                .unwrap_or_default();
            let text: String = row
                .try_get("text")
                .map_err(|e| DomainError::other(e.to_string()))?;
            out.push(Message {
                conversation_id: row
                    .try_get("conversation_id")
                    .map_err(|e| DomainError::other(e.to_string()))?,
                topic,
                from_user_id: row
                    .try_get("from_user_id")
                    .map_err(|e| DomainError::other(e.to_string()))?,
                seq: row
                    .try_get("sequence")
                    .map_err(|e| DomainError::other(e.to_string()))?,
                ts: row
                    .try_get("created_at")
                    .map_err(|e| DomainError::other(e.to_string()))?,
                text: text.clone(),
                content: content_from_row(row.try_get("content").ok(), &text),
                head: head_from_row(row.try_get("head").ok()),
            });
        }
        Ok(out)
    }

    pub async fn hard_delete_messages(
        &self,
        conversation_id: i64,
        from_user_id: i32,
        sequences: &[i32],
    ) -> DomainResult<Vec<i32>> {
        if sequences.is_empty() {
            return Ok(Vec::new());
        }
        let rows = sqlx::query(
            r#"
            DELETE FROM messages
            WHERE conversation_id = $1
              AND from_user_id = $2
              AND sequence = ANY($3)
            RETURNING sequence
            "#,
        )
        .bind(conversation_id)
        .bind(from_user_id)
        .bind(sequences)
        .fetch_all(&self.pool)
        .await
        .map_err(Self::map_sqlx)?;

        let mut deleted = Vec::with_capacity(rows.len());
        for row in rows {
            deleted.push(
                row.try_get("sequence")
                    .map_err(|e| DomainError::other(e.to_string()))?,
            );
        }
        deleted.sort_unstable();
        Ok(deleted)
    }
}
