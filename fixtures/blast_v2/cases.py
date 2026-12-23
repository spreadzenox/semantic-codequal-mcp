"""Generate byte-labelled intra-function clones. No external data or models."""
import json
from pathlib import Path

cases = []
base = """a = x * 17 + 3
b = (a - 8) * (a + 9)
c = (b ^ 37) + a
d = (c * 21 - b) % 97
e = d * c + 12
f = (e - d) * b
g = (f + 6) ^ d
h = g * 8 + e"""
renamed = base.translate(str.maketrans("abcdefghx", "ijklmnopy"))


def block(s):
    return "    " + s.replace("\n", "\n    ")


def case(name, left, right, positive=True, prelude=""):
    prefix = prelude + "def calcul_été(x, y, self):\n"
    sep = "\n    if x is None:\n        raise ValueError('été')\n    audit(x, y)\n"
    a, b = block(left), block(right)
    source = prefix + a + sep + b + "\n    return x, y\n"
    ranges = [[len(start.encode()) + 4, len((start + text).encode())]
              for start, text in [(prefix, a), (prefix + a + sep, b)]]
    cases.append(dict(name=name, source=source, gold=ranges if positive else None))


case("T1", base, base)
case("T2", base, renamed)
for count in (1, 2, 4, 5, 8):
    for pos in (2, 4, 6):
        lines = renamed.splitlines()
        lines[pos:pos] = [f"trace_{i} = y + {i}" for i in range(count)]
        case(f"T3-{count}-{pos}", base, "\n".join(lines))
case("T4-int", base, renamed.replace("y * 17", "((y << 4) + y)").replace("o * 8", "(o << 3)"))
case("inline", base, renamed.replace("y * 17 + 3", "mix(y)"),
     prelude="def mix(z):\n    return z * 17 + 3\n\n")
case("OO", "\n".join(f"self.attr{i} = x" for i in range(10)),
     "\n".join(f"self.attr{i} = y" for i in range(10)), False)
case("external", "\n".join(f"x = read_{i}(x)" for i in range(10)),
     "\n".join(f"y = delete_{i}(y)" for i in range(10)), False)
case("constants", base, "".join("0" if c.isdigit() else c for c in renamed), False)
case("opposite", base, renamed.replace("+", "-").replace("*", "//"), False)
Path(__file__).with_name("cases.json").write_text(json.dumps(cases, indent=2)+"\n")
