"""Markdown job summary of one `check_diff` answer."""

import json
import pathlib
import sys


def where(location):
    """`path:first-last`, with the lines counted in the checkout when the answer only gives bytes."""
    path = location.get("path", "?")
    first, last = location.get("start_line"), location.get("end_line")
    if not first and "start_byte" in location:
        try:
            data = pathlib.Path(path).read_bytes()
        except OSError:
            data = None
        if data is not None:
            first = data.count(b"\n", 0, location["start_byte"]) + 1
            last = data.count(b"\n", 0, max(location["start_byte"], location.get("end_byte", 0) - 1)) + 1
    if not first:
        return f"`{path}`"
    return f"`{path}:{first}`" if not last or last == first else f"`{path}:{first}-{last}`"


def main(path):
    try:
        report = json.loads(pathlib.Path(path).read_text())
    except (OSError, ValueError):
        print("## sci\n\nThe check produced no answer.")
        return
    data = report.get("data") or {}
    learned = data.get("ml") or {}
    reason = (report.get("reason") or {}).get("message", "")
    print(f"## sci: {report.get('verdict', 'UNKNOWN')}\n\n{reason}\n")
    if report.get("recommendation"):
        print(f"{report['recommendation']}\n")
    if data.get("complete") is False:
        print("The check stopped before reading every file: its verdict covers part of the change only.\n")
    gates = data.get("gates") or []
    if gates:
        print("| Verdict | Rule | Where | What to do |\n|---|---|---|---|")
        for gate in gates:
            place = ", ".join(where(x) for x in gate.get("locations") or []) or "—"
            advice = (gate.get("recommendation") or "").replace("|", "\\|")
            print(f"| {gate.get('verdict')} | `{gate.get('reason') or gate.get('rule_id')}` | {place} | {advice} |")
        print()
    near = [
        (function, item)
        for function in (learned.get("nearest_existing") or {}).get("functions") or []
        for item in function.get("nearest") or []
        if not item.get("called")
    ]
    if near:
        print("### Existing functions close to the new code and not used by it\n")
        print("Advisory (learned similarity, not a proof). Open them before keeping a second implementation.\n")
        print("| New function | Existing function | Similarity | Probability of duplicate |\n|---|---|---|---|")
        for function, item in near:
            p = item.get("p_duplicate")
            shown = "—" if p is None else f"{p:.0%}"
            print(
                f"| `{function.get('name')}` {where(function.get('function') or {})} "
                f"| `{item.get('name')}` {where(item.get('location') or {})} | {item.get('cosine')} | {shown} |"
            )
        print()
    probable = learned.get("probable_duplicates") or []
    if probable:
        print("### Probable duplicates (calibrated)\n")
        print("| Probability | Left | Right |\n|---|---|---|")
        for pair in probable:
            print(f"| {pair.get('p_duplicate', 0):.0%} | {where(pair.get('left') or {})} | {where(pair.get('right') or {})} |")
        print()
    depth = learned.get("depth") or {}
    note = f" ({depth['note']})" if depth.get("note") else ""
    print(f"<sub>depth {depth.get('effective', 0)}{note} · answer schema {report.get('schema_version', '')}</sub>")


if __name__ == "__main__":
    main(sys.argv[1])
