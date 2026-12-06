# Bill Investigator, Milestone 1 (Pipeline and Evaluation) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A command-line pipeline that ingests a medical bill and EOB, extracts typed line items with Claude, verifies every cited snippet against an independent text layer, runs the medical-bill checks, and is scored by an eval suite of about 30 synthetic cases against the milestone-1 accuracy gates.

**Architecture:** A `core` package (ingest, model backend with record/replay cache, extraction runner, verifier, module registry, pipeline) plus one plug-in module, `modules/medical_bill` (schemas, bill-to-EOB matching, checks), plus an `eval` package (synthetic PDF generator, corpus, metrics, runner). There is no database and no UI in this milestone; the pipeline returns an in-memory `Case`.

**Tech Stack:** Python ≥3.12 (3.13 in dev env), uv, Pydantic v2, `anthropic` SDK, pdfplumber, pypdfium2, pytesseract plus the Tesseract binary, Pillow, OpenCV (`opencv-python-headless`) for deskew, reportlab, PyYAML, rapidfuzz, pytest.

**Spec:** `docs/specs/2026-12-06-bill-investigator-design.md`

## Roadmap (separate plans, written when each starts)

| Plan | Spec milestone | Builds on |
|---|---|---|
| **This plan** | 1. Pipeline and evaluation | — |
| M2 | 2. Timeline and letters (+ letter fact-consistency eval) | `Case`, `Finding`, `ModelBackend.generate` |
| M3 | 3. Web app (FastAPI, Jinja, HTMX, Tailwind) + SQLite case store (SQLModel) | `run_case` |
| M3.5 | Local backend (Ollama), bake-off, comparison report | `ModelBackend` protocol, eval runner |
| M4 | Polish and deploy: Docker, samples-only hosted demo with precomputed results, README | everything |
| M5 | Claim-denial module | `DisputeModule` protocol |

## Global Constraints

- Default model `claude-opus-5-5`. Thinking: omit the `thinking` parameter (always adaptive on this model). Effort is set **explicitly**: `low` for classification, `medium` for extraction, `high` for model-judged checks.
- No assistant prefill. Always check `stop_reason` before reading output; `"refusal"` raises `ModelRefusal`.
- The Claude API's citations feature is **not** used, because it is incompatible with structured outputs. Grounding comes from `source_text` plus the verifier.
- Every finding's evidence must reference only **verified** records. A finding citing an unverified record is a bug.
- Findings never say "you are owed" or "you will win." `possible_upcoding` is always worded as "worth asking about."
- Synthetic data only. No real PHI in the repo, fixtures, cassettes or logs.
- Money is `Decimal` everywhere after parsing. LLM-facing schemas carry amounts as printed strings (for example `"$1,234.00"`).
- Full AMA CPT descriptors are not bundled. `codes.csv` is a small hand-built subset.
- CI and the default `pytest` run never call the live API. Cache mode `replay` is the default, and a cache miss is an error.
- Milestone-1 gates (clean-PDF cases): 100% of findings have verified citations; each deterministic rule has precision ≥ 0.95 and recall ≥ 0.90; clean cases with no planted errors produce zero deterministic findings. Model-judged rules and photo cases are reported but not gated.

## Review Focus

1. **Multi-page bills.** Line items continue across pages and the totals appear on the last page. Every page must be extracted, and `totals_dont_add_up` must sum across pages. (Tests in Tasks 6 and 9.)
2. **Money formats.** Inputs like `"$1,234.00"`, `"1234"`, `"(50.00)"`, `"50.00 CR"` and `"-$50.00"` parse to the right signed `Decimal`, and the verifier matches a snippet whose printed form differs from the normalized value. (Tests in Tasks 1 and 3.)
3. **Legitimate repeats.** The same code on the same date with different modifiers (`-RT`/`-LT`, `-59`), or with units greater than 1 on one line, must **not** produce `duplicate_charge`. (Test in Task 8.)
4. **Denied or $0 EOB lines.** A line where the plan paid $0 and everything went to `not_covered` must still match its bill line and must not produce `payment_not_credited`. (Test in Task 9.)
5. **Junk input.** A document that is neither a bill nor an EOB, an empty or 0-page PDF, or an encrypted PDF must produce a clear `IngestError` or an `unrecognized` document kind, never a crash or invented findings. (Tests in Tasks 2 and 5.)

---

### Task 1: Project scaffold and core data models

**Files:**
- Create: `pyproject.toml`, `src/investigator/__init__.py`, `src/investigator/core/__init__.py`, `src/investigator/core/models.py`, `src/investigator/core/money.py`, `.gitignore` (ignore `data/`, `.env`), `README.md` (one paragraph plus setup)
- Test: `tests/core/test_models.py`, `tests/core/test_money.py`

