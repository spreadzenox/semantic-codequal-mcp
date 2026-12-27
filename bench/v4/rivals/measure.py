"""measure.py <report.json> <command...>: run a command and write its cost.

Every process of the command counts, a daemon it leaves behind included: this script adopts
the orphans and waits for them (Linux "child subreaper").
"""

import ctypes
import json
import os
import resource
import sys
import time

PR_SET_CHILD_SUBREAPER = 36

report, *command = sys.argv[1:]
ctypes.CDLL(None).prctl(PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0)
start = time.monotonic()
pid = os.fork()
if pid == 0:
    try:
        os.execvp(command[0], command)
    except OSError as error:
        print(error, file=sys.stderr)
        os._exit(127)
_, status = os.waitpid(pid, 0)
answered = time.monotonic() - start  # what the user waits for
try:
    while True:
        os.wait()
except ChildProcessError:
    pass
used = resource.getrusage(resource.RUSAGE_CHILDREN)
code = os.waitstatus_to_exitcode(status)
with open(report, "w") as out:
    json.dump(dict(code=code, wall=round(answered, 3), user=round(used.ru_utime, 3), system=round(used.ru_stime, 3), megabytes=used.ru_maxrss // 1024), out)
sys.exit(code)
