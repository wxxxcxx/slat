#!/usr/bin/env python3
"""Acceptance observation harness for Spool native-tab handover.

Records, per step:
  - native CG surfaces for all applications (titles stripped) (id, onscreen, frame, layer, alpha)
  - AX windows for the fixture pid (title, pos, size, tab bar presence)
  - Spool layout for each Space (columns: id, ordinal, kind, width, windows)
  - Spool window list rows for the fixture pid (entity id, space, available, floating)
Steps are appended to a JSONL file; nothing is asserted here.
"""
import json, subprocess, sys, os, time
from contextvars import ContextVar

collection_issues = ContextVar("collection_issues", default=None)
from pathlib import Path

ROOT = Path("/Users/W/.orca/workspaces/spool/cowfish")
TMP = Path("/tmp/spool-native-tab-verify2")
SPOOL = str(ROOT / "target/debug/spool")
CGPROBE = str(TMP / "cgprobe")
AXPROBE = str(TMP / "axprobe")


def sh(args, timeout=20):
    result = subprocess.run(args, capture_output=True, text=True, timeout=timeout,
                            check=True)
    return result.stdout


def cg(pid):
    out = sh([CGPROBE])
    try:
        rows = json.loads(out)
        return [{k: v for k, v in row.items() if k not in ("name", "owner")} for row in rows]
    except Exception:
        raise RuntimeError("native CG observation failed")


def ax(pid):
    return sh([AXPROBE, str(pid)])


def spool_json(args):
    result = subprocess.run([SPOOL] + args, capture_output=True, text=True, timeout=20)
    try:
        doc = json.loads(result.stdout)
    except (TypeError, ValueError) as exc:
        raise RuntimeError("Spool returned invalid JSON") from exc
    partial = result.returncode == 3 and doc.get("status") == "partial"
    if result.returncode != 0 and not partial:
        raise RuntimeError(f"Spool collection failed: {args} (exit {result.returncode})")
    if "data" not in doc or doc.get("status") not in ("complete", "partial"):
        raise RuntimeError("Spool returned an unsuccessful observation")
    if partial or doc.get("issues"):
        issues = collection_issues.get()
        if issues is not None:
            issues.append({"command": args, "status": doc.get("status"),
                           "issues": doc.get("issues", [])})
    return doc


def layouts():
    spaces = spool_json(["space", "list", "--json"])
    ids = []
    for row in (spaces.get("data") or []):
        ids.append(row.get("id"))
    result = {}
    for sid in ids:
        if sid is None:
            continue
        doc = spool_json(["space", "layout", "inspect", "--space", str(sid), "--json"])
        cols = []
        data = doc.get("data") or {}
        for c in (data.get("columns") or []):
            cols.append({
                "id": c.get("id"),
                "ordinal": c.get("ordinal"),
                "kind": c.get("kind"),
                "width": c.get("width_intent"),
                "windows": [{"id": w.get("id"), "available": w.get("available"),
                             "visible": w.get("visible")} for w in (c.get("windows") or [])],
            })
        result[str(sid)] = cols
    return result


def spool_windows(pid):
    doc = spool_json(["window", "list", "--json"])
    rows = []
    for w in (doc.get("data") or []):
        if w.get("pid") != pid:
            continue
        rows.append({k: w.get(k) for k in
                     ("id", "pid", "title", "space_id", "available", "floating", "minimized", "on_screen")})
    return rows


def spool_window_detail(wid):
    doc = spool_json(["window", "inspect", str(wid), "--json"])
    d = doc.get("data") or {}
    return {
        "layout": d.get("layout"),
        "geometry": d.get("geometry"),
        "membership": d.get("membership"),
        "state": d.get("state"),
        "identity": d.get("identity"),
    }


def sample(label, pid, windows):
    collection_issues.set([])
    step = {
        "label": label,
        "t": time.time(),
        "pid": pid,
        "cg": cg(pid),
        "cg_scope": "desktop",
        "ax": ax(pid),
        "layouts": layouts(),
        "windows": spool_windows(pid),
        "tracked": {str(w): spool_window_detail(w) for w in windows},
    }
    step["collection_issues"] = collection_issues.get()
    step["sample_finished_at"] = time.time()
    return step


def append(path, step):
    with open(path, "a") as f:
        f.write(json.dumps(step, ensure_ascii=False) + "\n")


if __name__ == "__main__":
    label = sys.argv[1]
    pid = int(sys.argv[2])
    windows = [int(x) for x in sys.argv[3:]]
    path = TMP / "steps.jsonl"
    step = sample(label, pid, windows)
    append(path, step)
    cgrows = [w for w in step["cg"] if w.get("layer") == 0 and w.get("w", 0) > 200]
    print(f"== {label} pid={pid}")
    print(f"  cg layer0: {[(w['id'], w['onscreen'], int(w['x']), int(w['w'])) for w in cgrows]}")
    print(step["ax"].strip())
    for sid, cols in step["layouts"].items():
        mine = [c for c in cols if any(w["id"] in {r["id"] for r in step["windows"]} for w in c["windows"])]
        print(f"  space {sid}: cols={len(cols)} mine={json.dumps(mine)}")
    print(f"  spool windows: {json.dumps(step['windows'])}")
