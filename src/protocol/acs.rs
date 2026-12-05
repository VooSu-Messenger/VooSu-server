pub const NONE: i32 = 0x00;
pub const JOIN: i32 = 0x01;
pub const READ: i32 = 0x02;
pub const WRITE: i32 = 0x04;
pub const PRES: i32 = 0x08;
pub const APPROVE: i32 = 0x10;
pub const SHARE: i32 = 0x20;
pub const DELETE: i32 = 0x40;
pub const OWNER: i32 = 0x80;

pub const OWNER_BITS: i32 = JOIN | READ | WRITE | PRES | APPROVE | SHARE | DELETE | OWNER;

pub fn encode(val: i32) -> String {
    if val == NONE {
        return "N".into();
    }
    let bits = [
        (JOIN, b'J'),
        (READ, b'R'),
        (WRITE, b'W'),
        (PRES, b'P'),
        (APPROVE, b'A'),
        (SHARE, b'S'),
        (DELETE, b'D'),
        (OWNER, b'O'),
    ];
    let mut out = Vec::with_capacity(8);
    for (bit, ch) in bits {
        if val & bit != 0 {
            out.push(ch);
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| "N".into())
}

pub fn acs_map(bits: i32) -> serde_json::Value {
    acs_map_from_mode(&encode(bits))
}

pub fn acs_map_from_mode(mode: &str) -> serde_json::Value {
    let enc = if mode.is_empty() { "N" } else { mode };
    serde_json::json!({ "mode": enc, "given": enc, "want": enc })
}

pub fn owner_mode() -> String {
    encode(OWNER_BITS)
}
