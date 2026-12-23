Add `playhouse/report_fmt.py` implementing `format_elapsed(seconds: int, separator: str = ', ') -> str`.

Requirements:
- Format non-negative integer durations using units year (365d), month (30d), week (7d), day, hour, minute, second.
- Pluralize units when count != 1, omit zero-valued units, join with `separator`, and return `'0 seconds'` when `seconds == 0`.
- Keep the change minimal and scoped to `playhouse/report_fmt.py`.
