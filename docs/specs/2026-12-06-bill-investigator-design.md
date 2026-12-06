# Bill Investigator: Design

*Working name. Date: 2026-12-06. Status: awaiting approval.*

## 1. Intent

This is a consumer-side "investigator" for disputes with large institutions. A person uploads their paperwork. The tool builds a timeline, flags specific problems, and links each problem to the exact place in the documents it came from. It then drafts a letter the person can edit and send.

**Why it exists:** it's a learning project and portfolio piece. Success means:
- a live demo that shows the tool catching real, verifiable errors in under a minute; and
- a codebase that clearly shows strong AI-engineering practice: structured extraction, deterministic checks, grounded findings, and an evaluation suite with measured accuracy.

Getting users or revenue is **not** a goal.

**Scope order:** the shared core first, with medical bills as the first and fully built dispute type. Claim denials come next, then chargebacks. Each type is a plug-in module, and adding the second one is the test of whether the design works.

## 2. Goals, non-goals, anti-goals

**Goals (v1)**
- Upload a hospital or provider bill (itemized or summary) plus the matching insurer EOB, as PDFs or phone photos/scans.
- Extract line items from both into typed records.
- Run checks and produce **findings**. Each finding names its rule, explains the issue in plain English, gives the dollar impact, and cites the source location (document, page, line item, verbatim text).
- Build a case timeline: date of service, billing date, EOB date, payment dates, and any deadlines that can be derived from them.
- Draft a dispute letter, or an itemized-bill request when the bill is only a summary, using only verified facts and findings.
- Run an eval suite of synthetic cases with planted errors, and report precision and recall for each check.
- Make the plug-in interface real: a new dispute type is added as a new module without editing core code.

**Non-goals (v1)**
- Claim-denial and chargeback modules. They come later, but the interface must accommodate them.
- Payments, multi-user accounts, sharing, or a mobile app.
- Checking prices against market rates or price-transparency data.
- Sending letters for the user (no email, fax, or mail).
- Production-grade handling of protected health information (PHI).

**Anti-goals (a failure even if everything technically works)**
- **Invented findings.** A finding whose cited text isn't actually in the document is a critical bug, not a minor inaccuracy. Every finding must pass a check in code that its source text exists.
- **Legal advice or promised outcomes.** The wording is "here's what the documents show," never "you're owed $X" or "you will win."
- **A chatbot wrapper.** The value is in typed extraction, deterministic checks and evaluation, not a chat box over PDFs.
- **Real PHI in the repo, demo, or logs.** The demo and tests use synthetic documents only.

## 3. Constraints

- Python throughout, including the web front end. No separate JavaScript app.
- Uses the Claude API by default (model `claude-opus-5-5`). A **local-model backend** is supported as a second option (see 8.1).
- Hobby budget. API cost per case is reported in the UI and in eval runs.
- Must run locally with one command. The hosted demo serves **bundled sample cases only** (see 9).
- Medical data is sensitive. Uploaded files stay on local disk, a "delete case" action really deletes them, and nothing is sent to analytics.

## 4. Approaches considered

| Approach | Trade-off | Decision |
|---|---|---|
| A. Python backend plus a Next.js front end | Best extraction tools and a polished UI, but two languages and two deploys | Rejected: the user wants Python only |
| B. TypeScript throughout | Fastest to a demo link, but weaker PDF/OCR/table tooling where it matters most | Rejected |
| C. Python pipeline first, minimal UI | Fastest route to proving the checks work, but a weaker demo | Kept as the build *order*, not the end state |
| **D. Python full stack: FastAPI with Jinja templates, HTMX and Tailwind** | One language and one deploy, with server-rendered interactivity good enough for a polished case view | **Chosen**, built pipeline-first in the spirit of C |

## 5. Architecture

```
upload ─► ingest ─► classify ─► extract (per module) ─► verify ─► checks (per module) ─► findings
                                                          │                              │
                                                          └────────► timeline ◄──────────┘
                                                                         │
                                                                         ▼
                                                                  letter drafter
```

