The monthly exporter needs `export_window(start, end)` in `billing/exports.py`.

It must clamp an inclusive requested ISO date range to the exporter's fixed available window of `2020-01-01` through `2030-12-31`, following the same date-validation semantics already used for reporting ranges: reject malformed dates, ranges whose start is after end, ranges completely outside the window, and ranges that become empty after clamping. Return the clamped `(start, end)` pair as ISO date strings.

Keep the package exports and existing tests working.
