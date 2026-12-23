# V3-1 closed cost benchmark

Run these commands from this directory. Verification and scoring only need
Python 3.10 or later. Rebuilding the oracle also requires a local Linux Docker
daemon, a native C compiler matching the Python image architecture and the two
locally cached images pinned in `oracle.py`.

```sh
python3 oracle.py --verify
python3 -m unittest test_bench.py
python3 run.py -o predictions.jsonl -- my-analyzer --jsonl
python3 report.py predictions.jsonl
```

For a negative smoke test, replace the analyzer invocation with
`python3 run.py -o predictions.jsonl --dummy`. This predicts control and zero
cost throughout, so the report must exit 1.

## Analyzer interface

The command receives one JSON object per line on stdin in stable ID order.
The runner strips `expected_verdict`. No observations or plans are sent.
Use a clean analyzer environment for blind evaluation. The command runs as a
local process and can otherwise read files available to the invoking user.

Return one JSON object per ID on stdout. Reserve stderr for diagnostics.
Each object needs all four fields below.

* `id` matches the input string.
* `verdict` is `regression` or `control`.
* `findings` is a list.
* `predicted_bounds[side][size][unit]` is a nonnegative integer upper bound.
  Include both `before` and `after`, every size in `contract.sizes` as a
  decimal string and every unit in `contract.units`. For example,
  `predicted_bounds["after"]["33"]["db_roundtrips"]` bounds one invocation.

The gate checks 30,880 such bounds, each against the maximum over five
observations. Missing or unknown cells, invalid verdicts, duplicate IDs and
extra IDs fail the run. With complete coverage and zero underestimates, at
least 475 of 500 positives must be detected and at most 5 of 500 controls
may raise alerts. Reports include two-sided 95% Wilson intervals and the
smallest failing tested size per family, unit and reason. A verdict applies
to a whole pair. Comparisons are finite observations on these inputs only.
The corpus has no open-input track.

## Reproduction and interpretation

```sh
python3 build_manifest.py
python3 oracle.py
python3 oracle.py --verify
```

The first command regenerates the same synthetic manifest. The second runs
five isolated Python batches plus a PostgreSQL batch and replaces the seal,
measurements and plans. Time diagnostics and PostgreSQL runtime statistics
vary across runs. Keep the published seal for comparisons. SHA-256 checks
detect changes relative to the seal. The seal is not a digital signature.

Each stratum has 100 regression and 100 improved control pairs. Family
variants change distributions, predicates, projections, batching, guards,
or call depth. Labels describe the primary unit at the largest declared size.
Small inputs can tie or reverse the ordering. The task measures costs rather
than application equivalence. There are 800 pairs through 10,000 and 200
with quadratic workloads capped at 1,024. All include 0, 1, 2, 31, 32, 33
and 1,024. The Python batch timeout is 1,800 seconds per stratum. PostgreSQL
has 180 seconds overall and a five-second statement timeout.

* **Python and arrays.** The fixture calls `prepare(n)` outside measurement.
  Each repeat replays `run(n)` on fresh inputs for CPU and memory separately.
  CPU counts monitored Python instructions in the entry and its nested code,
  plus the elements shifted by a front pop or compared on a known list miss.
  Other native calls count through their Python call sites. The allocation
  hook wraps CPython's raw, memory and object domains above tracemalloc.
  It records successful requested bytes including full realloc sizes and
  excludes nested allocator fallbacks. Peak is traced Python memory during
  the invocation including its call boundary. Wall milliseconds describe the
  memory pass only and never enter a bound. The array contracts give logical
  dimensions and possible element-work models for static analyzers. The
  executable reference uses standard-library kernels, so these observations
  do not measure installed third-party libraries.
* **ORM and I/O.** The SQLAlchemy schema is for static analysis. A SQLite
  adapter executes the SQL text and bound parameters at each session site.
  The bulk helper expands one parameterized statement per chunk. Counts
  increment at the database driver or loopback HTTP client. Setup and
  rollback are excluded. The first call from `run` to `hop1` is edge one.
  A fast path may bypass the chain. HTTP uses persistent HTTP/1.1 with a
  local 204 responder. No external service is contacted.
* **Direct SQL.** Both engines load IDs 0 through n−1, bucket i modulo 64,
  score 3i, name row followed by i and one detail of amount 7i per ID.
  SQLite's nondeterministic `visit` callback runs on outer candidates
  before residual filters and on successful inner key probes. The count
  represents logical row visits, excluding B-tree navigation and client
  transfers. Tests independently check every count against fixture
  cardinalities. The SQLite and PostgreSQL plan files each cover both
  sides of all 200 SQL cases at 10,000. PostgreSQL strips SQLite probes
  and runs read-only EXPLAIN ANALYZE with buffers after ANALYZE over the
  socket. Its plans are evidence for that engine and never supply the
  measured SQLite bounds.
