"""Generate hyperion/error_codes.py from .agents/error-codes.tsv.

python3 packages/python/scripts/generate_error_codes.py         write the file
python3 packages/python/scripts/generate_error_codes.py --check fail if the file is stale
"""

import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
TSV = ROOT / ".agents" / "error-codes.tsv"
OUT = ROOT / "packages" / "python" / "hyperion" / "error_codes.py"

# The fix a person runs from the repository root after a stale check.
FIX = "python3 packages/python/scripts/generate_error_codes.py"
LINE_LENGTH = 100


def parse(tsv: Path) -> list[tuple[str, int, str]]:
    rows = []
    for line in tsv.read_text().splitlines():
        if not line or line.startswith("#"):
            continue
        parts = line.split("\t")
        if len(parts) < 3:
            continue
        code, status, message = parts[0], parts[1], parts[2]
        if code.startswith("@"):
            continue
        rows.append((code, int(status), message))
    return rows


def quoted(value: str) -> str:
    return '"' + value.replace("\\", "\\\\").replace('"', '\\"') + '"'


def render(rows: list[tuple[str, int, str]]) -> str:
    codes = [r[0] for r in rows]
    lines = []
    lines.append("# Generated from .agents/error-codes.tsv. Do not edit by hand.")
    lines.append("from typing import Literal")
    lines.append("")
    lines.append("ErrorCode = Literal[")
    for code in codes:
        lines.append(f"    {quoted(code)},")
    lines.append("]")
    lines.append("")
    lines.append("ERROR_CODES: tuple[ErrorCode, ...] = (")
    for code in codes:
        lines.append(f"    {quoted(code)},")
    lines.append(")")
    lines.append("")
    lines.append("ERROR_INFO: dict[str, tuple[int, str]] = {")
    for code, status, message in rows:
        single = f"    {quoted(code)}: ({status}, {quoted(message)}),"
        if len(single) > LINE_LENGTH:
            lines.append(f"    {quoted(code)}: (")
            lines.append(f"        {status},")
            lines.append(f"        {quoted(message)},")
            lines.append("    ),")
        else:
            lines.append(single)
    lines.append("}")
    return "\n".join(lines) + "\n"


def main(argv: list[str]) -> int:
    if argv == ["--check"]:
        expected = render(parse(TSV))
        current = OUT.read_text() if OUT.exists() else ""
        if current != expected:
            print(
                f"packages/python/hyperion/error_codes.py is out of date with .agents/error-codes.tsv. Run: {FIX}",
                file=sys.stderr,
            )
            return 1
        return 0
    if argv not in ([], ["--write"]):
        print(f"usage: {FIX} [--check|--write]", file=sys.stderr)
        return 2
    OUT.write_text(render(parse(TSV)))
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
