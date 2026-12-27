use crate::domain::{
    AuthToken, Conversation, Dialog, DialogPrefs, DomainResult, EmailOtp, GroupChat, Message,
    Store, User,
};
use crate::infrastructure::postgres::PostgresStore;
use crate::infrastructure::redis::RedisStore;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde_json::Value;

#[derive(Clone)]
pub struct AppStore {
    pg: PostgresStore,
    redis: RedisStore,
}

impl AppStore {
    pub fn new(pg: PostgresStore, redis: RedisStore) -> Self {
        Self { pg, redis }
    }
}

#[async_trait]
impl Store for AppStore {
    async fn create_user(&self, email: &str, name: &str, surname: &str) -> DomainResult<User> {
        self.pg.create_user(email, name, surname).await
    }

    async fn user_by_email(&self, email: &str) -> DomainResult<User> {
        self.pg.user_by_email(email).await
    }

    async fn user_by_id(&self, id: i32) -> DomainResult<User> {
        self.pg.user_by_id(id).await
    }

    async fn users_by_ids(&self, ids: &[i32]) -> DomainResult<Vec<User>> {
        self.pg.users_by_ids(ids).await
    }

    async fn update_user_profile(
        &self,
        user_id: i32,
        name: &str,
        surname: &str,
    ) -> DomainResult<User> {
        self.pg.update_user_profile(user_id, name, surname).await
    }

    async fn update_username(&self, user_id: i32, username: &str) -> DomainResult<User> {
        self.pg.update_username(user_id, username).await
    }

    async fn update_user_photo(&self, user_id: i32, file_id: Option<&str>) -> DomainResult<User> {
        self.pg.update_user_photo(user_id, file_id).await
    }

    async fn update_user_email(&self, user_id: i32, email: &str) -> DomainResult<User> {
        self.pg.update_user_email(user_id, email).await
    }

    async fn update_last_seen(&self, user_id: i32, at: DateTime<Utc>) -> DomainResult<()> {
        self.pg.update_last_seen(user_id, at).await
    }

    async fn save_email_otp(&self, otp: &EmailOtp) -> DomainResult<()> {
        self.redis.save_email_otp(otp).await
    }

    async fn email_otp_by_email(&self, email: &str) -> DomainResult<EmailOtp> {
        self.redis.email_otp_by_email(email).await
    }

    async fn delete_email_otp(&self, email: &str) -> DomainResult<()> {
        self.redis.delete_email_otp(email).await
    }

    async fn save_token(&self, token: &AuthToken) -> DomainResult<()> {
        self.pg.save_token(token).await
    }

    async fn token_by_value(&self, token: &str) -> DomainResult<AuthToken> {
        self.pg.token_by_value(token).await
    }

    async fn upsert_device_token(
        &self,
        user_id: i32,
        token: &str,
        platform: &str,
    ) -> DomainResult<()> {
        self.pg.upsert_device_token(user_id, token, platform).await
    }

    async fn delete_device_token(&self, token: &str) -> DomainResult<()> {
        self.pg.delete_device_token(token).await
    }

    async fn device_tokens_for_user(&self, user_id: i32) -> DomainResult<Vec<String>> {
        self.pg.device_tokens_for_user(user_id).await
    }

    async fn ensure_p2p(&self, user_a: i32, user_b: i32) -> DomainResult<Conversation> {
        self.pg.ensure_p2p(user_a, user_b).await
    }

    async fn create_group(
        &self,
        creator_id: i32,
        name: &str,
        discoverable: bool,
    ) -> DomainResult<(GroupChat, Conversation)> {
        self.pg.create_group(creator_id, name, discoverable).await
    }

    async fn conversation_by_topic(&self, topic: &str) -> DomainResult<Option<Conversation>> {
        self.pg.conversation_by_topic(topic).await
    }

    async fn update_group_name(&self, group_id: i32, name: &str) -> DomainResult<GroupChat> {
        self.pg.update_group_name(group_id, name).await
    }

    async fn update_group_discoverable(
        &self,
        group_id: i32,
        discoverable: bool,
    ) -> DomainResult<GroupChat> {
        self.pg
            .update_group_discoverable(group_id, discoverable)
            .await
    }

    async fn update_group_photo(
        &self,
        group_id: i32,
        file_id: Option<&str>,
    ) -> DomainResult<GroupChat> {
        self.pg.update_group_photo(group_id, file_id).await
    }

    async fn group_is_discoverable(&self, group_id: i32) -> DomainResult<bool> {
        self.pg.group_is_discoverable(group_id).await
    }

    async fn add_group_member(&self, group_id: i32, user_id: i32, role: i16) -> DomainResult<()> {
        self.pg.add_group_member(group_id, user_id, role).await
    }

    async fn remove_group_member(&self, group_id: i32, user_id: i32) -> DomainResult<()> {
        self.pg.remove_group_member(group_id, user_id).await
    }

    async fn list_group_members(&self, group_id: i32) -> DomainResult<Vec<(i32, i16)>> {
        self.pg.list_group_members(group_id).await
    }

    async fn group_member_role(&self, group_id: i32, user_id: i32) -> DomainResult<Option<i16>> {
        self.pg.group_member_role(group_id, user_id).await
    }

    async fn delete_group(&self, group_id: i32) -> DomainResult<()> {
        self.pg.delete_group(group_id).await
    }

    async fn ensure_dialog(
        &self,
        user_id: i32,
        conversation_id: i64,
        peer_user_id: Option<i32>,
    ) -> DomainResult<()> {
        self.pg
            .ensure_dialog(user_id, conversation_id, peer_user_id)
            .await
    }