**Interfaces:**
- Produces:
  - `parse_money(s: str | None) -> Decimal | None`: strips `$`, commas and spaces. `(x)`, a leading `-`, or a trailing `CR` means negative. `None` or an empty string gives `None`. Anything else that doesn't parse raises `ValueError`.
  - `class Page(BaseModel)`: `doc_id: str`, `number: int` (1-based), `image_path: Path`, `text: str`, `text_source: Literal["pdf", "ocr"]`
  - `class Document(BaseModel)`: `id: str`, `path: Path`, `media_type: Literal["application/pdf", "image/png", "image/jpeg", "text/plain"]`, `pages: list[Page]`, `kind: str | None = None`
  - `class SourceRef(BaseModel)`: `doc_id: str`, `page: int`, `source_text: str`
  - `class Record(BaseModel)`: `id: str`, `doc_id: str`, `type: str` (for example `"bill_line"`), `data: dict[str, Any]`, `source: SourceRef`, `verified: bool = False`, `verify_note: str | None = None`
  - `class Finding(BaseModel)`: `rule_id: str`, `severity: Literal["high", "medium", "low"]`, `title: str`, `explanation: str`, `dollar_impact: Decimal | None`, `evidence: list[str]` (record ids, at least 1), `confidence: Literal["deterministic", "model_judged"]`
  - `class Case(BaseModel)`: `id: str`, `module_id: str | None`, `documents: list[Document]`, `records: list[Record]`, `findings: list[Finding]`, `usage: Usage`, plus `def record(self, id: str) -> Record`
  - `class Usage(BaseModel)`: `input_tokens: int = 0`, `output_tokens: int = 0`, `cost_usd: Decimal = Decimal(0)`, plus `__add__`

- [ ] **Step 1: Set up the project.** Run `uv init --package`, add the dependencies from Tech Stack plus pytest, and set `pythonpath`/`testpaths` in `pyproject.toml`. Check: `uv run pytest` reports "no tests ran".
- [ ] **Step 2: Write the failing tests.**

```python
@pytest.mark.parametrize("s,expected", [
    ("$1,234.00", Decimal("1234.00")), ("1234", Decimal("1234")),
    ("(50.00)", Decimal("-50.00")), ("50.00 CR", Decimal("-50.00")),
    ("-$50.00", Decimal("-50.00")), ("$0.00", Decimal("0.00")),
    (None, None), ("", None)])
def test_parse_money(s, expected): assert parse_money(s) == expected

def test_parse_money_rejects_text():
    with pytest.raises(ValueError): parse_money("N/A")

def test_finding_requires_evidence():
    with pytest.raises(ValidationError):
        Finding(rule_id="x", severity="low", title="t", explanation="e",
                dollar_impact=None, evidence=[], confidence="deterministic")

def test_usage_adds():
    assert (Usage(input_tokens=1, cost_usd=Decimal("0.1")) + Usage(input_tokens=2, cost_usd=Decimal("0.2"))) \
        == Usage(input_tokens=3, cost_usd=Decimal("0.3"))
```

- [ ] **Step 3: Run the tests.** `uv run pytest tests/core -v` should FAIL with import errors.
- [ ] **Step 4: Implement `money.py` and `models.py`** with the interfaces above. `evidence` uses `Field(min_length=1)`.
- [ ] **Step 5: Run the tests.** `uv run pytest tests/core -v` should PASS.
- [ ] **Step 6: Commit.** `git init` (first task only), then `git add -A && git commit -m "feat: project scaffold, core models, money parsing"`.

### Task 2: Ingest (pages and text layers)

**Files:**
- Create: `src/investigator/core/ingest.py`
- Test: `tests/core/test_ingest.py`, plus `tests/fixtures/make_fixtures.py` (builds tiny PDFs and PNGs at test time with reportlab and Pillow, so no binaries are committed)

**Interfaces:**
- Consumes: `Document`, `Page` (Task 1)
- Produces:
  - `class IngestError(Exception)`
  - `ingest(path: Path, doc_id: str, work_dir: Path) -> Document`. For a PDF, render each page to a PNG at 200 DPI with pypdfium2. Use pdfplumber text when the page has at least 20 non-space characters (`text_source="pdf"`); otherwise OCR. For an image, there's one page, OCR'd.
  - `preprocess_for_ocr(img: PIL.Image.Image) -> PIL.Image.Image`: grayscale, deskew (OpenCV `minAreaRect` on the thresholded ink), then Otsu threshold.
  - `ocr(img) -> str`: `pytesseract.image_to_string(preprocess_for_ocr(img), config="--psm 6")`

- [ ] **Step 1: Write the failing tests.**
  - `test_text_pdf_uses_pdf_layer`: a 2-page reportlab PDF containing "TOTAL CHARGES $500.00" on page 2 gives `len(doc.pages) == 2`, `pages[1].text_source == "pdf"`, `"$500.00" in pages[1].text`, and both PNGs exist.
  - `test_image_only_pdf_falls_back_to_ocr`: a PDF that only embeds an image of text gives `text_source == "ocr"` and `"500.00"` in the text.
  - `test_rotated_photo_ocr`: text rendered into a PNG and rotated 4° gives `"500.00"` in the OCR text.
  - `test_empty_pdf_raises`, `test_encrypted_pdf_raises`, `test_unsupported_extension_raises` (`.docx`): each raises `IngestError` with a human-readable message. (Review Focus 5)
