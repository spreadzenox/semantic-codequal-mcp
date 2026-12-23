#!/usr/bin/env python3
"""Read the reports of `docs/research/data/v3.2` and write `site-next/numbers.json`.

    python3 site-next/collect.py            # write numbers.json
    python3 site-next/collect.py --print    # also list every figure with its source
    python3 site-next/collect.py --data DIR # read the reports of another directory

Every figure a page shows is one key here: its French and English form, and the report
and field it was read from. Nothing is typed by hand in the pages. A missing report or
field stops the build: a figure is never guessed.
"""

from __future__ import annotations

import json
import pathlib
import sys

HERE = pathlib.Path(__file__).resolve().parent
DATA = HERE.parent / "docs" / "research" / "data" / "v3.2"
NARROW = "\u202f"  # thousands separator and unit space in French


class Figures:
    def __init__(self) -> None:
        self.out: dict[str, dict[str, str]] = {}
        self.cache: dict[str, object] = {}

    def read(self, name: str, *path: str | int) -> object:
        """`path` inside the report `name`; the error names both when it is missing."""
        if name not in self.cache:
            self.cache[name] = json.loads((DATA / name).read_text())
        value = self.cache[name]
        for step in path:
            try:
                value = value[step]  # type: ignore[index]
            except (KeyError, IndexError, TypeError):
                raise SystemExit(f"{name}: no field {'.'.join(map(str, path))}") from None
        return value

    def put(self, key: str, fr: str, en: str, source: str) -> None:
        if key in self.out:
            raise SystemExit(f"figure {key} defined twice")
        self.out[key] = {"fr": fr, "en": en, "source": source}

    def text(self, key: str, value: str, source: str) -> None:
        self.put(key, value, value, source)

    def number(self, key: str, value: float, digits: int, source: str, unit: str = "") -> None:
        en = f"{value:,.{digits}f}"
        fr = en.replace(",", NARROW).replace(".", ",")
        if unit:
            en, fr = f"{en} {unit}", f"{fr}{NARROW}{unit}"
        self.put(key, fr, en, source)

    def of(self, key: str, count: int, total: int, source: str) -> None:
        en = f"{count:,} of {total:,}"
        self.put(key, en.replace(",", NARROW).replace(" of ", " sur "), en, source)

    def duration(self, key: str, seconds: float, source: str) -> None:
        """Seconds as `2 min 26 s` above a minute, `8,4 s` below."""
        if seconds >= 60:
            minutes, rest = divmod(round(seconds), 60)
            both = f"{minutes} min {rest:02d} s"
            self.put(key, both.replace(" ", NARROW), both, source)
        else:
            self.number(key, seconds, 1, source, "s")

    def milliseconds(self, key: str, value: float, source: str) -> None:
        if value >= 1000:
            self.number(key, value / 1000.0, 2, source, "s")
        else:
            self.number(key, value, 0, source, "ms")

    def megabytes(self, key: str, value_mb: float, source: str) -> None:
        if value_mb >= 1000:
            en, fr = f"{value_mb / 1000:.1f} GB", f"{value_mb / 1000:.1f}".replace(".", ",") + f"{NARROW}Go"
        elif value_mb >= 10:
            en, fr = f"{value_mb:.0f} MB", f"{value_mb:.0f}{NARROW}Mo"
        else:
            en, fr = f"{value_mb:.1f} MB", f"{value_mb:.1f}".replace(".", ",") + f"{NARROW}Mo"
        self.put(key, fr, en, source)


def audit(f: Figures) -> None:
    """Hybrid against the deterministic baseline on the audit split."""
    name = "w7_audit.json"
    for head, metrics in (("dup", ("strict_f1", "type34_f1", "span_f1", "recall10")), ("cost", ("action_f1", "top1"))):
        for metric in metrics:
            f.number(
                f"audit.base.{metric}",
                f.read(name, "full", "versus_baseline", head, metric, 1),
                2,
                f"{name}: full.versus_baseline.{head}.{metric}[1]",
            )
            for level, route in ((1, "structural"), (2, "full")):
                f.number(
                    f"audit.d{level}.{metric}",
                    f.read(name, route, "metrics", metric),
                    2,
                    f"{name}: {route}.metrics.{metric}",
                )
    for level, route in ((1, "structural"), (2, "full")):
        for metric in ("strict_precision", "strict_recall", "action_precision", "action_recall"):
            f.number(f"audit.d{level}.{metric}", f.read(name, route, "metrics", metric), 2, f"{name}: {route}.metrics.{metric}")
        f.of(
            f"audit.d{level}.false_alerts",
            f.read(name, route, "metrics", "fp_optimal"),
            f.read(name, route, "metrics", "n_optimal"),
            f"{name}: {route}.metrics.fp_optimal / n_optimal",
        )
    f.number("audit.pairs", f.read(name, "full", "support", "strict_f1"), 0, f"{name}: full.support.strict_f1")
    f.number("audit.recall_queries", f.read(name, "full", "support", "recall10"), 0, f"{name}: full.support.recall10")
    f.number("audit.hotspot_functions", f.read(name, "full", "support", "top1"), 0, f"{name}: full.support.top1")
    f.number("audit.cost_functions", f.read(name, "full", "support", "action_f1"), 0, f"{name}: full.support.action_f1")


