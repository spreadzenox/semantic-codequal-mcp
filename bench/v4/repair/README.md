# Corrections against the tests of real repositories

- `repos.json`: the repositories, their commit and how their tests run. `wave.json`: those of the next run and how many corrections of each (0: only their own tests).
- `setup.py`, `measure.py`: one repository on a fresh machine, each correction alone in a container without network.
- `choose.py`: draws the candidates of the fifth series.

## Fifth series of corrections

Written on 2026-12-27, before anything of sci was run on the new repositories.

**Why.** The fourth series gave 196 right of 212 covered (92 %), with a program made before the last corrections. The published version, v4.0.0, gives 198 of 198 on the same repositories, but their failures had guided the work. This series measures v4.0.0 on repositories nobody working on sci has used. It is run by someone who changes nothing in sci. Target: at least 80 %.

**Program.** `crates/` and `packs/` as in the tag v4.0.0.

**Which repositories.** Drawn by lot, not picked:
1. For each of the ten languages, what the search of GitHub gives (at most the 1,000 with the most stars per licence): MIT, Apache-2.0 or BSD-3-Clause, 500 to 30,000 stars, not archived, changed since 2026-06-01. Shuffled with seed 5 (`choose.py`).
2. Left out by the program: an owner of any repository already named in the repository of sci or in its working files (`corpus.json`, `rivals/`, `repos.json`, training and trials: about 9,500 repositories of 7,300 owners); less than 160 KB or more than 3.2 MB of code in the language (about 5,000 to 100,000 lines); fewer than 8 files of tests.
3. Then read in the order drawn, only the list of files and the build and test files, never the code nor what sci says. Left out: a package whose declarations sci ships (`THIRD-PARTY.md`), a language that is not the main one, a repository of examples or of exercises, tests that need a network, a service, a screen, a device or another system, a build that the images of `setup.py`, or an official image, cannot do with its own dependencies.
4. The first three of each language whose own tests pass alone (`wave.json` value 0), in less than 6 minutes for the whole job. One failed attempt may be repaired when the cause is our command or a missing dependency. Tests that fail without network may be left out by name when they are a small part. Otherwise the next one drawn takes the place. Each one left out is written with its reason.
5. A language with fewer than three after 20 repositories read keeps those it has, at least two if possible.

The list is then frozen and committed. A repository without any correction stays in it.

**What is counted.** As in the fourth series: at most 16 corrections of each repository, those told without `--all` first, the rest by lot (`measure.py`, unchanged). Each is applied alone and the tests of the project run.
- *covered*: a test runs the code it changes (a mark written there first leaves a trace).
- *right*: covered, and no test fails that did not fail before. One that fails is tried a second time, as before; those that pass only then are named.
- *refused*: covered, and the build or a test fails twice.
- *not covered*: counted apart, never as right.

The figure is right / covered, all languages together, with `--all`. The same without `--all`, and by language. Range at 95 %: whole repositories drawn again, 10,000 times. As a check against one repository speaking for all: the mean of the shares of the repositories.

**What stops the run.** It is run once. Nothing is corrected, run again or taken out after the results are seen. Only a failure of the machine (runner lost, download refused, time out before the first correction is judged) is run again, once, and is told apart. If the time runs out later, what was judged counts and the rest is told apart. The time given to a repository is 60 minutes instead of 25, so that this is rare; this is set before the run.

Each refused correction is read and its cause given in one line.

### The list, frozen before the corrections

The number is the place in the draw, from 0. All thirty pass their own tests alone.

| Language | Repositories |
|---|---|
| Python | ipyflow/ipyflow (2), StartLuxLabs/StartLux-Decision (3), kennethreitz/responder (4) |
| TypeScript | electron/fiddle (1), openyak/openyak (2), a2aproject/a2a-js (3) |
| JavaScript | NASA-AMMOS/3DTilesRendererJS (1), brookhong/Surfingkeys (2), clappr/clappr (5) |
| Go | zakirullin/files.md (0), k8spacket/k8spacket (1), kubernetes-csi/csi-driver-nfs (3) |
| Rust | J-F-Liu/lopdf (0), mesamirh/MovieBox-Tui (1), cessen/ropey (4) |
| C | h2o/quicly (2), cvxgrp/scs (8), vimpop/UCraft (12) |
| C++ | gulrak/filesystem (7), artivis/manif (8), potassco/clingo (11) |
| C# | TNG/ArchUnitNET (0), runceel/ReactiveProperty (2), BrianLima/UWPHook (3) |
| Ruby | jeremyevans/rodauth (2), anycable/anycable-rails (4), giovantenne/lastsignal (5) |
| PHP | jeremykenedy/laravel-logger (0), overblog/GraphQLBundle (1), nelmio/alice (2) |

Tests left out by name, or known to fail before any correction:
- StartLux-Decision, 1: waits for a process that nothing reaps in the container. electron/fiddle, 2, and anycable-rails, 1: the same.
- anycable-rails, 4 more of 177: broadcasts that never leave in the container.
- responder, 9: eight want `npm`, one downloads a file. 3DTilesRendererJS, 4: three download tiles, one wants the package built. k8spacket, 1: looks an address up on the network. laravel-logger, 1: wants the `zip` extension.

Left out, before the last one kept in each language:

