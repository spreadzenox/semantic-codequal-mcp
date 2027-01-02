# Benches of v5

`history.py` replays the history of a repository written by agents: what was written again although it existed, whether sci said it at
the time, how often it speaks, and how duplicates and slow places pile up.

    uv venv venv && uv pip install --python venv/bin/python -r bench/v5/requirements.txt
    git clone --filter=blob:none --no-checkout <url> repo
    venv/bin/python bench/v5/history.py repo --sci <program> --out out --fetch

The figures do not depend on how busy the machine is: the index is brought up to date before each call of the hook, which would else
give up on changed files after 500 ms, and a call cut by its limit of 8 s is made again. `--as-installed` leaves the hook as users have it and
counts the calls that did not have the time.

The history is read by tree-sitter, not by sci (`past/source.py`), and functions are followed through moves and renames (`past/lineage.py`).
The reading is kept in `out/past.pickle`; each program gets a folder of its own in `out`, so two versions of sci are compared on the same truth.
Judges read the batches made by `batches.py make`, which also reads their answers (`score`); a pair already judged is not asked again.
`--quick 200` asks sci only about the commits that write again what exists and 200 others drawn at random: for a new version of sci.

`rule.py` measures a stricter rule for what interrupts on pairs already judged, part by part; `histories.json` says which public histories the rule was
tuned on and which only confirm it. `signs.py` writes what was known of each pair at its commit, `learn.py` learns a decision from these signs, one
history left out at a time (it needs numpy and lightgbm besides). `twins.py` counts the files that hold the same functions on purpose, and how
often an edit made on one side only was brought to the other later: in ten histories 604 edits of a function that a twin held alike, 14 on one side only, 3 of them brought later.

`left.py` asks sci, on the repository as it was, what two functions of an announcement have in common, what differs, and what a correction would remove.
`moment.py` writes two more questions for judges: is it useful to say it now, about this edit; and once for a file that copies another.

`levels.py` counts each function written again once, at the loudest way it was told: refused, alert, quiet line, named before anything was written.
`confirm.py` gives the two figures that matter, for two programs side by side: warnings that are right, needless rewrites warned of; what was not judged
is stood for by what was, history by history.

`blind.py` compares two rules of `sci check` on histories nobody opened: it draws at most 100 pairs that both tell, that one tells alone, or that
neither tells though they are close, hides from the readers which is which, and says whether the new rule stays, by thresholds written before.

`train_settle.py` learns how often a family of copies is worth merging, from families read by a judge, and prints what the choice of the limit costs (it needs numpy, lightgbm and scikit-learn besides).

`venv/bin/python -m unittest test_history test_settle`, from this folder, runs the tests.

`clean/` tells how `sci clean` was tried, on three draws of repositories nobody had opened: the protocol, the results, and `clean/count.py`, which counts them.