def bench(f: Figures) -> None:
    """Agent drafts on three real repositories, one new process per call."""
    name = "depth_bench.json"
    first = f.read(name, "summary", "0")
    f.number("bench.drafts", first["reuse_drafts"], 0, f"{name}: summary.0.reuse_drafts")
    f.number("bench.duplicating", first["duplicating_drafts"], 0, f"{name}: summary.0.duplicating_drafts")
    f.number("bench.clean", first["clean_drafts"], 0, f"{name}: summary.0.clean_drafts")
    f.number("bench.cost_functions", first["cost_functions"], 0, f"{name}: summary.0.cost_functions")
    lines = sum(run["python_lines"] for run in f.read(name, "depths", "0").values())
    f.number("bench.lines", lines, 0, f"{name}: depths.0.*.python_lines")
    # The index is the same at depths 0 and 1: both runs are pooled into one figure.
    runs = [run for depth in ("0", "1") for run in f.read(name, "depths", depth).values()]
    f.duration(
        "bench.index_100k",
        sum(run["index"]["seconds"] for run in runs) * 100000.0 / sum(run["python_lines"] for run in runs),
        f"{name}: depths.0 and depths.1, index.seconds x 100000 / python_lines",
    )
    for depth in ("0", "1", "2"):
        cell = f.read(name, "summary", depth)
        where = f"{name}: summary.{depth}"
        for rank, found in zip((1, 5, 10), cell["helper_top_1_5_10"], strict=True):
            f.of(f"bench.d{depth}.top{rank}", found, cell["reuse_drafts"], f"{where}.helper_top_1_5_10")
        for rank, found in zip((1, 5, 10), cell["helper_top_1_5_10_duplicating"], strict=True):
            f.of(f"bench.d{depth}.dup_top{rank}", found, cell["duplicating_drafts"], f"{where}.helper_top_1_5_10_duplicating")
        for side, total in (("duplicating", cell["duplicating_drafts"]), ("clean", cell["clean_drafts"])):
            said = cell[f"{side}_compare"]
            f.of(f"bench.d{depth}.{side}.duplicate", said["duplicate"], total, f"{where}.{side}_compare.duplicate")
            f.of(f"bench.d{depth}.{side}.not_duplicate", said["not_duplicate"], total, f"{where}.{side}_compare.not_duplicate")
            f.of(f"bench.d{depth}.{side}.no_answer", said["no_answer"], total, f"{where}.{side}_compare.no_answer")
            f.of(
                f"bench.d{depth}.{side}.depth1",
                said["no_answer_depth1_duplicate"],
                total,
                f"{where}.{side}_compare.no_answer_depth1_duplicate",
            )
        f.of(
            f"bench.d{depth}.named",
            cell["duplicating_helper_named_by_check_diff"],
            cell["duplicating_drafts"],
            f"{where}.duplicating_helper_named_by_check_diff",
        )
        f.of(
            f"bench.d{depth}.review_names_helper",
            cell["duplicating_review_names_helper"],
            cell["duplicating_drafts"],
            f"{where}.duplicating_review_names_helper",
        )
        f.of(f"bench.d{depth}.clean_review", cell["clean_review_any"], cell["clean_drafts"], f"{where}.clean_review_any")
        f.of(f"bench.d{depth}.control_review", cell["control_review_any"], cell["control_drafts"], f"{where}.control_review_any")
        f.of(
            f"bench.d{depth}.costly_flagged",
            cell["costly_flagged_by_gate"],
            cell["costly_drafts"],
            f"{where}.costly_flagged_by_gate",
        )
        f.of(f"bench.d{depth}.costly_ml", cell["costly_ml_alert"], cell["costly_drafts"], f"{where}.costly_ml_alert")
        f.of(f"bench.d{depth}.cost_answers", cell["cost_ml_answers"], cell["cost_functions"], f"{where}.cost_ml_answers")
        verdicts = cell["check_verdicts"]
        f.text(
            f"bench.d{depth}.verdicts",
            " / ".join(str(verdicts.get(v, 0)) for v in ("PASS", "WARN", "FAIL", "UNKNOWN")),
            f"{where}.check_verdicts (PASS / WARN / FAIL / UNKNOWN)",
        )
        for tool in ("check", "find", "update", "compare", "cost"):
            f.milliseconds(f"bench.d{depth}.{tool}_ms", cell[f"{tool}_ms_median"], f"{where}.{tool}_ms_median")


def blind(f: Figures) -> None:
    """Helpers written again by a model that never saw them."""
    name = "blind.json"
    f.number("blind.drafts", f.read(name, "drafts"), 0, f"{name}: drafts")
    for depth in ("0", "1", "2"):
        cell = f.read(name, "depths", depth)
        for rank, found in zip((1, 5, 10), cell["top_1_5_10"], strict=True):
            f.of(f"blind.d{depth}.top{rank}", found, cell["n"], f"{name}: depths.{depth}.top_1_5_10")
            f.number(f"blind.d{depth}.top{rank}_pct", 100.0 * found / cell["n"], 0, f"{name}: depths.{depth}.top_1_5_10 / n", "%")
    # A depth-2 call that lists nothing answered before its encoder was loaded (the search by meaning always lists
    # its nearest functions); checked against the depth-0 rows, no other call of the run was in that case.
    empty = sum(1 for row in f.read(name, "depths", "2", "rows") if not row["candidates"])  # type: ignore[union-attr]
    f.number("blind.d2.empty", empty, 0, f"{name}: depths.2.rows with no candidate")
    # The same searches asked again later the same day, same build: the run where no call missed its encoder.
    again = "blind_again.json"
    cell = f.read(again, "depths", "2")
    for rank, found in zip((1, 5, 10), cell["top_1_5_10"], strict=True):
        f.of(f"blind.again.d2.top{rank}", found, cell["n"], f"{again}: depths.2.top_1_5_10")
    f.number(
        "blind.again.d2.empty",
        sum(1 for row in cell["rows"] if not row["candidates"]),
        0,
        f"{again}: depths.2.rows with no candidate",
    )


def latency(f: Figures) -> None:
    """One MCP server per session, as an agent lives it."""
    name = "latency.json"
    for depth in ("0", "1", "2"):
        cell = f.read(name, "summary", depth)
        where = f"{name}: summary.{depth}"
        f.milliseconds(f"latency.d{depth}.edit", cell["warm_total_ms_median"], f"{where}.warm_total_ms_median")
        f.milliseconds(f"latency.d{depth}.edit_p90", cell["warm_total_ms_p90"], f"{where}.warm_total_ms_p90")
        f.milliseconds(f"latency.d{depth}.first", cell["first_total_ms_median"], f"{where}.first_total_ms_median")
        for tool in ("update_index", "find_existing_implementation", "check_diff"):
            f.milliseconds(f"latency.d{depth}.{tool}", cell[f"warm_{tool}_ms_median"], f"{where}.warm_{tool}_ms_median")
        if depth != "0":
            f.milliseconds(
                f"latency.d{depth}.extra", max(cell["extra_ms_per_function_median"], 0.0), f"{where}.extra_ms_per_function_median"
            )
            f.milliseconds(
                f"latency.d{depth}.extra_p90", max(cell["extra_ms_per_function_p90"], 0.0), f"{where}.extra_ms_per_function_p90"
            )
        peaks = [value for value in cell["server_peak_rss_mb"].values() if value]
        f.megabytes(f"latency.d{depth}.memory", max(peaks), f"{where}.server_peak_rss_mb (largest repository)")
    f.number("latency.drafts", f.read(name, "summary", "0", "drafts"), 0, f"{name}: summary.0.drafts")


