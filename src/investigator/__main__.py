from __future__ import annotations

import argparse
import sys
from pathlib import Path

import investigator.modules  # noqa: F401  (registers the built-in modules)
from investigator.core.backend import CacheMiss, ModelBackend, ModelRefusal
from investigator.core.cache import backend_from_env
from investigator.core.ingest import IngestError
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


def _table(rows: list[tuple[str, str, str, str]]) -> str:
    header = ("rule", "severity", "$ impact", "title")
    rows = [header, *rows]
    widths = [max(len(r[i]) for r in rows) for i in range(3)]
    return "\n".join(
        "  ".join(r[i].ljust(widths[i]) for i in range(3)) + "  " + r[3] for r in rows
    )


def main(argv: list[str] | None = None, backend: ModelBackend | None = None) -> int:
    args = _parser().parse_args(argv)
    try:
        backend = backend or backend_from_env(args.cache_mode, args.cache_dir)
        case = run_case(args.files, backend, args.work_dir)
    except (IngestError, CacheMiss, ModelRefusal) as e:
        print(f"error: {e}", file=sys.stderr)
        return 2
    if case.module_id is None:
        print("No recognized documents; nothing to check.")
    elif case.findings:
        rows = [
            (
                f.rule_id,
                f.severity,
                f"${f.dollar_impact:,.2f}" if f.dollar_impact is not None else "-",
                f.title,
            )
            for f in case.findings
        ]
        print(_table(rows))
    else:
        print("No findings.")
    print(f"Total cost: ${case.usage.cost_usd}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
