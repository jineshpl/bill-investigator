# Bill Investigator

Extracts line items from medical bills and EOBs with an LLM, verifies each record against its source text, and runs checks that flag possible billing problems worth asking about. Uses synthetic data only.

## Setup

```
uv sync
uv run pytest
```

OCR needs the Tesseract binary on your PATH: `sudo apt install tesseract-ocr` (Debian/Ubuntu) or `brew install tesseract` (macOS).

For live runs, run `ant auth login` or `export ANTHROPIC_API_KEY=...` in your shell. The default test run never calls the API.

## Running on your own documents

```
uv run python -m investigator run bill.pdf eob.pdf --cache-mode live
```

- Cache mode `replay` is the default and never calls the API; a request that was never recorded is an error. Use `--cache-mode live` to call the API, or `--cache-mode record` to call it and save the responses for later replays.
- Recorded responses are kept in your user cache dir, `~/.cache/bill-investigator/cassettes` (or `$XDG_CACHE_HOME/bill-investigator/cassettes`). Override it with `--cache-dir` or `INVESTIGATOR_CACHE_DIR`. Runs never write to `tests/cassettes`; only the eval uses that directory.
- Rendered pages and other intermediate files go under `work/` (change it with `--work-dir`). It is git-ignored; delete it whenever you like.

## Running the eval

- Offline tests: `uv run pytest`
- Generate the corpus: `uv run python -m investigator.eval.generate eval_cases/medical_bill out/corpus`
- Live run (costs money): run `ant auth login` or set `ANTHROPIC_API_KEY`, then `uv run python -m investigator.eval --cache-mode record`. Try `--only <id>` first to see the per-case cost.
- Replay recorded responses (no API calls): `uv run python -m investigator.eval --cache-mode replay`
- The eval reads and records its responses in `tests/cassettes` (change it with `--cache-dir`).