- [ ] **Step 2: Run the tests.** `uv run pytest tests/core/test_ingest.py -v` should FAIL.
- [ ] **Step 3: Implement `ingest.py`.** Wrap pypdfium2 and pdfplumber exceptions in `IngestError`. Check for the encrypted flag before rendering.
- [ ] **Step 4: Run the tests.** They should PASS. They need the `tesseract` binary; if it's missing, apt-install `tesseract-ocr` and note that in the README.
- [ ] **Step 5: Commit.** `feat: ingest with pdf text layer and OCR fallback`

### Task 3: Verifier

**Files:**
- Create: `src/investigator/core/verify.py`
- Test: `tests/core/test_verify.py`

**Interfaces:**
- Consumes: `Record`, `Document`, `parse_money`
- Produces:
  - `normalize(s: str) -> str`: lowercase, collapse whitespace, unify dashes and quotes.
  - `verify_record(record: Record, doc: Document, money_fields: list[str], threshold: int = 90) -> Record`: returns a copy with `verified` and `verify_note` set.
    - Rule 1: `rapidfuzz.fuzz.partial_ratio(normalize(source_text), normalize(page.text)) >= threshold` on the page the record names.
    - Rule 2: every non-null field in `money_fields` has its `parse_money` value present among the money tokens parsed from `source_text`.
    - Both rules must hold. `verify_note` names whichever failed.
  - `verify_all(records: list[Record], docs: dict[str, Document], money_fields_by_type: dict[str, list[str]]) -> list[Record]`

- [ ] **Step 1: Write the failing tests.**
  - `test_exact_snippet_verifies`
  - `test_ocr_noise_still_verifies`: page text `"99213 0FFICE VISIT 1 $180.00"` against snippet `"99213 OFFICE VISIT 1 $180.00"` gives `verified is True`.
  - `test_invented_snippet_fails`: the snippet is not on the page, so `verified is False` and `"not found" in verify_note`.
  - `test_wrong_page_fails`: the snippet exists only on page 2 but the record says page 1, so the record fails.
  - `test_amount_mismatch_fails`: the snippet contains `$180.00` but `data["charge"]="$810.00"`, so the record fails and `verify_note` names `charge`.
  - `test_amount_format_differs_but_verifies`: the snippet shows `"1,234.00"` and the field is `"$1234"`, so the record verifies. (Review Focus 2)
- [ ] **Step 2: Run the tests.** They should FAIL.
- [ ] **Step 3: Implement.** Money tokens are taken from `source_text` with the regex `\(?-?\$?\d[\d,]*\.?\d*\)?(\s?CR)?`, then passed through `parse_money`, ignoring tokens that fail to parse.
- [ ] **Step 4: Run the tests.** They should PASS.
- [ ] **Step 5: Commit.** `feat: deterministic source verifier`

### Task 4: Model backend, Claude implementation and record/replay cache

**Files:**
- Create: `src/investigator/core/backend.py`, `src/investigator/core/claude_backend.py`, `src/investigator/core/cache.py`
- Test: `tests/core/test_cache.py`, `tests/core/test_claude_backend.py`

**Interfaces:**
- Consumes: `Document`, `Usage`
- Produces:
  - `Effort = Literal["low", "medium", "high"]`
  - `@dataclass class ModelResult(Generic[T])`: `value: T`, `usage: Usage`
  - `class ModelRefusal(Exception)`, `class CacheMiss(Exception)`
  - `class ModelBackend(Protocol)`:
    - `name: str`
    - `def extract(self, doc: Document, schema: type[T], instructions: str, effort: Effort) -> ModelResult[T]`
    - `def generate(self, instructions: str, inputs: str, effort: Effort) -> ModelResult[str]`
  - `class ClaudeBackend`: `__init__(self, client: anthropic.Anthropic | None = None, model: str = "claude-opus-5-5")`
  - `class CachingBackend(ModelBackend)`: `__init__(self, inner: ModelBackend, cache_dir: Path, mode: Literal["live", "record", "replay"])`
  - `backend_from_env() -> ModelBackend`: reads `INVESTIGATOR_CACHE_MODE` (default `replay`) and `INVESTIGATOR_CACHE_DIR` (default `tests/cassettes`).

- [ ] **Step 1: Write the failing tests.**
  - `test_replay_hit_returns_stored`: record with a `FakeBackend` that counts calls, then replay with a fresh `FakeBackend`. The value is equal and the second fake's call count is 0.
  - `test_replay_miss_raises`: replaying a request that was never recorded raises `CacheMiss`.
  - `test_key_changes_with_inputs`: changing the instructions, the schema, the effort or the document bytes produces a different cache file.
  - `test_claude_extract_builds_request`: using a stub client whose `messages.parse` captures its kwargs, assert that `model == "claude-opus-5-5"`, `output_config == {"effort": "medium"}`, `output_format is Schema`, the first content block is `{"type": "document", "source": {"type": "base64", "media_type": "application/pdf", ...}}` for a PDF (`image` blocks, one per page, for images), and `"thinking"` is not in the kwargs.
  - `test_claude_refusal_raises`: the stub returns `stop_reason="refusal"`, so `ModelRefusal` is raised.
  - `test_cost_computed`: 1,000,000 input and 1,000,000 output tokens give `cost_usd == Decimal("24")` (Opus 5.5 pricing is $4 per million input tokens and $20 per million output tokens; keep this in a `PRICES` dict per model).
