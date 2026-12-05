use crate::config::{AuthConfig, SmtpConfig};
use crate::domain::Mailer;
use async_trait::async_trait;
use lettre::message::Mailbox;
use lettre::transport::smtp::authentication::Credentials;
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};

pub fn build_mailer(cfg: &AuthConfig) -> anyhow::Result<std::sync::Arc<dyn Mailer>> {
    if cfg.smtp.enabled {
        tracing::info!(host = %cfg.smtp.host, port = cfg.smtp.port, "OTP delivery: SMTP");
        return Ok(std::sync::Arc::new(SmtpMailer::new(&cfg.smtp)?));
    }
    tracing::info!("OTP delivery: terminal (smtp.enabled=false)");
    Ok(std::sync::Arc::new(ConsoleMailer))
}

pub struct ConsoleMailer;

#[async_trait]
impl Mailer for ConsoleMailer {
    async fn send_otp(&self, email: &str, code: &str) -> Result<(), String> {
        eprintln!();
        eprintln!("========== VooSu OTP (dev) ==========");
        eprintln!("  email: {email}");
        eprintln!("  code:  {code}");
        eprintln!("=====================================");
        eprintln!();
        Ok(())
    }
}

pub struct SmtpMailer {
    transport: AsyncSmtpTransport<Tokio1Executor>,
    from: Mailbox,
}

impl SmtpMailer {
    pub fn new(cfg: &SmtpConfig) -> anyhow::Result<Self> {
        let from: Mailbox = cfg
            .from
            .parse()
            .map_err(|e| anyhow::anyhow!("auth.smtp.from: {e}"))?;

        let mut builder = AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&cfg.host)
            .map_err(|e| anyhow::anyhow!("smtp relay: {e}"))?
            .port(cfg.port);

        if !cfg.username.is_empty() {
            builder = builder.credentials(Credentials::new(
                cfg.username.clone(),
                cfg.password.clone(),
            ));
        }

        Ok(Self {
            transport: builder.build(),
            from,
        })
    }
}

#[async_trait]
impl Mailer for SmtpMailer {
    async fn send_otp(&self, email: &str, code: &str) -> Result<(), String> {
        let to: Mailbox = email
            .parse()
            .map_err(|e| format!("некорректный email получателя: {e}"))?;

        let message = Message::builder()
            .from(self.from.clone())
            .to(to)
            .subject("VooSu: код входа")
            .body(format!(
                "Ваш код для входа в VooSu: {code}\n\nКод действует ограниченное время.\nЕсли вы не запрашивали вход, проигнорируйте это письмо.\n"
            ))
            .map_err(|e| format!("сбор письма: {e}"))?;

        self.transport
            .send(message)
            .await
            .map_err(|e| format!("отправка SMTP: {e}"))?;

        tracing::info!(email = %email, "OTP отправлен по email");
        Ok(())
    }
}
