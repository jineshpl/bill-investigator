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
- Never infer values that are not printed. Use null only when the field is not \
printed at all. A printed $0.00 (or 0.00) is a value: copy it.
- Extract only per-service rows. Never extract subtotal, page-total, \
carried-forward, balance-forward or summary rows ("total charges") as line items.
- Payment or adjustment rows that are not per-service belong in the header's \
payments/adjustments, not in line_items. A per-service row's own adjustment, \
payment or balance columns go in that line's fields.
- Header grounding: for the header, `page` and `source_text` must point to the \
totals block (usually on the last page), copied verbatim and containing the \
printed total amounts. Non-money identity fields such as provider, payer, \
account number and dates may be taken from anywhere in the document. Any header \
money field that is not printed in that totals block must be null.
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

UPCODING = """\
You are given the outpatient visit (E/M) lines from a medical bill, with the \
other services printed for the same dates as context. Decide whether the \
billed visit level looks unusually high compared with the other services \
shown, such that it would be reasonable to ask the provider how the level was \
chosen. You cannot see the medical record, so most visit levels are \
unremarkable. Set `concern` to true only when the printed information gives a \
specific reason to ask. In `reason`, write one or two neutral sentences \
describing what is printed. Do not accuse anyone, and do not state that \
anything is wrong.
"""
