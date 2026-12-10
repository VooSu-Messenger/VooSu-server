use thiserror::Error;

#[derive(Debug, Error)]
pub enum DomainError {
    #[error("пользователь уже существует")]
    UserExists,
    #[error("пользователь не найден")]
    UserNotFound,
    #[error("недействительный токен")]
    TokenInvalid,
    #[error("не найдено")]
    NotFound,
    #[error("запрещено")]
    Forbidden,
    #[error("некорректный запрос: {0}")]
    BadRequest(String),
    #[error("{0}")]
    Other(String),
}

impl DomainError {
    pub fn bad_request(msg: impl Into<String>) -> Self {
        Self::BadRequest(msg.into())
    }

    pub fn other(msg: impl Into<String>) -> Self {
        Self::Other(msg.into())
    }
}

pub type DomainResult<T> = Result<T, DomainError>;
