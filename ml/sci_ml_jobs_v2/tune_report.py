"""Render only tune diagnostics from frozen campaign units. Never opens held-out shards."""

import argparse
import json
from pathlib import Path

from . import ablation_v2 as abl
from . import campaign_v2 as cv
from . import prod_adapters as pa


def table(head, rows):
    print("| " + " | ".join(head) + " |")
    print("|" + "|".join(["---"] * len(head)) + "|")
    for row in rows:

        def fmt(x):
            if x is None:
                return "ND"
            return f"{x:.5f}" if isinstance(x, float) else str(x)

        print("| " + " | ".join(map(fmt, row)) + " |")
    print()


def duplication(pack, rows):
    merged = [dict(m, **r) for m, r in zip(pack.meta, rows, strict=True)]
    p = abl.pairwise(merged)
    return [p["strict"][k] for k in ("f1", "precision", "recall")] + [
        p["relaxed"]["f1"],
        p["type34"]["f1"],
        p["hard_neg_fpr"],
        p["boilerplate_fpr"],
        cv.METRICS["span_f1"](rows),
        cv.METRICS["recall10"](rows),
        p["factor"]["f1"],
        cv.METRICS["ece_reduction"](rows),
    ]


def performance(pack, rows):
    optimal = [
        r["action_alert"]
        for r, m in zip(rows, pack.meta, strict=True)
        if m["optimal"] and "action_alert" in r
    ]
    return (
        [cv._action(k)(rows) for k in ("f1", "precision", "recall")]
        + [abl.mean(optimal)]
        + [cv.METRICS[k](rows) for k in ("cpu_macro_f1", "peak_macro_f1", "top1")]
    )


def baselines(pack, path):
    results = dict(json.loads(line) for line in path.read_text().splitlines())
    for name in ("B1", "B2", "B3"):
        decisions = [results[m["id"]][name] for m in pack.meta]
        rows = pa.dup_rows(pack, [dict(p=float(bool(d["prediction"]))) for d in decisions])
        ranking = pa.dup_rows(pack, [dict(p=d["score"]) for d in decisions])
        for r, q in zip(rows, ranking, strict=True):
            r.pop("p", None)
            if "recall10" in q:
                r["recall10"] = q["recall10"]
        yield [name, "—", *duplication(pack, rows)]


def render(checkpoint, path):
    c = cv.Checkpoint(checkpoint)
    runtimes = []
    for task in ("dup", "perf"):
        stage = "train_" + task
        pack = pa.Pack(Path(str(checkpoint) + ".prod") / task / "tune")
        print("## " + ("Duplication" if task == "dup" else "Performance") + " sur `tune`\n")
        if task == "dup":
            head = [
                "F1 strict",
                "P",
                "R",
                "F1 élargi",
                "F1 strict T3/4",
                "FPR difficile",
                "FPR boilerplate",
                "F1 spans",
                "R@10",
                "F1 factor.",
                "ECE",
            ]
            output = list(baselines(pack, path))
        else:
            head = ["F1 action", "P", "R", "FPR optimal", "F1 CPU", "F1 pic", "Top‑1"]
            output = []
        for family in (cv.BASELINE[task], *cv.FAMILIES[task], cv.STUDENT[task]):
            for seed in cv.SEEDS:
                fit = c.unit(stage, f"{family}/{seed}/fit")
                rows = c.unit(stage, f"{family}/{seed}/tune")
                if not rows:
                    continue
                metrics = duplication if task == "dup" else performance
                output.append([family, seed, *metrics(pack, rows)])
                if fit.get("seconds"):
                    runtimes.append(
                        [
                            family,
                            seed,
                            fit["seconds"],
                            fit.get("epochs"),
                            fit["truncated"],
                            fit.get("heads_p95_ms"),
                        ]
                    )
                if family in ("gbdt", "P1"):
                    raw = pa.ProdAdapters.load(fit)
                    for engine, data in raw.get("sweep", {}).items():
                        scores = pa.teacher_scores(
                            task, family, {k: v["tune"] for k, v in data.items()}, len(rows)
                        )
                        pred = (pa.dup_rows if task == "dup" else pa.perf_rows)(pack, scores)
                        output.append([engine, seed, *metrics(pack, pred)])
        table(["Modèle", "Graine", *head], output)
        result = c.stage(stage)
        if not result:
            continue
        print("### Décisions et intervalles appariés\n")
        trials = result["trials"]
        stats = []
        for names in (cv.FAMILIES[task], (cv.STUDENT[task],)):
            adj = abl.holm(
                {(name, k): v["p"] for name in names for k, v in trials[name]["stats"].items()}
            )
            for name in names:
                for k, v in trials[name]["stats"].items():
                    stats.append(
                        [
                            name,
                            result["decisions"][name],
                            k,
                            v["components"],
                            v["gain"],
                            v["lower"],
                            v["upper"],
                            v["p"],
                            adj[name, k],
                            v["undefined_draws"],
                        ]
                    )
        table(
            [
                "Famille",
                "Décision",
                "Mesure",
                "Composantes",
                "Gain",
                "IC bas",
                "IC haut",
                "p",
                "p Holm",
                "Tirages ND",
            ],
            stats,
        )
        print(
            f"Enseignant sélectionné pour le Student — `{result['teacher']}`.\n"
        )
    print("## Temps mesurés dans les fonctions distantes\n")
    table(["Famille", "Graine", "Secondes", "Époques", "Tronqué", "p95 têtes (ms)"], runtimes)


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("checkpoint", type=Path)
    p.add_argument("baselines", type=Path)
    args = p.parse_args()
    render(args.checkpoint, args.baselines)
