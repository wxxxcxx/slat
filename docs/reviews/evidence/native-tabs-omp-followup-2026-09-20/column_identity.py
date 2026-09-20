#!/usr/bin/env python3
"""Track the fixture's ORIGINAL column identity across a whole run.

PASS requires the fixture to keep the column (space, column_id) it owned at
baseline, so a same-ordinal relocation cannot masquerade as clean.

Per-run verdict, with unknown propagated to the process exit:
  PASS    - baseline column held for every readable sample
  FAULT   - the fixture's window was observed owned by a DIFFERENT column
  UNKNOWN - cannot decide (unreadable samples, no baseline column, empty input)

Exit code is the strictest outcome across all inputs:
  1 if any FAULT, else 2 if any UNKNOWN, else 0 if all PASS.
  No arguments and empty input are UNKNOWN -> 2 (never a vacuous 0).

Relocation is not the only possible defect; column removal after disposal is
checked separately by column_disposal.py.

Usage: column_identity.py <run.jsonl> ...
"""
import gzip
import json
import sys
from pathlib import Path


def load(p):
    if str(p).endswith(".gz"):
        return [json.loads(l) for l in gzip.open(p, "rt").read().splitlines() if l.strip()]
    return [json.loads(l) for l in Path(p).read_text().splitlines() if l.strip()]


def analyse(path: Path):
    if not path.exists():
        return "UNKNOWN", "file missing", []
    try:
        rows = load(path)
    except Exception as e:
        return "UNKNOWN", f"unreadable input: {e}", []
    if not rows:
        return "UNKNOWN", "empty input", []

    base = None
    for r in rows:
        if r.get("fixture_column"):
            base = (r["fixture_column"]["space"], r["fixture_column"]["column"])
            break
    if base is None:
        return "UNKNOWN", "fixture never owned a column", []

    relocations = []
    unreadable = 0
    for r in rows:
        if r.get("spool", {}).get("ok") is False or r.get("fixture_in_spool") is None \
                or not isinstance(r.get("spool", {}).get("layouts"), dict):
            unreadable += 1
            continue
        col = r.get("fixture_column")
        if col is None:
            continue  # absent: disposal path, handled by column_disposal.py
        got = (col["space"], col["column"])
        if got != base:
            relocations.append({"tag": r.get("tag", r.get("round")),
                                "from": list(base), "to": list(got), "t": r.get("t")})

    if relocations:
        return "FAULT", (f"base={base} relocations={len(relocations)} "
                         f"unreadable={unreadable}"), relocations
    if unreadable:
        return "UNKNOWN", (f"base={base} no relocation, but {unreadable} "
                           "sample(s) unreadable"), []
    return "PASS", f"base={base} relocations=0 unreadable=0", []


if len(sys.argv) < 2:
    print("UNKNOWN: no input files given (refusing a vacuous pass)")
    sys.exit(2)

worst = "PASS"
for arg in sys.argv[1:]:
    path = Path(arg)
    verdict, detail, relocations = analyse(path)
    print(f"{path.name}: {verdict} - {detail}")
    for rel in relocations[:6]:
        print(f"    relocated {tuple(rel['from'])} -> {tuple(rel['to'])} at {rel['tag']}")
    if verdict == "FAULT":
        worst = "FAULT"
    elif verdict == "UNKNOWN" and worst != "FAULT":
        worst = "UNKNOWN"

print(f"overall: {worst}")
sys.exit(1 if worst == "FAULT" else 2 if worst == "UNKNOWN" else 0)
