# sci — your agent writes code; sci tells it what already exists and what it will cost

[Français](README.fr.md) · [Depth levels](docs/DEPTH.md) · [Results](docs/RESULTS.md) · [MCP quickstart](docs/MCP-QUICKSTART.md)

`sci` is a local code-quality engine for AI coding agents, served over MCP and as a CLI.

- **Before the agent writes a function**, sci looks for the one the repository already has.
- **After the edit**, sci checks the diff: duplicated logic, costly loops, N+1 queries. It answers with a verdict, the evidence, and the lines to open.
- **Where nothing can be proved**, small learned models add a calibrated probability instead of "unknown": *these two functions are probably the same, p = 0.99, here and here*. The agent opens the code and decides.

One Rust binary (50 MB with the model runtime, 26 MB without). No service, no GPU, no code leaves the machine. MIT or Apache-2.0.

```text
agent ──MCP──▶ sci ──▶ deterministic core   parse, align, bounded proofs, exact cost bounds   → may block
                  └──▶ learned models       probability of duplicate, hot line of a costly    → advisory only
                       (optional, depth)    function, search by meaning
```

A learned score never fails a check. Only the deterministic core, under the policy committed in your repository, can return `FAIL`.

## What the agent reads

An agent drafts a helper in [rich](https://github.com/Textualize/rich) that already exists as `pick_bool`. `check_diff` at depth 1:

```json
{
  "tool": "check_diff",
  "verdict": "WARN",
  "recommendation": "Probable duplicate (learned, p = 1.00): `pick_bool` at rich/_pick.py:1 and `resolve_flag` at rich/flag_resolver.py:4. Open both: if they do the same job, keep one. Advisory, the verdict does not depend on it.",
  "data": {
    "ml": {
      "probable_duplicates": [
        {
          "names": ["pick_bool", "resolve_flag"],
          "left":  {"path": "rich/_pick.py", "start_line": 1, "end_line": 14},
          "right": {"path": "rich/flag_resolver.py", "start_line": 4, "end_line": 10},
          "p_duplicate": 1.0,
          "is_duplicate": true,
          "evidence": "ML_CALIBRATED",
          "proof_level": "P1_HEURISTIC"
        }
      ]
    }
  }
}
```

(Fields shortened. The full answer also carries the gate report, the snapshot identifiers and a reading note.)

## Depth: how long the agent can wait

One parameter, `depth`, on the eight analysis tools. It works like a thinking budget: the caller says how much time it can spend.

| | Depth 0 | Depth 1 | Depth 2 |
|---|---|---|---|
| What runs | the deterministic core | + small networks over what the core measures | + a code encoder on your CPU |
| Download | none | 3.4 MB | 513 MB |
| After an edit (update, search, check) | 473 ms | 609 ms | 1.44 s |
| Server memory in a session | 133 MB | 169 MB | 1.7 GB |
| First index, per 100,000 lines | 11.1 s | 11.1 s | 8 min 07 s on a shared 4-core server, 2 min 52 s on 8 dedicated cores |
| Agent rewrites of an existing helper recognised as duplicates | 0 of 45 | 28 of 45 | 25 of 45 |
| Helper rewritten blind, found in the first 10 | 12 of 50 | 12 of 50 | 48 of 50 |

Times are medians with an MCP server already running, on a shared 4-core machine. The default is depth 1 when the models are installed and depth 0 otherwise. Set it per call (`"depth": 2`), per machine (`SCI_DEPTH`, or `sci init --depth 2`) or cap it per repository (`max_depth` in `.sci-gate.toml`). When a depth is not available, sci answers at the depth below and says so in `data.ml.depth.note`.

Details, measurements and how to choose: [docs/DEPTH.md](docs/DEPTH.md).

## Measured

The rule for shipping a depth: on a held-out audit split, the core with models must beat the core alone on every measure.

| Audit split (2,532 pairs, 1,829 functions) | No model | Depth 1 | Depth 2 |
|---|---|---|---|
| Duplicates, strict F1 | 0.29 | 0.64 | 0.90 |
| Rewritten duplicates (types 3 and 4), F1 | 0.20 | 0.29 | 0.85 |
| Duplicated lines inside a function, F1 | 0.57 | 0.96 | 0.97 |
| Existing function found in the first 10 | 0.60 | 1.00 | 1.00 |
| Costly functions flagged, F1 | 0.00 | 0.74 | 0.72 |
| Costly line named first | 0.05 | 0.96 | 0.96 |

False cost alerts on already optimal functions: 0 of 1,120.

That split is benchmark clones and constructed cost patterns. On three real repositories (sqlglot, rich, peewee, 290,253 lines of Python) with changes written by agents:

- **Rewrites of an existing helper** (45 drafts): `compare_chunks` answers "duplicate" for 0 of 45 at depth 0, 28 of 45 at depth 1 and 25 of 45 at depth 2. On 23 correct drafts it wrongly answers "duplicate" for 4 of 23 at depth 1 and 3 of 23 at depth 2.
- **Finding the helper from a draft**: in the first 10 results for 11 of 68 drafts at depth 0 and 68 of 68 at depth 2. For 50 helpers rewritten by a model that never saw them: 12 of 50 then 48 of 50.
- **Probable duplicates read by hand** (a sample of the first 100 listed per repository, production code): at depth 1, 4 of 30 true duplicates, 19 of 30 near and 7 of 30 unrelated; 77 % worth opening.
- **Cost**: on real changes the learned cost model adds almost nothing to the core (0 of 5 costly drafts flagged by the model, 3 of 5 by the core).
- **A real agent** (144 trials, twelve tasks, two runs): when the repository already has the function, the agent reuses it in 13 of 20 trials with the previous deterministic release, 11 of 20 at depth 1 and 19 of 20 at depth 2, and leaves 7, 9 and 1 duplicates behind. Depth 2 is the level that changes what a live agent does; depth 1 showed no effect of its own in these trials.

Everything above, with the protocol, the raw reports and what went wrong on the way: [docs/RESULTS.md](docs/RESULTS.md).

## Install

```sh
curl -fsSL https://codequal.jpesquet.tech/install.sh | sh              # binary + depth 1 models (3.4 MB)
curl -fsSL https://codequal.jpesquet.tech/install.sh | sh -s -- --depth 2   # + the code encoder (513 MB)
```

The script downloads the release binary for your machine (Linux and macOS, x86-64 and arm64), checks it against the release's `SHA256SUMS`, puts it in `~/.local/bin` and runs `sci models install`. It edits no shell profile.

Then, in your repository:

```sh
sci init --client claude        # or codex, cursor, opencode; add --depth 2 to make it the default
sci models status               # which depths are available
sci doctor --json               # checks the install, the policy and a round trip
```

`sci init` writes the MCP configuration of the client (`.mcp.json`, `.cursor/mcp.json`, `.codex/config.toml` or `opencode.json`) and a starter `.sci-gate.toml`, then builds the index: 15.5 s for the 170,409 lines of sqlglot on our server. Preview with `--dry-run`. Add `--hook` for a pre-commit check of the staged files. Commit `.sci-gate.toml`: until it is committed, each check warns that the rules file changed.

The index then keeps serving across edits and commits: a call whose exact snapshot is not indexed starts from the last index and reads again only the files that changed. `sci index` refreshes it after a large change (0.7 s on sqlglot), and `sci index --depth 2` encodes every function once for depth 2, printing its progress and resuming where it stopped.

When the agent connects, the server tells it when to call which tool. If your client does not pass server instructions to the model, put the two rules in its instruction file (`CLAUDE.md`, `AGENTS.md`, …):

```text
Before writing a new function, call sci's find_existing_implementation with your draft.
Before finishing, call sci's check_diff with base HEAD and head WORKTREE, and read its recommendation.
```

Followed for real on our server, downloads included, from the start of the install command to the agent's first answer: 4.9 s on rich, 10.9 s on peewee, 20.1 s on sqlglot. The server downloads at datacentre speed; elsewhere, add the time to fetch 22 MB. Details in [docs/RESULTS.md](docs/RESULTS.md).

From source:

```sh
cargo build --locked --release -p sci-cli --features ml    # drop --features ml for a deterministic-only binary
./target/release/sci models install --depth 2
```

In CI, the GitHub Action checks each pull request and writes a job summary:

```yaml
- uses: actions/checkout@v4
  with: { fetch-depth: 0 }
- uses: spreadzenox/semantic-codequal-mcp@v3
  with: { depth: 1 }
```

`v3` is a moving tag: the latest 3.x version of the action, which installs sci 3.2.0. When the repository holds a file sci cannot read, the check answers `UNKNOWN`; the summary names those files and what was found anyway, and the verdict comes back once they are listed under `exclude` in `.sci-gate.toml` on the base branch.

## Tools

The same sixteen tools over MCP (`snake_case`) and on the command line (`sci <tool-in-kebab-case> --input <file|-> --json`), with the same input schema and the same answer envelope.

| Tool | What it answers | `depth` |
|---|---|---|
| `index_repository` | Index a commit. At depth 2, also encode every function (cached, incremental afterwards). | yes |
| `update_index` | Bring the index from a commit to the working tree after an edit. | yes |
| `find_existing_implementation` | "Does this draft already exist here?" Takes source text; nothing is written to disk. | yes |
| `check_diff` | The gate: apply the committed policy to a change, list what to review. | yes |
| `compare_chunks` | Are these two ranges duplicates? Alignment, proof when one exists, probability otherwise. | yes |
| `find_duplicates` | Duplicated ranges across the repository, then probable duplicates. | yes |
| `scan_repo` | Refactoring and cost hotspots of the repository. | yes |
| `estimate_resource_cost` | CPU and memory bounds of a function; hot line when the bound is opaque. | yes |
| `compare_resource_cost` | Cost of a function before and after a change. | |
| `find_factorizable_duplicates` | Pairs with a synthesized shared helper, replayed and verified. | |
| `compare_functions` | Signatures, effects and control flow of two functions. | |
| `prove_equivalence` | Bounded proof that two functions are equivalent, or a counterexample. | |
| `inspect_semantic_ir` | The intermediate representation sci reasons on. | |
| `get_duplication_metrics` | Duplicated tokens, overall or for a change. | |
| `get_gate_report` | A past `check_diff` report by its identifier. | |
| `get_analysis_coverage` | What was parsed, what was skipped and why. | |

Languages: Python, TypeScript, JavaScript, Go and Rust for the deterministic core. The learned models were trained and measured on Python.

## How it decides

- **Deterministic core.** Tree-sitter front ends, an SSA intermediate representation, local alignment of instruction sequences, normalisation and an e-graph for bounded equivalence proofs (Z3 optional), exact rational cost bounds over six units (CPU operations, peak memory, allocations, database and HTTP round trips, rows scanned), SQL and ORM analysis for N+1 queries.
- **Proof levels.** Every finding carries one, from `P1_HEURISTIC` to `P4_DEMONSTRATED`. The policy in `.sci-gate.toml` says which level may block. It is read from the base commit, so a change cannot weaken its own gate.
- **Learned models.** Depth 1: two small networks over features the core already computes, and a graph network over a function's instructions that points at its costly line. Depth 2: the same heads over vectors from a code encoder that runs on your CPU. Every bundle is checked at load (digests, operator allowlist, audit flag); a bundle that did not pass its audit is refused and the deterministic answer is returned unchanged.
- **Abstention.** When a model is not confident it says so, with the reason, instead of guessing.

## Limits

- **The probability is optimistic on real code.** It was calibrated on benchmark clones. In a real repository a pair announced at p = 0.99 is most often "near", not "identical": read it as "open this". It never changes a verdict.
- **Copies, not intentions.** The pair model recognises a function copied and edited. Two independent writings of one need often escape it; depth 2's search by meaning is what brings those together.
- **Python only for the learned models.** Other languages get the deterministic core.
- **Depth 2 costs once.** The first index encodes the first 128 tokens of every function: 8 min 07 s per 100,000 lines on a shared 4-core server, 2 min 52 s on 8 dedicated cores. Dense code takes longer: 12 min 37 s per 100,000 lines for peewee on that shared server. Later runs encode only what changed. A command-line call at depth 2 that has new code to encode loads the encoder first (4.74 s for one `update-index`); the MCP server loads it once, in the background, when it starts.
- **Whole-repository scans use memory**: up to 2.6 GB at depth 0 and 4.2 GB at depth 2 on 170,409 lines. `SCI_MODULE_CACHE_MB` trades memory for coverage.
- **Large repositories need a wider budget.** Below depth 2 a repository-wide call has 60 s. Above roughly 100,000 lines of Python a whole-repository scan needs more (61 s to 241 s on 9 repositories of 96,210 to 203,756 lines) and answers partially until `index_timeout_ms` is raised in `.sci-gate.toml`. An index stopped at its budget is not resumed. See [depth](docs/DEPTH.md).
- **Cost alerts are the weak side on real code.** The learned cost model is strong on the audit split and adds little on real changes. The core's own rules match a shape without knowing the size of the data: of 102 alerts read on 50 small repositories, none was worth reporting to a maintainer, against 38 of 96 for duplicated code. An agent editing the function can judge an alert; treat a cost alert in a whole-repository report as a lead.
- **Small samples.** Three repositories, a few dozen drafts, labels set on the author's side with an AI assistant, not by a third party. The audit split was opened three times during development; the test split was never opened.

## Documentation

- [docs/DEPTH.md](docs/DEPTH.md): the three depth levels, what each costs and buys.
- [docs/RESULTS.md](docs/RESULTS.md): audits, benchmarks on real repositories, hand review, agent trials.
- [docs/MCP-QUICKSTART.md](docs/MCP-QUICKSTART.md): exact payloads for every tool, policy file, time budgets (in French).
- [docs/VALIDATION-REPORT-V3.md](docs/VALIDATION-REPORT-V3.md), [docs/AGENT-AB-OSS-BENCHMARK-V3.1.md](docs/AGENT-AB-OSS-BENCHMARK-V3.1.md): earlier validation of the deterministic core.
- [docs/ADDING-A-LANGUAGE.md](docs/ADDING-A-LANGUAGE.md).

## License

MIT or Apache-2.0, at your option. The learned models are distributed under the same terms; the code encoder is [CodeRankEmbed](https://huggingface.co/nomic-ai/CodeRankEmbed) (MIT), redistributed with its notice.
