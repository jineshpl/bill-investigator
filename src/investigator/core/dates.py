from __future__ import annotations

from datetime import date, datetime

DATE_FORMATS = ("%m/%d/%Y", "%m/%d/%y", "%Y-%m-%d")


def parse_date(s: str | None) -> date | None:
    """Parse a printed service date in any accepted format; None if it does not parse."""
    if not s:
        return None
    for fmt in DATE_FORMATS:
        try:
            return datetime.strptime(s.strip(), fmt).date()
        except ValueError:
            continue
    return None
