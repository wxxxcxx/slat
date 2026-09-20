#!/usr/bin/env python3
"""Neighbour stability: during fixture-only tab operations, no OTHER window's
native frame may move, and no column outside the fixture's may change
ordinal/width.

Reports any sample where a non-fixture onscreen layer-0 window's frame differs
from its immediately preceding sample while the fixture's own column set is
unchanged.

Usage: neighbours.py <file.jsonl> [...]
"""
import gzip, json, sys
from pathlib import Path


def load(p):
    return [json.loads(l) for l in (gzip.open(p, "rt").read() if str(p).endswith(".gz") else Path(p).read_text()).splitlines() if l.strip()]


def frames(step):
    out = {}
    for w in step["cg"]:
        if w.get("layer") == 0 and w.get("onscreen") and w.get("w", 0) > 0 and w.get("h", 0) > 0:
            out[w["id"]] = (w["x"], w["y"], w["w"], w["h"])
    return out


def colset(step):
    return {(sid, c["id"]): (c["ordinal"],
                             c["width"].get("Absolute") if isinstance(c["width"], dict) else c["width"])
            for sid, cs in step["layouts"].items() for c in cs}


total_findings = 0
incomplete = False
for path in sys.argv[1:]:
    rows = load(path)
    print(f"\n########## {Path(path).name}")
    if any(r.get("cg_scope") != "desktop" for r in rows):
        print("  INCOMPLETE: native samples do not establish whole-desktop coverage")
        incomplete = True
    prev = None
    findings = 0
    for r in rows:
        if prev is not None:
            fp, fc = frames(prev), frames(r)
            cp, cc = colset(prev), colset(r)
            structural = set(cc) != set(cp)
            if not structural:
                # no column added/removed => nothing should have moved
                moved = {k: (fp[k], fc[k]) for k in fc if k in fp and fp[k] != fc[k]}
                changed_cols = {k: (cp[k], cc[k]) for k in cc if k in cp and cp[k] != cc[k]}
                if moved or changed_cols:
                    findings += 1
                    print(f"  {r['label']}: moved={moved} cols={changed_cols}")
        prev = r
    print(f"  {findings} sample(s) with unexplained neighbour motion")

    total_findings += findings

sys.exit(1 if total_findings else 2 if incomplete else 0)
