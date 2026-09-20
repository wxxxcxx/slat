#!/usr/bin/env python3
"""Whole-desktop diff over steps.jsonl.

Prints, per sample: every column of every Space as `space:colid@ord=width[wins]`,
and flags any change between consecutive samples that does NOT involve the
fixture pid. This catches neighbour damage, extra/missing columns (including in
other Spaces), and order/width churn.
"""
import json, sys
from pathlib import Path

TMP = Path("/tmp/spool-native-tab-verify2")
PATH = Path(sys.argv[1]) if len(sys.argv) > 1 else TMP / "steps.jsonl"
PID = int(sys.argv[2]) if len(sys.argv) > 2 else 87548


def desktop(step):
    out = {}
    for sid, cols in step["layouts"].items():
        for c in cols:
            w = c["width"]
            wv = w.get("Absolute") if isinstance(w, dict) else w
            out[(sid, c["id"])] = (c["ordinal"], wv, c["kind"],
                                   tuple(sorted(x["id"] for x in c["windows"])))
    return out


def fmt(d):
    return " ".join(f"{sid}:{cid}@{o}={wv}[{','.join(map(str, ws))}]"
                    for (sid, cid), (o, wv, _, ws) in sorted(d.items()))


rows = [json.loads(l) for l in PATH.read_text().splitlines() if l.strip()]
prev = None
prev_label = None
for r in rows:
    d = desktop(r)
    fixture_ids = {w["id"] for w in r["windows"]}
    if prev is not None:
        added = {k: v for k, v in d.items() if k not in prev}
        removed = {k: v for k, v in prev.items() if k not in d}
        changed = {k: (prev[k], d[k]) for k in d if k in prev and d[k] != prev[k]}
        # classify: does the change involve a fixture window id or the fixture's own column?
        def involves_fixture(vals):
            for v in vals:
                if isinstance(v, dict):
                    if v.get("col") in fixture_ids:
                        return True
                if isinstance(v, tuple) and len(v) > 3 and any(x in fixture_ids for x in v[3]):
                    return True
            return False
        noise = (not added and not removed and not changed)
        if not noise:
            fixt = involves_fixture(list(added.values()) + list(removed.values())
                                    + [x for pair in changed.values() for x in pair]
                                    + [k for k in list(added) + list(removed)])
            tag = "FIXTURE" if fixt else "*** OTHER ***"
            print(f"[{tag}] {prev_label} -> {r['label']}")
            for k, v in added.items():
                print(f"    +col {k} = {v}")
            for k, v in removed.items():
                print(f"    -col {k} = {v}")
            for k, (a, b) in changed.items():
                print(f"    ~col {k}: {a} -> {b}")
    prev = d
    prev_label = r["label"]

print("\n=== final desktop ===")
print(fmt(prev))
