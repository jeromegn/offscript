#!/usr/bin/env python3
"""Private test link for two local WAL gateways. See docs/unikernel-wal-peers.md."""

import argparse
import asyncio
import contextlib
import os
from pathlib import Path
import signal

# Variant indices in the v1 bincode control channel.
DECISIONS = {4: "prepared", 5: "fenced", 6: "active"}


async def frame(reader):
    prefix = await reader.readexactly(4)
    size = int.from_bytes(prefix, "big")
    if not 0 < size <= 5 << 20:
        raise ValueError("invalid move frame")
    return prefix + await reader.readexactly(size)


async def link(args, client, reply):
    upstream = None
    try:
        header = await client.readexactly(21)
        if header[:4] != b"OVG1":
            raise ValueError("unexpected gateway protocol")
        response, upstream = await asyncio.open_unix_connection(args.gateway)
        upstream.write(header)
        delay = args.rtt_ms / 2000
        op = header[20]
        if op in (1, 2):
            if op == 1:
                count = await client.readexactly(4)
                size = int.from_bytes(count, "big")
                if not 1 <= size <= (4 << 20) // 38:
                    raise ValueError("invalid file count")
                data = count + await client.readexactly(size * 38)
            else:
                data = await client.readexactly(54)
            await asyncio.sleep(delay)
            upstream.write(data)
            await upstream.drain()
            status = await response.readexactly(1)
            await asyncio.sleep(delay)
            reply.write(status)
            total = 0
            while buf := await response.read(256 << 10):
                total += len(buf)
                reply.write(buf)
                await reply.drain()
            if op == 2:
                print("get", total, status[0], int.from_bytes(data[38:46], "big"), flush=True)
            else:
                print("check", size, status[0], flush=True)
        elif op == 3:
            # Import and From are pipelined. To, Export, Prepared, Fenced
            # and Done then alternate direction. Delay each flight once.
            start = await frame(client)
            to_peer = True
            while True:
                reader, writer = (client, upstream) if to_peer else (response, reply)
                msg = await frame(reader)
                tag = msg[4]
                if args.cut_after and DECISIONS.get(tag) == args.cut_after:
                    print("disconnected", args.cut_after, flush=True)
                    args.cut_after = None
                    return
                await asyncio.sleep(delay)
                if start:
                    writer.write(start)
                    start = None
                writer.write(msg)
                await writer.drain()
                if tag in (6, 7):
                    return
                to_peer = not to_peer
        else:
            raise ValueError("unknown gateway operation")
    except (asyncio.IncompleteReadError, ConnectionError):
        pass
    finally:
        for stream in (reply, upstream):
            if stream:
                stream.close()
                with contextlib.suppress(ConnectionError):
                    await stream.wait_closed()


async def main(args):
    os.umask(0o077)
    stopped = asyncio.Event()
    for sig in (signal.SIGINT, signal.SIGTERM):
        asyncio.get_running_loop().add_signal_handler(sig, stopped.set)
    # Bind explicitly. Never unlink an existing operator-managed socket.
    import socket
    with socket.socket(socket.AF_UNIX) as sock:
        sock.bind(str(args.listen))
        try:
            async with await asyncio.start_unix_server(
                lambda r, w: link(args, r, w), sock=sock
            ):
                await stopped.wait()
        finally:
            args.listen.unlink(missing_ok=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--listen", required=True, type=Path)
    parser.add_argument("--gateway", required=True, type=Path)
    parser.add_argument("--rtt-ms", default=0, type=float)
    parser.add_argument("--cut-after", choices=DECISIONS.values())
    options = parser.parse_args()
    if not 0 <= options.rtt_ms <= 1000:
        parser.error("expected an RTT between 0 and 1000 ms")
    asyncio.run(main(options))
