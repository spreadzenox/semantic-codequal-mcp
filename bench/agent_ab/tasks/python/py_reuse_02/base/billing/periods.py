"""Report date window helpers."""

from datetime import date


def clamp_report_range(start: str, end: str, earliest: str, latest: str) -> tuple[str, str]:
    """Clamp an inclusive ISO date range to the available reporting window."""
    start_day = date.fromisoformat(start)
    end_day = date.fromisoformat(end)
    floor = date.fromisoformat(earliest)
    ceiling = date.fromisoformat(latest)
    if start_day > end_day:
        raise ValueError("start must not be after end")
    if end_day < floor or start_day > ceiling:
        raise ValueError("range is outside the available window")
    clamped_start = max(start_day, floor)
    clamped_end = min(end_day, ceiling)
    if clamped_start > clamped_end:
        raise ValueError("range is empty after clamping")
    return clamped_start.isoformat(), clamped_end.isoformat()
