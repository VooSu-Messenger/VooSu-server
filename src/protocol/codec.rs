use anyhow::{bail, Context, Result};
use serde_json::{Map, Value};

pub fn decode(raw: &[u8]) -> Result<(String, Map<String, Value>)> {
    let env: Map<String, Value> =
        serde_json::from_slice(raw).context("некорректный json")?;
    if env.len() != 1 {
        bail!("ожидался ровно один ключ пакета, получено {}", env.len());
    }
    let (key, value) = env.into_iter().next().unwrap();
    let body = match value {
        Value::Object(m) => m,
        other => bail!("некорректное тело пакета {key}: ожидался объект, получено {other}"),
    };
    Ok((key, body))
}

pub fn encode(packet_type: &str, body: &Value) -> Result<Vec<u8>> {
    let mut env = Map::new();
    env.insert(packet_type.to_string(), body.clone());
    Ok(serde_json::to_vec(&Value::Object(env))?)
}
