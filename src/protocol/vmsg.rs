use anyhow::{Result, bail};
use serde_json::{Map, Number, Value};

use crate::protocol::types;

pub const MAGIC: &[u8; 4] = b"VMSG";
pub const FRAME_VER: u8 = 1;

pub const KIND_PING: u8 = 0;
pub const KIND_HI: u8 = 1;
pub const KIND_LOGIN: u8 = 2;
pub const KIND_SUB: u8 = 3;
pub const KIND_LEAVE: u8 = 4;
pub const KIND_PUB: u8 = 5;
pub const KIND_GET: u8 = 6;
pub const KIND_SET: u8 = 7;
pub const KIND_DEL: u8 = 8;
pub const KIND_NOTE: u8 = 9;
pub const KIND_UP: u8 = 10;
pub const KIND_CTRL: u8 = 11;
pub const KIND_META: u8 = 12;
pub const KIND_DATA: u8 = 13;
pub const KIND_PRES: u8 = 14;
pub const KIND_INFO: u8 = 15;

const B_NULL: u8 = 0;
const B_FALSE: u8 = 1;
const B_TRUE: u8 = 2;
const B_I64: u8 = 3;
const B_STR: u8 = 4;
const B_ARR: u8 = 5;
const B_MAP: u8 = 6;

pub fn kind_name(kind: u8) -> Result<&'static str> {
    Ok(match kind {
        KIND_PING => "ping",
        KIND_HI => types::HI,
        KIND_LOGIN => types::LOGIN,
        KIND_SUB => types::SUB,
        KIND_LEAVE => types::LEAVE,
        KIND_PUB => types::PUB,
        KIND_GET => types::GET,
        KIND_SET => types::SET,
        KIND_DEL => types::DEL,
        KIND_NOTE => types::NOTE,
        KIND_UP => types::UP,
        KIND_CTRL => types::CTRL,
        KIND_META => types::META,
        KIND_DATA => types::DATA,
        KIND_PRES => types::PRES,
        KIND_INFO => types::INFO,
        _ => bail!("неизвестный kind {kind}"),
    })
}

pub fn kind_of(name: &str) -> Result<u8> {
    Ok(match name {
        "ping" => KIND_PING,
        types::HI => KIND_HI,
        types::LOGIN => KIND_LOGIN,
        types::SUB => KIND_SUB,
        types::LEAVE => KIND_LEAVE,
        types::PUB => KIND_PUB,
        types::GET => KIND_GET,
        types::SET => KIND_SET,
        types::DEL => KIND_DEL,
        types::NOTE => KIND_NOTE,
        types::UP => KIND_UP,
        types::CTRL => KIND_CTRL,
        types::META => KIND_META,
        types::DATA => KIND_DATA,
        types::PRES => KIND_PRES,
        types::INFO => KIND_INFO,
        _ => bail!("неизвестный пакет {name}"),
    })
}

struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.pos.checked_add(n).filter(|e| *e <= self.buf.len());
        let Some(end) = end else {
            bail!("кадр обрезан");
        };
        let out = &self.buf[self.pos..end];
        self.pos = end;
        Ok(out)
    }

    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }

    fn u32(&mut self) -> Result<u32> {
        let b = self.take(4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn i32(&mut self) -> Result<i32> {
        Ok(self.u32()? as i32)
    }

    fn i64(&mut self) -> Result<i64> {
        let b = self.take(8)?;
        Ok(i64::from_be_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    fn bool(&mut self) -> Result<bool> {
        Ok(self.u8()? != 0)
    }

    fn str(&mut self) -> Result<String> {
        let n = self.u32()? as usize;
        if n == 0 {
            return Ok(String::new());
        }
        let raw = self.take(n)?;
        Ok(std::str::from_utf8(raw)?.to_string())
    }

    fn bval(&mut self) -> Result<Value> {
        match self.u8()? {
            B_NULL => Ok(Value::Null),
            B_FALSE => Ok(Value::Bool(false)),
            B_TRUE => Ok(Value::Bool(true)),
            B_I64 => Ok(Value::Number(self.i64()?.into())),
            B_STR => Ok(Value::String(self.str()?)),
            B_ARR => {
                let n = self.u32()? as usize;
                let mut a = Vec::with_capacity(n);
                for _ in 0..n {
                    a.push(self.bval()?);
                }
                Ok(Value::Array(a))
            }
            B_MAP => {
                let n = self.u32()? as usize;
                let mut m = Map::with_capacity(n);
                for _ in 0..n {
                    let k = self.str()?;
                    let v = self.bval()?;
                    m.insert(k, v);
                }
                Ok(Value::Object(m))
            }
            t => bail!("неизвестный bval {t}"),
        }
    }
}

fn put_u8(w: &mut Vec<u8>, v: u8) {
    w.push(v);
}

fn put_u32(w: &mut Vec<u8>, v: u32) {
    w.extend_from_slice(&v.to_be_bytes());
}

fn put_i32(w: &mut Vec<u8>, v: i32) {
    put_u32(w, v as u32);
}

fn put_i64(w: &mut Vec<u8>, v: i64) {
    w.extend_from_slice(&v.to_be_bytes());
}

fn put_bool(w: &mut Vec<u8>, v: bool) {
    put_u8(w, u8::from(v));
}

fn put_str(w: &mut Vec<u8>, s: &str) {
    put_u32(w, s.len() as u32);
    w.extend_from_slice(s.as_bytes());
}

fn put_bval(w: &mut Vec<u8>, v: &Value) {
    match v {
        Value::Null => put_u8(w, B_NULL),
        Value::Bool(false) => put_u8(w, B_FALSE),
        Value::Bool(true) => put_u8(w, B_TRUE),
        Value::Number(n) => {
            put_u8(w, B_I64);
            put_i64(w, n.as_i64().unwrap_or(0));
        }
        Value::String(s) => {
            put_u8(w, B_STR);
            put_str(w, s);
        }
        Value::Array(a) => {
            put_u8(w, B_ARR);
            put_u32(w, a.len() as u32);
            for x in a {
                put_bval(w, x);
            }
        }
        Value::Object(m) => {
            put_u8(w, B_MAP);
            put_u32(w, m.len() as u32);
            for (k, x) in m {
                put_str(w, k);
                put_bval(w, x);
            }
        }
    }
}

fn map_of(body: &Value) -> Map<String, Value> {
    match body {
        Value::Object(m) => m.clone(),
        _ => Map::new(),
    }
}

fn s(m: &Map<String, Value>, k: &str) -> String {
    m.get(k)
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string()
}

fn i32v(m: &Map<String, Value>, k: &str) -> i32 {
    m.get(k).and_then(|v| v.as_i64()).unwrap_or(0) as i32
}

fn i64v(m: &Map<String, Value>, k: &str) -> i64 {
    m.get(k).and_then(|v| v.as_i64()).unwrap_or(0)
}

fn boolv(m: &Map<String, Value>, k: &str) -> bool {
    match m.get(k) {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0) != 0,
        _ => false,
    }
}

fn valv(m: &Map<String, Value>, k: &str) -> Value {
    m.get(k).cloned().unwrap_or(Value::Null)
}

fn put_s(w: &mut Vec<u8>, m: &Map<String, Value>, k: &str) {
    put_str(w, &s(m, k));
}

fn set_s(m: &mut Map<String, Value>, k: &str, v: String) {
    if !v.is_empty() {
        m.insert(k.into(), Value::String(v));
    }
}

fn set_i(m: &mut Map<String, Value>, k: &str, v: i64) {
    m.insert(k.into(), Value::Number(Number::from(v)));
}

fn set_b(m: &mut Map<String, Value>, k: &str, v: bool) {
    if v {
        m.insert(k.into(), Value::Bool(true));
    }
}

fn set_v(m: &mut Map<String, Value>, k: &str, v: Value) {
    if !v.is_null() {
        m.insert(k.into(), v);
    }
}

fn encode_body(kind: u8, body: &Value) -> Result<Vec<u8>> {
    let m = map_of(body);
    let mut w = Vec::new();
    match kind {
        KIND_PING => {}
        KIND_HI => {
            put_s(&mut w, &m, "id");
            put_i32(&mut w, i32v(&m, "ver"));
            put_i32(&mut w, i32v(&m, "build"));
            put_s(&mut w, &m, "ua");
            put_s(&mut w, &m, "dev");
            put_s(&mut w, &m, "lang");
            put_s(&mut w, &m, "platf");
        }
        KIND_LOGIN => {
            put_s(&mut w, &m, "id");
            put_s(&mut w, &m, "scheme");
            put_s(&mut w, &m, "secret");
            put_bval(&mut w, &valv(&m, "cred"));
        }
        KIND_SUB => {
            put_s(&mut w, &m, "id");
            put_s(&mut w, &m, "topic");
            put_bval(&mut w, &valv(&m, "get"));
            put_bval(&mut w, &valv(&m, "set"));
        }
        KIND_LEAVE => {
            put_s(&mut w, &m, "id");
            put_s(&mut w, &m, "topic");
            put_bool(&mut w, boolv(&m, "unsub"));
        }
        KIND_PUB => {
            put_s(&mut w, &m, "id");
            put_s(&mut w, &m, "topic");
            put_i32(&mut w, i32v(&m, "seq"));
            put_s(&mut w, &m, "from");
            put_s(&mut w, &m, "ts");
            put_bval(&mut w, &valv(&m, "head"));
            put_bval(&mut w, &valv(&m, "content"));
        }
        KIND_GET => {
            put_s(&mut w, &m, "id");
            put_s(&mut w, &m, "topic");
            put_s(&mut w, &m, "what");
            put_bval(&mut w, &valv(&m, "desc"));
            put_bval(&mut w, &valv(&m, "sub"));
            put_bval(&mut w, &valv(&m, "data"));
            put_bval(&mut w, &valv(&m, "find"));
        }
        KIND_SET => {
            put_s(&mut w, &m, "id");
            put_s(&mut w, &m, "topic");
            put_bval(&mut w, &valv(&m, "desc"));
            put_bval(&mut w, &valv(&m, "sub"));
            put_bval(&mut w, &valv(&m, "tags"));
            put_bval(&mut w, &valv(&m, "cred"));
        }
        KIND_DEL => {
            put_s(&mut w, &m, "id");
            put_s(&mut w, &m, "topic");
            put_s(&mut w, &m, "what");
            put_s(&mut w, &m, "user");
            put_bool(&mut w, boolv(&m, "hard"));
            put_bval(&mut w, &valv(&m, "delseq"));
            put_bval(&mut w, &valv(&m, "cred"));
        }
        KIND_NOTE => {
            put_s(&mut w, &m, "id");
            put_s(&mut w, &m, "topic");
            put_s(&mut w, &m, "what");
            put_bval(&mut w, &valv(&m, "seq"));
        }
        KIND_UP => {
            put_s(&mut w, &m, "id");
            put_s(&mut w, &m, "what");
            put_i64(&mut w, i64v(&m, "size"));
            put_s(&mut w, &m, "mime");
            put_s(&mut w, &m, "name");
            put_i32(&mut w, i32v(&m, "partSize"));
            put_s(&mut w, &m, "fingerprint");
            put_s(&mut w, &m, "uploadId");
            put_s(&mut w, &m, "fileId");
            put_i32(&mut w, i32v(&m, "part"));
            put_i32(&mut w, i32v(&m, "offset"));
            put_i32(&mut w, i32v(&m, "limit"));
        }
        KIND_CTRL => {
            put_s(&mut w, &m, "id");
            put_s(&mut w, &m, "topic");
            put_i32(&mut w, i32v(&m, "code"));
            put_s(&mut w, &m, "ts");
            put_bval(&mut w, &valv(&m, "params"));
        }
        KIND_META => {
            put_s(&mut w, &m, "id");
            put_s(&mut w, &m, "topic");
            put_s(&mut w, &m, "ts");
            put_bval(&mut w, &valv(&m, "desc"));
            put_bval(&mut w, &valv(&m, "sub"));
            put_bval(&mut w, &valv(&m, "tags"));
            put_bval(&mut w, &valv(&m, "cred"));
            put_bval(&mut w, &valv(&m, "del"));
        }
        KIND_DATA => {
            put_s(&mut w, &m, "topic");
            put_s(&mut w, &m, "from");
            put_s(&mut w, &m, "ts");
            put_i32(&mut w, i32v(&m, "seq"));
            put_i32(&mut w, i32v(&m, "hi"));
            put_bool(&mut w, boolv(&m, "noForwarding"));
            put_bval(&mut w, &valv(&m, "head"));
            put_bval(&mut w, &valv(&m, "content"));
        }
        KIND_PRES => {
            put_s(&mut w, &m, "topic");
            put_s(&mut w, &m, "src");
            put_s(&mut w, &m, "what");
            put_i32(&mut w, i32v(&m, "seq"));
            put_i32(&mut w, i32v(&m, "clear"));
            put_s(&mut w, &m, "ua");
            put_s(&mut w, &m, "act");
            put_s(&mut w, &m, "tgt");
            put_s(&mut w, &m, "ts");
            put_s(&mut w, &m, "ls");
            put_bval(&mut w, &valv(&m, "acs"));
            put_bval(&mut w, &valv(&m, "dacs"));
            put_bval(&mut w, &valv(&m, "delseq"));
        }
        KIND_INFO => {
            put_s(&mut w, &m, "topic");
            put_s(&mut w, &m, "from");
            put_s(&mut w, &m, "what");
            put_i32(&mut w, i32v(&m, "seq"));
            put_s(&mut w, &m, "ts");
        }
        _ => bail!("неизвестный kind {kind}"),
    }
    Ok(w)
}

fn decode_body(kind: u8, r: &mut Reader<'_>) -> Result<Map<String, Value>> {
    let mut m = Map::new();
    match kind {
        KIND_PING => {}
        KIND_HI => {
            set_s(&mut m, "id", r.str()?);
            set_i(&mut m, "ver", r.i32()? as i64);
            set_i(&mut m, "build", r.i32()? as i64);
            set_s(&mut m, "ua", r.str()?);
            set_s(&mut m, "dev", r.str()?);
            set_s(&mut m, "lang", r.str()?);
            set_s(&mut m, "platf", r.str()?);
        }
        KIND_LOGIN => {
            set_s(&mut m, "id", r.str()?);
            set_s(&mut m, "scheme", r.str()?);
            set_s(&mut m, "secret", r.str()?);
            set_v(&mut m, "cred", r.bval()?);
        }
        KIND_SUB => {
            set_s(&mut m, "id", r.str()?);
            set_s(&mut m, "topic", r.str()?);
            set_v(&mut m, "get", r.bval()?);
            set_v(&mut m, "set", r.bval()?);
        }
        KIND_LEAVE => {
            set_s(&mut m, "id", r.str()?);
            set_s(&mut m, "topic", r.str()?);
            set_b(&mut m, "unsub", r.bool()?);
        }
        KIND_PUB => {
            set_s(&mut m, "id", r.str()?);
            set_s(&mut m, "topic", r.str()?);
            set_i(&mut m, "seq", r.i32()? as i64);
            set_s(&mut m, "from", r.str()?);
            set_s(&mut m, "ts", r.str()?);
            set_v(&mut m, "head", r.bval()?);
            set_v(&mut m, "content", r.bval()?);
        }
        KIND_GET => {
            set_s(&mut m, "id", r.str()?);
            set_s(&mut m, "topic", r.str()?);
            set_s(&mut m, "what", r.str()?);
            set_v(&mut m, "desc", r.bval()?);
            set_v(&mut m, "sub", r.bval()?);
            set_v(&mut m, "data", r.bval()?);
            set_v(&mut m, "find", r.bval()?);
        }
        KIND_SET => {
            set_s(&mut m, "id", r.str()?);
            set_s(&mut m, "topic", r.str()?);
            set_v(&mut m, "desc", r.bval()?);
            set_v(&mut m, "sub", r.bval()?);
            set_v(&mut m, "tags", r.bval()?);
            set_v(&mut m, "cred", r.bval()?);
        }
        KIND_DEL => {
            set_s(&mut m, "id", r.str()?);
            set_s(&mut m, "topic", r.str()?);
            set_s(&mut m, "what", r.str()?);
            set_s(&mut m, "user", r.str()?);
            set_b(&mut m, "hard", r.bool()?);
            set_v(&mut m, "delseq", r.bval()?);
            set_v(&mut m, "cred", r.bval()?);
        }
        KIND_NOTE => {
            set_s(&mut m, "id", r.str()?);
            set_s(&mut m, "topic", r.str()?);
            set_s(&mut m, "what", r.str()?);
            set_v(&mut m, "seq", r.bval()?);
        }
        KIND_UP => {
            set_s(&mut m, "id", r.str()?);
            set_s(&mut m, "what", r.str()?);
            set_i(&mut m, "size", r.i64()?);
            set_s(&mut m, "mime", r.str()?);
            set_s(&mut m, "name", r.str()?);
            set_i(&mut m, "partSize", r.i32()? as i64);
            set_s(&mut m, "fingerprint", r.str()?);
            set_s(&mut m, "uploadId", r.str()?);
            set_s(&mut m, "fileId", r.str()?);
            set_i(&mut m, "part", r.i32()? as i64);
            set_i(&mut m, "offset", r.i32()? as i64);
            set_i(&mut m, "limit", r.i32()? as i64);
        }
        KIND_CTRL => {
            set_s(&mut m, "id", r.str()?);
            set_s(&mut m, "topic", r.str()?);
            m.insert("code".into(), Value::from(r.i32()?));
            set_s(&mut m, "ts", r.str()?);
            set_v(&mut m, "params", r.bval()?);
        }
        KIND_META => {
            set_s(&mut m, "id", r.str()?);
            set_s(&mut m, "topic", r.str()?);
            set_s(&mut m, "ts", r.str()?);
            set_v(&mut m, "desc", r.bval()?);
            set_v(&mut m, "sub", r.bval()?);
            set_v(&mut m, "tags", r.bval()?);
            set_v(&mut m, "cred", r.bval()?);
            set_v(&mut m, "del", r.bval()?);
        }
        KIND_DATA => {
            set_s(&mut m, "topic", r.str()?);
            set_s(&mut m, "from", r.str()?);
            set_s(&mut m, "ts", r.str()?);
            set_i(&mut m, "seq", r.i32()? as i64);
            set_i(&mut m, "hi", r.i32()? as i64);
            set_b(&mut m, "noForwarding", r.bool()?);
            set_v(&mut m, "head", r.bval()?);
            set_v(&mut m, "content", r.bval()?);
        }
        KIND_PRES => {
            set_s(&mut m, "topic", r.str()?);
            set_s(&mut m, "src", r.str()?);
            set_s(&mut m, "what", r.str()?);
            set_i(&mut m, "seq", r.i32()? as i64);
            set_i(&mut m, "clear", r.i32()? as i64);
            set_s(&mut m, "ua", r.str()?);
            set_s(&mut m, "act", r.str()?);
            set_s(&mut m, "tgt", r.str()?);
            set_s(&mut m, "ts", r.str()?);
            set_s(&mut m, "ls", r.str()?);
            set_v(&mut m, "acs", r.bval()?);
            set_v(&mut m, "dacs", r.bval()?);
            set_v(&mut m, "delseq", r.bval()?);
        }
        KIND_INFO => {
            set_s(&mut m, "topic", r.str()?);
            set_s(&mut m, "from", r.str()?);
            set_s(&mut m, "what", r.str()?);
            set_i(&mut m, "seq", r.i32()? as i64);
            set_s(&mut m, "ts", r.str()?);
        }
        _ => bail!("неизвестный kind {kind}"),
    }
    Ok(m)
}

pub fn encode(packet_type: &str, body: &Value) -> Result<Vec<u8>> {
    let kind = kind_of(packet_type)?;
    let inner = encode_body(kind, body)?;
    let mut out = Vec::with_capacity(10 + inner.len());
    out.extend_from_slice(MAGIC);
    put_u8(&mut out, FRAME_VER);
    put_u8(&mut out, kind);
    put_u32(&mut out, inner.len() as u32);
    out.extend_from_slice(&inner);
    Ok(out)
}

pub fn decode(raw: &[u8]) -> Result<(String, Map<String, Value>)> {
    let mut r = Reader { buf: raw, pos: 0 };
    if r.take(4)? != MAGIC {
        bail!("неверный magic (ожидался VMSG)");
    }
    let ver = r.u8()?;
    if ver != FRAME_VER {
        bail!("неподдерживаемый frame_ver {ver}");
    }
    let kind = r.u8()?;
    let n = r.u32()? as usize;
    let body_raw = r.take(n)?;
    if r.pos != raw.len() {
        bail!("лишние байты после body");
    }
    let mut br = Reader {
        buf: body_raw,
        pos: 0,
    };
    let map = decode_body(kind, &mut br)?;
    if br.pos != body_raw.len() {
        bail!("лишние байты в body");
    }
    Ok((kind_name(kind)?.to_string(), map))
}

pub fn is_vmsg(raw: &[u8]) -> bool {
    raw.len() >= 4 && &raw[..4] == MAGIC
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn roundtrip_hi() {
        let body = json!({
            "id": "1",
            "ver": 1,
            "build": 4,
            "ua": "x",
        });
        let raw = encode("hi", &body).unwrap();
        assert!(is_vmsg(&raw));
        let (k, m) = decode(&raw).unwrap();
        assert_eq!(k, "hi");
        assert_eq!(m["build"], json!(4));
        assert_eq!(m["ver"], json!(1));
    }

    #[test]
    fn truncated() {
        let raw = encode("ping", &json!({})).unwrap();
        assert!(decode(&raw[..raw.len().saturating_sub(1)]).is_err());
    }

    #[test]
    fn wrong_magic() {
        let mut raw = encode("note", &json!({"topic": "me", "what": "kp"})).unwrap();
        raw[0] = b'X';
        assert!(decode(&raw).is_err());
    }

    #[test]
    fn not_vuup() {
        assert!(!is_vmsg(b"VUUP...."));
        assert!(!is_vmsg(b"VUDP...."));
    }

    #[test]
    fn pub_content_map() {
        let body = json!({
            "id": "9",
            "topic": "grp1",
            "content": {"text": "hi", "image": {"ref": "f1"}},
        });
        let (k, m) = decode(&encode("pub", &body).unwrap()).unwrap();
        assert_eq!(k, "pub");
        assert_eq!(m["content"]["text"], json!("hi"));
    }
}
