"""Generate synthetic bill/EOB documents: `python -m investigator.eval.generate CASES OUT`."""
from __future__ import annotations

import sys
from pathlib import Path

from investigator.eval.photo import pdf_page_count, photoize, png_bytes, seed_for
from investigator.eval.render_bill import render_bill
from investigator.eval.render_eob import render_eob
from investigator.eval.spec import CaseSpec, load_case


def generate_case(spec: CaseSpec, out_dir: Path) -> list[Path]:
    case_dir = Path(out_dir) / spec.id
    case_dir.mkdir(parents=True, exist_ok=True)
    docs = {"bill": render_bill(spec)}
    if spec.eob is not None:
        docs["eob"] = render_eob(spec)
    paths: list[Path] = []
    for kind, pdf in docs.items():
        if spec.variant == "photo":
            if pdf_page_count(pdf) != 1:
                raise ValueError(
                    f"case {spec.id}: photo variant is restricted to single-page "
                    f"documents, but the {kind} paginates"
                )
            path = case_dir / f"{kind}.png"
            path.write_bytes(png_bytes(photoize(pdf, seed_for(spec.id, kind))))
        else:
            path = case_dir / f"{kind}.pdf"
            path.write_bytes(pdf)
        paths.append(path)
    return paths


def main(argv: list[str] | None = None) -> int:
    args = sys.argv[1:] if argv is None else argv
    if len(args) != 2:
        print("usage: python -m investigator.eval.generate <cases_dir> <out_dir>", file=sys.stderr)
        return 2
    cases_dir, out_dir = Path(args[0]), Path(args[1])
    count = 0
    for path in sorted(cases_dir.glob("*.yaml")):
        generate_case(load_case(path), out_dir)
        count += 1
    print(f"Generated {count} cases in {out_dir}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
