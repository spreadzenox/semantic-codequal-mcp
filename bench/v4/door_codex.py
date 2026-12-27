#!/usr/bin/env python3
"""The only way out of the sandbox for Codex itself: door_codex.py <unix socket> <log>

A proxy that opens tunnels to the model's own hosts and to nothing else. It carries TLS that it cannot
read, so it never sees the login; it writes down every host asked for, opened or refused.
"""
import os
import socket
import socketserver
import sys
import threading
import time

ALLOWED = {"chatgpt.com:443", "auth.openai.com:443"}


def pump(a, b):
    try:
        while data := a.recv(65536):
            b.sendall(data)
    except OSError:
        pass
    for s in (a, b):
        try:
            s.shutdown(socket.SHUT_RDWR)
        except OSError:
            pass


class Door(socketserver.BaseRequestHandler):
    def handle(self):
        head = b""
        while b"\r\n\r\n" not in head and len(head) < 65536:
            data = self.request.recv(4096)
            if not data:
                return
            head += data
        words = head.split(b"\r\n", 1)[0].decode(errors="replace").split()
        method, target = (words + ["", ""])[:2]
        good = method == "CONNECT" and target in ALLOWED
        with open(sys.argv[2], "a") as f:
            f.write(f"{int(time.time())} {'open' if good else 'refused'} {method} {target.split('?')[0]}\n")
        if not good:
            self.request.sendall(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n")
            return
        host, port = target.split(":")
        with socket.create_connection((host, int(port)), 30) as far:
            far.settimeout(None)
            self.request.sendall(b"HTTP/1.1 200 OK\r\n\r\n")
            rest = head.split(b"\r\n\r\n", 1)[1]
            if rest:
                far.sendall(rest)
            threading.Thread(target=pump, args=(far, self.request), daemon=True).start()
            pump(self.request, far)


class Server(socketserver.ThreadingUnixStreamServer):
    daemon_threads = True


if __name__ == "__main__":
    if os.path.exists(sys.argv[1]):
        os.unlink(sys.argv[1])
    with Server(sys.argv[1], Door) as server:
        os.chmod(sys.argv[1], 0o600)
        server.serve_forever()
