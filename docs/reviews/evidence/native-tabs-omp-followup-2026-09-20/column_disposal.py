#!/usr/bin/env python3
"""Original-column DISPOSAL analyzer.

Complements column_identity.py. After the fixture row disappears, the ORIGINAL
column ID (captured at baseline) must actually be gone from the layout. A layout
that keeps the original column with no windows (or only unavailable ones) is a
fault, not a pass.

Per-run verdict, with unknown propagated to the process exit:
  PASS   - row observed gone AND original column observed removed
  FAULT  - original column still present after the row disappeared
  UNKNOWN- the run could not decide (unreadable samples present, no baseline
           column, row never observed gone, or empty input)

Exit code is the strictest outcome across all inputs:
  1 if any FAULT, else 2 if any UNKNOWN, else 0 if all PASS.
  No arguments and empty input are UNKNOWN -> 2 (never a vacuous 0).

Usage: column_disposal.py <run.jsonl> ...
"""
import gzip
import json
import sys
from pathlib import Path


def load(p):
    if str(p).endswith(".gz"):
        return [json.loads(l) for l in gzip.open(p, "rt").read().splitlines() if l.strip()]
    return [json.loads(l) for l in Path(p).read_text().splitlines() if l.strip()]


def column_state(lays, space, col):
    """(present, window_count) for a column id in a space."""
    for sid, cols in (lays or {}).items():
        if sid != space:
            continue
        for c in cols:
            if c["id"] == col:
                return True, len(c.get("windows") or [])
    return False, None


def analyse(path: Path):
    """Return (verdict, detail). verdict in PASS/FAULT/UNKNOWN."""
    if not path.exists():
        return "UNKNOWN", "file missing"
    try:
        rows = load(path)
    except Exception as e:
        return "UNKNOWN", f"unreadable input: {e}"
    if not rows:
        return "UNKNOWN", "empty input"

    base = None
    for r in rows:
        if r.get("fixture_column"):
            base = (r["fixture_column"]["space"], r["fixture_column"]["column"])
            break
    if base is None:
        return "UNKNOWN", "no baseline column"

    unknown = 0
    row_gone_at = None
    orig_removed = None
    lingering = []
    for r in rows:
        if r.get("spool", {}).get("ok") is False or r.get("fixture_in_spool") is None \
                or not isinstance(r.get("spool", {}).get("layouts"), dict):
            unknown += 1
            continue
        lays = r["spool"]["layouts"]
        present, nwin = column_state(lays, base[0], base[1])
        if r.get("fixture_in_spool") is False:
            if row_gone_at is None:
                row_gone_at = r["t"]
            if present:
                lingering.append(r.get("n", r.get("tag")))
            elif orig_removed is None:
                orig_removed = r["t"]
        elif present and nwin == 0:
            lingering.append(r.get("n", r.get("tag")))

    if row_gone_at is None:
        return "UNKNOWN", f"base={base} row never observed gone (unknown={unknown})"
    if lingering:
        return "FAULT", (f"base={base} original column still present in "
                         f"{len(lingering)} sample(s): {lingering[:8]} (unknown={unknown})")
    if unknown:
        # A run with unreadable samples cannot be asserted clean.
        return "UNKNOWN", (f"base={base} column removed, but {unknown} sample(s) "
                           "unreadable")
    return "PASS", f"base={base} row gone, original column removed, unknown=0"


if len(sys.argv) < 2:
    print("UNKNOWN: no input files given (refusing a vacuous pass)")
    sys.exit(2)

worst = "PASS"
for arg in sys.argv[1:]:
    path = Path(arg)
    verdict, detail = analyse(path)
    print(f"{path.name}: {verdict} - {detail}")
    if verdict == "FAULT":
        worst = "FAULT"
    elif verdict == "UNKNOWN" and worst != "FAULT":
        worst = "UNKNOWN"

print(f"overall: {worst}")
sys.exit(1 if worst == "FAULT" else 2 if worst == "UNKNOWN" else 0)
