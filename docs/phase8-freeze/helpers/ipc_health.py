#!/usr/bin/env python3
"""Collector health probe for the frozen Phase 8 independent retest. Not a product test."""
import json
import os
import socket
import struct
import sys

path = sys.argv[1] if len(sys.argv) > 1 else "/run/maraton-gui-collector/collector.sock"
print(f"EUID={os.geteuid()}", flush=True)


def recvn(sock, n):
    data = b""
    while len(data) < n:
        chunk = sock.recv(n - len(data))
        if not chunk:
            raise RuntimeError("eof")
        data += chunk
    return data


sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
sock.settimeout(5)
try:
    sock.connect(path)
    header = json.dumps({"op": "health"}).encode()
    frame = struct.pack(">I", len(header)) + header + struct.pack(">I", 0)
    try:
        sock.sendall(frame)
    except BrokenPipeError:
        pass
    hlen = struct.unpack(">I", recvn(sock, 4))[0]
    print(recvn(sock, hlen).decode(), flush=True)
except Exception as exc:
    print(f"ERR {type(exc).__name__}: {exc}", flush=True)
    raise SystemExit(1)