def latency_ab(f: Figures) -> None:
    """The latency harness alternated between the previous build and the released one, after the campaign."""
    where = "measurements.json: latency_ab.runs"
    runs = f.read("measurements.json", "latency_ab", "runs")
    f.number("latency.ab.runs", len(runs), 0, where)  # type: ignore[arg-type]
    for build in ("previous", "released"):
        mine = [run for run in runs if run["build"] == build]  # type: ignore[union-attr]
        for depth, field, key in (
            ("depth0", "warm_total_ms_median", "d0.edit"),
            ("depth2", "warm_total_ms_median", "d2.edit"),
            ("depth2", "extra_ms_per_function_median", "d2.extra"),
        ):
            # The mean of the two rounds: one figure per build, the rounds stay in the report.
            f.milliseconds(
                f"latency.ab.{build}.{key}",
                sum(run[depth][field] for run in mine) / len(mine),
                f"{where}, build {build}, mean of {depth}.{field} over the rounds",
            )


def review(f: Figures) -> None:
    """Probable duplicates read by hand."""
    for depth in ("1", "2"):
        name = f"review_depth{depth}.json"
        cells = (
            ("production", "production"),
            ("test", "test"),
            # Production pairs whose two functions name the same things, and the others.
            ("shared", "production shared vocabulary"),
            ("other", "production other vocabulary"),
        )
        for scope, title in cells:
            cell = f.read(name, "cells").get(f"depth {depth} {title}")  # type: ignore[union-attr]
            if not cell:
                continue
            where = f"{name}: cells.depth {depth} {title}"
            f.number(f"review.d{depth}.{scope}.n", cell["n"], 0, f"{where}.n")
            for label in ("dup", "near", "no"):
                f.of(f"review.d{depth}.{scope}.{label}", cell[label], cell["n"], f"{where}.{label}")
            f.number(
                f"review.d{depth}.{scope}.useful_pct", 100.0 * cell["dup_or_near_share"], 0, f"{where}.dup_or_near_share", "%"
            )
            f.of(f"review.d{depth}.{scope}.useful", cell["dup"] + cell["near"], cell["n"], f"{where}.dup + near")


def measurements(f: Figures) -> None:
    """Measures taken by hand, each with the command that produced it."""
    name = "measurements.json"
    f.text("version", f.read(name, "version"), f"{name}: version")
    sizes = f.read(name, "sizes")
    for key in ("models_depth1", "models_depth2", "binary_ml", "binary_deterministic"):
        f.megabytes(f"size.{key}", sizes[f"{key}_bytes"] / 1e6, f"{name}: sizes.{key}_bytes")
    f.megabytes("memory.scan_d0_v31", f.read(name, "memory_v31_mb", "find_duplicates_first"), f"{name}: memory_v31_mb")
    alerts = f.read(name, "cost_alerts_rich")
    for key in ("before", "harmless_before", "after"):
        f.number(f"cost.rich.{key}", alerts[key], 0, f"{name}: cost_alerts_rich.{key}")
    reading = f.read(name, "cost_alerts_scans_reading")
    f.number("cost.scans.opened", reading["opened_in_file"], 0, f"{name}: cost_alerts_scans_reading.opened_in_file")
    f.number("cost.scans.lost_first", reading["real_alerts_lost_first_version"], 0, f"{name}: cost_alerts_scans_reading")
    scans = "cost_alerts_scans.json"
    for key in ("repositories", "lines", "before", "after"):
        f.number(f"cost.scans.{key}", f.read(scans, key), 0, f"{scans}: {key}")
    f.number("cost.scans.removed", f.read(scans, "removed_count"), 0, f"{scans}: removed_count")
    if f.read(scans, "removed_count") != reading["read"]:
        raise SystemExit("cost_alerts_scans.json: the removed alerts were not all read (measurements.json)")
    budget = f.read(name, "repository_budget")
    f.number("budget.scanned", budget["scanned"], 0, f"{name}: repository_budget.scanned")
    for part in ("scan", "index"):
        over = budget[f"{part}_over_default"]
        f.number(f"budget.{part}.repositories", over["repositories"], 0, f"{name}: repository_budget.{part}_over_default")
        for key in ("lines_min", "lines_max"):
            f.number(f"budget.{part}.{key}", over[key], 0, f"{name}: repository_budget.{part}_over_default.{key}")
        for key in ("seconds_min", "seconds_max"):
            f.number(f"budget.{part}.{key}", over[key], 0, f"{name}: repository_budget.{part}_over_default.{key}", "s")
    scan = f.read(name, "scan_depth2_sqlglot")
    f.number("scan.d2.pairs_before", scan["pairs_scored_before"], 0, f"{name}: scan_depth2_sqlglot.pairs_scored_before")
    f.number("scan.d2.pairs_after", scan["pairs_scored_after"], 0, f"{name}: scan_depth2_sqlglot.pairs_scored_after")
    f.duration("scan.d2.seconds", scan["seconds"], f"{name}: scan_depth2_sqlglot.seconds")


def memory(f: Figures) -> None:
    """Repository-wide calls on the largest repository, one process per call."""
    name = "memory.json"
    lines = f.read(name, "python_lines")
    f.number("memory.lines", lines, 0, f"{name}: python_lines")
    f.megabytes("memory.index", f.read(name, "depths", "0", "index", "peak_rss_mb"), f"{name}: depths.0.index.peak_rss_mb")
    f.megabytes("memory.index_d2", f.read(name, "depths", "2", "index", "peak_rss_mb"), f"{name}: depths.2.index.peak_rss_mb")
    for depth in ("0", "1", "2"):
        calls = f.read(name, "depths", depth, "find_duplicates")
        f.megabytes(f"memory.scan_d{depth}", calls[0]["peak_rss_mb"], f"{name}: depths.{depth}.find_duplicates[0].peak_rss_mb")
        f.megabytes(
            f"memory.scan_d{depth}_again", calls[1]["peak_rss_mb"], f"{name}: depths.{depth}.find_duplicates[1].peak_rss_mb"
        )
        f.duration(f"memory.scan_d{depth}_seconds", calls[0]["seconds"], f"{name}: depths.{depth}.find_duplicates[0].seconds")
        if calls[0]["candidate_pairs"] is not None:
            where = f"{name}: depths.{depth}.find_duplicates"
            f.number(f"memory.scan_d{depth}_candidates", calls[0]["candidate_pairs"], 0, f"{where}[0].candidate_pairs")
            f.number(f"memory.scan_d{depth}_scored", calls[0]["scored_pairs"], 0, f"{where}[0].scored_pairs")
            f.number(f"memory.scan_d{depth}_scored_again", calls[1]["scored_pairs"], 0, f"{where}[1].scored_pairs")


