#!/usr/bin/env python3
"""relay-link.py <listen port> <relay port> <delay ms> <jitter ms> <stall %> <stall ms> [<long %> <long ms>]

A TCP pass-through in front of the local relay that makes each connection to it behave like a
link to a far relay. The kernel here has no netem, so this models it in user space. TLS passes
through untouched.

Each chunk read in either direction is held for `delay` plus a uniform jitter of +-`jitter` ms,
and never released before the chunk ahead of it, as TCP delivers in order. With probability
`stall` percent a chunk is held `stall ms` instead: a lost segment that TCP sends again, which
holds everything behind it (head-of-line blocking). `long` adds rarer, longer holds, as a
retransmission timeout does. Prints a line of counts on SIGINT.
"""
import asyncio
import random
import signal
import sys
import time

args = sys.argv[1:]
LISTEN, RELAY = int(args[0]), int(args[1])
DELAY, JITTER = float(args[2]) / 1e3, float(args[3]) / 1e3
STALL_P, STALL = float(args[4]) / 100, float(args[5]) / 1e3
LONG_P, LONG = (float(args[6]) / 100, float(args[7]) / 1e3) if len(args) > 7 else (0.0, 0.0)
counts = {"chunks": 0, "stalls": 0, "long": 0, "conns": 0}


def hold():
    r = random.random()
    if r < LONG_P:
        counts["long"] += 1
        return LONG
    if r < LONG_P + STALL_P:
        counts["stalls"] += 1
        return STALL
    return max(0.0, DELAY + random.uniform(-JITTER, JITTER))


async def pipe(reader, writer):
    queue = asyncio.Queue()

    async def release():
        while True:
            at, data = await queue.get()
            if data is None:
                break
            wait = at - time.monotonic()
            if wait > 0:
                await asyncio.sleep(wait)
            writer.write(data)
            await writer.drain()
        writer.close()

    task = asyncio.create_task(release())
    last = 0.0
    try:
        while data := await reader.read(65536):
            counts["chunks"] += 1
            last = max(last, time.monotonic() + hold())
            queue.put_nowait((last, data))
    except ConnectionError:
        pass
    queue.put_nowait((0.0, None))
    await task


async def handle(client_r, client_w):
    counts["conns"] += 1
    try:
        relay_r, relay_w = await asyncio.open_connection("127.0.0.1", RELAY)
    except OSError:
        client_w.close()
        return
    await asyncio.gather(pipe(client_r, relay_w), pipe(relay_r, client_w), return_exceptions=True)


async def main():
    server = await asyncio.start_server(handle, "127.0.0.1", LISTEN)
    stop = asyncio.Event()
    asyncio.get_running_loop().add_signal_handler(signal.SIGINT, stop.set)
    asyncio.get_running_loop().add_signal_handler(signal.SIGTERM, stop.set)
    async with server:
        await stop.wait()
    print(counts, flush=True)


asyncio.run(main())
