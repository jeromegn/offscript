use super::{protocol::Packet, session::SessionMetrics};
use anyhow::Result;
use bytes::Bytes;
use serde_json::json;
#[derive(Default)]
pub struct Native {
    pub metrics: SessionMetrics,
}
impl Native {
    pub fn dispatch(&mut self, p: &Packet) -> Result<Vec<Packet>> {
        let start = std::time::Instant::now();
        self.metrics.dispatches += 1;
        let mut result = vec![];
        if p.kind == 1 {
            let url = p.meta["url"].as_str().unwrap_or("");
            let path = url.split_once("://").map(|(_, p)| p).unwrap_or(url);
            let path = path.find('/').map(|i| &path[i..]).unwrap_or("/");
            let (status, content_type, body) = match path {
                "/" | "/fixed" => (
                    200,
                    "text/plain;charset=UTF-8",
                    Bytes::from_static(b"Hello, world!"),
                ),
                "/echo" => (200, "application/octet-stream", p.body.clone()),
                "/headers" => {
                    let value = p.meta["headers"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .find(|pair| pair[0] == "x-name")
                        .and_then(|pair| pair[1].as_str())
                        .unwrap_or("world");
                    (
                        200,
                        "text/plain;charset=UTF-8",
                        Bytes::from(format!("Hello, {value}!")),
                    )
                }
                "/json" => {
                    let v: serde_json::Value = serde_json::from_slice(&p.body)?;
                    (
                        200,
                        "application/json",
                        serde_json::to_vec(
                            &json!({"name":v["name"],"total":v["count"].as_i64().unwrap_or(0)+1}),
                        )?
                        .into(),
                    )
                }
                _ => (
                    404,
                    "text/plain;charset=UTF-8",
                    Bytes::from_static(b"Not found"),
                ),
            };
            result.push(Packet::from_bytes(
                1,
                p.id,
                status,
                json!({"complete":true,"headers":[["content-type",content_type]]}),
                body,
            ));
        }
        self.metrics.guest_nanoseconds += start.elapsed().as_nanos() as u64;
        Ok(result)
    }
}