def index_depth2(f: Figures) -> None:
    """First index at depth 2: the default head view on two kinds of machine, and the lengths that were compared."""
    name = "measurements.json"
    index = f.read(name, "index_depth2")
    f.number("index.d2.head", index["head_tokens"], 0, f"{name}: index_depth2.head_tokens")
    shared = index["shared_server"]
    where = f"{name}: index_depth2.shared_server"
    f.duration(
        "index.d2.shared",
        sum(run["seconds"] for run in shared.values()) * 100000.0 / sum(run["python_lines"] for run in shared.values()),
        f"{where}: seconds x 100000 / python_lines, the three repositories together",
    )
    for repo, run in shared.items():
        f.duration(f"index.d2.shared.{repo}", run["seconds"] * 100000.0 / run["python_lines"], f"{where}.{repo}")
    dedicated = index["dedicated"]["repositories"]
    where = f"{name}: index_depth2.dedicated.repositories"
    lines = sum(run["python_lines"] for run in dedicated.values())
    for threads in ("8", "4"):
        seconds = sum(run["seconds"][threads] for run in dedicated.values())
        tokens = sum(run["head_tokens"] for run in dedicated.values())
        f.number(f"encoder.tokens_per_second.{threads}", tokens / seconds, 0, f"{where}: head_tokens / seconds.{threads}")
        f.duration(f"index.d2.cores{threads}", seconds * 100000.0 / lines, f"{where}: seconds.{threads} x 100000 / python_lines")
        for repo, run in dedicated.items():
            f.duration(
                f"index.d2.cores{threads}.{repo}",
                run["seconds"][threads] * 100000.0 / run["python_lines"],
                f"{where}.{repo}: seconds.{threads} x 100000 / python_lines",
            )
    longer = index["dedicated_256"]["repositories"]
    where = f"{name}: index_depth2.dedicated_256.repositories"
    for threads in ("8", "4"):
        seconds = sum(run["seconds"][threads] for run in longer.values())
        f.duration(
            f"index.d2.256.cores{threads}", seconds * 100000.0 / lines, f"{where}: seconds.{threads} x 100000 / python_lines"
        )
    # The runtime comparison of the first builds (256-token head view), kept for the account of what went wrong.
    first = f.read(name, "index_shared_server")
    ours = first["rich"]["head_tokens"] / first["rich"]["encoding_seconds"]
    other = first["other_runtime"]["tokens"] / first["other_runtime"]["seconds"]
    f.number("history.other_runtime.gain_pct", 100.0 * (other / ours - 1.0), 0, f"{name}: index_shared_server", "%")
    head = f.read(name, "head_length")
    lines = sum(head["python_lines"].values())
    for length, cell in head["lengths"].items():
        where = f"{name}: head_length.lengths.{length}"
        runs = [sum(run.values()) * 100000.0 / lines for run in cell["index_runs"]]
        f.duration(f"head.{length}.shared", max(runs), f"{where}.index_runs: slowest, seconds x 100000 / python_lines")
        f.duration(f"head.{length}.shared_fast", min(runs), f"{where}.index_runs: fastest, seconds x 100000 / python_lines")
        for rank, found in zip((1, 5, 10), cell["helper_top_1_5_10"], strict=True):
            f.of(f"head.{length}.top{rank}", found, cell["reuse_drafts"], f"{where}.helper_top_1_5_10")
        f.of(
            f"head.{length}.dup_top1",
            cell["helper_top_1_duplicating"],
            cell["duplicating_drafts"],
            f"{where}.helper_top_1_duplicating",
        )
        f.of(f"head.{length}.names_helper", cell["names_helper"], cell["duplicating_drafts"], f"{where}.names_helper")
        f.of(f"head.{length}.false_leads", cell["clean_with_lead"], cell["clean_drafts"], f"{where}.clean_with_lead")
        f.of(
            f"head.{length}.sentence",
            cell["sentence_names_helper"],
            cell["duplicating_drafts"],
            f"{where}.sentence_names_helper",
        )
        f.of(
            f"head.{length}.sentence_other",
            cell["sentence_names_another"],
            cell["duplicating_drafts"],
            f"{where}.sentence_names_another",
        )
        f.of(f"head.{length}.sentence_clean", cell["clean_sentence"], cell["clean_drafts"], f"{where}.clean_sentence")
        f.number(
            f"head.{length}.longer_pct",
            100.0 * cell["longer_functions"] / head["functions"],
            0,
            f"{where}.longer_functions / head_length.functions",
            "%",
        )
        for rank, found in zip((1, 5, 10), cell["blind_top_1_5_10"], strict=True):
            f.of(f"head.{length}.blind_top{rank}", found, cell["blind_n"], f"{where}.blind_top_1_5_10")
        if length == "128":
            low = head["threshold_045_at_128"]
            where_low = f"{name}: head_length.threshold_045_at_128"
            n = cell["duplicating_drafts"]
            f.of(
                "head.128.low.helper", low["sentence_names_helper_by_nearest"], n, f"{where_low}.sentence_names_helper_by_nearest"
            )
            f.of(
                "head.128.low.helper_now",
                low["sentence_names_helper_by_nearest_at_050"],
                n,
                f"{where_low}.sentence_names_helper_by_nearest_at_050",
            )
            f.of("head.128.low.other", low["sentence_names_another"], n, f"{where_low}.sentence_names_another")
            f.of("head.128.low.control", low["control_sentence"], head["control_drafts"], f"{where_low}.control_sentence")
        if "extra_ms_per_function_median" in cell:
            f.milliseconds(f"head.{length}.extra", cell["extra_ms_per_function_median"], f"{where}.extra_ms_per_function_median")
            f.milliseconds(f"head.{length}.extra_p90", cell["extra_ms_per_function_p90"], f"{where}.extra_ms_per_function_p90")
            f.number(
                f"head.{length}.scan_scored", cell["scan_scored_pairs_first_call"], 0, f"{where}.scan_scored_pairs_first_call"
            )


