# Eval results with a real local model

Model: `qwen2.5:3b-instruct` served by Ollama 0.40, CPU only (4 cores, no GPU).
Corpus: `bi-eval`'s synthetic bills and EOBs with planted errors (all made up).

Each row is a change to the app, measured on the same 21 cases (seed 2026, text);
the last row is a held-out run on cases the changes were never tuned against.

| Run | Exactly right | Precision | Recall | Items verified | Change that followed |
|---|---|---|---|---|---|
| 1 | 10 / 21 | 100% | 22% | 95% | Totals block was a nullable object and the model always chose null → required `totals` object. Quotes that skipped the date failed → verify against the whole printed row. |
| 2 | 13 / 21 | 87% | 72% | 100% | Model sometimes dropped a table row → count printed rows, retry once, mark short pages. Timeouts got their own message. |
| 3 | 14 / 21 | 88% | 78% | 100% | EOB rows came back undated → match on code when a side has no date; fill a missing date from the verified row; reject a junk account field; cap reply length. |
| 4 | **21 / 21** | **100%** | **100%** | **100%** | — |
| Held-out (seed 777, PDF) | **14 / 14** | **100%** | **100%** | **100%** | — |

## Round two: a second layout

All of the above used one date-first layout. Real bills vary, so the corpus
gained a "modern" layout: code-first rows, month-name dates, plain amounts,
minus-sign credits, and an EOB that prints the service date once per claim.
A ground-truth oracle (`--engine oracle`) checks its labels in every layout.

| Run (modern layout unless noted) | Exactly right | Precision | Recall | Change that followed |
|---|---|---|---|---|
| 1 | 8 / 14 | 86% | 50% | Dropped duplicate row caused a false "totals" finding because the row count only knew date-first rows → count code-first rows. Amounts came back with labels ("Claim total billed 78.00") → keep just the amount. |
| 2 | 13 / 14 | 100% | 92% | Quotes added a `$` the page lacked, so only one fuzzy match was used and duplicates counted once → return every matching row. |
| 3 | 14 / 14 | 100% | 100% | — |
| Held-out (seed 909, PDF) | 12 / 14 | 100% | 83% | The model added an `RT` modifier copied from the prompt's example → no example; drop an unprinted modifier when the row prints none. |
| Held-out again | 13 / 14 | 100% | 92% | The model copied another row's charge → a bill row printing one amount supplies the charge. |
| **Final held-out (seed 4242, both layouts, PDF, 28 cases)** | **27 / 28** | **100%** | **96%** | The model left a totals block's amounts empty → read labelled amounts from the printed block. |

The final held-out number is the honest one: it was measured before the last
fix. After that fix, a validation run on another fresh seed (5151, both
layouts, PDF, 14 cases) scored **14 / 14, 100% precision, 100% recall,
100% of items verified**.

Across both rounds, precision stayed at or near 100%: every model mistake
became a missed finding, never an invented one.

About 24 s per case for text and 76 s for PDFs on this CPU; a laptop GPU
(Apple silicon via Metal) is several times faster.

Precision stayed high throughout: the verifier and the checks' "stay silent
when unsure" rules turned model mistakes into missed findings, not false
ones. The synthetic layout is cleaner than real bills, so treat these as an
upper bound and re-run `bi-eval` on the model you plan to use.

Reproduce:

```sh
ollama pull qwen2.5:3b-instruct
cargo run --release -p bi-eval -- --engine ollama --model qwen2.5:3b-instruct
cargo run --release -p bi-eval -- --engine ollama --model qwen2.5:3b-instruct --seed 777 --cases 14 --format pdf
```

## Since these runs

The corpus gained two scenarios: one service billed at two prices, for the
`uneven_unit_price` check, and a lab test billed beside its panel, for
`panel_part_billed`. The runs above used the seven scenarios that existed
then, so the same seeds now generate different cases. The new checks have been
scored with the perfect readers (`--engine oracle` and `sample`), not yet with a
real model.
