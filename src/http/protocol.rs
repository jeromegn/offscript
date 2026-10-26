use anyhow::{Context, Result, ensure};
use bytes::Bytes;
use serde_json::Value;

pub const HEADER_SIZE: usize = 20;
pub const MAX_METADATA: usize = 64 * 1024;
pub const CHUNK_SIZE: usize = 64 * 1024;
const COMPACT: u32 = 1 << 31;
pub(crate) const BULK_BODY: u32 = 1 << 30;
pub(crate) const BULK_THRESHOLD: usize = 4096;

#[derive(Debug, Clone)]
pub struct Packet {
    pub kind: u32,
    pub id: u32,
    pub aux: u32,
    pub meta: Value,
    pub body: Bytes,
}
impl Packet {
    pub fn new(kind: u32, id: u32, aux: u32, meta: Value, body: Vec<u8>) -> Self {
        Self::from_bytes(kind, id, aux, meta, body.into())
    }
    /// Retain an already-owned network buffer without copying its contents.
    pub fn from_bytes(kind: u32, id: u32, aux: u32, meta: Value, body: Bytes) -> Self {
        Self {
            kind,
            id,
            aux,
            meta,
            body,
        }
    }
    pub fn encode(&self) -> Result<Vec<u8>> {
        let meta = serde_json::to_vec(&self.meta)?;
        ensure!(meta.len() <= MAX_METADATA, "HTTP metadata limit");
        let size = HEADER_SIZE + meta.len() + self.body.len();
        ensure!(size <= super::guest::FRAME_CAPACITY, "HTTP packet limit");
        let mut out = Vec::with_capacity(size);
        for n in [
            self.kind,
            self.id,
            self.aux,
            meta.len() as u32,
            self.body.len() as u32,
        ] {
            out.extend_from_slice(&n.to_le_bytes());
        }
        out.extend_from_slice(&meta);
        out.extend_from_slice(&self.body);
        Ok(out)
    }
    /// Version 2 keeps the envelope and raw body, replacing JSON metadata with
    /// a field mask and length-prefixed UTF-8. Legacy artifacts still use encode.
    pub(crate) fn encode_compact_into(&self, out: &mut Vec<u8>) -> Result<()> {
        self.encode_compact_header_into(out)?;
        out.extend_from_slice(&self.body);
        Ok(())
    }
    /// Encode only the envelope and metadata. The declared body length and
    /// logical packet limit still include the separately owned body.
    pub(crate) fn encode_compact_header_into(&self, out: &mut Vec<u8>) -> Result<()> {
        let fields = self.meta.as_object().context("HTTP metadata object")?;
        ensure!(
            fields.keys().all(|k| matches!(
                k.as_str(),
                "url" | "method" | "headers" | "complete" | "error" | "delay"
            )),
            "Unknown compact metadata field"
        );
        ensure!(
            self.kind & (COMPACT | BULK_BODY) == 0,
            "Reserved HTTP packet kind"
        );
        out.clear();
        out.resize(HEADER_SIZE + 4, 0);
        let mut flags = 0u32;
        for (name, bit) in [("url", 1), ("method", 2)] {
            if let Some(value) = fields.get(name) {
                flags |= bit;
                write_text(out, value.as_str().context("HTTP metadata string")?)?;
            }
        }
        if let Some(headers) = fields.get("headers") {
            flags |= 4;
            let headers = headers.as_array().context("HTTP headers array")?;
            ensure!(headers.len() <= 256, "HTTP header count limit");
            out.extend_from_slice(&(headers.len() as u32).to_le_bytes());
            for pair in headers {
                let pair = pair.as_array().context("HTTP header pair")?;
                ensure!(pair.len() == 2, "HTTP header pair length");
                for value in pair {
                    write_text(out, value.as_str().context("HTTP header string")?)?;
                }
            }
        }
        if let Some(value) = fields.get("complete") {
            flags |= 8;
            if value.as_bool().context("HTTP complete flag")? {
                flags |= 16;
            }
        }
        if let Some(value) = fields.get("error") {
            flags |= 32;
            write_text(out, value.as_str().context("HTTP error string")?)?;
        }
        if let Some(value) = fields.get("delay") {
            flags |= 64;
            let delay = value.as_f64().context("HTTP timer delay")?;
            ensure!(
                delay.is_finite()
                    && delay.fract() == 0.0
                    && (0.0..=9_007_199_254_740_991.0).contains(&delay),
                "Invalid timer delay"
            );
            out.extend_from_slice(&delay.to_le_bytes());
        }
        let ml = out.len() - HEADER_SIZE;
        ensure!(ml <= MAX_METADATA, "HTTP metadata limit");
        ensure!(
            out.len() + self.body.len() <= super::guest::FRAME_CAPACITY,
            "HTTP packet limit"
        );
        out[20..24].copy_from_slice(&flags.to_le_bytes());
        for (i, n) in [
            self.kind | COMPACT,
            self.id,
            self.aux,
            ml as u32,
            self.body.len() as u32,
        ]
        .into_iter()
        .enumerate()
        {
            out[i * 4..i * 4 + 4].copy_from_slice(&n.to_le_bytes());
        }
        Ok(())
    }
    pub fn decode_all(data: &[u8]) -> Result<Vec<Self>> {
        Self::decode_with_bulk(data, |_, _| {
            anyhow::bail!("Bulk HTTP body requires GC-array transport")
        })
    }
    pub(crate) fn decode_with_bulk(
        mut data: &[u8],
        mut body: impl FnMut(u32, usize) -> Result<Vec<u8>>,
    ) -> Result<Vec<Self>> {
        let mut logical = 0usize;
        let mut packets = Vec::new();
        while !data.is_empty() {
            ensure!(data.len() >= HEADER_SIZE, "Truncated HTTP packet");
            let n = |at: usize| u32::from_le_bytes(data[at..at + 4].try_into().unwrap());
            let (kind, id, aux, ml, bl) = (n(0), n(4), n(8), n(12) as usize, n(16) as usize);
            ensure!(ml <= MAX_METADATA, "HTTP metadata limit");
            let bulk = kind & BULK_BODY != 0;
            ensure!(
                !bulk || kind & COMPACT != 0,
                "Bulk body requires compact metadata"
            );
            logical = logical
                .checked_add(HEADER_SIZE)
                .and_then(|n| n.checked_add(ml))
                .and_then(|n| n.checked_add(bl))
                .context("HTTP length overflow")?;
            ensure!(logical <= super::guest::FRAME_CAPACITY, "HTTP output limit");
            let end = HEADER_SIZE
                .checked_add(ml)
                .and_then(|n| n.checked_add(if bulk { 4 } else { bl }))
                .context("HTTP length overflow")?;
            ensure!(end <= data.len(), "Truncated HTTP payload");
            let metadata = &data[HEADER_SIZE..HEADER_SIZE + ml];
            let meta = if kind & COMPACT != 0 {
                read_compact(metadata)?
            } else {
                serde_json::from_slice(metadata)?
            };
            packets.push(Self {
                kind: kind & !(COMPACT | BULK_BODY),
                id,
                aux,
                meta,
                body: if bulk {
                    body(
                        u32::from_le_bytes(data[HEADER_SIZE + ml..end].try_into()?),
                        bl,
                    )?
                } else {
                    data[HEADER_SIZE + ml..end].to_vec()
                }
                .into(),
            });
            data = &data[end..];
            ensure!(packets.len() <= 1024, "HTTP command count limit");
        }
        Ok(packets)
    }
}

