# What the judge is asked

You read pairs of places from one repository. Some tool said they are the same code; you are
not told which one, and you must not guess. Judge the code, not the way the lines were cut: a
tool may cut in the middle of a function.

For each pair, one verdict:

- **merge**: worth merging. The two places do the same job, or carry the same real piece of
  logic, and a careful reviewer of this project would ask for one of them to call the other,
  or for one shared helper (with a parameter for what differs). A later fix in one would have to be
  made in the other. Different names or constants do not matter, nor does another way of writing.
- **same**: the text or the shape is the same, but merging is not worth it: a declaration, a
  table, an import list, a constructor that only stores its arguments, a one-line accessor, glue
  imposed by a framework or an interface, a repetition that the language forces, variants kept
  apart on purpose (versions, platforms, generated code), so little logic that a helper would
  cost more than it saves.
- **false**: not the same job. They look alike only from afar, or share only common idioms.

When you hesitate between two, take the less favourable one (merge → same → false).

Answer one JSON line per pair, in the order of the sheet, nothing else:

    {"id": "P000", "verdict": "merge", "why": "at most 15 words"}
