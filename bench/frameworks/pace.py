"""Fixed-rate latency probe for the Next and Nuxt benchmark fixtures.

Usage: pace.py PORT PATH DURATION_SECONDS RPS

Offers int(RPS * DURATION_SECONDS) equally spaced GETs to 127.0.0.1:PORT over 16
HTTP/1.1 keepalive connections, one outstanding request per connection. The
schedule is fixed up front: a slow server delays requests, but none is dropped
or rescheduled. For each request:

  latency_ms  scheduled time -> complete response (includes any backlog)
  wire_ms     just before send -> complete response
  wait_ms     scheduled time -> just before send

Prints one JSON object. Any failure prints one line to stderr and exits 1, with
no partial statistics; invalid arguments exit 2.

The client spins while it waits for the next scheduled send, so give it its own CPU.
"""
import collections
import json
import math
import re
import select
import socket
import sys
from time import perf_counter_ns

CONNECTIONS = 16
CONNECT_TIMEOUT_S = 10
START_DELAY_NS = 5_000_000
GRACE_S = 30  # How long past DURATION_SECONDS a backlog may take to drain.
HTML_PATH = "/?name=Robin"
JSON_PATH = "/api/greet?name=Robin"
HTML_MARKER = b"<h1>Hello Robin</h1>"
JSON_BODY = b'{"name":"Robin"}'


class ProbeError(Exception):
    """The run is invalid and must not produce statistics."""


def parse_response(buf):
    """Return the body of one complete 200 response, or None if more bytes are needed."""
    head_end = buf.find(b"\r\n\r\n")
    if head_end < 0:
        return None
    status, *lines = bytes(buf[:head_end]).split(b"\r\n")
    if not status.startswith(b"HTTP/1.1 200 "):
        raise ProbeError(f"unexpected status line {status[:100]!r}")
    headers = {}
    for line in lines:
        name, colon, value = line.partition(b":")
        name = name.lower()
        if not colon:
            raise ProbeError(f"malformed header {line[:100]!r}")
        if name in headers and name in (b"content-length", b"transfer-encoding"):
            raise ProbeError(f"repeated framing header {name!r}")
        headers[name] = value.strip()
    if headers.get(b"connection", b"").lower() == b"close":
        raise ProbeError("server refused keepalive")

    length = headers.get(b"content-length")
    encoding = headers.get(b"transfer-encoding")
    start = head_end + 4
    if encoding is not None:
        if length is not None or encoding.lower() != b"chunked":
            raise ProbeError(f"unsupported framing: {encoding[:50]!r}, length {length!r}")
        return parse_chunks(buf, start)
    if length is None or not re.fullmatch(rb"[0-9]+", length):
        raise ProbeError(f"missing or invalid content-length {length!r}")
    end = start + int(length)
    if len(buf) < end:
        return None
    if len(buf) > end:
        raise ProbeError("unexpected bytes after response")
    return bytes(buf[start:end])


def parse_chunks(buf, pos):
    """Decode a chunked body at pos, or return None if incomplete. Rejects trailers."""
    chunks = []
    while True:
        line_end = buf.find(b"\r\n", pos)
        if line_end < 0:
            return None
        size_text = bytes(buf[pos:line_end]).split(b";")[0].strip()
        if not re.fullmatch(rb"[0-9a-fA-F]+", size_text):
            raise ProbeError(f"invalid chunk size {size_text[:50]!r}")
        size = int(size_text, 16)
        pos = line_end + 2
        end = pos + size
        if len(buf) < end + 2:
            return None
        if buf[end:end + 2] != b"\r\n":
            raise ProbeError("chunk not terminated by CRLF, or trailers present")
        if size == 0:
            if len(buf) != end + 2:
                raise ProbeError("unexpected bytes after response")
            return b"".join(chunks)
        chunks.append(bytes(buf[pos:end]))
        pos = end + 2


def check_body(path, body):
    if path == JSON_PATH:
        valid = body == JSON_BODY
    else:
        # Renderers may split text with comments; strip them only when needed.
        valid = HTML_MARKER in body or HTML_MARKER in re.sub(
            rb"<!--.*?-->", b"", body, flags=re.S)
    if not valid:
        raise ProbeError(f"unexpected body for {path}: {body[:100]!r}")