fn write_text(out: &mut Vec<u8>, text: &str) -> Result<()> {
    ensure!(
        text.len() <= MAX_METADATA && out.len() + 4 + text.len() <= HEADER_SIZE + MAX_METADATA,
        "HTTP metadata limit"
    );
    out.extend_from_slice(&(text.len() as u32).to_le_bytes());
    out.extend_from_slice(text.as_bytes());
    Ok(())
}

fn take<'a>(bytes: &mut &'a [u8], count: usize) -> Result<&'a [u8]> {
    ensure!(bytes.len() >= count, "Truncated compact HTTP metadata");
    let (part, rest) = bytes.split_at(count);
    *bytes = rest;
    Ok(part)
}
fn read_u32(bytes: &mut &[u8]) -> Result<u32> {
    Ok(u32::from_le_bytes(take(bytes, 4)?.try_into()?))
}
fn read_text(bytes: &mut &[u8]) -> Result<Value> {
    let length = read_u32(bytes)? as usize;
    Ok(Value::String(
        std::str::from_utf8(take(bytes, length)?)?.to_owned(),
    ))
}
fn read_compact(mut bytes: &[u8]) -> Result<Value> {
    let flags = read_u32(&mut bytes)?;
    ensure!(
        flags & !127 == 0 && (flags & 16 == 0 || flags & 8 != 0),
        "Invalid compact HTTP flags"
    );
    let mut meta = serde_json::Map::new();
    for (name, bit) in [("url", 1), ("method", 2)] {
        if flags & bit != 0 {
            meta.insert(name.into(), read_text(&mut bytes)?);
        }
    }
    if flags & 4 != 0 {
        let count = read_u32(&mut bytes)?;
        ensure!(count <= 256, "HTTP header count limit");
        let mut headers = Vec::with_capacity(count as usize);
        for _ in 0..count {
            headers.push(Value::Array(vec![
                read_text(&mut bytes)?,
                read_text(&mut bytes)?,
            ]));
        }
        meta.insert("headers".into(), Value::Array(headers));
    }
    if flags & 8 != 0 {
        meta.insert("complete".into(), Value::Bool(flags & 16 != 0));
    }
    if flags & 32 != 0 {
        meta.insert("error".into(), read_text(&mut bytes)?);
    }
    if flags & 64 != 0 {
        let delay = f64::from_le_bytes(take(&mut bytes, 8)?.try_into()?);
        ensure!(
            delay.is_finite() && (0.0..=9_007_199_254_740_991.0).contains(&delay),
            "Invalid timer delay"
        );
        // The host timer scheduler consumes integer milliseconds.
        ensure!(delay.fract() == 0.0, "Fractional timer delay");
        meta.insert("delay".into(), Value::from(delay as u64));
    }
    ensure!(bytes.is_empty(), "Trailing compact HTTP metadata");
    Ok(Value::Object(meta))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compact_packets_preserve_fields_and_reject_truncation_and_bad_flags() {
        let packets = [
            serde_json::json!({}),
            serde_json::json!({"url":"https://example.test/é?x=😀","method":"POST","headers":[["set-cookie","a=1"],["set-cookie","b=2"],["x","\u{feff}é"]],"complete":false}),
            serde_json::json!({"error":"\u{feff}failed\n😀","delay":9_007_199_254_740_991u64,"complete":true}),
        ];
        let mut out = vec![];
        for meta in packets {
            let packet = Packet::new(2, 7, 41, meta, (0..=255).collect::<Vec<u8>>());
            packet.encode_compact_into(&mut out).unwrap();
            let mut header = Vec::new();
            packet.encode_compact_header_into(&mut header).unwrap();
            assert_eq!(header.len() + packet.body.len(), out.len());
            header.extend_from_slice(&packet.body);
            assert_eq!(header, out);
            let actual = Packet::decode_all(&out).unwrap().remove(0);
            assert_eq!(actual.kind, packet.kind);
            assert_eq!(actual.meta, packet.meta);
            assert_eq!(actual.body, packet.body);
            for end in 1..out.len() {
                assert!(Packet::decode_all(&out[..end]).is_err());
            }
            let mut mixed = packet.encode().unwrap();
            mixed.extend_from_slice(&out);
            assert_eq!(Packet::decode_all(&mixed).unwrap().len(), 2);
            out[20..24].copy_from_slice(&128u32.to_le_bytes());
            assert!(Packet::decode_all(&out).is_err());
        }
    }

    #[test]
    fn compact_metadata_limits_are_enforced() {
        let mut bytes = Vec::new();
        for meta in [
            serde_json::json!({"unknown": 1}),
            serde_json::json!({"delay": 0.5}),
            serde_json::json!({"delay": -1}),
            serde_json::json!({"complete": 1}),
            serde_json::json!({"headers": vec![vec!["x", "y"]; 257]}),
            serde_json::json!({"headers": [["x"]]}),
            serde_json::json!({"url": "x".repeat(MAX_METADATA)}),
        ] {
            assert!(
                Packet::new(1, 1, 0, meta, vec![])
                    .encode_compact_into(&mut bytes)
                    .is_err()
            );
        }
        let packet = Packet::new(1, 1, 0, serde_json::json!({}), vec![]);
        packet.encode_compact_into(&mut bytes).unwrap();
        bytes[20..24].copy_from_slice(&16u32.to_le_bytes()); // true without present
        assert!(Packet::decode_all(&bytes).is_err());
        packet.encode_compact_into(&mut bytes).unwrap();
        bytes[12..16].copy_from_slice(&5u32.to_le_bytes());
        bytes.push(0); // unconsumed metadata
        assert!(Packet::decode_all(&bytes).is_err());
    }
}

