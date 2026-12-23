Implement `ReportWindow(start, end string) (string, string, error)` in `report.go`.

Clamp the requested inclusive date range to `2020-01-01` through `2030-12-31` using the package's existing window-clamping rules, returning formatted ISO dates and errors for invalid or out-of-window ranges. Existing helpers must keep their behavior.
