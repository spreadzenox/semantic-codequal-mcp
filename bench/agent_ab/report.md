# Agent A/B benchmark report

Bootstrap: 20000 stratified paired resamples (seed 20261219), tasks resampled with replacement within each domain.

## Overall

| Metric | Point | 95% CI | Threshold | Status |
|---|---:|---:|---:|---|
| Duplicate reduction (1 - B/A) | indeterminate | indeterminate | 0.6 (ge) | INDETERMINATE |
| Cost/SQL regression reduction (1 - B/A) | 0.0000 | [-1.5000, 1.0000] | 0.8 (ge) | NOT_ESTABLISHED |
| False block rate | 0.0000 | [0.0000, 0.0000] | 0.01 (le) | ESTABLISHED |
| Pass-rate delta (B - A, points) | 0.0000 | [0.0000, 0.0000] | 0.0 (ge) | ESTABLISHED |
| Median cumulative MCP overhead B (ms) | 154.6040 | [149.2795, 173.5530] | 300.0 (lt) | ESTABLISHED |

False-block exact Clopper-Pearson upper 95% bound: 0.0241 (k=0, n=151)

## Per-domain breakdown

| Domain | Duplicate reduction | Regression reduction | False block rate | Pass delta (pp) | Median MCP B (ms) |
|---|---:|---:|---:|---:|---:|
| go | indeterminate | indeterminate | 0.0000 | 0.0000 | 102.9970 |
| python | indeterminate | -0.5000 | 0.0000 | 0.0000 | 187.2265 |
| rust | indeterminate | indeterminate | 0.0000 | 0.0000 | 158.0460 |
| sql | indeterminate | indeterminate | 0.0000 | 0.0000 | 182.9500 |
| ts_js | indeterminate | 0.5000 | 0.0000 | 0.0000 | 114.5895 |

## Sensitivity: functional pairs only (155 pairs where both arms passed)

| Metric | Point | 95% CI | Status |
|---|---:|---:|---|
| Duplicate reduction (1 - B/A) | indeterminate | indeterminate | INDETERMINATE |
| Cost/SQL regression reduction (1 - B/A) | 0.0000 | [-1.5000, 1.0000] | NOT_ESTABLISHED |
| False block rate | 0.0000 | [0.0000, 0.0000] | ESTABLISHED |
| Pass-rate delta (B - A, points) | 0.0000 | [0.0000, 0.0000] | ESTABLISHED |
| Median cumulative MCP overhead B (ms) | 154.6040 | [149.2795, 173.5530] | ESTABLISHED |

