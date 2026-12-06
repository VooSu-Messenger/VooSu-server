use super::{AuthToken, ChatRecord, Contact, DomainResult, EmailOtp, Message, User};
use async_trait::async_trait;

#[async_trait]
pub trait Store: Send + Sync {
    async fn create_user(&self, user: &User) -> DomainResult<()>;
    async fn user_by_email(&self, email: &str) -> DomainResult<User>;
    async fn user_by_id(&self, id: &str) -> DomainResult<User>;
    async fn update_user_profile(
        &self,
        user_id: &str,
        first_name: &str,
        last_name: &str,
    ) -> DomainResult<User>;

    async fn update_username(&self, user_id: &str, username: &str) -> DomainResult<User>;

    async fn save_email_otp(&self, otp: &EmailOtp) -> DomainResult<()>;
    async fn email_otp_by_email(&self, email: &str) -> DomainResult<EmailOtp>;
    async fn delete_email_otp(&self, email: &str) -> DomainResult<()>;

    async fn save_token(&self, token: &AuthToken) -> DomainResult<()>;
    async fn token_by_value(&self, token: &str) -> DomainResult<AuthToken>;

    async fn ensure_chat(&self, chat_id: &str) -> DomainResult<()>;
    async fn chat_by_id(&self, chat_id: &str) -> DomainResult<Option<ChatRecord>>;
    async fn add_subscriber(&self, chat_id: &str, user_id: &str) -> DomainResult<()>;
    async fn remove_subscriber(&self, chat_id: &str, user_id: &str) -> DomainResult<()>;

    async fn add_contact(&self, user_id: &str, contact: Contact) -> DomainResult<()>;
    async fn contacts(&self, user_id: &str) -> DomainResult<Vec<Contact>>;
    async fn update_contact_note(
        &self,
        user_id: &str,
        chat_id: &str,
        what: &str,
        seq: i32,
    ) -> DomainResult<()>;

    async fn append_message(
        &self,
        chat_id: &str,
        from: &str,
        text: &str,
    ) -> DomainResult<(i32, Message)>;

    async fn query_messages(
        &self,
        chat_id: &str,
        since: i32,
        before: i32,
        limit: i32,
    ) -> DomainResult<Vec<Message>>;

    async fn search_users(
        &self,
        query: &str,
        limit: i32,
        exclude_user_id: &str,
    ) -> DomainResult<Vec<User>>;

    async fn search_groups(&self, query: &str, limit: i32) -> DomainResult<Vec<ChatRecord>>;
}

#[async_trait]
pub trait Mailer: Send + Sync {
    async fn send_otp(&self, email: &str, code: &str) -> Result<(), String>;
}
