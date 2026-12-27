#!/usr/bin/env python3
"""The only door between an agent under test and a model.

    gateway.py serve <socket> <ledger.jsonl> --endpoint <url> --key-file <json> --key-name <name> [--limit 2.0]

The agent runs without network and without key: inside its namespace it speaks to
`http://127.0.0.1:4000/<tag>/v1`, which a relay carries to this unix socket. The gateway adds
the key, forwards, writes tokens and cost under `<tag>` in the ledger, and refuses everything
once the ledger passes the limit. `ask()` is the same door for the scripts of this directory.
"""
import argparse
import gzip
import http.client
import json
import os
import socket
import socketserver
import ssl
import threading
import time
import urllib.parse
import urllib.request
from http.server import BaseHTTPRequestHandler
from pathlib import Path

LOCK = threading.Lock()


class Ledger:
    def __init__(self, path, limit):
        self.path, self.limit = Path(path), limit
        self.spent = 0.0
        if self.path.exists():
            self.spent = sum(json.loads(x)["usd"] for x in self.path.read_text().splitlines() if x)

    def add(self, tag, model, usage, price, seconds, status):
        read = (usage.get("prompt_tokens_details") or {}).get("cached_tokens") or 0
        sent, got = usage.get("prompt_tokens") or 0, usage.get("completion_tokens") or 0
        usd = ((sent - read) * price["input_per_m"] + read * price["cached_input_per_m"] + got * price["output_per_m"]) / 1e6
        row = dict(at=round(time.time(), 1), tag=tag, model=model, input=sent, cached=read, output=got,
                   usd=round(usd, 8), seconds=round(seconds, 2), status=status)
        with LOCK:
            self.spent += usd
            with self.path.open("a") as f:
                f.write(json.dumps(row) + "\n")


def handler(args, ledger, key, prices):
    url = urllib.parse.urlsplit(args.endpoint)

    class Door(BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def log_message(self, *a):
            pass

        def address_string(self):
            return "agent"

        def refuse(self, code, text):
            body = json.dumps({"error": {"message": text, "type": "gateway"}}).encode()
            self.send_response(code)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def do_POST(self):
            _, tag, rest = self.path.split("/", 2)
            raw = self.rfile.read(int(self.headers["Content-Length"]))
            if not rest.endswith("chat/completions"):
                return self.refuse(404, "only chat completions")
            ask = json.loads(raw)
            model = ask.get("model", "").split("/")[-1]
            if model not in prices:
                return self.refuse(400, "model not allowed")
            if ledger.spent >= ledger.limit:
                return self.refuse(402, "budget spent")
            ask["model"] = model
            if ask.get("stream"):
                ask["stream_options"] = {"include_usage": True}
            if args.keep:
                # The last request of a trial holds the whole conversation, as the model saw it.
                with gzip.open(Path(args.keep) / f"{tag}.json.gz", "wt") as f:
                    json.dump({"messages": ask["messages"], "tools": [t["function"]["name"] for t in ask.get("tools") or []]}, f)
            began, usage = time.time(), {}
            link = http.client.HTTPSConnection(url.netloc, timeout=300, context=ssl.create_default_context())
            try:
                link.request("POST", url.path.rstrip("/") + "/chat/completions", json.dumps(ask),
                             {"Authorization": "Bearer " + key, "Content-Type": "application/json", "User-Agent": "generic"})
                r = link.getresponse()
                self.send_response(r.status)
                self.send_header("Content-Type", r.getheader("Content-Type") or "application/json")
                self.send_header("Transfer-Encoding", "chunked")
                self.end_headers()
                if ask.get("stream") and r.status == 200:
                    for line in r:
                        self.wfile.write(b"%x\r\n%s\r\n" % (len(line), line))
                        self.wfile.flush()
                        if line.startswith(b"data: {") and b'"usage"' in line:
                            usage = json.loads(line[6:]).get("usage") or usage
                else:
                    body = r.read()
                    self.wfile.write(b"%x\r\n%s\r\n" % (len(body), body))
                    if r.status == 200:
                        usage = json.loads(body).get("usage") or {}
                self.wfile.write(b"0\r\n\r\n")
                ledger.add(tag, model, usage, prices[model], time.time() - began, r.status)
            except (OSError, http.client.HTTPException) as e:
                self.close_connection = True
                ledger.add(tag, model, usage, prices[model], time.time() - began, type(e).__name__)
            finally:
                link.close()

    return Door


class Unix(socketserver.ThreadingMixIn, socketserver.UnixStreamServer):
    daemon_threads = True
    request_queue_size = 32

    def get_request(self):
        s, _ = super().get_request()
        return s, ("agent", 0)


def ask(sock, tag, model, messages, **more):
    """One answer, through the gateway: its text."""
    body = json.dumps({"model": model, "messages": messages, **more})
    for wait in (2, 8, 30, 0):
        link = http.client.HTTPConnection("gateway", timeout=300)
        link.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        link.sock.settimeout(300)
        try:
            link.sock.connect(str(sock))
            link.request("POST", f"/{tag}/v1/chat/completions", body, {"Content-Type": "application/json"})
            r = link.getresponse()
            data = json.loads(r.read())
            if r.status == 200:
                return data["choices"][0]["message"].get("content") or ""
            error = f"{r.status} {str(data)[:200]}"
            if r.status in (400, 402):
                break
        except (OSError, ValueError, KeyError, http.client.HTTPException) as e:
            error = repr(e)
        finally:
            link.close()
        time.sleep(wait)
    raise RuntimeError(error)


def main():
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("what", choices=["serve"])
    p.add_argument("socket")
    p.add_argument("ledger")
    p.add_argument("--endpoint", required=True)
    p.add_argument("--key-file", required=True)
    p.add_argument("--key-name", required=True)
    p.add_argument("--models", nargs="+", required=True)
    p.add_argument("--limit", type=float, default=2.0)
    p.add_argument("--keep", help="directory for the last request of each tag")
    args = p.parse_args()
    key = json.loads(Path(args.key_file).read_text())[args.key_name]["key"]
    link = urllib.request.Request(args.endpoint + "/models", headers={"Authorization": "Bearer " + key, "User-Agent": "generic"})
    prices = {m["id"]: m["pricing"] for m in json.load(urllib.request.urlopen(link, timeout=60))["data"] if m["id"] in args.models}
    if os.path.exists(args.socket):
        os.unlink(args.socket)
    server = Unix(args.socket, handler(args, Ledger(args.ledger, args.limit), key, prices))
    os.chmod(args.socket, 0o600)
    print("ready", prices, flush=True)
    server.serve_forever()


if __name__ == "__main__":
    main()
