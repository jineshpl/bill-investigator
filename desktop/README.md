# Bill Investigator Desktop

A native desktop app, written in Rust, that reads a medical bill (and the
insurer's explanation of benefits, if you have one) with a **model running on
your own computer** and lists the questions worth asking: duplicate charges,
totals that don't add up, unusual unit counts, one service billed at two
prices, lab tests billed again next to a panel that includes them, a balance
higher than the EOB says you owe, services the EOB never mentions, and
payments that may not have been applied.

It can also draft a letter to the billing office listing each question with
the text it rests on, and, if you turn it on, ask the model whether a
high office-visit level looks out of line with the other services that day
(an experimental, clearly labelled judgment with no dollar amount).

Documents never leave the machine. Every finding cites the exact text on the
page it rests on, and nothing the model extracts is trusted until it is found
on the page.

![Demo: loading a sample bill and EOB, investigating, and opening the evidence for each finding](docs/demo.gif)

*A 30-second run of two bundled samples, no model needed. [Full-quality video (MP4)](docs/demo.mp4).*

![Bill Investigator showing two findings for a bill and EOB that disagree](docs/screenshot.png)

*Above: the app reading a bill and EOB with `qwen2.5:3b-instruct` running
locally in Ollama, on a CPU-only machine.*

Every piece of evidence opens on its page, highlighted, so you can check it
yourself:

![The bill page with the totals line the finding rests on highlighted](docs/evidence.png)

*All names and amounts in the bundled samples are made up.*

## Quick start

Commands below run from this `desktop/` folder.

Prebuilt binaries for Linux, macOS (Apple silicon) and Windows are attached
to each [release](https://github.com/jineshpl/bill-investigator/releases)
(pushing a `desktop-v*` tag builds them). To build
from source:

1. Install [Rust](https://rustup.rs) (1.85 or newer).
2. Install [Ollama](https://ollama.com) and pull a model that follows JSON schemas well:

   ```sh
   ollama pull qwen2.5:3b-instruct
   ```

   That's the default: on the eval it found every planted error type with
   no false alarms, and it runs on a CPU. Any chat model Ollama serves
   will work; pick it in **Settings**. Already
   running llama.cpp's `llama-server`, LM Studio or vLLM? Choose
   **Local server with an OpenAI-style API** in Settings and enter its
   address (e.g. `http://127.0.0.1:8080/v1`). Larger
   models read messy bills more reliably.
3. Run the app:

   ```sh
   cargo run --release
   ```

   Add a bill (PDF with a text layer, `.txt`, or a photo/scan as `.png`/`.jpg`)
   and press **Investigate**.

No model yet? Choose **Try a sample**, or start a sample directly:

```sh
cargo run --release -- --sample 2
```

If no model server is running, **Try a sample** reads the sample with the built-in reader automatically and says so.
Samples run through the same verifier and checks. They're read by a small
built-in reader that understands only the samples' fixed layout, so the app
can be tried without a model. It refuses any other document.

Reading photos and scanned PDFs needs [Tesseract](https://github.com/tesseract-ocr/tesseract),
plus poppler's `pdftoppm` for scanned PDFs (`apt install tesseract-ocr poppler-utils`,
`brew install tesseract poppler`). On Linux the app needs
the usual desktop libraries (`libxkbcommon-x11-0`, and `xdg-desktop-portal` for
file dialogs).

## How it works

```
files ─▶ ingest ─▶ classify ─▶ extract (per page) ─▶ verify ─▶ checks ─▶ findings
           │          │               │                  │          │
       text / PDF   local model   local model,      quote must be  deterministic
       / OCR        (bill, EOB,   JSON-schema       on the page;   rules over
                    other)        constrained       values read    verified
                                  output            from the page  records only
```

* **Ingest** (`bi-core::ingest`): plain text (form feeds split pages), PDFs
  with a text layer via `pdf-extract`; scanned PDF pages are rendered with
  `pdftoppm` and read with Tesseract, as are images.
* **Extraction** (`bi-core::extract`): one request per page to the model, with a
  hand-written JSON Schema passed as Ollama's `format`, temperature 0. The page
  number comes from the app, not the model. Parsing is lenient about the small
  mistakes small models make (`48.0` for `"$48.00"`, `""` for null).
* **Verification** (`bi-core::verify`): a record counts only if its quoted
  `source_text` is found on the cited page (exactly, or ≥ 0.9 similar) *and*
  its amounts, code, modifiers, service date and units are printed in that
  token-aligned stretch of the page. Values are read from the page, never from
  the model's quote, so a misread `$148.00` can't confirm itself. Anything
  unconfirmed is shown as such and never feeds a finding.
* **Checks** (`bi-core::checks`): plain Rust rules. They lean toward silence:
  a duplicate must be printed as many times as it's extracted, within one
  document; totals are summed only when every line verified; bill/EOB
  comparisons stay quiet when there are several totals blocks or split
  services; two prices for one code count only with the same modifiers,
  description and year, and never for catch-all codes; a lab test counts as part
  of a panel only on the same day, with the same modifiers, and with none that
  mark a repeat or separate test. Wording is always "may be worth asking",
  never an accusation.
* **Letter** (`bi-core::letter`): a draft to the billing office built only
  from verified findings and their quoted text, with `[placeholders]` for
  personal details.
* **Visit-level question** (`bi-core::checks::visit_level`, opt-in): the only
  model-judged check. Its reason is filtered for accusatory language, it never
  carries a dollar amount, and if it can't run the results say so.
* **Model backends** (`bi-llm`): `OllamaBackend` talks to `/api/chat`;
  `OpenAiBackend` talks to any local OpenAI-style `/chat/completions` server
  with `response_format: json_schema`. Neither ever goes
  through an HTTP proxy, with clear errors for "the server isn't running" and
  "model not installed". `CachingBackend` records replies (in the user cache
  directory) so re-running the same documents is instant.
* **App** (`bill-investigator-desktop`): [egui](https://github.com/emilk/egui)
  via eframe. State and background work are toolkit-independent and unit
  tested; the UI is tested headlessly with `egui_kittest`.

## Workspace

| Crate | What |
|---|---|
| `crates/core` (`bi-core`) | Domain model, money and date parsing, ingest, verifier, checks, prompts, pipeline, report export. No UI, no network. |
| `crates/llm` (`bi-llm`) | Ollama backend and record/replay cache. |
| `crates/app` | The desktop app, bundled samples, settings. |
| `crates/eval` (`bi-eval`) | Synthetic corpus with planted errors and a scorer for comparing local models. |
| `samples/` | Synthetic sample documents. |

## Which local model is good enough?

`bi-eval` scores any local model on a synthetic corpus of bills and EOBs,
printed in more than one layout (date-first with `$` amounts; code-first
with month-name dates, plain amounts and an EOB that prints the service
date once per claim), with known planted errors (duplicates, wrong totals, unusual units, uneven prices, tests billed beside their panel, balances
above the EOB, services missing from the EOB, and clean controls), and
reports per-rule precision and recall, how many extracted items verified,
and time per case:

```sh
cargo run --release -p bi-eval -- --engine ollama --model qwen2.5:3b-instruct --format pdf
cargo run --release -p bi-eval -- --engine openai --url http://127.0.0.1:8080/v1
```

Measured with a real local model (`qwen2.5:3b-instruct`, CPU only), the
app went from 22% to 100% recall over four rounds of fixes driven by this
harness. On a second, code-first layout and corpora it was never tuned on
(read from PDFs), it scored 100% precision with 96–100% recall. The
progression is in [docs/eval-results.md](docs/eval-results.md).

`--cache-dir` keeps replies so re-runs are free, `--out report.json` saves
the details, and `--min-precision` / `--min-recall` turn it into a gate. CI
runs it with `--engine oracle`, which answers from the corpus's ground
truth and must score 100% in every layout and format: that checks the
corpus labels and the whole pipeline, including PDF extraction.

## Development

```sh
cargo test --workspace          # all tests; no model, display or network needed
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo fmt --all --check
```

The tests cover parsing, the verifier (including misread amounts, codes,
dates and units), every check, extraction mapping, the pipeline with a
scripted model, the Ollama backend and the full pipeline over HTTP against an
in-process server, and the UI (click Investigate, see findings and evidence).

## Limitations

* Not tested against every model. Small models miss rows on dense bills;
  missed rows show up as fewer findings, never as invented ones.
* The code reference list is a small hand-built subset with typical daily
  unit maximums, used only to suggest questions.

This is a portfolio project, not legal, medical or financial advice. A finding
is not proof of an error.

## License

MIT
