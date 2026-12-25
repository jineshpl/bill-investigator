# Bill Investigator

Find questions worth asking about a medical bill. Load a bill (and the
insurer's explanation of benefits); a model extracts the line items, every
extracted fact is checked against the page it came from, and plain rules
flag duplicates, totals that don't add up, unusual units, one service billed
at two prices, lab tests billed beside a panel that includes them, balances above
what the EOB says you owe, and services the EOB never mentions. Every
finding cites the exact text it rests on.

![Demo: loading a sample bill and EOB, investigating, and opening the evidence for each finding](desktop/docs/demo.gif)

*The desktop app running a bundled sample with no model installed: two findings, each with the exact text it rests on, highlighted on its page. [Full-quality video (MP4)](desktop/docs/demo.mp4).*

This repository holds two implementations of the idea:

| Folder | What | Model |
|---|---|---|
| [`desktop/`](desktop/README.md) | Native desktop app in Rust (egui), with bundled samples, evidence viewer, letter drafting, and `bi-eval` for comparing local models | Runs **on your computer** via Ollama or any OpenAI-style local server (llama.cpp, LM Studio, vLLM) |
| `src/`, `tests/`, `eval_cases/` (Python, on the `m1-pipeline` branch until merged) | The original pipeline: FastAPI-ready core, synthetic corpus generator, record/replay eval | Claude API |

Design notes and plans are in [`docs/`](docs/).

All names, accounts and amounts in samples and test data are made up. This
is a portfolio project, not legal, medical or financial advice.
