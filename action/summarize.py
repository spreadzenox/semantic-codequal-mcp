"""Markdown job summary of one `check_diff` answer.

    python3 action/summarize.py <check_diff answer> [<get_analysis_coverage answer>]

The second file, when given, names the files sci could not read: an incomplete check
then says which they are and how to get a verdict.
"""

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


SHOWN = 30


def unread_files(path):
    """Paths the coverage answer lists as not read, or nothing when there is no such answer."""
    try:
        coverage = json.loads(pathlib.Path(path).read_text())
    except (OSError, ValueError, TypeError):
        return []
    return [item.get("path", "?") for item in (coverage.get("data") or {}).get("unsupported_files") or []]


def incomplete(unread, code):
    """Why the check is incomplete and what to do about it."""
    if code == "TIMEOUT":
        print(
            "The check ran out of its time budget on this runner. `fast_timeout_ms` (the check, at most 10000) and "
            "`index_timeout_ms` (the index, at most 600000) in `.sci-gate.toml` on the base branch set those budgets.\n"
        )
        return
    if not unread:
        print(
            "The check is incomplete: a file could not be read, or the search ran out of its time budget. "
            "What it found is listed below; it does not say that the rest is clean.\n"
        )
        return
    names = ", ".join(f"`{name}`" for name in unread[:SHOWN])
    more = f" and {len(unread) - SHOWN} more" if len(unread) > SHOWN else ""
    files = "1 file" if len(unread) == 1 else f"{len(unread)} files"
    print(
        f"sci could not read {files} of this repository: {names}{more}. A check answers for the whole "
        "repository, so it stays `UNKNOWN` while a file in its scope cannot be read. To get a verdict, "
        "add them to `exclude` in `.sci-gate.toml` and commit that on the base branch "
        "(`sci init` writes the file). What the check found anyway is listed below.\n"
    )


def main(path, coverage=None):
    try:
        report = json.loads(pathlib.Path(path).read_text())
    except (OSError, ValueError):
        print("## sci\n\nThe check produced no answer.")
        return
    data = report.get("data") or {}
    learned = data.get("ml") or {}
    reason = (report.get("reason") or {}).get("message", "")
    print(f"## sci: {report.get('verdict', 'UNKNOWN')}\n\n{reason}\n")
    # The advice of a timed-out call is written for an agent in a session, not for a runner.
    if report.get("recommendation") and (report.get("reason") or {}).get("code") != "TIMEOUT":
        print(f"{report['recommendation']}\n")
    if data.get("complete") is False:
        incomplete(unread_files(coverage), (report.get("reason") or {}).get("code"))
    gates = data.get("gates") or []
    if gates:
        print("| Verdict | Rule | Where | What to do |\n|---|---|---|---|")
        for gate in gates:
            place = ", ".join(where(x) for x in gate.get("locations") or []) or "—"
            advice = (gate.get("recommendation") or "").replace("|", "\\|")
            print(f"| {gate.get('verdict')} | `{gate.get('reason') or gate.get('rule_id')}` | {place} | {advice} |")
        print()
    unclassified = data.get("unclassified") or []
    if unclassified:
        print("### Found, not classified as new or old\n")
        print("An incomplete check cannot tell whether these were already there. Open them.\n")
        print("| Rule | Where | Similarity |\n|---|---|---|")
        for finding in unclassified:
            place = ", ".join(where(x) for x in finding.get("locations") or []) or "—"
            similarity = finding.get("similarity_pct")
            shown = "—" if similarity is None else f"{similarity:.0f} %"
            print(f"| `{finding.get('rule_id') or finding.get('reason')}` | {place} | {shown} |")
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
    main(*sys.argv[1:3])
