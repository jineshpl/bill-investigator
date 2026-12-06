import re
from decimal import Decimal, InvalidOperation

_NUMBER = re.compile(r"\d+(\.\d+)?|\.\d+")


def parse_money(s: str | None) -> Decimal | None:
    """Parse a printed amount into a signed Decimal.

    `(x)`, a leading `-`, or a trailing `CR` mean negative. None or empty gives None.
    """
    if s is None:
        return None
    t = re.sub(r"[\s$,]", "", s)
    if not t:
        return None
    negative = False
    if t.startswith("(") and t.endswith(")"):
        negative, t = True, t[1:-1]
    if t.upper().endswith("CR"):
        negative, t = True, t[:-2]
    if t.startswith("-"):
        negative, t = True, t[1:]
    if not _NUMBER.fullmatch(t):
        raise ValueError(f"cannot parse money: {s!r}")
    try:
        value = Decimal(t)
    except InvalidOperation as e:  # pragma: no cover
        raise ValueError(f"cannot parse money: {s!r}") from e
    return -value if negative else value
