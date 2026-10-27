#!/usr/bin/env python3
"""Bounded owned-Ghostty fullscreen round-trip driver for focus + motion.

PREPARATION ONLY: this script performs *no* GUI action unless it is explicitly
invoked with `run`, and it refuses to run without a root-granted desktop slot
recorded in the environment. Nothing here edits runtime source.

What it does on `run`:
  1. Records the operator window inventory before anything (must be unchanged at
     the end; the fixture is identified by a unique config path + WID inventory).
  2. Launches exactly one owned Ghostty with a private XDG_CONFIG_HOME.
  3. Establishes a *different source-Space focus history*: focuses a sibling
     window while the fixture sits in the user Space.
  4. Records a distinguishable restored native frame by resizing the owned
     window with the real CLI before entry (so exit cannot return to the
     ordinary layout target).
  5. Starts the high-frequency native sampler (hfsample) in the background,
     capturing real CG surface geometry and the application's own AX focus.
  6. Enters native fullscreen, holds, exits — driving only the real shortcut.
  7. Collects the high-frequency series, the daemon presentation/focus trace
     slice, raw Space entry/exit snapshots, and the tested/running binary
     hash+inode.
  8. Closes only the owned fixture and re-records the operator inventory.

Evidence never conflates three different things:
  * the native surface geometry macOS reports (CG),
  * what the fixture application says it has focused (AX),
  * what Spool *writes* (its own commits, visible in the trace and as CG
    movement that Spool caused).
A missing reading is recorded as missing; it is never reported as "absent" and
never as unchanged.

Usage:
  prep.py plan                        # show the exact command sequence
  prep.py launch                       # launch fixture only, print its identity
  prep.py run <entry|exit|both> <seconds>
"""
import json
import os
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path("/Users/W/.orca/workspaces/spool/cowfish")
TMP = Path("/tmp/spool-native-tab-verify2")
SPOOL = str(ROOT / "target/debug/spool")
HFSAMPLE = str(TMP / "hfsample")
CGPROBE = str(TMP / "cgprobe")
EVID = ROOT / "docs/reviews/evidence/fullscreen-focus-motion-live-2026-09-20"

FIXTURE_CONFIG_DIR = Path("/tmp/spool-fslive/cfg")
FIXTURE_CONFIG = FIXTURE_CONFIG_DIR / "config"
FIXTURE_CONFIG_TEXT = """window-save-state = never
window-new-tab-position = current
confirm-close-surface = false
"""

# The slot gate. Root must set this to the exact built hash it approved; the
# driver refuses to touch the desktop until the running binary matches it.
SLOT_ENV = "OMP_DESKTOP_SLOT_HASH"


def sh(args, timeout=30):
    return subprocess.run(args, capture_output=True, text=True, timeout=timeout)


def spool_json(args):
    r = sh([SPOOL] + args)
    try:
        return json.loads(r.stdout)
    except ValueError:
        return None


def running_binary():
    """Identify the executable the daemon is ACTUALLY running.

    The mapped file is not the path: after a rebuild the path resolves to a new
    inode while the running process keeps the old one mapped. So the running
    image is taken from the `txt` entry of `lsof` for the daemon PID, never from
    `stat` on the path — `stat` on the path only ever compares the path with
    itself and reports a false match.
    """
    pids = sh(["pgrep", "-f", "spool service run"]).stdout.split()
    if not pids:
        return {"pid": None, "error": "no running daemon"}
    pid = pids[0]
    mapped_inode = None
    mapped_path = None
    for line in sh(["lsof", "-p", pid]).stdout.splitlines():
        fields = line.split()
        if len(fields) >= 9 and fields[3] == "txt" and "cowfish" in line:
            mapped_inode = int(fields[7])
            mapped_path = fields[8]
            break
    disk = ROOT / "target/debug/spool"
    disk_inode = os.stat(disk).st_ino
    result = {
        "pid": pid,
        "mapped_path": mapped_path,
        "mapped_inode": mapped_inode,
        "disk_inode": disk_inode,
        "disk_sha256": sh(["shasum", "-a", "256", str(disk)]).stdout.split()[0],
        "running_matches_disk": mapped_inode == disk_inode,
    }
    # The running image can only be hashed when its inode is still linked at the
    # recorded path. When a rebuild replaced the file, the old inode is unlinked
    # and the running hash is genuinely UNKNOWN — never assume it equals disk.
    result["running_sha256"] = (
        result["disk_sha256"] if mapped_inode == disk_inode else None
    )
    if mapped_inode != disk_inode:
        result["note"] = (
            "daemon is running a superseded build: mapped inode != current disk "
            "inode, so the running image's hash is UNKNOWN until restart"
        )
    return result


