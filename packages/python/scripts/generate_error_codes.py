"""Generate hyperion/error_codes.py from .agents/error-codes.tsv."""

from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
TSV = ROOT / ".agents" / "error-codes.tsv"
OUT = ROOT / "packages" / "python" / "hyperion" / "error_codes.py"


def main() -> None:
    rows = []
    for line in TSV.read_text().splitlines():
        if not line or line.startswith("#"):
            continue
        parts = line.split("\t")
        if len(parts) < 3:
            continue
        code, status, message = parts[0], parts[1], parts[2]
        if code.startswith("@"):
            continue
        rows.append((code, int(status), message))
    codes = [r[0] for r in rows]
    lines = []
    lines.append("# Generated from .agents/error-codes.tsv. Do not edit by hand.")
    lines.append("from typing import Literal")
    lines.append("")
    lines.append("ErrorCode = Literal[" + ", ".join(f'"{c}"' for c in codes) + "]")
    lines.append("")
    lines.append("ERROR_CODES: tuple[ErrorCode, ...] = (")
    for c in codes:
        lines.append(f'    "{c}",')
    lines.append(")")
    lines.append("")
    lines.append("ERROR_INFO: dict[str, tuple[int, str]] = {")
    for code, status, msg in rows:
        safe = msg.replace('"', '\\"')
        lines.append(f'    "{code}": ({status}, "{safe}"),')
    lines.append("}")
    lines.append("")
    OUT.write_text("\n".join(lines) + "\n")


if __name__ == "__main__":
    main()
