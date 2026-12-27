use super::{
    AuthToken, Conversation, Dialog, DialogPrefs, DomainResult, EmailOtp, FileRecord, GroupChat,
    Message, UploadSession, User,
};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[async_trait]
pub trait RealtimeDispatcher: Send + Sync {
    async fn broadcast_raw(&self, chat_id: &str, raw: Vec<u8>, except_session: u64);
    async fn deliver_me_pres_raw(&self, user_wires: &[String], raw: Vec<u8>, except_session: u64);
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PushNotify {
    pub user_id: i32,
    pub title: String,
    pub body: String,
    pub topic: String,
    pub seq: i32,
}

#[async_trait]
pub trait PushEnqueue: Send + Sync {
    async fn enqueue_message_notify(&self, job: &PushNotify) -> Result<(), String>;
}

#[async_trait]
pub trait Store: Send + Sync {
    async fn create_user(&self, email: &str, name: &str, surname: &str) -> DomainResult<User>;
    async fn user_by_email(&self, email: &str) -> DomainResult<User>;
    async fn user_by_id(&self, id: i32) -> DomainResult<User>;
    async fn users_by_ids(&self, ids: &[i32]) -> DomainResult<Vec<User>>;
    async fn update_user_profile(
        &self,
        user_id: i32,
        name: &str,
        surname: &str,
    ) -> DomainResult<User>;
    async fn update_username(&self, user_id: i32, username: &str) -> DomainResult<User>;
    async fn update_user_photo(&self, user_id: i32, file_id: Option<&str>) -> DomainResult<User>;
    async fn update_user_email(&self, user_id: i32, email: &str) -> DomainResult<User>;
    async fn update_last_seen(&self, user_id: i32, at: DateTime<Utc>) -> DomainResult<()>;

    async fn save_email_otp(&self, otp: &EmailOtp) -> DomainResult<()>;
    async fn email_otp_by_email(&self, email: &str) -> DomainResult<EmailOtp>;
    async fn delete_email_otp(&self, email: &str) -> DomainResult<()>;

    async fn save_token(&self, token: &AuthToken) -> DomainResult<()>;
    async fn token_by_value(&self, token: &str) -> DomainResult<AuthToken>;
    async fn upsert_device_token(
        &self,
        user_id: i32,
        token: &str,
        platform: &str,
    ) -> DomainResult<()>;
    async fn delete_device_token(&self, token: &str) -> DomainResult<()>;
    async fn device_tokens_for_user(&self, user_id: i32) -> DomainResult<Vec<String>>;

    async fn ensure_p2p(&self, user_a: i32, user_b: i32) -> DomainResult<Conversation>;
    async fn create_group(
        &self,
        creator_id: i32,
        name: &str,
        discoverable: bool,
    ) -> DomainResult<(GroupChat, Conversation)>;
    async fn conversation_by_topic(&self, topic: &str) -> DomainResult<Option<Conversation>>;
    async fn update_group_name(&self, group_id: i32, name: &str) -> DomainResult<GroupChat>;
    async fn update_group_discoverable(
        &self,
        group_id: i32,
        discoverable: bool,
    ) -> DomainResult<GroupChat>;
    async fn update_group_photo(
        &self,
        group_id: i32,
        file_id: Option<&str>,
    ) -> DomainResult<GroupChat>;
    async fn group_is_discoverable(&self, group_id: i32) -> DomainResult<bool>;
    async fn add_group_member(&self, group_id: i32, user_id: i32, role: i16) -> DomainResult<()>;
    async fn remove_group_member(&self, group_id: i32, user_id: i32) -> DomainResult<()>;
    async fn list_group_members(&self, group_id: i32) -> DomainResult<Vec<(i32, i16)>>;
    async fn group_member_role(&self, group_id: i32, user_id: i32) -> DomainResult<Option<i16>>;
    async fn delete_group(&self, group_id: i32) -> DomainResult<()>;

    async fn ensure_dialog(
        &self,
        user_id: i32,
        conversation_id: i64,
        peer_user_id: Option<i32>,
    ) -> DomainResult<()>;
    async fn delete_dialog(&self, user_id: i32, conversation_id: i64) -> DomainResult<()>;
    async fn dialogs(&self, user_id: i32) -> DomainResult<Vec<Dialog>>;
    async fn p2p_viewers_of_peer(&self, peer_user_id: i32) -> DomainResult<Vec<(i32, String)>>;
    async fn update_dialog_note(
        &self,
        user_id: i32,
        conversation_id: i64,
        what: &str,
        seq: i32,
    ) -> DomainResult<()>;