- [ ] **Step 2: Run the tests.** They should FAIL.
- [ ] **Step 3: Implement.**
  - **ClaudeBackend:** call `client.messages.parse(model=..., max_tokens=16000, system=instructions, cache_control={"type": "ephemeral"}, output_config={"effort": effort}, output_format=schema, messages=[{"role": "user", "content": [doc_block, {"type": "text", "text": "Extract per the schema."}]}])` and read `response.parsed_output`.
  - **Refusal fallbacks (spec section 8):** if the installed SDK exposes `client.beta.messages.parse`, use it with `betas=["server-side-fallback-2026-07-01"], fallbacks="default"`. Otherwise use the non-beta call and leave a `# TODO(fallbacks)` comment. Check the installed SDK rather than guessing.
  - **`generate`:** uses `client.messages.create` and returns the joined text blocks.
  - **Cache key:** `sha256` of the JSON `[backend.name, schema.model_json_schema(), instructions, effort, sha256(doc bytes)]`. Store files as `<key>.json` holding the serialized value and the usage.
- [ ] **Step 4: Run the tests.** They should PASS.
- [ ] **Step 5: Live smoke test (manual, costs a few cents).** With `INVESTIGATOR_CACHE_MODE=record`, run `uv run python -m investigator.core.claude_backend tests/fixtures/<generated-bill>.pdf` (add a tiny `__main__` that extracts a `{"title": str}` schema). Expected: valid output and a printed cost.
- [ ] **Step 6: Commit.** `feat: model backend protocol, Claude backend, record/replay cache`

### Task 5: Module interface, registry and classification

**Files:**
- Create: `src/investigator/core/module.py`, `src/investigator/core/registry.py`, `src/investigator/core/classify.py`
- Test: `tests/core/test_registry.py`, `tests/core/test_classify.py`

**Interfaces:**
- Consumes: `ModelBackend`, `Document`, `Case`, `Finding`
- Produces:
  - `class Check(Protocol)`: `id: str`, `kind: Literal["deterministic", "model"]`, `def run(self, case: Case, backend: ModelBackend | None) -> list[Finding]`
  - `class DisputeModule(Protocol)`:
    - `id: str`, `document_kinds: list[str]`
    - `def extraction_schemas(self) -> dict[str, type[BaseModel]]` (keyed by document kind)
    - `def records_from_extraction(self, doc: Document, extraction: BaseModel) -> list[Record]`
    - `def money_fields(self) -> dict[str, list[str]]` (keyed by record type)
    - `def checks(self) -> list[Check]`
    - `def eval_cases_dir(self) -> Path`
    - Timeline and letter hooks are added in M2.
  - `register(module: DisputeModule) -> None`, `get_module(id: str) -> DisputeModule`, `module_for_kinds(kinds: set[str]) -> DisputeModule | None`
  - `class Classification(BaseModel)`: `kind: str`, `reason: str`
  - `classify(doc: Document, backend: ModelBackend, known_kinds: list[str]) -> str`: returns one of `known_kinds` or `"unrecognized"`, with effort `low`. The instructions list the known kinds and tell the model to answer `"unrecognized"` otherwise; any answer outside the list is coerced to `"unrecognized"`.

- [ ] **Step 1: Write the failing tests.**
  - `test_module_for_kinds`: a dummy module with `{"eob", "itemized_bill"}` is selected for `{"eob"}`, and `None` is returned for `{"denial_letter"}`.
  - `test_classify_coerces_unknown`: a fake backend answering `"menu"` gives `"unrecognized"`. (Review Focus 5)
  - `test_core_does_not_import_modules`: grepping for `"investigator.modules"` in `src/investigator/core` finds nothing (the plug-in boundary from the spec).
- [ ] **Step 2: Run the tests.** They should FAIL.
- [ ] **Step 3: Implement.** The registry is a module-level dict. `investigator/modules/__init__.py` (Task 6) calls `register` on import. Core never imports it, which the test above enforces.
- [ ] **Step 4: Run the tests.** They should PASS.
- [ ] **Step 5: Commit.** `feat: dispute module protocol, registry, document classification`

### Task 6: Medical bill schemas and extraction

**Files:**
- Create: `src/investigator/modules/__init__.py`, `src/investigator/modules/medical_bill/__init__.py`, `.../schemas.py`, `.../module.py`, `.../prompts.py`, `src/investigator/core/extract.py`
- Test: `tests/modules/medical_bill/test_extraction.py`

