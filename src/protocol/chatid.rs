pub const ME: &str = "me";
pub const FND: &str = "fnd";
pub const NEW: &str = "new";
pub const NEW_CHAN: &str = "nch";
pub const CHAN: &str = "chn";
pub const GRP: &str = "grp";
pub const USER: &str = "usr";
pub const P2P: &str = "p2p_";

pub const KIND_P2P: i16 = 1;
pub const KIND_GROUP: i16 = 2;

pub const ROLE_MEMBER: i16 = 0;
pub const ROLE_ADMIN: i16 = 1;
pub const ROLE_OWNER: i16 = 2;

pub fn format_user(id: i32) -> String {
    format!("{USER}{id}")
}

pub fn parse_user(topic: &str) -> Option<i32> {
    let rest = topic.strip_prefix(USER)?;
    if rest.is_empty() || !rest.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    rest.parse().ok()
}

pub fn format_group(id: i32) -> String {
    format!("{GRP}{id}")
}

pub fn parse_group(topic: &str) -> Option<i32> {
    let rest = topic
        .strip_prefix(GRP)
        .or_else(|| topic.strip_prefix(CHAN))?;
    if rest.is_empty() || !rest.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    rest.parse().ok()
}

pub fn p2p_id(a: i32, b: i32) -> String {
    let (lo, hi) = if a < b { (a, b) } else { (b, a) };
    format!("{P2P}{}_{}", format_user(lo), format_user(hi))
}

pub fn parse_p2p(topic: &str) -> Option<(i32, i32)> {
    let rest = topic.strip_prefix(P2P)?;
    let (a, b) = rest.split_once('_')?;
    let lo = parse_user(a)?;
    let hi = parse_user(b)?;
    if lo < hi { Some((lo, hi)) } else { None }
}

pub fn p2p_peer(topic: &str, user_id: i32) -> Option<i32> {
    let (lo, hi) = parse_p2p(topic)?;
    if user_id == lo {
        Some(hi)
    } else if user_id == hi {
        Some(lo)
    } else {
        None
    }
}

pub fn is_user_topic(chat_id: &str) -> bool {
    parse_user(chat_id).is_some()
}

pub fn topic_for_conversation(
    kind: i16,
    user_lo: Option<i32>,
    user_hi: Option<i32>,
    group_id: Option<i32>,
) -> Option<String> {
    match kind {
        KIND_P2P => Some(p2p_id(user_lo?, user_hi?)),
        KIND_GROUP => Some(format_group(group_id?)),
        _ => None,
    }
}

pub fn acs_for_role(role: i16) -> i32 {
    use crate::protocol::acs;
    match role {
        ROLE_OWNER => acs::OWNER_BITS,
        ROLE_ADMIN => {
            acs::JOIN | acs::READ | acs::WRITE | acs::PRES | acs::APPROVE | acs::SHARE | acs::DELETE
        }
        _ => acs::JOIN | acs::READ | acs::WRITE | acs::PRES,
    }
}
