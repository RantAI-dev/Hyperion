from pathlib import Path

from hyperion.error_codes import ERROR_CODES, ERROR_INFO

TSV = Path(__file__).resolve().parents[3] / ".agents" / "error-codes.tsv"


def test_error_codes_match_tsv():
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
    tsv_codes = [r[0] for r in rows]
    assert list(ERROR_CODES) == tsv_codes
    for code, status, message in rows:
        assert ERROR_INFO[code] == (status, message)


def test_error_code_is_literal_list():
    assert "invalid_request" in ERROR_CODES
    assert "run_not_finished" in ERROR_CODES
    assert "annotation_claimed" in ERROR_CODES
    assert len(ERROR_CODES) == 20
