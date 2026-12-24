//! HTTP/1 switches protocols only after the guest sends a valid 101 response.
//! Hyper keeps any bytes read past the header terminator in the upgraded I/O.
//! Poll it on the existing Store driver, with one read credit and at most one
//! guest write outstanding. Closing the Store closes all of its upgraded peers.
use super::*;
use bytes::Buf;
use hyper::{
    HeaderMap, Version,
    header::{CONNECTION, CONTENT_LENGTH, TRANSFER_ENCODING, UPGRADE},
    upgrade::{OnUpgrade, Upgraded},
};
use std::{
    mem::MaybeUninit,
    pin::Pin,
    task::{Context, Poll, ready},
};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

enum Socket {
    Switching(OnUpgrade),
    Open(TokioIo<Upgraded>),
}

pub(super) struct State {
    socket: Socket,
    timeout: Duration,
    stalled: Option<Pin<Box<Sleep>>>,
    read: bool,
    eof: bool,
    write: Option<Bytes>,
    ending: bool,
}

fn switching(headers: &HeaderMap) -> bool {
    headers.get(UPGRADE).is_some_and(|h| !h.is_empty())
        && headers.get_all(CONNECTION).iter().any(|h| {
            h.as_bytes()
                .split(|b| *b == b',')
                .any(|token| token.trim_ascii().eq_ignore_ascii_case(b"upgrade"))
        })
}

pub(super) fn prepare(req: &mut Request<Incoming>) -> Option<Box<State>> {
    if req.version() != Version::HTTP_11
        || !switching(req.headers())
        || !hyper::body::Body::is_end_stream(req.body())
    {
        return None;
    }
    let on_upgrade = req.extensions_mut().remove::<OnUpgrade>()?;
    Some(Box::new(State {
        socket: Socket::Switching(on_upgrade),
        timeout: TIMEOUT,
        stalled: None,
        read: false,
        eof: false,
        write: None,
        ending: false,
    }))
}

/// The guest parses the header block written by the upgrade listener. Hyper
/// serializes only validated HTTP headers. Raw bytes follow the handshake.
fn response(meta: &[u8]) -> Option<(u32, Reply)> {
    let (rid, status, headers): (u32, u16, Vec<(String, String)>) =
        serde_json::from_slice(meta).ok()?;
    if status != 101 {
        return None;
    }
    let mut reply = Response::builder().status(status);
    for (key, value) in headers {
        reply = reply.header(key, value);
    }
    let headers = reply.headers_ref()?;
    if !switching(headers)
        || headers.contains_key(CONTENT_LENGTH)
        || headers.contains_key(TRANSFER_ENCODING)
    {
        return None;
    }
    Some((rid, reply.body(ReplyBody::empty()).ok()?))
}

pub(super) fn control<T: Host>(
    caller: &mut Caller<'_, T>,
    op: i32,
    meta: &[u8],
    data: Option<Rooted<AnyRef>>,
    off: i32,
    len: i32,
) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
    let (rid, handshake) = if op == 40 {
        let Some((rid, reply)) = response(meta) else {
            return fail_i31(caller, "EINVAL", "Invalid HTTP upgrade handshake");
        };
        (rid, Some(reply))
    } else {
        let Ok(rid) = serde_json::from_slice::<u32>(meta) else {
            return fail_i31(caller, "EINVAL", "Invalid upgraded socket");
        };
        (rid, None)
    };
    let bytes = if op == 41 {
        if len < 0 || len as usize > MAX_DELIVER_CHUNK {
            return fail_i31(caller, "EINVAL", "HTTP upgrade write exceeds chunk limit");
        }
        Some(Bytes::from(read_guest_bytes(
            caller,
            data,
            off,
            len,
            MAX_DELIVER_CHUNK,
        )?))
    } else {
        None
    };
    let io = &mut caller.data_mut().offscript_mut().node_state_mut().io;
    let Some(servers) = io.listeners.as_mut() else {
        return fail_i31(caller, "EACCES", "HTTP listener unavailable");
    };
    let Some(request) = servers.pending.get_mut(&rid) else {
        return fail_i31(caller, "EPIPE", "Upgraded socket is closed");
    };
    let Some(state) = request.upgrade.as_deref_mut() else {
        return fail_i31(caller, "EINVAL", "Expected an HTTP upgrade request");
    };
    if let Some(reply) = handshake {
        if !matches!(request.reply, Output::Head(_)) {
            return fail_i31(caller, "EINVAL", "Already sent HTTP headers");
        }
        let Output::Head(tx) = std::mem::replace(&mut request.reply, Output::Upgraded) else {
            unreachable!()
        };
        servers.upgraded += 1;
        state.timeout = request.timeout;
        if tx.send(reply).is_ok() {
            return Ok(None);
        }
        // The client disconnected before the response reached Hyper.
    } else if op != 44 {
        if !matches!(request.reply, Output::Upgraded) {
            return fail_i31(caller, "EINVAL", "Expected an HTTP upgrade handshake");
        }
        match op {
            41 if !state.ending && state.write.is_none() => state.write = bytes,
            42 if !state.eof => state.read = true,
            43 => state.ending = true,
            _ => return fail_i31(caller, "EPIPE", "Upgraded socket is not ready"),
        }
        return Ok(None);
    }
    let request = servers.retire(rid).unwrap();
    if let Output::Head(tx) = request.reply {
        let _ = tx.send(error(400));
    }
    if servers.can_release(request.listener) {
        io.sockets.remove(&request.listener);
    }
    if op == 44 {
        Ok(None)
    } else {
        fail_i31(caller, "EPIPE", "Upgrade handshake canceled")
    }
}

