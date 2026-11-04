//! Perf's acknowledged FIFO protocol. Open outside the measured phase.
use std::io::{BufRead, Write};
pub struct Counters(Option<(std::fs::File, std::io::BufReader<std::fs::File>)>);
impl Counters {
    pub fn open() -> std::io::Result<Self> {
        let Some(ctl) = std::env::var_os("PROBE_PERF_CTL") else {
            return Ok(Self(None));
        };
        let ack = std::env::var_os("PROBE_PERF_ACK")
            .ok_or_else(|| std::io::Error::other("missing acknowledgement FIFO"))?;
        Ok(Self(Some((
            std::fs::OpenOptions::new().write(true).open(ctl)?,
            std::io::BufReader::new(std::fs::File::open(ack)?),
        ))))
    }
    pub fn set(&mut self, enabled: bool) -> std::io::Result<()> {
        if let Some((ctl, ack)) = &mut self.0 {
            ctl.write_all(if enabled { b"enable\n" } else { b"disable\n" })?;
            let mut message = String::new();
            ack.read_line(&mut message)?;
            if message.trim_matches(|c: char| c == '\0' || c.is_whitespace()) != "ack" {
                return Err(std::io::Error::other(format!(
                    "perf acknowledgement: {message:?}"
                )));
            }
        }
        Ok(())
    }
}
