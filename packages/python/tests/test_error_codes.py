from pathlib import Path
from typing import get_args

from hyperion.error_codes import ERROR_CODES, ERROR_INFO, ErrorCode

TSV = Path(__file__).resolve().parents[3] / ".agents" / "error-codes.tsv"


def _rows():
    rows = []
    for line in TSV.read_text().splitlines():
        if not line or line.startswith("#"):
            continue
        parts = line.split("\t")
        if len(parts) < 3:
            continue
        code = parts[0]
        if code.startswith("@"):
            continue
        rows.append((parts[0], int(parts[1]), parts[2]))
    return rows


def test_error_codes_match_tsv():
    rows = _rows()
    tsv_codes = [r[0] for r in rows]
    assert list(ERROR_CODES) == tsv_codes
    assert list(ERROR_INFO.items()) == [(code, (status, message)) for code, status, message in rows]
    assert list(get_args(ErrorCode)) == tsv_codes