    async fn dialog_muted(&self, user_id: i32, topic: &str) -> DomainResult<bool>;
    async fn update_dialog_prefs(
        &self,
        user_id: i32,
        conversation_id: i64,
        muted: Option<bool>,
        pinned: Option<bool>,
        archived: Option<bool>,
    ) -> DomainResult<DialogPrefs>;

    async fn append_message(
        &self,
        conversation_id: i64,
        from_user_id: i32,
        text: &str,
        content: &Value,
        head: Option<&Value>,
    ) -> DomainResult<(i32, Message)>;

    async fn query_messages(
        &self,
        conversation_id: i64,
        since: i32,
        before: i32,
        limit: i32,
    ) -> DomainResult<Vec<Message>>;

    async fn hard_delete_messages(
        &self,
        conversation_id: i64,
        from_user_id: i32,
        sequences: &[i32],
    ) -> DomainResult<Vec<i32>>;

    async fn search_users(
        &self,
        query: &str,
        limit: i32,
        offset: i32,
        exclude_user_id: i32,
    ) -> DomainResult<Vec<User>>;

    async fn search_discoverable_groups(
        &self,
        query: &str,
        limit: i32,
        offset: i32,
    ) -> DomainResult<Vec<GroupChat>>;

    async fn search_messages(
        &self,
        user_id: i32,
        query: &str,
        topic: Option<&str>,
        limit: i32,
    ) -> DomainResult<Vec<Message>>;

    async fn fnd_rate_limit_allow(&self, user_id: i32, limit_per_minute: i64)
    -> DomainResult<bool>;

    async fn pub_rate_limit_allow(&self, user_id: i32, limit_per_minute: i64)
    -> DomainResult<bool>;

    async fn upsert_device_e2e_key(
        &self,
        user_id: i32,
        device_id: &str,
        pubkey: &str,
    ) -> DomainResult<()>;
    async fn device_e2e_keys_for_users(
        &self,
        user_ids: &[i32],
    ) -> DomainResult<Vec<(i32, String, String)>>;
    async fn e2e_wrap_epoch(&self, topic: &str) -> DomainResult<i32>;
    async fn e2e_wraps_for_user(
        &self,
        topic: &str,
        epoch: i32,
        user_id: i32,
    ) -> DomainResult<Vec<(String, String)>>;
    async fn upsert_e2e_wraps(
        &self,
        topic: &str,
        epoch: i32,
        wraps: &[(i32, String, String)],
    ) -> DomainResult<()>;
    async fn e2e_wrapped_devices(
        &self,
        topic: &str,
        epoch: i32,
    ) -> DomainResult<Vec<(i32, String)>>;
}

#[async_trait]
pub trait MediaStore: Send + Sync {
    async fn init_upload(
        &self,
        owner: i32,
        size: i64,
        mime: &str,
        name: &str,
        part_size: i32,
        fingerprint: &str,
    ) -> DomainResult<UploadSession>;
    async fn get_upload(&self, upload_id: &str, owner: i32) -> DomainResult<UploadSession>;
    async fn put_part(
        &self,
        upload_id: &str,
        owner: i32,
        part_index: u32,
        data: &[u8],
        crc32: u32,
    ) -> DomainResult<UploadSession>;
    async fn finalize(&self, upload_id: &str, owner: i32) -> DomainResult<FileRecord>;
    async fn get_file(&self, file_id: &str) -> DomainResult<FileRecord>;
    async fn read_file_part(
        &self,
        file_id: &str,
        part_index: u32,
        part_size: u32,
    ) -> DomainResult<Vec<u8>>;
    async fn file_accessible(&self, file_id: &str, user_id: i32) -> DomainResult<bool>;
    async fn ensure_thumb(&self, file_id: &str) -> DomainResult<Option<String>>;
    async fn purge_expired(&self) -> DomainResult<u64>;
}

#[async_trait]
pub trait Mailer: Send + Sync {
    async fn send_otp(&self, email: &str, code: &str) -> Result<(), String>;
}