**Interfaces:**
- Consumes: `DisputeModule`, `ModelBackend`, `Record`, `SourceRef`
- Produces:
  - **Schemas** (amounts are printed strings, and every item has `page: int` and `source_text: str`):
    - `BillLineItem`: `date_of_service: str`, `code: str | None`, `modifiers: list[str]`, `code_type: Literal["CPT", "HCPCS", "REV", "OTHER"] | None`, `description: str`, `units: int | None`, `charge: str`, `adjustment: str | None`, `payment: str | None`, `line_balance: str | None`
    - `BillHeader`: `provider: str`, `account_number: str | None`, `statement_date: str | None`, `total_charges: str | None`, `adjustments: str | None`, `payments: str | None`, `balance_due: str | None`
    - `BillExtraction`: `header: BillHeader`, `is_itemized: bool`, `line_items: list[BillLineItem]`
    - `EobLineItem`: `date_of_service: str`, `code: str | None`, `modifiers: list[str]`, `billed: str`, `allowed: str | None`, `plan_paid: str | None`, `deductible: str | None`, `copay: str | None`, `coinsurance: str | None`, `not_covered: str | None`, `patient_responsibility: str | None`, `remark_codes: list[str]`
    - `EobHeader`: `payer: str`, `claim_number: str | None`, `processed_date: str | None`, `total_billed: str | None`, `total_plan_paid: str | None`, `total_patient_responsibility: str | None`
    - `EobExtraction`: `header: EobHeader`, `line_items: list[EobLineItem]`
  - **Document kinds:** `itemized_bill`, `summary_bill`, `eob`. `summary_bill` uses `BillExtraction` with `is_itemized=False`.
  - **Record types:** `bill_header`, `bill_line`, `eob_header`, `eob_line`. Record ids are `f"{doc_id}:{type}:{index}"`.
  - **`money_fields()`:** for `bill_line`, `["charge", "adjustment", "payment", "line_balance"]`; for `eob_line`, `["billed", "plan_paid", "patient_responsibility"]`; header totals for the header types.
  - `MedicalBillModule` instance `medical_bill`, registered in `modules/__init__.py`
  - `extract_document(doc: Document, module: DisputeModule, backend: ModelBackend) -> tuple[list[Record], Usage]` in `core/extract.py`, effort `medium`

- [ ] **Step 1: Write the failing tests.**
  - `test_records_from_extraction`: a hand-built `BillExtraction` with 2 lines on pages 1 and 2 gives 3 records with the ids `"d1:bill_header:0"`, `"d1:bill_line:0"` and `"d1:bill_line:1"`, each `source.page` matching its item.
  - `test_extract_document_with_fake_backend`: the fake returns a canned `EobExtraction`, so the record types are as expected and the usage is passed through.
  - `test_prompt_mentions_every_page`: `prompts.BILL` contains "every page" and "verbatim" (Review Focus 1: the prompt must require all pages and verbatim snippets).
- [ ] **Step 2: Run the tests.** They should FAIL.
- [ ] **Step 3: Implement.** The prompts instruct the model to:
  - extract every line item from every page;
  - copy `source_text` verbatim as the full printed row;
  - copy amounts exactly as printed;
  - put modifiers in `modifiers`, not in `code`;
  - never infer values that aren't printed (use `null` instead).
- [ ] **Step 4: Run the tests.** They should PASS.
- [ ] **Step 5: Commit.** `feat: medical bill schemas, prompts, extraction runner`

### Task 7: Bill-to-EOB line matching

**Files:**
- Create: `src/investigator/modules/medical_bill/matching.py`
- Test: `tests/modules/medical_bill/test_matching.py`

**Interfaces:**
- Consumes: `Record`, `parse_money`
- Produces:
  - `@dataclass class Match`: `bill: Record`, `eob: Record | None`, `method: Literal["date_code", "date_amount", "none"]`
  - `match_lines(bill_lines: list[Record], eob_lines: list[Record]) -> list[Match]`: one `Match` per bill line. Matching is one-to-one. It tries an exact date plus code plus modifiers first, then the date plus billed amount equal to the charge. It logs a warning for each `date_amount` fallback.
  - `parse_date(s: str) -> date | None`: accepts `MM/DD/YYYY`, `MM/DD/YY` and `YYYY-MM-DD`.

- [ ] **Step 1: Write the failing tests.**
  - `test_match_by_date_code`
  - `test_fallback_by_amount_when_code_missing`
  - `test_one_to_one`: two identical bill lines and one EOB line give one match and one `"none"`.
  - `test_modifiers_distinguish`: bill lines `73560-RT` and `73560-LT` each match their own EOB line. (Review Focus 3)
  - `test_denied_line_still_matches`: an EOB line with `plan_paid="$0.00"` and `not_covered="$250.00"` matches by date and code. (Review Focus 4)
- [ ] **Step 2: Run the tests.** They should FAIL.
- [ ] **Step 3: Implement.** Run two passes over the unmatched EOB lines, tracking which have been used.
- [ ] **Step 4: Run the tests.** They should PASS.
- [ ] **Step 5: Commit.** `feat: bill-to-EOB line matching`

### Task 8: Deterministic checks on the bill alone

**Files:**
- Create: `src/investigator/modules/medical_bill/checks/__init__.py`, `.../checks/bill_only.py`, `src/investigator/modules/medical_bill/reference/codes.csv` (columns `code,code_type,short_description,max_units_per_day`; about 40 common codes, with short descriptions written in your own words)
- Test: `tests/modules/medical_bill/test_checks_bill_only.py`, plus `tests/modules/medical_bill/conftest.py` with a `make_case(bill_lines=..., bill_header=..., eob_lines=..., eob_header=...)` builder that creates verified records