    async fn delete_dialog(&self, user_id: i32, conversation_id: i64) -> DomainResult<()> {
        self.pg.delete_dialog(user_id, conversation_id).await
    }

    async fn dialogs(&self, user_id: i32) -> DomainResult<Vec<Dialog>> {
        self.pg.dialogs(user_id).await
    }

    async fn p2p_viewers_of_peer(&self, peer_user_id: i32) -> DomainResult<Vec<(i32, String)>> {
        self.pg.p2p_viewers_of_peer(peer_user_id).await
    }

    async fn update_dialog_note(
        &self,
        user_id: i32,
        conversation_id: i64,
        what: &str,
        seq: i32,
    ) -> DomainResult<()> {
        self.pg
            .update_dialog_note(user_id, conversation_id, what, seq)
            .await
    }

    async fn dialog_muted(&self, user_id: i32, topic: &str) -> DomainResult<bool> {
        self.pg.dialog_muted(user_id, topic).await
    }

    async fn update_dialog_prefs(
        &self,
        user_id: i32,
        conversation_id: i64,
        muted: Option<bool>,
        pinned: Option<bool>,
        archived: Option<bool>,
    ) -> DomainResult<DialogPrefs> {
        self.pg
            .update_dialog_prefs(user_id, conversation_id, muted, pinned, archived)
            .await
    }

    async fn append_message(
        &self,
        conversation_id: i64,
        from_user_id: i32,
        text: &str,
        content: &Value,
        head: Option<&Value>,
    ) -> DomainResult<(i32, Message)> {
        self.pg
            .append_message(conversation_id, from_user_id, text, content, head)
            .await
    }

    async fn query_messages(
        &self,
        conversation_id: i64,
        since: i32,
        before: i32,
        limit: i32,
    ) -> DomainResult<Vec<Message>> {
        self.pg
            .query_messages(conversation_id, since, before, limit)
            .await
    }

    async fn hard_delete_messages(
        &self,
        conversation_id: i64,
        from_user_id: i32,
        sequences: &[i32],
    ) -> DomainResult<Vec<i32>> {
        self.pg
            .hard_delete_messages(conversation_id, from_user_id, sequences)
            .await
    }

    async fn search_users(
        &self,
        query: &str,
        limit: i32,
        offset: i32,
        exclude_user_id: i32,
    ) -> DomainResult<Vec<User>> {
        self.pg
            .search_users(query, limit, offset, exclude_user_id)
            .await
    }

    async fn search_discoverable_groups(
        &self,
        query: &str,
        limit: i32,
        offset: i32,
    ) -> DomainResult<Vec<GroupChat>> {
        self.pg
            .search_discoverable_groups(query, limit, offset)
            .await
    }

    async fn search_messages(
        &self,
        user_id: i32,
        query: &str,
        topic: Option<&str>,
        limit: i32,
    ) -> DomainResult<Vec<Message>> {
        self.pg.search_messages(user_id, query, topic, limit).await
    }

    async fn fnd_rate_limit_allow(
        &self,
        user_id: i32,
        limit_per_minute: i64,
    ) -> DomainResult<bool> {
        self.redis
            .fnd_rate_limit_allow(user_id, limit_per_minute)
            .await
    }

    async fn pub_rate_limit_allow(
        &self,
        user_id: i32,
        limit_per_minute: i64,
    ) -> DomainResult<bool> {
        self.redis
            .pub_rate_limit_allow(user_id, limit_per_minute)
            .await
    }

    async fn upsert_device_e2e_key(
        &self,
        user_id: i32,
        device_id: &str,
        pubkey: &str,
    ) -> DomainResult<()> {
        self.pg
            .upsert_device_e2e_key(user_id, device_id, pubkey)
            .await
    }

    async fn device_e2e_keys_for_users(
        &self,
        user_ids: &[i32],
    ) -> DomainResult<Vec<(i32, String, String)>> {
        let rows = self.pg.device_e2e_keys_for_users(user_ids).await?;
        Ok(rows
            .into_iter()
            .map(|r| (r.user_id, r.device_id, r.pubkey))
            .collect())
    }

    async fn e2e_wrap_epoch(&self, topic: &str) -> DomainResult<i32> {
        self.pg.e2e_wrap_epoch(topic).await
    }

    async fn e2e_wraps_for_user(
        &self,
        topic: &str,
        epoch: i32,
        user_id: i32,
    ) -> DomainResult<Vec<(String, String)>> {
        let rows = self.pg.e2e_wraps_for_user(topic, epoch, user_id).await?;
        Ok(rows.into_iter().map(|r| (r.device_id, r.wrap)).collect())
    }

    async fn upsert_e2e_wraps(
        &self,
        topic: &str,
        epoch: i32,
        wraps: &[(i32, String, String)],
    ) -> DomainResult<()> {
        let rows: Vec<_> = wraps
            .iter()
            .map(|(uid, dev, wrap)| crate::infrastructure::E2eWrap {
                user_id: *uid,
                device_id: dev.clone(),
                wrap: wrap.clone(),
            })
            .collect();
        self.pg.upsert_e2e_wraps(topic, epoch, &rows).await
    }

    async fn e2e_wrapped_devices(
        &self,
        topic: &str,
        epoch: i32,
    ) -> DomainResult<Vec<(i32, String)>> {
        self.pg.e2e_wrapped_devices(topic, epoch).await
    }
}
