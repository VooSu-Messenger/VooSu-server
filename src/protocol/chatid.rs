pub const ME: &str = "me";
pub const FND: &str = "fnd";
pub const SYS: &str = "sys";
pub const NEW: &str = "new";
pub const NEW_CHAN: &str = "nch";
pub const CHAN: &str = "chn";
pub const GRP: &str = "grp";
pub const USER: &str = "usr";
pub const P2P: &str = "p2p_";

pub fn kind(chat_id: &str) -> &str {
    match chat_id {
        ME => ME,
        FND => FND,
        SYS => SYS,
        id if id.starts_with(NEW)
            || id.starts_with(NEW_CHAN)
            || id.starts_with(CHAN)
            || id.starts_with(GRP) =>
        {
            GRP
        }
        id if id.starts_with(USER) || id.starts_with(P2P) => "p2p",
        _ => "unknown",
    }
}

pub fn p2p_id(a: &str, b: &str) -> String {
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    format!("{P2P}{lo}_{hi}")
}

pub fn is_user_topic(chat_id: &str) -> bool {
    chat_id.starts_with(USER)
}