**Interfaces:**
- Consumes: `Check`, `Case`, `Finding`, `Record`, `parse_money`
- Produces: the check classes `DuplicateCharge` (`duplicate_charge`), `TotalsDontAddUp` (`totals_dont_add_up`), `UnitsOutlier` (`units_outlier`) and `SummaryBillOnly` (`summary_bill_only`), all with `kind="deterministic"`, plus `verified_records(case, type) -> list[Record]` (the shared helper every check uses; it only returns verified records).

| Rule | Severity | `dollar_impact` | Evidence |
|---|---|---|---|
| `duplicate_charge`: same date, code, modifiers and charge appear on two or more lines | high | the duplicated charge amounts, excluding the first | all the involved lines |
| `totals_dont_add_up`: sum of line charges ≠ `total_charges` (tolerance $0.01), **or** `total_charges − adjustments − payments ≠ balance_due` | medium | absolute difference | the header and lines |
| `units_outlier`: units > `max_units_per_day` from the CSV | medium | `charge × (units − max) / units` | the line |
| `summary_bill_only`: `is_itemized` is false on a bill document | low | `None` | the header |

- [ ] **Step 1: Write the failing tests.** Write one positive and one negative test per rule, plus:
  - `test_duplicate_ignores_modifiers_and_units`: `73560-RT` and `73560-LT` on the same date, and a single line with `units=3`, give no `duplicate_charge`. (Review Focus 3)
  - `test_totals_sum_across_pages`: lines on pages 1 to 3 with the header on page 3, consistent, give no finding. (Review Focus 1)
  - `test_unverified_records_ignored`: a duplicate pair where one record has `verified=False` gives no finding.
  - `test_findings_cite_only_verified`: every `evidence` id in any finding has `case.record(id).verified is True`.
- [ ] **Step 2: Run the tests.** They should FAIL.
- [ ] **Step 3: Implement.** Explanations use neutral wording, for example "This charge appears twice on the same date…"
- [ ] **Step 4: Run the tests.** They should PASS.
- [ ] **Step 5: Commit.** `feat: bill-only deterministic checks`

### Task 9: Deterministic checks comparing the bill with the EOB

**Files:**
- Create: `src/investigator/modules/medical_bill/checks/bill_vs_eob.py`
- Test: `tests/modules/medical_bill/test_checks_bill_vs_eob.py`

**Interfaces:**
- Consumes: `match_lines`, `verified_records`, the `make_case` fixture
- Produces: `BillEobAmountMismatch` (`bill_eob_amount_mismatch`), `BilledNotOnEob` (`billed_not_on_eob`) and `PaymentNotCredited` (`payment_not_credited`)

| Rule | Logic | Severity | `dollar_impact` |
|---|---|---|---|
| `bill_eob_amount_mismatch` | **Claim level:** `balance_due` > EOB `total_patient_responsibility` + $0.01. **Line level** (only when the line has `line_balance`): matched line's `line_balance` > EOB `patient_responsibility` | high | the excess |
| `billed_not_on_eob` | the match method is `"none"` (only when an EOB document is present) | medium | that line's charge |
| `payment_not_credited` | EOB `total_plan_paid` > 0, but the bill's `payments` + `adjustments` < `total_plan_paid` − $0.01 (when the bill shows a payments field) | high | the shortfall |

- [ ] **Step 1: Write the failing tests.** Write a positive and a negative test per rule, plus:
  - `test_denied_line_no_payment_finding`: a matched line with `plan_paid=$0` and `not_covered=$250`, with the EOB total paid at $0, gives no `payment_not_credited`. (Review Focus 4)
  - `test_no_eob_document_skips_comparisons`: a bill-only case gives no findings from any rule in this task.
  - `test_line_level_only_when_line_balance_present`
- [ ] **Step 2: Run the tests.** They should FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run the tests.** They should PASS.
- [ ] **Step 5: Commit.** `feat: bill-vs-EOB deterministic checks`

### Task 10: Model-judged `possible_upcoding` check and pipeline

**Files:**
- Create: `src/investigator/modules/medical_bill/checks/upcoding.py`, `src/investigator/core/pipeline.py`, `src/investigator/__main__.py`
- Test: `tests/modules/medical_bill/test_upcoding.py`, `tests/core/test_pipeline.py`

**Interfaces:**
- Consumes: everything above
- Produces:
  - `PossibleUpcoding` (`possible_upcoding`, `kind="model"`): only E/M codes `99202`–`99215` (outpatient visit levels) on verified lines are considered; there's no model call when there are none. It calls `backend.extract` with a `UpcodingJudgement` schema (`concern: bool`, `reason: str`) and effort `high`, sending the line descriptions and any visit details on the bill. When `concern` is true, it emits a finding with `severity="low"`, `confidence="model_judged"`, `dollar_impact=None`, and a title that starts "Worth asking about:". It never asserts upcoding.
  - Because `extract` takes a `Document`, give the module a helper that builds the judgement input as a `text/plain` document. Add the `ClaudeBackend` branch that sends `text/plain` documents as a text block, with a test (`test_claude_text_plain_block`) in `tests/core/test_claude_backend.py`.
  - `run_case(paths: list[Path], backend: ModelBackend, work_dir: Path, case_id: str | None = None) -> Case`. The steps are: ingest → classify each document → `module_for_kinds` → extract each recognized document → `verify_all` → run all checks → sum usage.
    - Unrecognized documents stay in `case.documents` with `kind="unrecognized"` and produce no records.
    - If no module matches, return a `Case` with `module_id=None` and no findings.
  - CLI: `python -m investigator run <files...> [--cache-mode live|record|replay]` prints the findings table and the cost.

