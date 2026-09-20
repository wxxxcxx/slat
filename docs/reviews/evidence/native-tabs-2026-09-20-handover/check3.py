#!/usr/bin/env python3
"""Authoritative acceptance checker for Spool tab handover.

The invariant the historical Finder bug violated: a *continuing* fixture window
keeps its owning column identity. Only the native window id inside that column
may change as tabs are added, switched or closed.

Usage: check2.py <fixture-native-id> <file.jsonl> [<file.jsonl> ...]

Checks per sample:
  P1 fixture lost/replaced its owning column identity   -> FAIL (the historical bug)
  P2 fixture has no column slot at all                  -> FAIL
  P3 owning column became unavailable while fixture lives-> FAIL
  P4 one native id in 2+ columns simultaneously         -> FAIL
  P5 columns appeared in a Space that had none          -> FAIL
  P6 existing column changed ordinal/width without the
     Space's column set changing                        -> FAIL
"""
import gzip, json, sys
from pathlib import Path


def load(path):
    return [json.loads(l) for l in (gzip.open(path, "rt").read() if str(path).endswith(".gz") else Path(path).read_text()).splitlines() if l.strip()]


def snapshot(step):
    cols, loc = {}, {}
    for sid, cs in step["layouts"].items():
        for c in cs:
            w = c["width"]
            cols[(sid, c["id"])] = {
                "ord": c["ordinal"],
                "width": w.get("Absolute") if isinstance(w, dict) else w,
                "wins": [x["id"] for x in c["windows"]],
                "avail": [x["available"] for x in c["windows"]],
            }
            for x in c["windows"]:
                loc.setdefault(x["id"], []).append((sid, c["id"]))
    return cols, loc


def run(fixture, path):
    rows = load(path)
    fails, notes = [], []
    base_cols, base_loc = snapshot(rows[0])
    owners0 = base_loc.get(fixture, [])
    if not owners0:
        return [f"{Path(path).name}: fixture {fixture} absent at baseline"], notes
    base_owner = owners0[0]
    base_space = base_owner[0]

    # the set of native ids seen for the fixture chain = union over samples of
    # the column that owns base_owner (plus the original id)
    chain = {fixture}
    prev_cols, prev_row = base_cols, rows[0]

    for r in rows:
        cols, loc = snapshot(r)
        # extend chain: whatever native id sits in the owner column this sample
        if base_owner in cols:
            chain |= set(cols[base_owner]["wins"])
        owners = {c for wid in chain for c in loc.get(wid, [])}
        present = any(wid in loc for wid in chain)

        if present and base_owner not in owners:
            fails.append(f"P1 {r['label']}: fixture chain {sorted(chain)} owner "
                         f"moved {base_owner} -> {sorted(owners)}")
        if not present:
            fails.append(f"P2 {r['label']}: fixture chain has no column slot")
        if base_owner in cols and False in cols[base_owner]["avail"]:
            fails.append(f"P3 {r['label']}: owner {base_owner} unavailable")

        for wid, ls in loc.items():
            if len(ls) > 1:
                fails.append(f"P4 {r['label']}: native {wid} in columns {ls}")
        for sid, cs in r["layouts"].items():
            if sid != base_space and sid != "1" and cs:
                fails.append(f"P5 {r['label']}: Space {sid} has {len(cs)} columns")

        added = set(cols) - set(prev_cols)
        removed = set(prev_cols) - set(cols)
        if not added and not removed:
            for k in cols:
                if cols[k]["ord"] != prev_cols[k]["ord"]:
                    fails.append(f"P6 {r['label']}: col {k} ordinal "
                                 f"{prev_cols[k]['ord']} -> {cols[k]['ord']}")
                if cols[k]["width"] != prev_cols[k]["width"]:
                    fails.append(f"P6 {r['label']}: col {k} width "
                                 f"{prev_cols[k]['width']} -> {cols[k]['width']}")
        prev_cols, prev_row = cols, r
    return fails, notes


if __name__ == "__main__":
    fixture = int(sys.argv[1])
    failed = False
    for path in sys.argv[2:]:
        f, _ = run(fixture, path)
        failed |= bool(f)
        print(f"\n########## {Path(path).name}  [{'FAIL' if f else 'PASS'}]")
        for x in f[:12]:
            print("   FAIL:", x)
        if len(f) > 12:
            print(f"   ... {len(f)} failures")

    sys.exit(1 if failed else 0)
