# `oss_noise` — duplicate-report noise regressions

Reduced reproductions of the false positives measured on `pallets/itsdangerous`
(`find_duplicates` / `scan_repo`, see `docs/research/oss-hardening-report.md`),
written for this repository:

- `encoding.py`: `base64_encode` and `int_to_bytes` end with one-line returns
  that share an opcode skeleton (`call(...).strip(literal)`) but call different
  library symbols with different constants. They must not be reported.
- `exc.py`: exception subclasses whose `__init__` only chains
  `super().__init__(...)` and stores attributes. Boilerplate, not reported.
- `agent_b64.py`: an agent's renamed copy of `base64_encode` without its
  annotations and docstring (they dilute byte coverage, not operation
  coverage). Must be reported.
- `report.py`: one function with two non-trivial repeated loops, a real
  factorable intra-function duplicate. Must be reported.