- [ ] **Step 1: Write the failing tests.**
  - `test_upcoding_skips_without_em_codes`: the fake backend is called 0 times.
  - `test_upcoding_wording`: the title starts with "Worth asking about:", and the text does not contain "fraud" or "overcharged".
  - `test_pipeline_end_to_end_fake`: `FakeBackend` returns canned classifications and extractions for a generated bill+EOB pair with a planted duplicate. The case contains exactly one `duplicate_charge`, every evidence record is verified, and `module_id == "medical_bill"`.
  - `test_pipeline_unrecognized_doc`: a "restaurant menu" PDF plus a valid bill gives the menu `kind == "unrecognized"`, no records from it, and no crash. (Review Focus 5)
  - `test_pipeline_invented_snippet_dropped`: the fake extraction includes a line whose `source_text` isn't on the page, so that record has `verified=False` and no finding cites it.
- [ ] **Step 2: Run the tests.** They should FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run the tests.** `uv run pytest -v` (the whole suite) should PASS.
- [ ] **Step 5: Commit.** `feat: upcoding check, end-to-end pipeline, CLI`

### Task 11: Synthetic document generator

**Files:**
- Create: `src/investigator/eval/__init__.py`, `.../spec.py`, `.../render_bill.py`, `.../render_eob.py`, `.../photo.py`, `.../generate.py`
- Test: `tests/eval/test_generate.py`

**Interfaces:**
- Produces:
  - `class CaseSpec(BaseModel)` (loaded from YAML):
    - `id: str`, `variant: Literal["clean_pdf", "photo"]`
    - `bill_style: Literal["itemized", "itemized_with_line_balances", "summary"]`
    - `provider`, `payer`, `lines: list[LineSpec]`
    - `eob: EobSpec | None`, `bill_payments: Decimal | None`
    - `planted: list[str]` (a rule id per planted error, repeats allowed), `totals_offset: Decimal = Decimal(0)`
    - `expected_findings: list[ExpectedFinding]`, where `ExpectedFinding` is `rule_id: str` plus `codes: list[str]`, used to match evidence
  - `LineSpec`: `date`, `code`, `modifiers`, `description`, `units`, `charge: Decimal`, plus the optional EOB values `allowed`, `plan_paid`, `patient_responsibility`, `not_covered`, `remark_codes`, and `omit_from_eob: bool = False`
  - `generate_case(spec: CaseSpec, out_dir: Path) -> list[Path]`: renders the bill PDF and (if present) the EOB PDF with reportlab. The bill's totals are computed from the lines **unless** `totals_dont_add_up` is planted, in which case `total_charges` is offset by a stated amount (`spec.totals_offset`). For `variant="photo"`, it rasterizes each page, then rotates it ±(1–5)°, adds Gaussian noise and blur, and lowers the contrast (in `photo.py`, with a fixed seed derived from `spec.id`), saving PNGs.
  - Long bills paginate at 25 lines per page, with totals on the last page.
  - CLI: `python -m investigator.eval.generate eval_cases/medical_bill/ out/`

- [ ] **Step 1: Write the failing tests.**
  - `test_generated_bill_text_has_lines`: for a 3-line spec, `ingest` on the output finds each code and charge in the page text.
  - `test_pagination`: a 40-line spec gives a 2-page bill with "TOTAL CHARGES" only on page 2.
  - `test_photo_variant_deterministic`: generating twice gives byte-identical PNGs.
  - `test_summary_style_has_no_line_items`: no line codes appear in the text.
- [ ] **Step 2: Run the tests.** They should FAIL.
- [ ] **Step 3: Implement.** Layouts should look plausibly realistic: a provider header block, a table with columns for date, code, description, units and charge, and a totals block. The EOB has a payer header, a claim number, and line columns for billed, allowed, plan paid, deductible, copay, coinsurance, not covered and your responsibility. Every name, address and number is fictional.
- [ ] **Step 4: Run the tests.** They should PASS.
- [ ] **Step 5: Commit.** `feat: synthetic bill/EOB generator with photo variants`

### Task 12: Eval corpus

**Files:**
- Create: `eval_cases/medical_bill/*.yaml` (about 30 files) and `eval_cases/medical_bill/README.md` (one line per case: id, variant, planted errors)

**Composition (fixed):**