def field(f: Figures) -> None:
    """The findings read one by one on the small repositories scanned for the messages to maintainers."""
    name = "outreach_reading.json"
    for key in ("repositories", "read", "kept", "messages"):
        f.number(f"field.{key}", f.read(name, key), 0, f"{name}: {key}")
    f.number("field.lines", f.read(name, "python_lines"), 0, f"{name}: python_lines")
    for kind in ("duplicated", "probable", "costly"):
        counts = f.read(name, "kinds", kind)
        f.number(f"field.{kind}.read", counts["read"], 0, f"{name}: kinds.{kind}.read")
        f.number(f"field.{kind}.kept", counts["kept"], 0, f"{name}: kinds.{kind}.kept")
        f.of(f"field.{kind}.of", counts["kept"], counts["read"], f"{name}: kinds.{kind}")


def abstention(f: Figures) -> None:
    """The directed probe: does an abstention reach a live agent, with its reason?"""
    name = "agent_abstention.json"
    depths = f.read(name, "depths")
    total = {
        key: sum(depths[d][key] for d in ("1", "2"))
        for key in ("trials", "tool_abstained", "agent_said_undetermined", "agent_repeated_reason")
    }
    f.number("abstain.trials", total["trials"], 0, f"{name}: depths.*.trials")
    for key in ("tool_abstained", "agent_said_undetermined", "agent_repeated_reason"):
        f.of(f"abstain.{key}", total[key], total["trials"], f"{name}: depths.*.{key}")
    for depth in ("1", "2"):
        for key, short in (
            ("tool_abstained", "abstained"),
            ("agent_said_undetermined", "said"),
            ("agent_repeated_reason", "read"),
        ):
            f.of(f"abstain.d{depth}.{short}", depths[depth][key], depths[depth]["trials"], f"{name}: depths.{depth}.{key}")
    f.number("abstain.reasons", len({reason for d in depths.values() for reason in d["reasons"]}), 0, f"{name}: depths.*.reasons")
    # Abstentions whose reason carries a probability: did the agent report that probability?
    bounded = [trial for trial in f.read(name, "trials") if "between the guaranteed bounds" in (trial["tool_reason"] or "")]  # type: ignore[union-attr]
    reported = sum(1 for trial in bounded if str(trial["agent_probability"]).replace(".", "", 1).isdigit())
    f.of("abstain.bounds.reported", reported, len(bounded), f"{name}: trials with a bounded probability, agent_probability given")
    cost = sum(depths[d]["cost_usd"] for d in depths)
    f.put("abstain.cost_usd", f"{cost:.3f}".replace(".", ",") + f"{NARROW}$", f"${cost:.3f}", f"{name}: depths.*.cost_usd")