def summarize(samples_ns):
    """Percentiles in milliseconds, by index int((n - 1) * q)."""
    ordered = sorted(samples_ns)
    last = len(ordered) - 1
    return {name: ordered[int(last * q)] / 1e6
            for name, q in (("p50", .5), ("p95", .95), ("p99", .99), ("max", 1))}


def measure(sockets, port, path, duration, rps):
    count = int(rps * duration)
    message = (f"GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n"
               "Connection: keep-alive\r\n\r\n").encode()
    by_fd = {sock.fileno(): sock for sock in sockets}
    idle = collections.deque(sockets)
    active = {}  # fd -> (scheduled, sent_at, response buffer)
    latency, wire, wait = [], [], []
    sent = 0
    with select.epoll() as poll:
        start = perf_counter_ns() + START_DELAY_NS
        scheduled = start
        deadline = start + int((duration + GRACE_S) * 1e9)
        while len(latency) < count:
            now = perf_counter_ns()
            if now >= deadline:
                raise ProbeError(f"timed out: {len(latency)} of {count} requests completed")

            # Send everything that is due before reading responses.
            if sent < count and idle and now >= scheduled:
                sock = idle.popleft()
                if sock.send(message) != len(message):
                    raise ProbeError("partial request send")
                active[sock.fileno()] = (scheduled, now, bytearray())
                poll.register(sock, select.EPOLLIN)
                sent += 1
                # From start, not the previous send, so delays never shift the schedule.
                scheduled = start + sent * 1_000_000_000 // rps
                continue
            if not active:
                continue

            # Block only when no send can become due before a response arrives.
            for fd, _ in poll.poll(0 if sent < count and idle else 2):
                sock = by_fd[fd]
                data = sock.recv(262144)
                received = perf_counter_ns()
                if not data:
                    raise ProbeError("connection closed before the response completed")
                planned, sent_at, buf = active[fd]
                buf += data
                body = parse_response(buf)
                if body is None:
                    continue
                check_body(path, body)
                latency.append(received - planned)
                wire.append(received - sent_at)
                wait.append(sent_at - planned)
                del active[fd]
                poll.unregister(fd)
                idle.append(sock)
        end = perf_counter_ns()
    return {
        "requests": count,
        "requests_per_second": count * 1e9 / (end - start),
        "target": rps,
        "latency_ms": summarize(latency),
        "wire_ms": summarize(wire),
        "wait_ms": summarize(wait),
    }


def parse_args(args):
    if len(args) != 4:
        raise ValueError("expected 4 arguments")
    port, path, duration, rps = int(args[0]), args[1], float(args[2]), int(args[3])
    if not 1 <= port <= 65535:
        raise ValueError("PORT must be in 1..65535")
    if path not in (HTML_PATH, JSON_PATH):
        raise ValueError(f"PATH must be {HTML_PATH} or {JSON_PATH}")
    if not math.isfinite(duration) or duration <= 0 or rps <= 0:
        raise ValueError("DURATION_SECONDS and RPS must be positive and finite")
    if int(rps * duration) < 1:
        raise ValueError("DURATION_SECONDS * RPS must be at least 1")
    return port, path, duration, rps


def main():
    try:
        port, path, duration, rps = parse_args(sys.argv[1:])
    except ValueError as error:
        print(f"pace.py: {error}\nusage: pace.py PORT PATH DURATION_SECONDS RPS",
              file=sys.stderr)
        return 2
    sockets = []
    try:
        for _ in range(CONNECTIONS):
            sock = socket.create_connection(("127.0.0.1", port), timeout=CONNECT_TIMEOUT_S)
            sockets.append(sock)
            sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
            sock.setblocking(False)
        result = measure(sockets, port, path, duration, rps)
    except (ProbeError, OSError) as error:
        print(f"pace.py: {type(error).__name__}: {error}", file=sys.stderr)
        return 1
    finally:
        for sock in sockets:
            sock.close()
    print(json.dumps(result))
    return 0


if __name__ == "__main__":
    sys.exit(main())
