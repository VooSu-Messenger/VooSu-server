use base64::engine::general_purpose::STANDARD;
use base64::Engine;

pub fn decode_email_secret(secret: &str) -> Result<(String, String, bool), String> {
    let raw = STANDARD
        .decode(secret)
        .map_err(|e| format!("некорректный email secret: {e}"))?;
    let value = String::from_utf8(raw).map_err(|_| "некорректный email secret".to_string())?;
    if let Some((email, code)) = value.split_once(':') {
        Ok((email.to_string(), code.to_string(), false))
    } else {
        Ok((value, String::new(), true))
    }
}

pub fn normalize_email(email: &str) -> String {
    email.trim().to_lowercase()
}
