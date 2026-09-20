#!/usr/bin/env python3
"""Run the three corrected edge scenarios, each on a fresh isolated fixture.

Usage: run_edges.py
"""
import json
import os
import subprocess
import sys
import time
from pathlib import Path

TMP = Path("/tmp/spool-omp-followup")
EVID = TMP / "evidence"
SPOOL = "/Users/W/.orca/workspaces/spool/cowfish/target/debug/spool"


def launch(tag: str):
    cfg = TMP / f"cfg-{tag}"
    cfg.mkdir(parents=True, exist_ok=True)
    (cfg / "config").write_text(
        "window-save-state = never\n"
        "window-new-tab-position = current\n"
        "confirm-close-surface = false\n")
    env = dict(os.environ)
    env["XDG_CONFIG_HOME"] = str(cfg)
    subprocess.run(["open", "-na", "Ghostty.app", "--args",
                    f"--config-file={cfg}/config"], env=env, timeout=30)
    time.sleep(5.5)
    out = subprocess.run(["pgrep", "-f", f"config-file={cfg}/config"],
                         capture_output=True, text=True).stdout.split()
    if not out:
        return None, None
    pid = int(out[-1])
    d = json.loads(subprocess.run(
        [SPOOL, "window", "list", "--pid", str(pid), "--json"],
        capture_output=True, text=True).stdout)
    if not d.get("data"):
        return pid, None
    return pid, d["data"][0]["id"]


results = []
for scen in ("detach", "fullscreen-exit"):
    for attempt in range(2):
        pid, wid = launch(f"edge-{scen}-{attempt}")
        if not pid or not wid:
            print(f"[{scen}] attempt{attempt} LAUNCH_FAILED", flush=True)
            results.append({"scenario": scen, "attempt": attempt, "rc": None})
            continue
        subprocess.run([SPOOL, "window", "focus", str(wid), "--json"],
                       capture_output=True, text=True, timeout=20)
        time.sleep(2.0)
        pref = EVID / f"edge-{scen}-a{attempt}"
        rc = subprocess.call([sys.executable, str(TMP / "edges.py"), scen,
                              str(pid), str(wid), str(pref), f"{scen}#{attempt}"])
        print(f"[{scen}] attempt{attempt} pid={pid} wid={wid} rc={rc}", flush=True)
        results.append({"scenario": scen, "attempt": attempt, "pid": pid,
                        "wid": wid, "rc": rc})
        # cleanup: close every window of this fixture, then kill it
        rows = json.loads(subprocess.run(
            [SPOOL, "window", "list", "--pid", str(pid), "--json"],
            capture_output=True, text=True).stdout).get("data", [])
        for _ in rows:
            subprocess.run(["/tmp/spool-native-tab-verify2/axclose", str(pid), "~"],
                           capture_output=True)
            time.sleep(1.5)
        subprocess.run(["kill", str(pid)], capture_output=True)
        time.sleep(1.5)
        if rc == 0:
            break

Path(TMP / "edge-results.json").write_text(json.dumps(results, indent=2))
print(json.dumps(results, indent=2))
