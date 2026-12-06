# M1 follow-ups

Items reviewed during Milestone 1 and deliberately deferred.

## Before / during the first live record run (Task 14)
- Run `uv run python -m investigator.eval --cache-mode record --only clean-01`, then the full corpus; commit `tests/cassettes/`.
- Measure how often strict line verification rejects correct extractions: date formats such as "Oct 13, 2026" or `10-13-2026`, units printed as `1.00`, a model filling units where the bill has no units column. Widen `parse_date` and the units token match if it does.
- PDFs are sent as raw base64 with no size cap; large scanned PDFs may exceed API limits.

## Accuracy
- Cost uses the default model's price even when a fallback model served the turn.
- `_money_values` ignores sign, so a credit extracted as a positive charge still verifies.
- `totals_dont_add_up` can blame the bill when the model misses a line; consider a completeness heuristic.
- `duplicate_charge` printed-row count ignores modifiers (rare false positive).
- Photo variants: OCR misreads now leave lines unconfirmed (recall drop; not gated).
- Totals use only the first bill header.

## Robustness / hygiene
- Cache key hashes JPEG bytes; a Pillow/libjpeg upgrade can invalidate image cassettes.
- Cassette writes are not atomic.
- OCR errors are not wrapped in IngestError; no page cap.
- CI: no branch filter, permissions block or timeout; actions pinned to tags.
- ruff: remaining issues are import order / style only.
