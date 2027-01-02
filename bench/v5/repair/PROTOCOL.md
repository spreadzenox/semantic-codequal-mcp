# Corrections of `sci fix`: how they are judged

## The draw

- **Repositories**: 132 public ones, none used to write the rules, read at one commit each. sci is frozen before they are
  opened, and nothing is changed, given or set aside until the readers are back.
- **Drawn**: 60 repositories by hash, one correction in each, by hash too, among those `sci fix` offers without `--all`.
  An offer with the diff of another one is left out before the draw.
- **Names and types**: given by a model that is not of the builders' family, that sees what `sci fix` shows. It may decline. When sci
  refuses its answer and says why, it answers once more; the two tries are counted apart.
- **Readers**: a model of another family than the builders'. For each correction: is the behaviour the same, and would you
  merge it as it is? They see the diff, the whole functions and the callers, not who wrote it.

## What is counted, in three columns that are never mixed

1. **Right by build**: a compiler or type checker, before and after. A project that does not build before the change is *not measured*,
   never right.
2. **Right by the readers.**
3. **Accepted as it is.**

Each over what was written and over what was **drawn**: a refusal by sci or by the namer counts against it there.

## The projects' own tests (fifth draw)

The tests of each project ran on a copy before the correction and after it, without network once installed. "Lost" is a test
that passed before and does not after.

| | |
|---|---|
| corrections written | 55 |
| measured, tests that pass before and after | 17 |
| with a test lost | 0 |
| not measured | 38: no test, no install without a key, a browser, Windows or macOS, or no end within the time |

In one of the 17, one test less is counted after, and none is lost by name. Whether the tests run the changed lines was not measured. One correction that the
readers found wrong passes the tests of its project: passing them is no proof.

## Coverage by reasons

Each family without an offer is counted under the first reason that sci gives. The repositories are split in two halves by
`sha256('half:' + name)`: one is read to choose what to lift, the other is counted. The target is written before the count.
`sci fix` stops after two minutes: two versions are compared on the families that both looked at, and the plain totals are told beside.
