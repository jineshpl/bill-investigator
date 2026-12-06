# Bill Investigator

Extracts line items from medical bills and EOBs with an LLM, verifies each record against its source text, and runs checks that flag possible billing problems worth asking about. Uses synthetic data only.

## Setup

```
uv sync
uv run pytest
```

OCR needs the Tesseract binary on your PATH: `sudo apt install tesseract-ocr` (Debian/Ubuntu) or `brew install tesseract` (macOS).

Set `ANTHROPIC_API_KEY` in `.env` for live runs. The default test run never calls the API.

## Running the eval

- Offline tests: `uv run pytest`
- Generate the corpus: `uv run python -m investigator.eval.generate eval_cases/medical_bill out/corpus`
- Live run (costs money): run `ant auth login` or set `ANTHROPIC_API_KEY`, then `uv run python -m investigator.eval --cache-mode record`. Try `--only <id>` first to see the per-case cost.
- Replay recorded responses (no API calls): `uv run python -m investigator.eval --cache-mode replay`
