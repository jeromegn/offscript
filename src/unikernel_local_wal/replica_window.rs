//! Short-lived read-ahead for private gateway requests. SlateDB's mmap
//! cache still owns decoded block hits. This cache amortizes the first
//! network read of adjacent blocks within one immutable file.
use super::{gateway::Object, *};
use std::{
    collections::VecDeque,
    io::Write,
    os::unix::fs::{FileExt, OpenOptionsExt},
    sync::Mutex,
};
use tokio::{io::AsyncReadExt, sync::OnceCell, time::timeout};

const WINDOWS: usize = 16;
const STRIDE: u64 = 128 << 10;
// A serialized 4 KiB page includes framing. Overlap just enough to serve
// a small request straddling a stride boundary in a single round trip.
pub(super) const SMALL: u64 = 8 << 10;

#[derive(Default, Debug)]
pub(super) struct Windows(Mutex<VecDeque<Arc<Window>>>);

#[derive(Debug)]
struct Window {
    origin: u128,
    name: String,
    size: u64,
    start: u64,
    data: OnceCell<Backing>,
}

#[derive(Debug)]
enum Backing {
    Disk(File),
    Memory(Vec<u8>),
}

impl Windows {
    fn slot(&self, obj: &Object, start: u64) -> Arc<Window> {
        let mut lru = self.0.lock().unwrap();
        let slot = if let Some(pos) = lru.iter().position(|w| {
            w.origin == obj.id && w.start == start && w.name == obj.name && w.size == obj.size
        }) {
            lru.remove(pos).unwrap()
        } else {
            if lru.len() == WINDOWS {
                lru.pop_front();
            }
            Arc::new(Window {
                origin: obj.id,
                name: obj.name.clone(),
                size: obj.size,
                start,
                data: OnceCell::new(),
            })
        };
        lru.push_back(slot.clone());
        slot
    }

    pub async fn read(
        &self,
        root: &Path,
        obj: &Object,
        offset: u64,
        len: usize,
    ) -> io::Result<Bytes> {
        let start = offset / STRIDE * STRIDE;
        let end = start.saturating_add(STRIDE + SMALL).min(obj.size);
        let slot = self.slot(obj, start);
        slot.data
            .get_or_try_init(|| async {
                let mut stream = obj.open(start, end).await?;
                let mut data = vec![0; (end - start) as usize];
                timeout(Duration::from_secs(10), stream.read_exact(&mut data)).await??;
                let dir = root.to_owned();
                tokio::task::spawn_blocking(move || {
                    // Anonymous scratch files leave no stale entries on a
                    // crash. Keep the bounded window in RAM if this filesystem
                    // lacks O_TMPFILE or cannot accept a cache write.
                    if let Ok(mut f) = File::options()
                        .read(true)
                        .write(true)
                        .mode(0o600)
                        .custom_flags(libc::O_TMPFILE | libc::O_EXCL)
                        .open(dir)
                        && f.write_all(&data).is_ok()
                    {
                        return Backing::Disk(f);
                    }
                    Backing::Memory(data)
                })
                .await
                .map_err(io::Error::other)
            })
            .await?;
        // Return only the requested block. A tiny cached value must
        // never retain a backing window or keep an evicted file open.
        tokio::task::spawn_blocking(move || {
            let at = offset - start;
            match slot.data.get().unwrap() {
                Backing::Disk(file) => {
                    let mut buf = vec![0; len];
                    file.read_exact_at(&mut buf, at)?;
                    Ok(Bytes::from(buf))
                }
                Backing::Memory(data) => Ok(Bytes::copy_from_slice(&data[at as usize..][..len])),
            }
        })
        .await?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::unikernel_local_wal::tests::Scratch;
    use tokio::{io::AsyncWriteExt, net::UnixListener};

    #[tokio::test]
    async fn truncated_reply_cannot_publish_a_window_or_mask_another_origin() -> Result<()> {
        let root = Scratch::new();
        let mut obj = Object {
            socket: root.path().join("read"),
            name: "01M9P960GJ1JNG5J5AQQWG0000.sst".into(),
            size: 2 * SMALL,
            id: 1,
        };
        let listener = UnixListener::bind(&obj.socket)?;
        let server = tokio::spawn(async move {
            for (count, value) in [(128, 9), (2 * SMALL, 42), (2 * SMALL, 71)] {
                let (mut io, _) = listener.accept().await?;
                // OVG1 header, immutable file identity and two offsets.
                io.read_exact(&mut [0; 21 + 38 + 16]).await?;
                io.write_u8(1).await?;
                io.write_all(&vec![value; count as usize]).await?;
            }
            Ok::<_, io::Error>(())
        });
        let windows = Windows::default();
        // Even a request wholly inside the received prefix must fail.
        let error = windows.read(root.path(), &obj, 0, 16).await.unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof);
        assert_eq!(
            &windows.read(root.path(), &obj, 0, 16).await?[..],
            &[42; 16]
        );
        obj.id = 2;
        assert_eq!(
            &windows.read(root.path(), &obj, 0, 16).await?[..],
            &[71; 16]
        );
        server.await??;
        for n in 0..2 * WINDOWS {
            windows.slot(&obj, n as u64 * STRIDE);
        }
        assert_eq!(windows.0.lock().unwrap().len(), WINDOWS);
        Ok(())
    }
}
