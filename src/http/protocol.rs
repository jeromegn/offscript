use anyhow::{Context, Result, ensure};
use bytes::Bytes;
use serde_json::Value;

pub const FRAME_CAPACITY: usize = 2 * 1024 * 1024;
pub const HEADER_SIZE: usize = 20;
pub const MAX_METADATA: usize = 64 * 1024;
pub const CHUNK_SIZE: usize = 64 * 1024;
const COMPACT: u32 = 1 << 31;
pub(crate) const BULK_BODY: u32 = 1 << 30;
/// Bodies from this size cross as GC arrays instead of through linear
/// memory. A guest copy costs about 11 instructions a byte (one `array.get_u`
/// each) and the bulk handoff about 8k per body plus a host memcpy, so the
/// two break even near 800 bytes.
pub(crate) const BULK_THRESHOLD: usize = 1024;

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
        ensure!(size <= FRAME_CAPACITY, "HTTP packet limit");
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
            out.len() + self.body.len() <= FRAME_CAPACITY,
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
            ensure!(logical <= FRAME_CAPACITY, "HTTP output limit");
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

/// The incoming request an HTTP/1 connection decoded, before it is framed.
pub(crate) struct RequestHead<'a> {
    pub encrypted: bool,
    pub method: &'a str,
    pub uri: &'a hyper::Uri,
    pub headers: &'a hyper::HeaderMap,
}
impl RequestHead<'_> {
    fn prefix(&self) -> &'static str {
        if self.encrypted { "https://" } else { "http://" }
    }
    fn host(&self) -> &str {
        self.headers
            .get(hyper::header::HOST)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("localhost")
    }
    /// JSON metadata for engines without compact framing (the native reference
    /// and legacy artifacts). Values are ISO-8859-1 bytes as code points.
    pub(crate) fn packet(&self, id: u32, complete: bool, body: Bytes) -> Packet {
        let headers: Vec<_> = self
            .headers
            .iter()
            .map(|(k, v)| (k.as_str(), latin1_text(v.as_bytes())))
            .collect();
        let meta = serde_json::json!({"method":self.method,
            "url":format!("{}{}{}", self.prefix(), self.host(), self.uri),"headers":headers});
        Packet::from_bytes(1, id, u32::from(complete), meta, body)
    }
    /// Frame exactly what `packet(..).encode_compact_header_into` would, straight
    /// from the transport's header map: no JSON values or per-header Strings.
    pub(crate) fn encode_compact_header_into(
        &self,
        out: &mut Vec<u8>,
        id: u32,
        complete: bool,
        body: usize,
    ) -> Result<()> {
        use std::io::Write;
        fn text(out: &mut Vec<u8>, write: impl FnOnce(&mut Vec<u8>)) -> Result<()> {
            let at = out.len();
            out.extend_from_slice(&[0; 4]);
            write(out);
            // Same bound as write_text, checked after the (transport-bounded) copy.
            ensure!(out.len() <= HEADER_SIZE + MAX_METADATA, "HTTP metadata limit");
            let length = (out.len() - at - 4) as u32;
            out[at..at + 4].copy_from_slice(&length.to_le_bytes());
            Ok(())
        }
        out.clear();
        out.resize(HEADER_SIZE + 4, 0);
        text(out, |out| {
            out.extend_from_slice(self.prefix().as_bytes());
            out.extend_from_slice(self.host().as_bytes());
            let _ = write!(out, "{}", self.uri);
        })?;
        text(out, |out| out.extend_from_slice(self.method.as_bytes()))?;
        ensure!(self.headers.len() <= 256, "HTTP header count limit");
        out.extend_from_slice(&(self.headers.len() as u32).to_le_bytes());
        for (name, value) in self.headers {
            text(out, |out| out.extend_from_slice(name.as_str().as_bytes()))?;
            text(out, |out| push_latin1(out, value.as_bytes()))?;
        }
        let ml = out.len() - HEADER_SIZE;
        ensure!(
            out.len() + body <= FRAME_CAPACITY,
            "HTTP packet limit"
        );
        out[20..24].copy_from_slice(&7u32.to_le_bytes());
        for (i, n) in [1 | COMPACT, id, u32::from(complete), ml as u32, body as u32]
            .into_iter()
            .enumerate()
        {
            out[i * 4..i * 4 + 4].copy_from_slice(&n.to_le_bytes());
        }
        Ok(())
    }
}
/// HTTP field values are ISO-8859-1 bytes; the guest sees each as a code point.
fn push_latin1(out: &mut Vec<u8>, bytes: &[u8]) {
    if bytes.is_ascii() {
        out.extend_from_slice(bytes);
    } else {
        for &b in bytes {
            if b < 0x80 {
                out.push(b);
            } else {
                out.extend_from_slice(&[0xc0 | (b >> 6), 0x80 | (b & 0x3f)]);
            }
        }
    }
}
pub(crate) fn latin1_text(bytes: &[u8]) -> String {
    let mut out = Vec::with_capacity(bytes.len());
    push_latin1(&mut out, bytes);
    // SAFETY: push_latin1 writes ASCII bytes and complete two-byte sequences.
    unsafe { String::from_utf8_unchecked(out) }
}
/// The inverse of `latin1_text`, validated as an HTTP field value.
pub(crate) fn latin1_header_value(text: &str) -> Option<hyper::header::HeaderValue> {
    if text.is_ascii() {
        return hyper::header::HeaderValue::from_bytes(text.as_bytes()).ok();
    }
    let bytes = text
        .chars()
        .map(|c| u8::try_from(c as u32).ok())
        .collect::<Option<Vec<_>>>()?;
    hyper::header::HeaderValue::from_bytes(&bytes).ok()
}
// The transport owns message framing and connection lifetime. Forwarded
// responses must not reuse an upstream connection's hop-by-hop framing.
pub(crate) fn transport_header(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "connection" | "keep-alive" | "transfer-encoding" | "content-length" | "te" | "trailer" | "upgrade"
    )
}
pub(crate) enum ResponseBody {
    /// Offset and length within the output frame.
    Inline(usize, usize),
    /// The sole bulk body, of this length.
    Bulk(usize),
}
pub(crate) struct ResponseHead {
    pub status: u16,
    pub headers: hyper::HeaderMap,
    pub body: ResponseBody,
}
/// The one complete response a dispatch for request `id` produced, decoded
/// straight into transport headers. None for every other output (more
/// commands, streaming, timers, fetches, or anything invalid), which the
/// general decoder then handles and reports exactly as before.
pub(crate) fn complete_response(frame: &[u8], id: u32, bulk: bool) -> Option<ResponseHead> {
    if frame.len() < HEADER_SIZE {
        return None;
    }
    let n = |at: usize| u32::from_le_bytes(frame[at..at + 4].try_into().unwrap());
    let (kind, packet, status, ml, bl) = (n(0), n(4), n(8), n(12) as usize, n(16) as usize);
    let expected = 1 | COMPACT | if bulk { BULK_BODY } else { 0 };
    if kind != expected || packet != id || !(200..=599).contains(&status) || ml > MAX_METADATA {
        return None;
    }
    let logical = (HEADER_SIZE + ml).checked_add(bl)?;
    let end = HEADER_SIZE + ml + if bulk { 4 } else { bl };
    if logical > FRAME_CAPACITY || end != frame.len() {
        return None;
    }
    if bulk && n(HEADER_SIZE + ml) != 0 {
        return None;
    }
    let mut meta = &frame[HEADER_SIZE..HEADER_SIZE + ml];
    // Headers present, complete present and true; nothing else.
    if read_u32(&mut meta).ok()? != 4 | 8 | 16 {
        return None;
    }
    let count = read_u32(&mut meta).ok()?;
    if count > 256 {
        return None;
    }
    let mut headers = hyper::HeaderMap::with_capacity(count as usize);
    for _ in 0..count {
        let name = read_str(&mut meta)?;
        let value = read_str(&mut meta)?;
        let name = hyper::header::HeaderName::from_bytes(name.as_bytes()).ok()?;
        let value = latin1_header_value(value)?;
        // HeaderName is already lowercase.
        if matches!(
            name.as_str(),
            "connection" | "keep-alive" | "transfer-encoding" | "content-length" | "te" | "trailer" | "upgrade"
        ) {
            continue;
        }
        headers.append(name, value);
    }
    if !meta.is_empty() {
        return None;
    }
    Some(ResponseHead {
        status: status as u16,
        headers,
        body: if bulk {
            ResponseBody::Bulk(bl)
        } else {
            ResponseBody::Inline(HEADER_SIZE + ml, bl)
        },
    })
}
fn read_str<'a>(bytes: &mut &'a [u8]) -> Option<&'a str> {
    let length = read_u32(bytes).ok()? as usize;
    std::str::from_utf8(take(bytes, length).ok()?).ok()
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
    fn direct_request_framing_matches_json_metadata_framing() {
        let mut headers = hyper::HeaderMap::new();
        headers.insert("host", "example.test:8080".parse().unwrap());
        headers.append("x-a", "1".parse().unwrap());
        headers.append("x-a", hyper::header::HeaderValue::from_bytes(b"\xe9t\xff").unwrap());
        headers.insert("x-empty", "".parse().unwrap());
        for (encrypted, uri, headers) in [
            (false, "/p/a?q=%20&x", headers.clone()),
            (true, "/p/a?q=%20&x", headers.clone()),
            (false, "http://other.test/abs", headers.clone()),
            (false, "*", hyper::HeaderMap::new()),
        ] {
            let uri: hyper::Uri = uri.parse().unwrap();
            let head = RequestHead { encrypted, method: "PATCH", uri: &uri, headers: &headers };
            for (complete, body) in [(true, &b"body"[..]), (false, &b""[..])] {
                let mut expected = Vec::new();
                head.packet(6, complete, Bytes::copy_from_slice(body))
                    .encode_compact_header_into(&mut expected)
                    .unwrap();
                let mut actual = vec![9; 3];
                head.encode_compact_header_into(&mut actual, 6, complete, body.len()).unwrap();
                assert_eq!(actual, expected);
            }
        }
        let mut many = hyper::HeaderMap::new();
        for i in 0..257 {
            many.append(hyper::header::HeaderName::from_bytes(format!("x-{i}").as_bytes()).unwrap(), "v".parse().unwrap());
        }
        let uri: hyper::Uri = "/".parse().unwrap();
        let mut out = Vec::new();
        let error = RequestHead { encrypted: false, method: "GET", uri: &uri, headers: &many }
            .encode_compact_header_into(&mut out, 2, true, 0)
            .unwrap_err();
        assert_eq!(error.to_string(), "HTTP header count limit");
        // The URL is checked first, as the JSON framing does.
        many.insert("host", "h".repeat(MAX_METADATA).parse().unwrap());
        let error = RequestHead { encrypted: false, method: "GET", uri: &uri, headers: &many }
            .encode_compact_header_into(&mut out, 2, true, 0)
            .unwrap_err();
        assert_eq!(error.to_string(), "HTTP metadata limit");
    }

    #[test]
    fn complete_response_fast_decoding_agrees_with_general_decoding() {
        let decode = |meta: serde_json::Value, id: u32, status: u32| {
            let mut frame = Vec::new();
            Packet::new(1, 4, status, meta, b"hi".to_vec())
                .encode_compact_into(&mut frame)
                .unwrap();
            complete_response(&frame, id, false).map(|head| {
                let ResponseBody::Inline(at, length) = head.body else { panic!() };
                assert_eq!(&frame[at..at + length], b"hi");
                (head.status, head.headers)
            })
        };
        let (status, headers) = decode(
            serde_json::json!({"headers":[["content-type","text/plain"],["x-l","\u{e9}"],["Content-Length","9"],["set-cookie","a"],["set-cookie","b"]],"complete":true}),
            4,
            201,
        )
        .unwrap();
        assert_eq!(status, 201);
        assert_eq!(headers.len(), 4);
        assert_eq!(headers["x-l"].as_bytes(), b"\xe9");
        assert_eq!(headers.get_all("set-cookie").iter().count(), 2);
        assert!(!headers.contains_key("content-length"));
        for (meta, id, status) in [
            (serde_json::json!({"headers":[],"complete":false}), 4, 200),
            (serde_json::json!({"headers":[],"complete":true}), 5, 200),
            (serde_json::json!({"headers":[],"complete":true}), 4, 600),
            (serde_json::json!({"headers":[["bad name","x"]],"complete":true}), 4, 200),
            (serde_json::json!({"headers":[["x","\u{100}"]],"complete":true}), 4, 200),
            (serde_json::json!({"headers":[["x","a\nb"]],"complete":true}), 4, 200),
            (serde_json::json!({"complete":true}), 4, 200),
        ] {
            assert!(decode(meta, id, status).is_none());
        }
        let mut frame = Vec::new();
        let packet = Packet::new(1, 4, 200, serde_json::json!({"headers":[],"complete":true}), vec![]);
        packet.encode_compact_into(&mut frame).unwrap();
        let mut two = frame.clone();
        two.extend_from_slice(&frame);
        assert!(complete_response(&two, 4, false).is_none());
        assert!(complete_response(&frame[..frame.len() - 1], 4, false).is_none());
    }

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