#[cfg(test)]
mod bulk_tests {
    use super::*;
    #[test]
    fn bulk_envelopes_validate_lengths_flags_and_logical_budget() {
        let mut frame = Vec::new();
        Packet::new(3, 7, 9, serde_json::json!({}), vec![0; 4])
            .encode_compact_into(&mut frame)
            .unwrap();
        frame[..4].copy_from_slice(&(3 | COMPACT | BULK_BODY).to_le_bytes());
        frame[16..20].copy_from_slice(&8192u32.to_le_bytes());
        assert!(Packet::decode_all(&frame).is_err());
        let rows = Packet::decode_with_bulk(&frame, |slot, len| {
            assert_eq!(slot, 0);
            assert_eq!(len, 8192);
            Ok(vec![42; len])
        })
        .unwrap();
        assert_eq!(rows[0].body, vec![42; 8192]);
        assert_eq!(rows[0].kind, 3);
        for n in 1..frame.len() {
            assert!(
                Packet::decode_with_bulk(&frame[..n], |_, _| panic!(
                    "truncated body reference accepted"
                ))
                .is_err()
            );
        }
        frame[16..20].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(
            Packet::decode_with_bulk(&frame, |_, _| panic!("oversized body accepted")).is_err()
        );
        frame[16..20].copy_from_slice(&(1024 * 1024u32).to_le_bytes());
        let mut batch = frame.clone();
        batch.extend_from_slice(&frame);
        assert!(Packet::decode_with_bulk(&batch, |_, n| Ok(vec![0; n])).is_err());
        frame[..4].copy_from_slice(&(3 | BULK_BODY).to_le_bytes());
        assert!(Packet::decode_with_bulk(&frame, |_, _| panic!("invalid flags accepted")).is_err());
    }
}
