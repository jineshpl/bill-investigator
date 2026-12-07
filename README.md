# Bill Investigator

Find questions worth asking about a medical bill. Load a bill (and the
insurer's explanation of benefits); a model extracts the line items, every
extracted fact is checked against the page it came from, and plain rules
flag duplicates, totals that don't add up, unusual units, balances above
what the EOB says you owe, and services the EOB never mentions. Every
finding cites the exact text it rests on.

This repository holds two implementations of the idea:

| Folder | What | Model |
|---|---|---|
| [`desktop/`](desktop/README.md) | Native desktop app in Rust (egui), with bundled samples, evidence viewer, letter drafting, and `bi-eval` for comparing local models | Runs **on your computer** via Ollama or any OpenAI-style local server (llama.cpp, LM Studio, vLLM) |
| `src/`, `tests/`, `eval_cases/` ([below](#python-pipeline)) | The original pipeline: extraction core, synthetic corpus generator, record/replay eval | Claude API |

Design notes and plans are in [`docs/`](docs/).

All names, accounts and amounts in samples and test data are made up. This
is a portfolio project, not legal, medical or financial advice.

## Python pipeline

Extracts line items from medical bills and EOBs with an LLM, verifies each record against its source text, and runs checks that flag possible billing problems worth asking about. Uses synthetic data only.

### Setup

```
uv sync
uv run pytest
```

OCR needs the Tesseract binary on your PATH: `sudo apt install tesseract-ocr` (Debian/Ubuntu) or `brew install tesseract` (macOS).

For live runs, run `ant auth login` or `export ANTHROPIC_API_KEY=...` in your shell. The default test run never calls the API.

### Running on your own documents

```
uv run python -m investigator run bill.pdf eob.pdf --cache-mode live
```

- Cache mode `replay` is the default and never calls the API; a request that was never recorded is an error. Use `--cache-mode live` to call the API, or `--cache-mode record` to call it and save the responses for later replays.
- Recorded responses are kept in your user cache dir, `~/.cache/bill-investigator/cassettes` (or `$XDG_CACHE_HOME/bill-investigator/cassettes`). Override it with `--cache-dir` or `INVESTIGATOR_CACHE_DIR`. Runs never write to `tests/cassettes`; only the eval uses that directory.
- Rendered pages and other intermediate files go under `work/` (change it with `--work-dir`). It is git-ignored; delete it whenever you like.

### Running the eval

- Offline tests: `uv run pytest`
- Generate the corpus: `uv run python -m investigator.eval.generate eval_cases/medical_bill out/corpus`
- Live run (costs money): run `ant auth login` or set `ANTHROPIC_API_KEY`, then `uv run python -m investigator.eval --cache-mode record`. Try `--only <id>` first to see the per-case cost.
- Replay recorded responses (no API calls): `uv run python -m investigator.eval --cache-mode replay`
- The eval reads and records its responses in `tests/cassettes` (change it with `--cache-dir`).