| Repository | Reason |
|---|---|
| KohakuBlueleaf/LyCORIS (Python 0) | two attempts failed: a module of another project is missing, then not enough memory |
| PrimeIntellect-ai/verifiers (Python 1) | two attempts failed: example packages missing |
| plhery/node-twitter-api-v2 (TypeScript 0) | its tests call Twitter |
| lucidworks/banana, json-editor/json-editor (JavaScript 0, 3) | tests in a browser |
| ricktu288/ray-optics (JavaScript 4) | two attempts failed: command not found, then the native part of `canvas` missing |
| runmedev/runme (Go 2) | two attempts failed: version of Go, then one package stops as a whole |
| tessi/wasmex (Rust 2) | tests written in Elixir |
| LiteSVM/litesvm (Rust 3) | needs programs built with the tools of Solana |
| FoloToy/ai-passport, Minep/lunaix-os (C 0, 11) | firmware, operating system |
| grimfang4/sdl-gpu (C 1) | needs a screen |
| Netis/cloud-probe, libcsp/libcsp, SiriDB/siridb-server (C 3, 5, 10) | libraries that the image does not have (pcap and ZeroMQ, check, libcleri) |
| xenophobentx/takedawn (C 4) | needs the disc of a game |
| open-quantum-safe/oqs-provider, v923z/micropython-ulab (C 6, 7) | built inside another project |
| InterceptSuite/ProxyBridge (C 9) | needs eBPF in the kernel |
| manycoretech/aholo-viewer (C++ 0) | mostly TypeScript, needs a graphics card |
| metacall/core (C++ 1) | needs the runtimes of the languages it joins |
| QuEST-Kit/QuEST (C++ 2) | more than 6 minutes |
| zackb/tether, phucvinh57/biopass, jlobue10/SteamDeck_rEFInd (C++ 3, 4, 10) | need a device |
| jgaa/restc-cpp, treefrogframework/treefrog-framework (C++ 5, 9) | libraries that the image does not have (Boost, Qt) |
| owasp-modsecurity/ModSecurity (C++ 6) | without YAJL, not in the image, all its tests are skipped |
| codewithmukesh/dotnet-agent-kit (C# 1) | templates and starters |
| bolshakov/stoplight, discourse/logster (Ruby 0, 1) | need Redis |
| d12frosted/homebrew-emacs-plus (Ruby 3) | formulae of Homebrew |

More were tried than were needed (libfort, kissat, libsixel, ukf, zxing-cpp, kangaru, fs-extra, Dommel, message_bus and others): they come later in the draw and are not used.

Set before the run: 110 minutes for each repository instead of the 60 written above, because one build of manif takes 5 minutes.

### Results

One run, all thirty finished, nothing run again: [52103281476](https://github.com/spreadzenox/semantic-codequal-mcp/actions/runs/52103281476). Details and the cause of each refusal: `results-5.json` (`figures.py`).

**195 right of 207 covered, 94 %** (range 90 to 98 %) with `--all`; 55 of 60, 92 % (85 to 98 %) for what is told without it. The target was 80 %. Mean of the shares of the repositories: 94 %.

| Language | Tried | Covered | Right | Refused | Not covered | Right / covered |
|---|---|---|---|---|---|---|
| Python | 34 | 33 | 31 | 2 | 1 | 94 % |
| TypeScript | 23 | 20 | 20 | 0 | 3 | 100 % |
| JavaScript | 48 | 38 | 38 | 0 | 10 | 100 % |
| Go | 23 | 20 | 20 | 0 | 3 | 100 % |
| Rust | 24 | 19 | 15 | 4 | 5 | **79 %** |
| C | 6 | 5 | 4 | 1 | 1 | 80 % |
| C++ | 20 | 4 | 4 | 0 | 16 | not known |
| C# | 19 | 16 | 16 | 0 | 3 | 100 % |
| Ruby | 21 | 21 | 19 | 2 | 0 | 90 % |
| PHP | 34 | 31 | 28 | 3 | 3 | 90 % |
| **All** | 252 | 207 | **195** | **12** | 45 | **94 %** |

What makes it look better than it is:
- C++ is not measured. In manif and filesystem the marks broke the build, so their 16 corrections count as not covered. Three of them fail the build or the tests, so tests do reach them: two in filesystem compile and are plainly wrong (`rename` made to do the work of `copy_symlink`). With these three as refused: 195 of 210, 93 %.
- 181 of the 207 are in tests and examples (171 right). In the rest of the code: 24 of 26, or 24 of 29 with the three above.
- With all the corrections of a repository together, 19 pass and 10 fail. In a2a-js each one passes alone and together they do not. For clingo the program did not finish in 400 seconds.

What makes it look worse: 8 of the 12 refusals stop the build or the loading of a file, so `--check` or a first run of the tests shows them at once. The other 4 fail while the tests run.

Lines removed: 7,236 of 1,210,444 with `--all` (0.6 %), 1,526 without (0.13 %); clingo counts for none.
At most 16 corrections of a repository were tried, of 1,633 proposed in all. Weighted by what each repository proposes, the share is 93 %.

## The same thirty repositories with version 4.0.1

Written on 2026-12-27, 18:47 UTC, as the run started and before any result. The published program is now 4.0.1. Its changes touch the readers and the search for the target of a call, not `sci fix`, but what it corrects depends on both, so the series is run again, once, with `crates/` and `packs/` of 4.0.1 and nothing else changed: same list, same commits, same tests, same count, same rule for what is right. No failure of the first run was used to change anything in sci, so these repositories are still ones that nobody worked from. This run gives the figure of the final program; it is not added to the first one, because it judges mostly the same corrections. Every difference between the two is told.

**Outcome** (`results-5-4.0.1.json`): the same 252 corrections, each with the same outcome: 195 right of 207 covered, 94 % (90 to 98); without `--all`, 55 of 60. No difference to tell.