def agents(f: Figures) -> None:
    """Live agent trials, one arm per binary and depth (`bench/depth_eval/agent_ab.py`)."""
    name = "agent_ab.json"
    if not (DATA / name).exists():
        return
    for arm, cell in f.read(name, "arms").items():  # type: ignore[union-attr]
        where = f"{name}: arms.{arm}"
        f.of(f"agents.{arm}.passed", cell["passed"], cell["trials"], f"{where}.passed / trials")
        f.of(f"agents.{arm}.reused", cell["reused"], cell["reuse_trials"], f"{where}.reused / reuse_trials")
        f.number(f"agents.{arm}.duplicates", cell["duplicates"], 0, f"{where}.duplicates")
        f.number(f"agents.{arm}.regressions", cell["regressions"], 0, f"{where}.regressions")
        f.of(f"agents.{arm}.saw_probability", cell["saw_probability"], cell["trials"], f"{where}.saw_probability / trials")
        f.of(
            f"agents.{arm}.saw_recommendation",
            cell.get("saw_recommendation", 0),
            cell["trials"],
            f"{where}.saw_recommendation / trials",
        )
        f.of(f"agents.{arm}.set_depth", cell["set_depth_itself"], cell["trials"], f"{where}.set_depth_itself / trials")
        f.number(f"agents.{arm}.timed_out_calls", cell["timed_out_calls"], 0, f"{where}.timed_out_calls")
        f.milliseconds(f"agents.{arm}.mcp_ms", cell["mcp_ms_median"], f"{where}.mcp_ms_median")
        f.number(f"agents.{arm}.agent_s", cell["agent_s_median"], 0, f"{where}.agent_s_median", "s")
    # The provider prefix says through which account the model was called, not which model.
    f.text("agents.model", str(f.read(name, "model")).rsplit("/", 1)[-1], f"{name}: model")
    tasks = f.read(name, "reuse_by_task")
    same = sum(all(cell["reused"] == cell["trials"] for cell in arms.values()) for arms in tasks.values())  # type: ignore[union-attr]
    f.number("agents.reuse.tasks", len(tasks), 0, f"{name}: reuse_by_task")  # type: ignore[arg-type]
    f.number("agents.reuse.every_arm", same, 0, f"{name}: reuse_by_task, tasks every arm reused in every run")
    f.number(
        "agents.cost_usd", sum(cell["cost_usd"] for cell in f.read(name, "arms").values()), 2, f"{name}: arms.*.cost_usd", "$"
    )  # type: ignore[union-attr]
    f.number("agents.trials", sum(cell["trials"] for cell in f.read(name, "arms").values()), 0, f"{name}: arms.*.trials")
    # The whole set is run twice on the released build: the first run is kept beside the second.
    first = "agent_ab_run1.json"
    both = f"{first} + {name}"
    for arm, cell in f.read(name, "arms").items():  # type: ignore[union-attr]
        before = f.read(first, "arms", arm)
        f.of(f"agents.run1.{arm}.reused", before["reused"], before["reuse_trials"], f"{first}: arms.{arm}.reused")  # type: ignore[index]
        f.number(f"agents.run1.{arm}.duplicates", before["duplicates"], 0, f"{first}: arms.{arm}.duplicates")  # type: ignore[index]

        def total(key: str, cell=cell, before=before) -> int:
            return cell.get(key, 0) + before.get(key, 0)  # type: ignore[union-attr]

        f.of(f"agents.both.{arm}.passed", total("passed"), total("trials"), f"{both}: arms.{arm}.passed / trials")
        f.of(f"agents.both.{arm}.reused", total("reused"), total("reuse_trials"), f"{both}: arms.{arm}.reused / reuse_trials")
        f.number(f"agents.both.{arm}.duplicates", total("duplicates"), 0, f"{both}: arms.{arm}.duplicates")
        f.number(f"agents.both.{arm}.regressions", total("regressions"), 0, f"{both}: arms.{arm}.regressions")
        for key in ("saw_probability", "saw_recommendation", "saw_abstention", "set_depth_itself"):
            f.of(f"agents.both.{arm}.{key}", total(key), total("trials"), f"{both}: arms.{arm}.{key} / trials")
        f.number(f"agents.both.{arm}.timed_out_calls", total("timed_out_calls"), 0, f"{both}: arms.{arm}.timed_out_calls")
    runs = [f.read(first, "arms"), f.read(name, "arms")]
    f.number("agents.both.trials", sum(cell["trials"] for arms in runs for cell in arms.values()), 0, f"{both}: arms.*.trials")  # type: ignore[union-attr]
    f.number("agents.both.cost_usd", sum(cell["cost_usd"] for arms in runs for cell in arms.values()), 2, f"{both}: cost", "$")  # type: ignore[union-attr]
    earlier = f.read(first, "reuse_by_task")
    always = sum(
        all(cell["reused"] == cell["trials"] for run in (tasks, earlier) for cell in run[task].values())  # type: ignore[index]
        for task in tasks  # type: ignore[union-attr]
    )
    f.number("agents.both.reuse.every_arm", always, 0, f"{both}: reuse_by_task, tasks every arm reused in every trial")
    # The two runs made on the builds whose index read 256 tokens of each function.
    names = ("agent_ab_earlier_run1.json", "agent_ab_earlier_run2.json")
    earlier_runs = [f.read(name, "arms") for name in names]
    for arm in earlier_runs[0]:  # type: ignore[union-attr]
        where = f"{names[0]} + {names[1]}: arms.{arm}"

        def earlier_total(key: str, arm=arm) -> int:
            return sum(run[arm].get(key, 0) for run in earlier_runs)  # type: ignore[index]

        f.of(
            f"agents.earlier.{arm}.reused",
            earlier_total("reused"),
            earlier_total("reuse_trials"),
            f"{where}.reused / reuse_trials",
        )
        f.number(f"agents.earlier.{arm}.duplicates", earlier_total("duplicates"), 0, f"{where}.duplicates")
        # The two runs on the build before the released one: the same answers from sci on an indexed
        # repository, a 128-token index, but no instructions sent by the server.
        previous_names = ("agent_ab_previous_run1.json", "agent_ab_previous_run2.json")
        previous_runs = [f.read(name, "arms") for name in previous_names]
        where = f"{previous_names[0]} + {previous_names[1]}: arms.{arm}"
        f.of(
            f"agents.previous.{arm}.reused",
            sum(run[arm]["reused"] for run in previous_runs),  # type: ignore[index]
            sum(run[arm]["reuse_trials"] for run in previous_runs),  # type: ignore[index]
            f"{where}.reused / reuse_trials",
        )
        f.number(
            f"agents.previous.{arm}.duplicates",
            sum(run[arm]["duplicates"] for run in previous_runs),  # type: ignore[index]
            0,
            f"{where}.duplicates",
        )
        every_run = [*earlier_runs, *previous_runs, *runs]
        every = f"agent_ab_earlier_run*.json + agent_ab_previous_run*.json + {both}: arms.{arm}"
        f.of(
            f"agents.all.{arm}.reused",
            sum(run[arm]["reused"] for run in every_run),  # type: ignore[index]
            sum(run[arm]["reuse_trials"] for run in every_run),  # type: ignore[index]
            f"{every}.reused / reuse_trials",
        )
        f.number(f"agents.all.{arm}.duplicates", sum(run[arm]["duplicates"] for run in every_run), 0, f"{every}.duplicates")  # type: ignore[index]
        f.text(
            f"agents.all.{arm}.by_run",
            ", ".join(str(run[arm]["reused"]) for run in every_run),  # type: ignore[index]
            f"{every}.reused, run by run",
        )
    f.number(
        "agents.all.runs", 6, 0, "agent_ab_earlier_run*.json, agent_ab_previous_run*.json, agent_ab_run1.json, agent_ab.json"
    )
    read = f.read("measurements.json", "agent_reading")
    where = "measurements.json: agent_reading"
    n = read["reuse_trials"]  # type: ignore[index]
    f.of("agents.read.search_listed", read["search_lists_helper"], n, f"{where}.search_lists_helper")  # type: ignore[index]
    f.of(
        "agents.read.search_top2", read["search_lists_helper_first_or_second"], n, f"{where}.search_lists_helper_first_or_second"
    )  # type: ignore[index]
    for key in (
        "own_function_first",
        "own_function_warned_then_reused",
        "own_function_passed_duplicate_left",
        "trials_with_sentence",
        "sentence_names_helper",
        "sentence_names_another_function_reuse_task",
        "sentence_on_cost_task",
        "search_lists_its_implementation_only",
    ):
        f.number(f"agents.read.{key}", read[key], 0, f"{where}.{key}")  # type: ignore[index]
    f.number("agents.read.previous_loose", read["previous_build_loose_match"], 0, f"{where}.previous_build_loose_match")  # type: ignore[index]
    f.number("agents.read.previous_exact", read["previous_build_exact_match"], 0, f"{where}.previous_build_exact_match")  # type: ignore[index]


