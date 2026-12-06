use crate::domain::{AuthToken, ChatRecord, Contact, DomainResult, EmailOtp, Message, Store, User};
use crate::infrastructure::postgres::PostgresStore;
use crate::infrastructure::redis::RedisStore;
use async_trait::async_trait;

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
    async fn create_user(&self, user: &User) -> DomainResult<()> {
        self.pg.create_user(user).await
    }

    async fn user_by_email(&self, email: &str) -> DomainResult<User> {
        self.pg.user_by_email(email).await
    }

    async fn user_by_id(&self, id: &str) -> DomainResult<User> {
        self.pg.user_by_id(id).await
    }

    async fn update_user_profile(
        &self,
        user_id: &str,
        first_name: &str,
        last_name: &str,
    ) -> DomainResult<User> {
        self.pg
            .update_user_profile(user_id, first_name, last_name)
            .await
    }

    async fn update_username(&self, user_id: &str, username: &str) -> DomainResult<User> {
        self.pg.update_username(user_id, username).await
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
        self.redis.save_token(token).await
    }

    async fn token_by_value(&self, token: &str) -> DomainResult<AuthToken> {
        self.redis.token_by_value(token).await
    }

    async fn ensure_chat(&self, chat_id: &str) -> DomainResult<()> {
        self.pg.ensure_chat(chat_id).await
    }

    async fn chat_by_id(&self, chat_id: &str) -> DomainResult<Option<ChatRecord>> {
        self.pg.chat_by_id(chat_id).await
    }

    async fn add_subscriber(&self, chat_id: &str, user_id: &str) -> DomainResult<()> {
        self.pg.add_subscriber(chat_id, user_id).await
    }

    async fn remove_subscriber(&self, chat_id: &str, user_id: &str) -> DomainResult<()> {
        self.pg.remove_subscriber(chat_id, user_id).await
    }

    async fn add_contact(&self, user_id: &str, contact: Contact) -> DomainResult<()> {
        self.pg.add_contact(user_id, contact).await
    }

    async fn contacts(&self, user_id: &str) -> DomainResult<Vec<Contact>> {
        self.pg.contacts(user_id).await
    }

    async fn update_contact_note(
        &self,
        user_id: &str,
        chat_id: &str,
        what: &str,
        seq: i32,
    ) -> DomainResult<()> {
        self.pg
            .update_contact_note(user_id, chat_id, what, seq)
            .await
    }

    async fn append_message(
        &self,
        chat_id: &str,
        from: &str,
        text: &str,
    ) -> DomainResult<(i32, Message)> {
        self.pg.append_message(chat_id, from, text).await
    }

    async fn query_messages(
        &self,
        chat_id: &str,
        since: i32,
        before: i32,
        limit: i32,
    ) -> DomainResult<Vec<Message>> {
        self.pg.query_messages(chat_id, since, before, limit).await
    }

    async fn search_users(
        &self,
        query: &str,
        limit: i32,
        exclude_user_id: &str,
    ) -> DomainResult<Vec<User>> {
        self.pg.search_users(query, limit, exclude_user_id).await
    }

    async fn search_groups(&self, query: &str, limit: i32) -> DomainResult<Vec<ChatRecord>> {
        self.pg.search_groups(query, limit).await
    }
}