### 5.1 Core (shared by every dispute type)
- **Ingest:** store the uploaded file and split it into pages. For each page, get a text layer: pdfplumber when the PDF has embedded text, Tesseract OCR when it's a scan or photo. Keep both the page image and the page text. The text layer exists for **verification** (see 5.3). The model reads the PDF or image directly.
- **Classify:** a short model call labels each document (for example `itemized_bill`, `summary_bill`, `eob`, or `other`) and routes the case to a module. In v1 the only module is medical bills, and anything unrecognized is shown to the user rather than guessed.
- **Extraction runner:** sends the document to Claude (PDF document block or image block) with the module's schema, using structured outputs (`client.messages.parse` with Pydantic models). Every extracted field that will feed a finding carries `page` and `source_text`, a verbatim snippet.
- **Verifier (deterministic):** checks that each `source_text` occurs, after whitespace and case normalization with a fuzzy-match threshold, in that page's text layer. It also checks that the numbers in the snippet match the extracted values. Records that fail are marked `unverified`. Unverified records can't support a finding; they're shown to the user as "couldn't confirm."
- **Findings model:** `rule_id`, `severity`, `title`, `explanation`, `dollar_impact`, `evidence` (a list of record references, each pointing to a page and source text), and `confidence` (`deterministic` or `model_judged`).
- **Timeline builder:** collects dated events from the extracted records across documents and orders them. Each module can supply derived deadlines.
- **Letter drafter:** fills a module-supplied template with verified facts and findings. Claude writes the prose. Every dollar amount and date in the letter is checked in code against the facts it was given, and the user edits the draft in the browser.
- **Case store:** SQLite through SQLModel. Tables are `case`, `document`, `page`, `record` (JSON payload plus provenance), `finding`, `event`, and `letter`.
- **Web app:** FastAPI with Jinja2, HTMX and Tailwind. Screens are an upload page, a case view (documents with a page viewer, the timeline, a findings list where clicking a finding highlights its evidence, and the letter editor), and an eval report page.

### 5.2 Module interface (plug-in)

Each dispute type is a Python package that implements:

```python
class DisputeModule(Protocol):
    id: str                                   # "medical_bill"
    document_kinds: list[str]                 # kinds this module consumes
    def extraction_schemas(self) -> dict[str, type[BaseModel]]: ...
    def checks(self) -> list[Check]: ...      # each Check: id, kind (deterministic|model), run(case) -> list[Finding]
    def timeline_rules(self) -> list[DeadlineRule]: ...
    def letter_templates(self) -> list[LetterTemplate]: ...
    def eval_cases_dir(self) -> Path: ...
```

Modules are registered through an entry point or a registry dict. Core never imports a module directly.

### 5.3 Why verification works this way
The API's built-in citations feature can't be used together with structured outputs. Extraction needs structured outputs. So grounding is done by requesting verbatim `source_text` in the schema and verifying it in code against an independent text layer. This is stricter than trusting model citations, and it's a good story to tell in a portfolio.

## 6. Medical bill module (v1)

**Extraction schemas**
- `BillLineItem`: date_of_service, code (CPT/HCPCS/revenue code; may be missing), code_type, description, units, charge, page, source_text
- `BillHeader`: provider, patient account number, statement date, total charges, adjustments, payments, balance due, page, source_text
- `EobLineItem`: date_of_service, code, billed, allowed, plan_paid, patient_responsibility (deductible, copay, coinsurance, not covered), remark/denial codes, page, source_text
- `EobHeader`: payer, claim number, processed date, totals, page, source_text

**Checks (v1)**

| Rule | Kind | What it flags |
|---|---|---|
| `duplicate_charge` | deterministic | Same date, code and amount appearing more than once without a units explanation |
| `bill_eob_amount_mismatch` | deterministic | Balance billed for a line is more than the EOB's patient responsibility (possible balance billing) |
| `billed_not_on_eob` | deterministic | Bill line with no matching EOB line, meaning it may never have gone to insurance |
| `totals_dont_add_up` | deterministic | Line items don't sum to the header totals, or the balance math is wrong |
| `payment_not_credited` | deterministic | EOB or insurer payment not reflected on the bill |
| `units_outlier` | deterministic | Units implausible for the code (for example, 10 units of a single-visit code), using a small bundled table |
| `possible_upcoding` | model-judged | Evaluation and management (E/M) level looks high relative to the described visit. Always labeled "worth asking about," never asserted |
| `summary_bill_only` | deterministic | No itemization present. Triggers the itemized-bill request letter instead of a dispute |

Matching bill lines to EOB lines is a deterministic function: by date and code, falling back to date and amount, with the fallback logged.

**Reference data:** a bundled CSV of common CPT/HCPCS codes with short descriptions and typical unit limits, a small hand-built subset. Full AMA CPT descriptors are licensed and are not bundled.

**Letters:** (1) itemized-bill request, (2) billing dispute to the provider, (3) a note to the insurer asking that the claim be reprocessed when `billed_not_on_eob` fires.

**Timeline/deadlines:** statement and EOB dates, and a "typical dispute window" reminder shown as general information, not a legal deadline.

## 7. Evaluation

- **Synthetic corpus:** a generator script (Python with reportlab) produces realistic bills and EOBs from YAML case specs. Each spec lists planted errors and the expected findings. Variants include clean PDFs, rotated or noisy "phone photo" renders made with Pillow, and summary-only bills. The target for v1 is about 30 cases, including clean cases with no errors to measure false positives.
- **Metrics:** field-level extraction accuracy; per-rule precision and recall for findings; the share of findings whose citations verify (must be 100%); letter fact-consistency (every amount and date in the letter is present in the case facts); and cost and latency per case.
- **Runner:** `python -m investigator.eval` writes a JSON report plus the HTML page in the app. It can be run in CI on a small subset.

## 8. Claude API usage