pub(super) struct Event {
    pub(super) meta: &'static [u8],
    pub(super) body: Bytes,
    pub(super) retire: bool,
}

impl Event {
    fn notify(meta: &'static [u8]) -> Poll<Self> {
        Poll::Ready(Self {
            meta,
            body: Bytes::new(),
            retire: false,
        })
    }
    fn close() -> Poll<Self> {
        Poll::Ready(Self {
            meta: br#""upgrade-close""#,
            body: Bytes::new(),
            retire: true,
        })
    }
}

pub(super) fn poll(cx: &mut Context<'_>, state: &mut State) -> Poll<Event> {
    let event = progress(cx, state);
    if matches!(&event, Poll::Ready(ev) if ev.retire) {
        return event;
    }
    // Only create a deadline for a blocked handshake, write or shutdown.
    // Idle WebSockets can wait for inbound traffic indefinitely.
    if matches!(state.socket, Socket::Switching(_)) || state.write.is_some() || state.ending {
        let timer = state
            .stalled
            .get_or_insert_with(|| Box::pin(tokio::time::sleep(state.timeout)));
        if timer.as_mut().poll(cx).is_ready() {
            return Event::close();
        }
    } else {
        state.stalled = None;
    }
    event
}

fn progress(cx: &mut Context<'_>, state: &mut State) -> Poll<Event> {
    if let Socket::Switching(upgrade) = &mut state.socket {
        let Ok(io) = ready!(Pin::new(upgrade).poll(cx)) else {
            return Event::close();
        };
        state.socket = Socket::Open(TokioIo::new(io));
        state.stalled = None;
    }
    let Socket::Open(io) = &mut state.socket else {
        unreachable!()
    };
    let mut io = Pin::new(io);
    // A blocked writer cannot prevent reads, or both peers could deadlock.
    if let Some(bytes) = &mut state.write {
        while !bytes.is_empty() {
            match io.as_mut().poll_write(cx, bytes) {
                Poll::Ready(Err(_)) | Poll::Ready(Ok(0)) => return Event::close(),
                Poll::Ready(Ok(n)) => {
                    state.stalled = None;
                    bytes.advance(n);
                }
                Poll::Pending => break,
            }
        }
        if bytes.is_empty() {
            match io.as_mut().poll_flush(cx) {
                Poll::Ready(Ok(())) => {
                    state.write = None;
                    return Event::notify(br#""upgrade-drain""#);
                }
                Poll::Ready(Err(_)) => return Event::close(),
                Poll::Pending => {}
            }
        }
    } else if state.ending {
        let _ = ready!(io.poll_shutdown(cx));
        return Event::close();
    }
    if state.read && !state.eof {
        // The scratch space is shared on the driver's stack. An idle socket
        // retains no inbound buffer and a pending read allocates nothing.
        let mut scratch = [MaybeUninit::uninit(); MAX_DELIVER_CHUNK];
        let mut buf = ReadBuf::uninit(&mut scratch);
        if ready!(io.poll_read(cx, &mut buf)).is_err() {
            return Event::close();
        }
        state.read = false;
        if buf.filled().is_empty() {
            state.eof = true;
            return Event::notify(br#""upgrade-end""#);
        }
        return Poll::Ready(Event {
            meta: br#""upgrade-data""#,
            body: Bytes::copy_from_slice(buf.filled()),
            retire: false,
        });
    }
    Poll::Pending
}
