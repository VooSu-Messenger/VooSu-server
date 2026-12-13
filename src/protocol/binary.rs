use anyhow::{Result, bail};

pub const MAGIC_UP: &[u8; 4] = b"VUUP";
pub const MAGIC_DP: &[u8; 4] = b"VUDP";
pub const VERSION: u8 = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpPart<'a> {
    pub upload_id: String,
    pub part_index: u32,
    pub crc32: u32,
    pub payload: &'a [u8],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownPart<'a> {
    pub file_id: String,
    pub part_index: u32,
    pub payload: &'a [u8],
}

struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.pos.checked_add(n).filter(|e| *e <= self.buf.len());
        let Some(end) = end else {
            bail!("фрейм обрезан");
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
}

fn read_id(r: &mut Reader<'_>) -> Result<String> {
    let len = r.u8()? as usize;
    if len == 0 {
        bail!("пустой id в фрейме");
    }
    let raw = r.take(len)?;
    Ok(std::str::from_utf8(raw)?.to_string())
}

pub fn decode_up_part(raw: &[u8]) -> Result<UpPart<'_>> {
    let mut r = Reader { buf: raw, pos: 0 };
    if r.take(4)? != MAGIC_UP {
        bail!("неверный magic upload-фрейма");
    }
    if r.u8()? != VERSION {
        bail!("неподдерживаемая версия upload-фрейма");
    }
    let upload_id = read_id(&mut r)?;
    let part_index = r.u32()?;
    let crc32 = r.u32()?;
    let payload_len = r.u32()? as usize;
    let payload = r.take(payload_len)?;
    if r.pos != raw.len() {
        bail!("лишние байты после payload");
    }
    Ok(UpPart {
        upload_id,
        part_index,
        crc32,
        payload,
    })
}

pub fn encode_up_part(
    upload_id: &str,
    part_index: u32,
    crc32: u32,
    payload: &[u8],
) -> Result<Vec<u8>> {
    let uid = upload_id.as_bytes();
    if uid.is_empty() || uid.len() > u8::MAX as usize {
        bail!("некорректная длина upload_id");
    }
    let mut out = Vec::with_capacity(4 + 2 + uid.len() + 12 + payload.len());
    out.extend_from_slice(MAGIC_UP);
    out.push(VERSION);
    out.push(uid.len() as u8);
    out.extend_from_slice(uid);
    out.extend_from_slice(&part_index.to_be_bytes());
    out.extend_from_slice(&crc32.to_be_bytes());
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(payload);
    Ok(out)
}

pub fn encode_down_part(file_id: &str, part_index: u32, payload: &[u8]) -> Result<Vec<u8>> {
    let fid = file_id.as_bytes();
    if fid.is_empty() || fid.len() > u8::MAX as usize {
        bail!("некорректная длина file_id");
    }
    let mut out = Vec::with_capacity(4 + 2 + fid.len() + 8 + payload.len());
    out.extend_from_slice(MAGIC_DP);
    out.push(VERSION);
    out.push(fid.len() as u8);
    out.extend_from_slice(fid);
    out.extend_from_slice(&part_index.to_be_bytes());
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(payload);
    Ok(out)
}

pub fn decode_down_part(raw: &[u8]) -> Result<DownPart<'_>> {
    let mut r = Reader { buf: raw, pos: 0 };
    if r.take(4)? != MAGIC_DP {
        bail!("неверный magic download-фрейма");
    }
    if r.u8()? != VERSION {
        bail!("неподдерживаемая версия download-фрейма");
    }
    let file_id = read_id(&mut r)?;
    let part_index = r.u32()?;
    let payload_len = r.u32()? as usize;
    let payload = r.take(payload_len)?;
    if r.pos != raw.len() {
        bail!("лишние байты после payload");
    }
    Ok(DownPart {
        file_id,
        part_index,
        payload,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn up_roundtrip() {
        let payload = b"hello world";
        let crc = crc32fast::hash(payload);
        let raw = encode_up_part("abc123", 7, crc, payload).unwrap();
        let p = decode_up_part(&raw).unwrap();
        assert_eq!(p.upload_id, "abc123");
        assert_eq!(p.part_index, 7);
        assert_eq!(p.crc32, crc);
        assert_eq!(p.payload, payload);
    }

    #[test]
    fn down_roundtrip() {
        let raw = encode_down_part("f1", 2, b"xyz").unwrap();
        let p = decode_down_part(&raw).unwrap();
        assert_eq!(p.file_id, "f1");
        assert_eq!(p.part_index, 2);
        assert_eq!(p.payload, b"xyz");
    }

    #[test]
    fn rejects_garbage() {
        assert!(decode_up_part(b"NOPE").is_err());
        let mut raw = encode_up_part("u", 0, 0, b"abc").unwrap();
        raw.pop();
        assert!(decode_up_part(&raw).is_err());
        raw.push(0);
        raw.push(0);
        assert!(decode_up_part(&raw).is_err());
    }
}