- Model `claude-opus-5-5`, with adaptive thinking (on by default). Set `effort` explicitly: `low` for classification, `medium` for extraction, `high` for model-judged checks and letter drafting. Tune these with the eval suite.
- Structured outputs via `client.messages.parse` with Pydantic schemas. No assistant prefill (the API no longer supports it).
- PDFs go in as base64 `document` blocks; photos go in as `image` blocks.
- Opt into server-side refusal fallbacks (`fallbacks: "default"`) and always check `stop_reason` before reading the content.
- Prompt caching on the stable system prompt and schema instructions.
- All model calls go through one thin client wrapper that logs token usage and cost per case.

### 8.1 Model backends

The wrapper is an interface, `ModelBackend`, with two operations: `extract(doc_pages, schema, effort) -> BaseModel` and `generate(prompt, inputs, effort) -> str`. There are two implementations:
- **`ClaudeBackend`** (default and quality baseline). Uses the Anthropic Python SDK as described above.
- **`LocalBackend`**. Talks to a local OpenAI-compatible server (Ollama first; llama.cpp and vLLM should also work) running an open vision-language model. PDF pages are rendered to images with pypdfium2, and JSON-schema constrained decoding enforces the Pydantic schemas. The specific model is chosen by running the eval suite on the target hardware, and the choice is recorded in the README.

The backend is selected per run by config or command-line flag (`--backend claude|local`). Everything after the model (verifier, checks, timeline, fact-checking of letters) is backend-agnostic. That's the point: the verifier is what keeps a weaker model honest.

The eval runner can run both backends on the same corpus and write a **comparison report**: per-rule precision and recall, citation verification rate, cost, and latency, side by side. That report is a headline portfolio artifact. The local backend has no accuracy gate in v1; its numbers are reported as they are.

## 9. Privacy and safety posture (portfolio level)

- Synthetic data only in the repo, demo and eval suite.
- **The hosted demo serves bundled samples only:** about 5 synthetic cases with planted errors, chosen from a picker. Results are precomputed at build time, so the demo is fast, costs nothing per visit, and needs no API key on the server. It has no upload endpoint at all (disabled by config). A short screen recording in the README shows the live upload flow.
- Local mode with uploads enabled is for running on your own machine. Combined with `--backend local`, nothing leaves the machine, which the README presents as the privacy-preserving way to try the tool on your own bills.
- Local mode: files stay on disk under `data/`, and deleting a case removes its files and rows.
- A disclaimer appears on findings and letters: informational, not legal or medical advice.

## 10. Milestones

1. **Pipeline and evaluation (no UI):** ingest, extraction, verifier, deterministic checks, synthetic generator and eval runner. Exit: eval report with per-rule metrics.
2. **Timeline and letters:** timeline builder, letter drafter, and fact-consistency eval.
3. **Web app:** upload, case view with evidence highlighting, letter editor, and eval page. Exit: the 60-second demo works end to end on sample cases.
3.5. **Local backend:** `LocalBackend` running on Ollama, page rendering, a model bake-off with the eval suite, and the Claude-vs-local comparison report.
4. **Polish and deploy:** one-command run, Docker, the samples-only hosted demo with precomputed results, a README with the architecture diagram, the eval numbers, the comparison table and a screen recording.
5. **Second module: claim denials.** This proves the plug-in interface. (Chargebacks after that.)

## 11. Decisions settled after review (author's calls, open to change)

- **Case scope (v1):** a case is one claim, meaning one bill (any number of pages) plus at most one EOB. Several claims per case is out of scope for v1.
- **`bill_eob_amount_mismatch` level:** the check compares at claim level, the bill's balance due against the EOB's total patient responsibility. When a bill does show per-line adjustments or balances, the check also compares line by line. To support that, `BillLineItem` gains optional `adjustment`, `payment` and `line_balance` fields. The synthetic generator produces both bill styles.
- **Photo inputs:** apply basic preprocessing (deskew, grayscale, threshold) before Tesseract. When verification fails, records show as "couldn't confirm"; that's acceptable, and findings are never invented to fill the gap. The eval reports clean-PDF and photo metrics separately, and photo recall has no target in v1.
- **Accuracy bars:** milestone 1 exits when, on clean-PDF cases, (a) 100% of findings have verified citations, (b) every deterministic rule has precision ≥ 0.95 and recall ≥ 0.90, and (c) clean cases with no planted errors produce zero findings from deterministic rules. Model-judged rules are reported but not gated.
- **Cost control:** the client wrapper has a record/replay cache keyed by a hash of each request. CI and prompt-unrelated development run against recorded responses. Live eval runs are manual, and each run reports its total cost.

## 12. Left to the builder

- Project layout, package names, and the exact Pydantic field names.
- Fuzzy-match algorithm and thresholds in the verifier (tune them with the eval).
- Tailwind styling details and the page viewer implementation.
- Prompt wording.
- Hosting provider for the demo.
- Which local model to use, and the Ollama quantization choice (decided by the bake-off).
- Logging and observability details beyond per-case cost.
