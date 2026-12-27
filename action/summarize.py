"""Markdown job summary of one `sci check --json` answer.

    python3 action/summarize.py <answer>
"""

import json
import sys

SHOWN = 30


def where(item):
    first, last = item["lines"]
    return f"`{item['path']}:{first}-{last}` `{item['name']}`"


def main(path):
    with open(path) as file:
        answer = json.load(file)
    alerts, checked = answer["alerts"], answer["checked"]
    print("## sci: what this change repeats\n")
    print(f"{checked['functions']} new or changed functions in {checked['files']} files, **{len(alerts)} to look at**.\n")
    if alerts:
        print("| new code | already in | chance | why |\n|---|---|---|---|")
    for alert in alerts[:SHOWN]:
        twin = alert["repeats"]
        why = twin.get("why", "").replace("|", "\\|")
        print(f"| {where(alert)} | {where(twin)} | {twin['chance'] * 100:.0f} % | {why}. {alert['fix']} |")
    if len(alerts) > SHOWN:
        print(f"\n{len(alerts) - SHOWN} more in the JSON report.")
    if answer["tests"]:
        print(f"\n{len(answer['tests'])} more in test code.")
    for file in answer["unread"]:
        print(f"\nNot read in full: `{file['path']}`")


main(sys.argv[1])
