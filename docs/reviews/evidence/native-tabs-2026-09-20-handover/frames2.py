#!/usr/bin/env python3
"""Frame-equality proof across handovers, scoped to the fixture's own column.

The fixture chain is grown only from the native id occupying the fixture's
*own column* (or its declared slot), so unrelated windows of the same pid
(e.g. the user's other Finder window) never enter the chain.

Usage: frames2.py <column-id> <file.jsonl> [...]
"""
import gzip, json, sys
from pathlib import Path


def load(p):
    return [json.loads(l) for l in (gzip.open(p, "rt").read() if str(p).endswith(".gz") else Path(p).read_text()).splitlines() if l.strip()]


def onscreen(step):
    out = {}
    for w in step["cg"]:
        if w.get("layer") == 0 and w.get("onscreen") and w.get("w", 0) > 400:
            out[w["id"]] = (w["x"], w["y"], w["w"], w["h"])
    return out


def occupant(step, col):
    for sid, cs in step["layouts"].items():
        for c in cs:
            if c["id"] == col:
                return [x["id"] for x in c["windows"]]
    return []


def run(col, path):
    rows = load(path)
    chain = set(occupant(rows[0], col))
    print(f"\n########## {Path(path).name}  (column {col}, seed {sorted(chain)})")
    prev_os, prev_id, bad, n = None, None, 0, 0
    for r in rows:
        chain |= set(occupant(r, col))
        os_ = onscreen(r)
        visible = [i for i in chain if i in os_]
        if visible:
            cur = visible[0]
            if prev_id is not None and cur != prev_id:
                n += 1
                a, b = prev_os.get(prev_id), os_[cur]
                same = (a == b)
                if not same:
                    bad += 1
                print(f"  {r['label']:26} {prev_id}->{cur} out={a} in={b} "
                      f"{'SAME' if same else 'DIFFERENT'}")
            prev_id, prev_os = cur, os_
    print(f"  {n} handover(s), {bad} frame change(s)")
    return bad


if __name__ == "__main__":
    col = int(sys.argv[1])
    total = sum(run(col, p) for p in sys.argv[2:])
    print(f"\nTOTAL frame-changing handovers: {total}")

    sys.exit(1 if total else 0)
