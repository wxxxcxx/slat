#!/usr/bin/env python3
"""Neighbour frame drift, with a bounded reflow window and a settled-tail check.

Closing the fixture removes its column, which legitimately reflows the columns to
its right. That reflow is expected ONLY at the transition where the fixture's
column actually disappears. My previous version excused *any* neighbour movement
in *any* later sample while the fixture was absent, which could hide post-close
drift indefinitely. This version bounds it:

  - EXPECTED reflow: neighbour movement in the single transition where the
    fixture's owner column disappears (previous sample still had the column,
    current sample no longer does).
  - SETTLED TAIL: after the reflow transition plus a short settle allowance,
    any further neighbour movement is UNEXPLAINED and fails.
  - UNEXPLAINED drift before the row disappears also fails.
  - Unreadable samples are counted and make the run INCOMPLETE (exit 2), never a
    silent pass.

Exit: 1 unexplained drift; 2 unknown/unreadable/no input; 0 clean.

Usage: neighbours_omp.py <run.jsonl> ... [--settle N]
"""
import gzip
import json
import sys
from pathlib import Path

SETTLE_DEFAULT = 2  # samples after the reflow transition that may still move


def load(p):
    if str(p).endswith(".gz"):
        return [json.loads(l) for l in gzip.open(p, "rt").read().splitlines() if l.strip()]
    return [json.loads(l) for l in Path(p).read_text().splitlines() if l.strip()]


def analyse(path: Path, settle: int):
    if not path.exists():
        return "INCOMPLETE", "file missing", {}
    try:
        rows = load(path)
    except Exception as e:
        return "INCOMPLETE", f"unreadable input: {e}", {}
    if not rows:
        return "INCOMPLETE", "empty input", {}

    wid = next((r["cg"]["fixture"]["id"] for r in rows
                if r.get("cg", {}).get("fixture")), None)

    unreadable = 0
    readable = []
    for r in rows:
        cg = r.get("cg", {})
        if not cg.get("ok") or not isinstance(cg.get("rows"), list):
            unreadable += 1
            continue
        readable.append(r)

    # frame maps for readable samples
    frames = []
    for r in readable:
        cur = {x["id"]: (x["x"], x["y"], x["w"], x["h"], x["alpha"])
               for x in r["cg"]["rows"]
               if x.get("layer") == 0 and x.get("w", 0) > 0 and x.get("h", 0) > 0}
        frames.append((r, cur))

    reflow_index = None          # index of the transition where the column vanished
    for i in range(1, len(frames)):
        prev_col = frames[i - 1][0].get("fixture_column")
        cur_col = frames[i][0].get("fixture_column")
        if prev_col is not None and cur_col is None:
            reflow_index = i
            break

    unexplained = []
    expected = 0
    for i in range(1, len(frames)):
        r, cur = frames[i]
        _, prev = frames[i - 1]
        moves = {k for k in cur if k in prev and k != wid and prev[k] != cur[k]}
        if not moves:
            continue
        if reflow_index is not None and reflow_index <= i <= reflow_index + settle:
            expected += 1
        else:
            unexplained.append({"sample": r.get("n", r.get("tag")),
                                "surfaces": sorted(moves)[:6]})

    detail = {
        "wid": wid,
        "readable_samples": len(frames),
        "unreadable_samples": unreadable,
        "reflow_transition_index": reflow_index,
        "settle_allowance": settle,
        "expected_reflow_transitions": expected,
        "unexplained_transitions": len(unexplained),
        "unexplained_detail": unexplained[:6],
    }
    if unreadable:
        return "INCOMPLETE", f"{unreadable} unreadable sample(s)", detail
    if unexplained:
        return "FAIL", f"{len(unexplained)} unexplained neighbour transition(s)", detail
    return "PASS", (f"no unexplained drift; expected reflow at transition "
                    f"{reflow_index} (+/-{settle})"), detail


def main(argv):
    settle = SETTLE_DEFAULT
    if "--settle" in argv:
        i = argv.index("--settle")
        settle = int(argv[i + 1])
        argv = argv[:i] + argv[i + 2:]
    if len(argv) < 2:
        print("INCOMPLETE: no input files given (refusing a vacuous pass)")
        return 2

    worst = "PASS"
    for arg in argv[1:]:
        v, why, detail = analyse(Path(arg), settle)
        print(f"{Path(arg).name}: {v} - {why}")
        print(json.dumps(detail, indent=2))
        if v == "FAIL":
            worst = "FAIL"
        elif v == "INCOMPLETE" and worst != "FAIL":
            worst = "INCOMPLETE"
    print(f"overall: {worst}")
    return 1 if worst == "FAIL" else 2 if worst == "INCOMPLETE" else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
