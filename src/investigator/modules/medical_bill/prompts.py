_COMMON = """\
Extract structured data from this document.
- Extract every line item from every page. Line items continue across pages; \
do not stop at the first page, and do not skip rows.
- Set `page` to the 1-based page number where the row appears.
- Copy `source_text` verbatim: the full printed row exactly as it appears, \
including the date, code, description and amounts.
- Copy every amount exactly as printed (for example "$1,234.00", "(50.00)", \
"50.00 CR"). Do not normalize, round or compute amounts.
- Put modifiers (for example "59", "RT", "LT") in `modifiers`, never in `code`.
- Never infer values that are not printed. Use null for anything missing.
- Totals usually appear on the last page; read them into the header.
"""

BILL = (
    "This document is a medical bill from a provider.\n"
    + _COMMON
    + """\
- Set `is_itemized` to false when no per-service lines are printed (a \
summary-only bill); in that case return an empty `line_items` list.
- Set `code_type` to CPT, HCPCS, REV or OTHER only when it is clear from the \
printed code; otherwise null.
"""
)

EOB = (
    "This document is an Explanation of Benefits (EOB) from a health plan.\n"
    + _COMMON
    + """\
- Copy remark or reason codes printed for a line into `remark_codes`.
- A denied line may show $0.00 plan paid with the whole amount not covered; \
extract it like any other line.
"""
)