| Group | Count | Content |
|---|---|---|
| Clean, no errors | 6 | 2 itemized, 2 itemized with line balances, 1 with a 40-line multi-page bill, 1 with RT/LT modifiers and multi-unit lines (the Review Focus 1 and 3 traps) |
| One planted error each (clean PDF) | 14 | 2 for each deterministic rule in Tasks 8 and 9 (7 rules) |
| Multiple errors (clean PDF) | 4 | 2–3 rules combined, including one with a denied line (Review Focus 4) |
| Upcoding bait | 2 | `99215` with a description of a brief visit; one control with `99213` and a plausible description |
| Photo variants | 4 | copies of 4 of the cases above as `variant: photo` |

- [ ] **Step 1: Write the specs.** Write `test_corpus_valid` in `tests/eval/test_corpus.py`: every YAML loads as a `CaseSpec`; every planted rule has at least one matching `expected_findings` entry; and the group counts match the table above.
- [ ] **Step 2: Run the test.** `uv run pytest tests/eval/test_corpus.py -v` should PASS.
- [ ] **Step 3: Generate the corpus.** Run `uv run python -m investigator.eval.generate eval_cases/medical_bill/ out/corpus/`, then open three PDFs and one photo and look at them. They should be legible and realistic.
- [ ] **Step 4: Commit.** `feat: medical bill eval corpus (30 cases)`. The YAML is committed; `out/` is gitignored.

### Task 13: Eval metrics, runner and gates

**Files:**
- Create: `src/investigator/eval/metrics.py`, `src/investigator/eval/run.py`, `src/investigator/eval/__main__.py`
- Test: `tests/eval/test_metrics.py`

**Interfaces:**
- Consumes: `run_case`, `generate_case`, `CaseSpec`, `Case`
- Produces:
  - `score_case(spec: CaseSpec, case: Case) -> CaseScore`. A predicted finding is a **true positive** when an unused expected finding has the same `rule_id` and its `codes` are a subset of the codes on the finding's evidence records. Unmatched predictions are false positives; unmatched expectations are false negatives.
    - `CaseScore` holds: `tp`, `fp` and `fn` counts per rule; `citations_total`; `citations_verified`; `extraction` (field accuracy, comparing extracted line `(date, code, charge)` triples to the spec's lines); `usage`; and `seconds`.
  - `aggregate(scores: list[tuple[CaseSpec, CaseScore]]) -> Report`. The report contains:
    - per-rule precision and recall, split by `variant`;
    - the citation verification rate;
    - zero false positives from deterministic rules on clean no-error cases;
    - extraction accuracy;
    - total and mean cost and latency;
    - `gates: dict[str, bool]` and `passed: bool`. Only the clean-PDF deterministic gates from Global Constraints count toward `passed`.
  - CLI: `python -m investigator.eval [--cases eval_cases/medical_bill] [--cache-mode replay|record|live] [--only ID ...]`. It writes `out/eval/report.json` and prints a summary table. The exit code is 1 if `passed` is false.

- [ ] **Step 1: Write the failing tests.**
  - `test_tp_requires_matching_codes`: a predicted `duplicate_charge` on the wrong code is one false positive plus one false negative.
  - `test_precision_recall_math`: a hand-built set of scores gives the expected numbers.
  - `test_gate_fails_on_clean_case_fp`: one deterministic finding on a clean no-error case makes `passed is False`.
  - `test_photo_not_gated`: zero recall on photo cases with perfect clean-PDF scores still gives `passed is True`.
  - `test_citation_gate`: any unverified citation makes `passed is False`.
- [ ] **Step 2: Run the tests.** They should FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run the tests.** They should PASS.
- [ ] **Step 5: Commit.** `feat: eval metrics, gates, runner`

### Task 14: Live baseline run, tuning and recorded cassettes

**Files:**
- Modify: `prompts.py` and check thresholds as tuning requires
- Create: `tests/cassettes/*.json` (recorded responses), `docs/eval/m1-baseline.md`

- [ ] **Step 1: Estimate the cost.** Run the eval on 2 cases with `--cache-mode record` and read the cost each case reports. Multiply by 30 and **tell the user the estimate before running the full corpus.**
- [ ] **Step 2: Run the full baseline.** With approval, run `uv run python -m investigator.eval --cache-mode record`. Save the summary table to `docs/eval/m1-baseline.md`.
- [ ] **Step 3: Tune until the gates pass.** For each failing gate, find the cause (extraction miss, failed verification, or check logic), fix it, and re-run only the affected cases with `--only`. Record each change and its effect in `m1-baseline.md`. Don't loosen the gates.
- [ ] **Step 4: Check replay.** Run `uv run python -m investigator.eval --cache-mode replay`. It should exit 0, make no network calls, and give the same numbers as the last live run.
- [ ] **Step 5: Run the full test suite.** `uv run pytest` should PASS fully offline.
- [ ] **Step 6: Add CI.** Create `.github/workflows/ci.yml`: on push, install Tesseract, run `uv sync`, run `uv run pytest`, then run `uv run python -m investigator.eval --cache-mode replay`. Check: the workflow file passes `uv run python -c "import yaml,sys; yaml.safe_load(open('.github/workflows/ci.yml'))"`.
- [ ] **Step 7: Commit.** `chore: record cassettes, M1 baseline (gates passing), CI`
