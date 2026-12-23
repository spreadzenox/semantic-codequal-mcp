Implement `report_window(start, end)` in `src/report.rs`.

Clamp the requested inclusive ISO date window to `2020-01-01` through `2030-12-31` using the crate's existing window-clamping rules, returning formatted dates and errors for invalid or out-of-window ranges. Existing helpers must keep their behavior.