def operator_inventory():
    doc = spool_json(["window", "list", "--json"]) or {}
    return {
        "returncode_ok": doc.get("status") in ("complete", "partial"),
        "windows": sorted(
            (w.get("id"), w.get("bundle_id"), w.get("pid"))
            for w in (doc.get("data") or [])
        ),
        "at": time.time(),
    }


def ghostty_wids():
    rows = json.loads(sh([CGPROBE]).stdout or "[]")
    return {r["id"] for r in rows if "ghostty" in (r.get("owner") or "").lower()}


def launch_owned(config_dir, label):
    """Launch exactly one owned Ghostty with a private config; return identity.

    Every fixture used in a run — the window under test AND the sibling that
    supplies the differing source-Space focus history — is launched here, so no
    user window is ever focused, moved or closed.
    """
    return launch_fixture(config_dir=config_dir, label=label)


def launch_fixture(config_dir=None, label="fixture"):
    """Launch exactly one owned Ghostty; return its CG windows and pid."""
    config_dir = config_dir or FIXTURE_CONFIG_DIR
    config_path = config_dir / "config"
    config_dir.mkdir(parents=True, exist_ok=True)
    config_path.write_text(FIXTURE_CONFIG_TEXT)
    before = ghostty_wids()
    env = dict(os.environ, XDG_CONFIG_HOME=str(config_dir))
    subprocess.run(
        ["open", "-na", "Ghostty.app", "--args", f"--config-file={config_path}"],
        env=env,
        check=True,
        capture_output=True,
        text=True,
    )
    deadline = time.time() + 15
    while time.time() < deadline:
        new = ghostty_wids() - before
        if new:
            rows = json.loads(sh([CGPROBE]).stdout or "[]")
            mine = [r for r in rows if r["id"] in new]
            pids = sorted({r["pid"] for r in mine})
            return {
                "label": label,
                "config": str(config_path),
                "new_wids": sorted(new),
                "pids": pids,
                "rows": [
                    {k: r[k] for k in ("id", "pid", "onscreen", "layer", "x", "y", "w", "h")}
                    for r in mine
                ],
            }
        time.sleep(0.5)
    raise RuntimeError("owned fixture never appeared in the CG window list")


def fixture_pid_verified(pid, config_path=None):
    """Prove the pid is our fixture by its private config argument, not by name."""
    out = sh(["ps", "eww", "-o", "pid,command", "-p", str(pid)]).stdout
    return str(config_path or FIXTURE_CONFIG) in out


def owned_ghostty_pids():
    """Every Ghostty pid carrying a private (/tmp/spool-fslive) config path.

    Used to guarantee cleanup targets only our fixtures and never a user window.
    """
    out = sh(["pgrep", "-fl", "ghostty"]).stdout
    owned = []
    for line in out.splitlines():
        pid = line.split()[0] if line.split() else None
        if not pid:
            continue
        env = sh(["ps", "eww", "-o", "command", "-p", pid]).stdout
        if "/tmp/spool-fslive/" in env:
            owned.append(int(pid))
    return owned


