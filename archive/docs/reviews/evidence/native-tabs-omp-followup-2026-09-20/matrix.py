#!/usr/bin/env python3
"""Bounded close matrix: fresh isolated Ghostty per scenario, one measured close.

Each iteration launches a NEW Ghostty instance (`open -na`, own config dir), so
every close starts from a genuinely fresh single-window fixture. The instance is
killed afterwards, keeping fixture provenance exact.

Records for each scenario: exit code, decomposition, daemon-log branch hits.

Usage: matrix.py <n-per-scenario>
"""
import json
import subprocess
import sys
import time
from pathlib import Path

TMP = Path("/tmp/spool-omp-followup")
EVID = TMP / "evidence"
SPOOL = "/Users/W/.orca/workspaces/spool/cowfish/target/debug/spool"
DAEMON_LOG = TMP / "daemon.log"

N = int(sys.argv[1]) if len(sys.argv) > 1 else 1
PLANS = ["none", "tab-close", "tab-switch", "tab-switch-close", "tabs3-collapse"]


def log_lines():
    return DAEMON_LOG.read_text(errors="replace").splitlines()


def launch(cfgdir: Path):
    cfgdir.mkdir(parents=True, exist_ok=True)
    (cfgdir / "config").write_text(
        "window-save-state = never\n"
        "window-new-tab-position = current\n"
        "confirm-close-surface = false\n")
    env = {"XDG_CONFIG_HOME": str(cfgdir)}
    import os
    e = dict(os.environ); e.update(env)
    subprocess.run(["open", "-na", "Ghostty.app", "--args",
                    f"--config-file={cfgdir}/config"], env=e, timeout=30)
    time.sleep(4.5)
    # newest ghostty process using this config dir
    out = subprocess.run(["pgrep", "-f", f"config-file={cfgdir}/config"],
                         capture_output=True, text=True).stdout.split()
    if not out:
        return None, None
    pid = int(out[-1])
    rows = subprocess.run([SPOOL, "window", "list", "--pid", str(pid), "--json"],
                          capture_output=True, text=True).stdout
    try:
        doc = json.loads(rows)
        wid = doc["data"][0]["id"] if doc.get("data") else None
    except Exception:
        wid = None
    return pid, wid


results = []
for plan in PLANS:
    for i in range(N):
        cfg = TMP / f"cfg-{plan}-{i}"
        pid, wid = launch(cfg)
        if not pid or not wid:
            results.append({"plan": plan, "i": i, "outcome": "LAUNCH_FAILED"})
            print(f"[{plan}#{i}] LAUNCH_FAILED", flush=True)
            continue
        before = len(log_lines())
        pref = EVID / f"close-{plan}-{i}"
        rc = subprocess.call([sys.executable, str(TMP / "scenario.py"),
                              str(pid), str(wid), plan, str(pref),
                              f"{plan}#{i}"])
        # collect daemon branches for THIS wid
        branch = {"invalid_root": 0, "normal_missing": 0, "windowclosed": 0,
                  "space_destroyed": 0, "rebound": 0, "refused": 0}
        for line in log_lines()[before:]:
            if f"window_id={wid}" not in line and f"target={wid}" not in line:
                continue
            if "invalid retained root confirmed window teardown" in line:
                branch["invalid_root"] += 1
            if "inventories confirmed missing window" in line:
                branch["normal_missing"] += 1
            if "WindowClosed" in line:
                branch["windowclosed"] += 1
            if "SpaceWindowDestroyed" in line:
                branch["space_destroyed"] += 1
            if "rebound native target" in line:
                branch["rebound"] += 1
            if "refusing to infer continuity" in line:
                branch["refused"] += 1

        res = {"plan": plan, "i": i, "pid": pid, "wid": wid, "rc": rc, "branch": branch}
        rf = Path(str(pref) + ".jsonl.result.json")
        if rf.exists():
            res["timing"] = json.loads(rf.read_text())
        results.append(res)
        print(f"[{plan}#{i}] pid={pid} wid={wid} rc={rc} branch={branch}", flush=True)

        subprocess.run(["kill", str(pid)], capture_output=True)
        time.sleep(1.5)

Path(TMP / "matrix-results.json").write_text(json.dumps(results, indent=2))
ok = [r for r in results if r.get("rc") == 0]
print(f"\n=== {len(ok)}/{len(results)} valid PASS; "
      f"{sum(1 for r in results if r.get('rc') == 2)} INVALID baselines; "
      f"{sum(1 for r in results if r.get('rc') not in (0, 2))} other ===")
sys.exit(0 if len(ok) == len(results) else 1)