def gains(f: Figures) -> None:
    """Points gained over depth 0, for the go / no-go rule set before measuring."""

    def points(key: str, value: float, source: str) -> None:
        sign = "+" if value >= 0 else "\u2212"
        f.put(key, f"{sign}{abs(value):.0f}{NARROW}points", f"{sign}{abs(value):.0f} points", source)

    bench_name, blind_name, audit_name = "depth_bench.json", "blind.json", "w7_audit.json"
    base = f.read(bench_name, "summary", "0")
    blind_base = f.read(blind_name, "depths", "0")
    for depth, route in (("1", "structural"), ("2", "full")):
        cell = f.read(bench_name, "summary", depth)
        points(
            f"gain.d{depth}.recognised",
            100.0
            * (cell["duplicating_compare"]["duplicate"] - base["duplicating_compare"]["duplicate"])
            / cell["duplicating_drafts"],
            f"{bench_name}: summary.{depth} - summary.0, duplicating_compare.duplicate / duplicating_drafts",
        )
        points(
            f"gain.d{depth}.helper_top10",
            100.0 * (cell["helper_top_1_5_10"][2] - base["helper_top_1_5_10"][2]) / cell["reuse_drafts"],
            f"{bench_name}: summary.{depth} - summary.0, helper_top_1_5_10[2] / reuse_drafts",
        )
        blind_cell = f.read(blind_name, "depths", depth)
        points(
            f"gain.d{depth}.blind_top10",
            100.0 * (blind_cell["top_1_5_10"][2] - blind_base["top_1_5_10"][2]) / blind_cell["n"],
            f"{blind_name}: depths.{depth} - depths.0, top_1_5_10[2] / n",
        )
        points(
            f"gain.d{depth}.audit_strict_f1",
            100.0
            * (
                f.read(audit_name, route, "metrics", "strict_f1")
                - f.read(audit_name, "full", "versus_baseline", "dup", "strict_f1", 1)
            ),
            f"{audit_name}: {route}.metrics.strict_f1 - baseline",
        )