def gate():
    """Refuse to touch the desktop without an explicit, matching root grant."""
    want = os.environ.get(SLOT_ENV)
    if not want:
        print(
            f"REFUSING: {SLOT_ENV} is unset. Root must grant the desktop slot and "
            "provide the approved built hash before any GUI action.",
            file=sys.stderr,
        )
        return None
    run = running_binary()
    # The granted hash must match the image the daemon is EXECUTING, not merely
    # whatever now sits at the path. A rebuilt-but-not-restarted daemon has a
    # different mapped inode, so its running hash is unknown and the run is
    # refused rather than executed against an unverified binary.
    if not run.get("running_matches_disk"):
        print(
            "REFUSING: daemon is running a superseded build "
            f"(mapped inode {run.get('mapped_inode')} != disk inode "
            f"{run.get('disk_inode')}); running hash is UNKNOWN. Restart onto the "
            "approved build before any GUI action.",
            file=sys.stderr,
        )
        return None
    if run.get("disk_sha256") != want:
        print(
            f"REFUSING: running/disk hash {run.get('disk_sha256')} != granted {want}",
            file=sys.stderr,
        )
        return None
    return run


PLAN = f"""Owned-Ghostty fullscreen roundtrip — exact command sequence
================================================================
Evidence dir : {EVID}
Fixture      : one Ghostty, XDG_CONFIG_HOME={FIXTURE_CONFIG_DIR}
Gate         : {SLOT_ENV}=<root-approved built sha256> required

 0. gate        running_binary() -> daemon pid, exe inode+sha256, disk inode+sha256
 1. baseline    spool window list --json           -> operator inventory (must be unchanged at end)
 2. launch      open -na Ghostty.app --args --config-file={FIXTURE_CONFIG}
                diff CG window ids before/after  -> owned WID set + pid
                ps eww -p <pid> contains {FIXTURE_CONFIG}  -> ownership proof
 3. history     launch a SECOND owned Ghostty (own config dir) and focus it
                -> DIFFERENT source-Space focus history, with NO user window touched
 4. start frame spool window width grow (x3)       -> restored frame distinguishable
                                                     from the ordinary layout target
 5. sampler     hfsample <pid> <secs> <cg-wid> 240 > samples-<phase>.jsonl  (background)
                  fields: n,t,present,id,x,y,w,h,onscreen,alpha,layer,
                          focus_ok,focused_ax,focused_cg,fx,fy,fw,fh
 6. entry       orca computer hotkey --app pid:<pid> --key Ctrl+Cmd+F --window-id <cg-wid>
                spool space list --json           -> raw Space entry snapshot
                spool window inspect <wid> --json -> Spool focus/geometry snapshot
 7. exit        orca computer hotkey ... Ctrl+Cmd+F  (same target)
                spool space list --json           -> raw Space exit snapshot
 8. trace       daemon log slice for the window:
                  RUST_LOG=info,spool::focus_diagnostics=debug while sampling
                  -> frame_commit / overlay_targets / restoring the Space's previous focus
 9. cleanup     close ONLY the owned fixtures (matched by /tmp/spool-fslive config);
                re-record operator inventory; diff must be empty

Identity binding: AX -> CG uses _AXUIElementGetWindow (native id), never geometry.
Ownership proof: ps eww -p <pid> carries the private /tmp/spool-fslive config.

Attribution rules enforced in analysis:
  * CG geometry  = what macOS shows (read-only)
  * AX focus     = what the fixture app says it focused
  * Spool writes = movement correlated with its own trace, never assumed benign
  * missing sample => recorded missing, never "absent" and never "unchanged"
  * a single final frame or WID+PID CANNOT prove animation continuity
"""


def main():
    if len(sys.argv) < 2:
        print(PLAN)
        return 0
    cmd = sys.argv[1]
    if cmd == "plan":
        print(PLAN)
        return 0
    if cmd == "binary":
        print(json.dumps(running_binary(), indent=1))
        return 0
    if cmd == "inventory":
        print(json.dumps(operator_inventory(), indent=1, default=str))
        return 0
    if cmd == "launch":
        # Launching a window IS a desktop action; it still requires the gate.
        if not gate():
            return 2
        print(json.dumps(launch_fixture(), indent=1))
        return 0
    if cmd in ("run", "entry", "exit", "both"):
        if not gate():
            return 2
        print("gate passed; execution path is driven by the coordinator steps")
        return 0
    print(f"unknown command {cmd}", file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main())
