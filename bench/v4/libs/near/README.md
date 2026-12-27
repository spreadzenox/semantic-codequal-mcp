# What a question asks for: how `near.bin`, `std/*.near` and `asked.*` were made

Run on Modal with `run.py`, from a directory whose `code/` holds these files; everything lives in `/v/lr` of a volume. In order:

| File | Role |
|---|---|
| `dump.py`, `so_rules.py` | questions of the Stack Overflow dump (CC BY-SA), the functions their answers link to or call |
| `label.py` | which function of our packs each one is (`crates/sci-libs/examples/label.rs`) |
| `prep.py`, `pop.py` | folds by library; questions of the evaluation, and those that say nearly the same, are left out; popular questions kept to choose with |
| `teacher.py`, `docs.py` | Qwen3-Embedding-0.6B taught to put the right function first; `--fold k` leaves out a third of the libraries, `--fold 3` none |
| `embed.py`, `student.py` | the small network and the vectors, taught by it and by the same answers |
| `pack_near.py` | the files of `crates/sci-libs`; `examples/near.rs` checks that Rust and Python say the same |
| `rankcases.py`, `ship.py` | candidates of the real search on questions no model learnt from; the trees |
| `final.py` | the order on the questions kept to choose with |
| `read.py`, `crates/sci-libs/examples/shown.rs` | the evaluation, read at the end: the order alone, then what the product shows |
| `cross.py`, `shots.py` | two ways that were tried and not kept |

`prep.py` needs `never.tsv`, the ids, languages and titles of the evaluation (`../cases.py`).
