# Goal

Build **Bill Investigator Desktop**: a native Rust desktop app that investigates a
medical bill (and optional insurance EOB) entirely on a **local model**.

Load a bill → extract line items with a local model through Ollama → verify every
extracted record against the document text → run deterministic checks → show
findings with the exact evidence, and export a report. No document leaves the machine.

## Parts (each tested and committed)
1. Workspace, CI, goal.
2. `bi-core` domain model + money parsing.
3. `bi-core` grounding verifier (record must be found on the page; amounts, code, date, units checked against the page window).
4. `bi-core` checks: duplicate_charge, totals_dont_add_up, units_outlier, summary_bill_only.
5. `bi-core` bill↔EOB matching and checks: bill_eob_amount_mismatch, billed_not_on_eob, payment_not_credited.
6. `bi-core` ingest: plain text and text-layer PDFs.
7. `bi-llm`: backend trait, Ollama client with JSON-schema structured output, mock backend, record/replay cache.
8. `bi-core` pipeline: classify → extract → verify → check → report (JSON + Markdown).
9. App: egui UI (open files, settings for Ollama URL/model, run in background, findings with evidence, export).
10. Bundled synthetic samples + end-to-end tests with a mock model; README.

## Rules
- Synthetic data only. No real PHI anywhere.
- Wording is neutral: "may be worth asking about", never accusations.
- A finding cites only verified records.
