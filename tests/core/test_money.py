from decimal import Decimal

import pytest

from investigator.core.money import parse_money


@pytest.mark.parametrize("s,expected", [
    ("$1,234.00", Decimal("1234.00")), ("1234", Decimal("1234")),
    ("(50.00)", Decimal("-50.00")), ("50.00 CR", Decimal("-50.00")),
    ("-$50.00", Decimal("-50.00")), ("$0.00", Decimal("0.00")),
    (None, None), ("", None)])
def test_parse_money(s, expected):
    assert parse_money(s) == expected


def test_parse_money_rejects_text():
    with pytest.raises(ValueError):
        parse_money("N/A")
