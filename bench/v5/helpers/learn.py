"""learn.py <all.npz> <folder of sci-engine/src>: the two models of `lines.rs`, from every open pair and from functions taken by chance.
`all.npz`: names, asks, X, y, q, as `few.rs` gives them: see `train.py`; an ask with `any` was taken by chance and has no right answer."""
import json
import sys
from pathlib import Path

import lightgbm as lgb
import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "v4"))
import train as T
from train_pair import packed

ROUNDS = 300

if __name__ == "__main__":
    z = np.load(sys.argv[1], allow_pickle=True)
    asks, X, y, q, out = z["asks"].tolist(), z["X"], z["y"], z["q"], Path(sys.argv[2])
    w, can = T.weights(asks, y, q), np.zeros(len(asks), bool)
    can[q[y]] = True
    m = can[q]
    order = T.fit(X[m], y[m], q[m], w[m], "lambdarank", ROUNDS, lambdarank_truncation_level=8)
    speak = T.fit(X, y, q, w, "binary", ROUNDS)
    for name, model in (("order", order), ("speak", speak)):
        (out / f"lines.{name}").write_bytes(packed(model, X.shape[1]))
    some = np.random.default_rng(5).choice(len(y), 40, replace=False)
    rows = [(X[i].tolist(), float(a), float(b)) for i, a, b in zip(some, order.predict(X[some], raw_score=True), speak.predict(X[some]))]
    (out / "lines.test.json").write_text(json.dumps(rows))
    print(m.sum(), "rows to order,", len(y), "to say when to speak")
