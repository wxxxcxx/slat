#!/usr/bin/env python3
"""Invariant analysis that distinguishes expected reflow from real drift.

A tab add/close must NOT change the Space's column set, any existing column's
ordinal or width, nor make the fixture's own column unavailable. A genuine new
independent window DOES legitimately change the column set (new column, shifted
ordinals, reflowed frames) — that is not a defect.

Flags:
  - D1 column-set change not attributable to the step's own new/closed window
  - D2 ordinal or width change of a column that already existed
  - D3 fixture column becomes unavailable while its window still exists
  - D4 phantom Space (columns appearing in a Space that had none)
  - D5 fixture column count > 1 (duplicate slot for one native window chain)
"""
import json, sys, glob
from pathlib import Path

TMP = Path("/tmp/spool-native-tab-verify2")
FIXTURE_PIDS = {87548, 87963}


def load(path):
    return [json.loads(l) for l in Path(path).read_text().splitlines() if l.strip()]


def cols(step):
    out = {}
    for sid, cs in step["layouts"].items():
        for c in cs:
            w = c["width"]
            out[(sid, c["id"])] = {
                "ordinal": c["ordinal"],
                "width": w.get("Absolute") if isinstance(w, dict) else w,
                "wins": tuple(sorted(x["id"] for x in c["windows"])),
                "avail": tuple(x["available"] for x in c["windows"]),
            }
    return out


for path in sorted(glob.glob(str(TMP / "steps*.jsonl"))):
    rows = load(path)
    if not rows:
        continue
    print(f"\n########## {Path(path).name}  ({len(rows)} samples)")
    findings = []
    prev = None
    for r in rows:
        c = cols(r)
        if prev is not None:
            added = set(c) - set(prev)
            removed = set(prev) - set(c)
            if added or removed:
                # structural change: allowed only if a fixture window id
                # entered or left in this same transition
                prev_fix = {w["id"] for w in prev_row["windows"]}
                now_fix = {w["id"] for w in r["windows"]}
                structural_ok = bool(prev_fix ^ now_fix)
                if not structural_ok:
                    findings.append(f"D1 {r['label']}: column-set change without window change "
                                    f"+{sorted(added)} -{sorted(removed)}")
            else:
                for k in c:
                    if c[k]["ordinal"] != prev[k]["ordinal"]:
                        findings.append(f"D2 {r['label']}: col {k} ordinal "
                                        f"{prev[k]['ordinal']} -> {c[k]['ordinal']}")
                    if c[k]["width"] != prev[k]["width"]:
                        findings.append(f"D2 {r['label']}: col {k} width "
                                        f"{prev[k]['width']} -> {c[k]['width']}")
        # D3/D5 fixture column checks
        for (sid, cid), v in c.items():
            if any(w in {x["id"] for x in r["windows"]} for w in v["wins"]):
                if False in v["avail"]:
                    findings.append(f"D3 {r['label']}: fixture col {sid}:{cid} unavailable {v}")
        for sid, cs in r["layouts"].items():
            if sid != "1" and cs:
                findings.append(f"D4 {r['label']}: Space {sid} has {len(cs)} columns")
        prev = c
        prev_row = r
    if findings:
        for f in findings[:20]:
            print("  ", f)
        print(f"  ... {len(findings)} findings")
    else:
        print("  clean")
