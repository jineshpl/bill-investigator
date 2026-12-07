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
