from __future__ import annotations

import argparse
import sys
from pathlib import Path

import anthropic

import investigator.modules  # noqa: F401  (registers the built-in modules)
from investigator.core.backend import CacheMiss, ModelBackend, ModelOutputError, ModelRefusal
from investigator.core.cache import ConfigError, backend_from_env
from investigator.core.ingest import IngestError
from investigator.core.models import Case
from investigator.core.pipeline import run_case


def _parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog="investigator")
    sub = parser.add_subparsers(dest="command", required=True)
    run = sub.add_parser("run", help="analyze bill and EOB files")
    run.add_argument("files", nargs="+", type=Path)
    run.add_argument("--cache-mode", choices=["live", "record", "replay"], default=None)
    run.add_argument("--work-dir", type=Path, default=Path("work"))
    run.add_argument(
        "--cache-dir", type=Path, default=None,
        help="recorded responses (default: $INVESTIGATOR_CACHE_DIR or "
        "~/.cache/bill-investigator/cassettes)",
    )
    return parser


def _table(rows: list[tuple[str, str, str]]) -> str:
    header = ("severity", "$ impact", "title")
    rows = [header, *rows]
    widths = [max(len(r[i]) for r in rows) for i in range(2)]
    return "\n".join(
        "  ".join(r[i].ljust(widths[i]) for i in range(2)) + "  " + r[2] for r in rows
    )


def _report(case: Case) -> str:
    if case.module_id is None:
        return "No recognized documents; nothing to check."
    out: list[str] = []
    if case.findings:
        rows = [
            (
                f.severity,
                f"${f.dollar_impact:,.2f}" if f.dollar_impact is not None else "-",
                f.title,
            )
            for f in case.findings
        ]
        out.append(_table(rows))
        out.append("")
        for f in case.findings:
            out.append(f"{f.title}: {f.explanation}")
    total = len(case.records)
    unconfirmed = sum(1 for r in case.records if not r.verified)
    if unconfirmed:
        if not case.findings:
            out.append(
                f"No problems found among the {total - unconfirmed} confirmed records, "
                "but this is not a clean result:"
            )
        elif out:
            out.append("")
        out.append(
            f"{unconfirmed} of {total} records couldn't be confirmed against the document "
            "and were not checked."
        )
    elif not case.findings:
        out.append("No findings.")
    return "\n".join(out)


def main(argv: list[str] | None = None, backend: ModelBackend | None = None) -> int:
    args = _parser().parse_args(argv)
    try:
        backend = backend or backend_from_env(args.cache_mode, args.cache_dir)
        case = run_case(args.files, backend, args.work_dir)
    except (
        IngestError, CacheMiss, ModelRefusal, ModelOutputError, ConfigError,
        anthropic.AnthropicError,
    ) as e:
        message = " ".join(str(e).split()) or type(e).__name__
        print(f"error: {message}", file=sys.stderr)
        return 2
    print(_report(case))
    print(f"Total cost: ${case.usage.cost_usd}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
