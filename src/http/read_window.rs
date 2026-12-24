//! Bound individual socket reads without lowering HTTP's header-size limit.
//! Hyper's adaptive read strategy otherwise grows large buffers for streaming
//! uploads, even though the guest consumes at most one 64 KiB chunk at a time.
use std::{
    io,
    pin::Pin,
    task::{Context, Poll},
};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

pub(super) struct ReadWindow<T> {
    pub(super) stream: T,
    // A WebSocket upgrade transfers the IO object out of the HTTP connection.
    // Keep the admission slot until that socket actually closes.
    _slot: Option<tokio::sync::OwnedSemaphorePermit>,
}

impl<T> ReadWindow<T> {
    pub(super) fn new(stream: T, slot: Option<tokio::sync::OwnedSemaphorePermit>) -> Self {
        Self {
            stream,
            _slot: slot,
        }
    }
}
impl<T: AsyncRead + Unpin> AsyncRead for ReadWindow<T> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let mut window = buf.take(super::protocol::CHUNK_SIZE);
        let result = Pin::new(&mut self.stream).poll_read(cx, &mut window);
        let filled = window.filled().len();
        // SAFETY: `take` borrows the original buffer's unfilled prefix. The
        // inner AsyncRead initialized exactly these bytes before marking them filled.
        unsafe {
            buf.assume_init(filled);
        }
        buf.advance(filled);
        result
    }
}
impl<T: AsyncWrite + Unpin> AsyncWrite for ReadWindow<T> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write(cx, bytes)
    }
    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bytes: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write_vectored(cx, bytes)
    }
    fn is_write_vectored(&self) -> bool {
        self.stream.is_write_vectored()
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn reads_preserve_existing_data_and_complete_across_windows() {
        let input: Vec<_> = (0..200_000).map(|i| (i % 251) as u8).collect();
        let mut reader = ReadWindow::new(input.as_slice(), None);
        let mut storage = vec![0; input.len() + 7];
        let mut buf = ReadBuf::new(&mut storage);
        buf.put_slice(b"prefix:");
        while buf.filled().len() < input.len() + 7 {
            let before = buf.filled().len();
            std::future::poll_fn(|cx| Pin::new(&mut reader).poll_read(cx, &mut buf))
                .await
                .unwrap();
            assert!(buf.filled().len() - before <= super::super::protocol::CHUNK_SIZE);
        }
        assert_eq!(&buf.filled()[..7], b"prefix:");
        assert_eq!(&buf.filled()[7..], input);
        let mut tail = [0; 1];
        let mut tail = ReadBuf::new(&mut tail);
        std::future::poll_fn(|cx| Pin::new(&mut reader).poll_read(cx, &mut tail))
            .await
            .unwrap();
        assert!(tail.filled().is_empty());
    }
}
