"""ask.py <questions.json> <answers.json> <server command...>: put questions to an MCP server.

A question is [tool, arguments]; an answer is {"seconds": s, "result": ...}. The first
answer also says how long the server took to be ready.
"""

import json
import subprocess
import sys
import time

questions, answers, *command = sys.argv[1:]
start = time.monotonic()
server = subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8")
number = 0


def call(method, params):
    global number
    number += 1
    print(json.dumps(dict(jsonrpc="2.0", id=number, method=method, params=params)), file=server.stdin, flush=True)
    for line in server.stdout:
        message = json.loads(line)
        if message.get("id") == number and "method" not in message:
            return message.get("result") or message
    raise SystemExit("the server stopped")


call("initialize", dict(protocolVersion="2025-06-18", capabilities={}, clientInfo=dict(name="bench", version="1")))
print(json.dumps(dict(jsonrpc="2.0", method="notifications/initialized")), file=server.stdin, flush=True)
out, ready = [], time.monotonic() - start
for tool, arguments in json.load(open(questions)):
    start = time.monotonic()
    result = call("tools/call", dict(name=tool, arguments=arguments))
    out.append(dict(seconds=round(time.monotonic() - start, 4), result=result))
    json.dump(dict(ready=round(ready, 3), answers=out), open(answers, "w"))
server.stdin.close()
try:
    server.wait(20)
except subprocess.TimeoutExpired:
    server.kill()
