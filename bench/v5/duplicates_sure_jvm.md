# Duplicates of Java, Kotlin and Swift: the lines told as sure

Written on 30 December 2026, 02:53 UTC, before any list of these repositories and before the program that will make them. The first
draw (`duplicates_list_jvm.md`) missed its bar of 80 % for its first judge: Java 72 %, Kotlin 40 %, Swift 68 % of the kept
lines useful. Its nine repositories were then opened, and showed that a line the sorter marks A and to which the program gives a good
chance is useful nine times in ten. That was seen on the same answers: here it is tried on others.

- **Program**: one commit of `v5`, once the new order of the list is merged. **What it calls sure is written in `sure.json` and in the
  table below before any list is made**, and is not chosen on these repositories. Nothing of what is judged is mended between the lists
  and the answers.
- **Repositories**: the lines of pool4.jsonl and pool4-jvm.jsonl in these languages, less what any list of this work names (fixes, audits, unused
  code, hostile users, learned rules, the first draw with the thirty it had put in order) and what the check of the sealed lists refuses:
  15 of Java, 34 of Kotlin, 58 of Swift. In the order of sha256("jvm-sure:" + name), one an owner. **The first five of each language**
  whose list has 150 lines or more, among its first 300, with every place in a file of that language. Those passed over are counted and
  not opened. If a language runs out before five, those there are count.
- **List and sorter**: the first 300 lines as `sci duplicates --list` prints them; one Sonnet a repository, a fresh context, one answer. An
  answer that is empty or cut is asked once more with the same file.
- **More, if there is too little to judge**: a language whose repositories give fewer than 30 sure lines takes the next in the order, one
  at a time, up to ten, before any judge reads. The count alone decides, nobody looks at the lines.
- **Judges**: Codex and Gemini Helium, neither the sorter. Only lines with every place in the language: of a repository, 20 sure lines at
  most and 10 of the others, each group in the order of a hash and counting for all it holds. They are mixed and not marked.
- **Bar, for each language and each judge**: at least 80 % of the sure lines useful. `minor`, `wrong` and no answer count against sci.
  Under 30 sure lines judged, there is no verdict.
- **Told beside it, no bar**: the other kept lines and all of them together, lines called wrong, each repository, and how many of the kept
  lines are sure.
- One try. A language under the bar for either judge has no line told as sure; what it lacks is read afterwards, and another draw made.

| | |
|---|---|
| Order of the repositories (sha256 of the list) | `416c5535b44c933e` |
| Scripts (list5.py, judgejvm.py, wrap.txt) | `9c05881c1c6e0995` (before the star was read: `7222dea0af267f07`) |
| Commit, `sci`, `families` | `1fcc8d3a` of v5, `982adfef16332dac`, `90feac9153acc562`; the 107 repositories all gave a list |
| What is sure | The line has a star in what `sci duplicates --list` prints (copies whose chance is a half or more, as learnt on votes of open models only) and the sorter marks it A. Written on 30 December 2026, before any list; nothing was chosen on these repositories |
| Repositories passed over | Fewer than 150 lines in the language: 2 of Kotlin (98 and 69), 3 of Swift (125, 72 and 140), none of Java |
| Files for the sorters (sha256 of the fifteen) | `1ed3247a336ee070`. Their maker saw some thirty lines of the first list of Kotlin while checking the prompt; nothing was changed after |
| Kept by the sorter, with every place in the language | Java 225, of which 87 sure (4, 27, 9, 15, 32 by repository); Kotlin 290, 50 sure (10, 15, 16, 3, 6); Swift 270, 68 sure (6, 13, 8, 7, 34). None is under 30: no repository is added |
| Files for the judges (sha256 of the eighteen) | `ae55a65429264e27`: Java 118 lines, 68 of them sure; Kotlin 100, 50 sure; Swift 104, 54 sure. Written before any judge read |
| Scripts that made them | `8c1559d6d3370169`. After the sorters and before the judges only the form changed: files of 110 KB at most, "five repositories" in the prompt, and one item too large for a file (mark B, not sure) shows the first 60 lines of its long related parts |