def install(f: Figures) -> None:
    """The installation rehearsed offline: seconds of each step, bytes to download, and the calls that follow."""
    name = "install_rehearsal.json"
    runs = f.read(name, "repositories")
    for repo, run in runs.items():
        where = f"{name}: repositories.{repo}"
        f.number(f"install.{repo}.lines", run["python_lines"], 0, f"{where}.python_lines")
        f.number(f"install.{repo}.functions", run["index"]["functions"], 0, f"{where}.index.functions")
        f.duration(f"install.{repo}.install", run["steps"]["install_depth1"], f"{where}.steps.install_depth1")
        f.duration(f"install.{repo}.connect", run["steps"]["connect"], f"{where}.steps.connect")
        f.duration(f"install.{repo}.first", run["steps"]["first_answer"], f"{where}.steps.first_answer")
        f.duration(f"install.{repo}.total", run["install_to_first_answer_seconds"], f"{where}.install_to_first_answer_seconds")
        f.duration(f"install.{repo}.refresh", run["steps"]["refresh_index"], f"{where}.steps.refresh_index")
    calls = [
        (row["seconds"], repo, key) for repo, run in runs.items() for key, row in run["calls"].items() if "depth2" not in key
    ]
    f.number("install.calls", len(calls), 0, f"{name}: repositories.*.calls, depth 2 apart")
    f.number("install.calls_per_repository", len(calls) // len(runs), 0, f"{name}: repositories.*.calls, depth 2 apart")
    slowest = max(calls)
    f.duration("install.slowest_call", slowest[0], f"{name}: repositories.{slowest[1]}.calls.{slowest[2]}.seconds")
    after = [seconds for seconds, _, key in calls if "commit" in key]
    f.duration("install.slowest_after_commit", max(after), f"{name}: repositories.*.calls.*commit*.seconds")
    sizes = next(iter(runs.values()))["download_bytes"]
    archive = next(size for file, size in sizes.items() if not file.startswith("sci-models"))
    f.megabytes("install.archive", archive / 1e6, f"{name}: download_bytes, the archive of the executable")
    download = archive + sizes["sci-models-depth1.tar.gz"]
    f.megabytes("install.download", download / 1e6, f"{name}: download_bytes, executable + depth-1 models")
    # The slowest connection on which the download and the slowest rehearsal fit in two minutes.
    longest = max(run["install_to_first_answer_seconds"] for run in runs.values())
    f.number(
        "install.min_mbit",
        max(1, -(-download * 8 // int((120 - longest) * 1e6))),
        0,
        f"{name}: download bits / (120 s - slowest total), rounded up",
    )
    # The first rehearsal, on the build measured until then: what a new user would have met.
    before = "install_rehearsal_first.json"
    for repo, run in f.read(before, "repositories").items():
        f.duration(f"install.before.{repo}.first", run["first_answer"]["seconds"], f"{before}: repositories.{repo}.first_answer")
    timed_out = [repo for repo, run in f.read(before, "repositories").items() if run["first_answer"]["reason"] == "TIMEOUT"]
    f.of("install.before.timed_out", len(timed_out), len(runs), f"{before}: repositories.*.first_answer.reason == TIMEOUT")
    deep = [(repo, run) for repo, run in runs.items() if "index_depth2" in run["steps"]]
    for repo, run in deep[:1]:
        where = f"{name}: repositories.{repo}"
        f.text("install.d2.repo", repo, where)
        f.duration("install.d2.index", run["steps"]["index_depth2"], f"{where}.steps.index_depth2")
        f.duration("install.d2.first", run["calls"]["first_search_at_depth2"]["seconds"], f"{where}.calls.first_search_at_depth2")
        f.duration(
            "install.d2.second", run["calls"]["second_search_at_depth2"]["seconds"], f"{where}.calls.second_search_at_depth2"
        )


def install_online(f: Figures) -> None:
    """The same steps once the release was published: the page's command, downloads included."""
    name = "install_online.json"
    runs = f.read(name, "repositories")
    for repo, run in runs.items():
        where = f"{name}: repositories.{repo}"
        f.duration(f"install.online.{repo}.install", run["steps"]["install_depth1"], f"{where}.steps.install_depth1")
        f.duration(f"install.online.{repo}.connect", run["steps"]["connect"], f"{where}.steps.connect")
        f.duration(f"install.online.{repo}.first", run["steps"]["first_answer"], f"{where}.steps.first_answer")
        f.duration(
            f"install.online.{repo}.total", run["install_to_first_answer_seconds"], f"{where}.install_to_first_answer_seconds"
        )
    calls = [
        (row["seconds"], repo, key) for repo, run in runs.items() for key, row in run["calls"].items() if "depth2" not in key
    ]
    f.number("install.online.calls", len(calls), 0, f"{name}: repositories.*.calls, depth 2 apart")
    slowest = max(calls)
    f.duration("install.online.slowest_call", slowest[0], f"{name}: repositories.{slowest[1]}.calls.{slowest[2]}.seconds")
    passed = [repo for repo, run in runs.items() if run["passed"]]
    f.of("install.online.passed", len(passed), len(runs), f"{name}: repositories.*.passed")
    longest = max(run["install_to_first_answer_seconds"] for run in runs.values())
    f.duration("install.online.longest", longest, f"{name}: the largest install_to_first_answer_seconds")
    deep = [(repo, run) for repo, run in runs.items() if "index_depth2" in run["steps"]]
    for repo, run in deep[:1]:
        where = f"{name}: repositories.{repo}"
        f.duration("install.online.d2.install", run["steps"]["install_depth2"], f"{where}.steps.install_depth2")
        f.duration("install.online.d2.index", run["steps"]["index_depth2"], f"{where}.steps.index_depth2")
        f.duration(
            "install.online.d2.first", run["calls"]["first_search_at_depth2"]["seconds"], f"{where}.calls.first_search_at_depth2"
        )


def released(f: Figures) -> None:
    """The executable of the release (built by the workflow) against the build every figure was measured on."""
    name, measured = "blind_released.json", "blind_again.json"
    same = total = 0
    for depth in ("0", "1", "2"):
        cell = f.read(name, "depths", depth)
        for rank, found in zip((1, 5, 10), cell["top_1_5_10"], strict=True):
            f.of(f"released.blind.d{depth}.top{rank}", found, cell["n"], f"{name}: depths.{depth}.top_1_5_10")
        before = {row["task_id"]: row for row in f.read(measured, "depths", depth, "rows")}
        for row in cell["rows"]:
            other = before[row["task_id"]]
            # At depth 2, a search answered before the encoder was ready is not the comparison meant here.
            if depth == "2" and not (row["by_meaning"] and other["by_meaning"]):
                continue
            total += 1
            same += all(row[key] == other[key] for key in ("rank", "first", "first_score", "candidates"))
    f.of("released.blind.same", same, total, f"{name} against {measured}: rank, first result, its score and the number listed")
    # The drafts of the benchmark: every field of every answer, the times apart.
    bench, reference = "depth_bench_released.json", "depth_bench.json"

    def timeless(value):
        if isinstance(value, dict):
            return {key: timeless(item) for key, item in value.items() if not (key.endswith("_ms") or key in ("ms", "seconds"))}
        if isinstance(value, list):
            return [timeless(item) for item in value]
        return value

    same = total = 0
    for depth, repositories in f.read(reference, "depths").items():
        for repository, measured in repositories.items():
            for kind in ("reuse", "cost"):
                released_rows = {
                    (row["task_id"], row.get("label")): row for row in f.read(bench, "depths", depth, repository, kind)
                }
                for row in measured[kind]:
                    total += 1
                    same += timeless(released_rows[row["task_id"], row.get("label")]) == timeless(row)
    f.of("released.bench.same", same, total, f"{bench} against {reference}: every field of each draft's answer, times apart")
    rows = f.read(name, "depths", "2", "rows")
    f.number(
        "released.blind.d2.not_by_meaning",
        sum(1 for row in rows if not row["by_meaning"]),
        0,
        f"{name}: depths.2.rows not compared by meaning",
    )


def action(f: Figures) -> None:
    """The GitHub Action tried on pull requests, on hosted runners."""
    name = "measurements.json"
    trial = f.read(name, "action_trial")
    where = f"{name}: action_trial"
    f.number("action.functions", trial["repository"]["functions"], 0, f"{where}.repository.functions")
    f.number("action.files", trial["repository"]["files"], 0, f"{where}.repository.files")
    f.number("action.unreadable", trial["repository"]["unreadable_files"], 0, f"{where}.repository.unreadable_files")
    f.number("action.runs", len(trial["runs"]), 0, f"{where}.runs")
    last = trial["runs"][-1]
    for runner, key in (("ubuntu-22.04", "linux"), ("macos-15", "macos")):
        f.duration(f"action.{key}.step", last[runner]["step_seconds"], f"{where}.runs[-1].{runner}.step_seconds")
        f.duration(f"action.{key}.index", last[runner]["sci_index_seconds"], f"{where}.runs[-1].{runner}.sci_index_seconds")
    slow = [run["ubuntu-22.04"]["sci_index_seconds"] for run in trial["runs"] if "sci_index_seconds" in run["ubuntu-22.04"]]
    f.duration("action.linux.index_slowest", max(slow), f"{where}.runs.*.ubuntu-22.04.sci_index_seconds, the largest")
    timed_out = next(run for run in trial["runs"] if run["ubuntu-22.04"]["reason"] == "TIMEOUT")
    f.duration("action.linux.step_timed_out", timed_out["ubuntu-22.04"]["step_seconds"], f"{where}.runs: the one that timed out")
    retry = trial["retry_after_timeout"]
    f.number("action.retry.calls", retry["calls"], 0, f"{where}.retry_after_timeout.calls")
    elsewhere = trial["unreadable_files_elsewhere"]
    f.of(
        "action.elsewhere",
        elsewhere["with_unreadable_files"],
        elsewhere["repositories"],
        f"{where}.unreadable_files_elsewhere",
    )
    f.of(
        "action.elsewhere.files",
        elsewhere["its_unreadable_files"],
        elsewhere["its_files"],
        f"{where}.unreadable_files_elsewhere: files of that repository",
    )


def main() -> None:
    global DATA
    if "--data" in sys.argv:  # another directory of reports, to rehearse a build
        DATA = pathlib.Path(sys.argv[sys.argv.index("--data") + 1])
    figures = Figures()
    for section in (
        measurements,
        index_depth2,
        memory,
        audit,
        bench,
        blind,
        latency,
        latency_ab,
        review,
        gains,
        agents,
        abstention,
        field,
        install,
        install_online,
        released,
        action,
    ):
        section(figures)
    (HERE / "numbers.json").write_text(json.dumps(figures.out, indent=1, sort_keys=True, ensure_ascii=False) + "\n")
    print(f"{len(figures.out)} figures")
    if "--print" in sys.argv:
        for key, value in sorted(figures.out.items()):
            print(f"{key:42} {value['en']:>16}   {value['source']}")


if __name__ == "__main__":
    main()
