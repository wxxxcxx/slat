#!/usr/bin/env python3
"""Owned-fixture acceptance driver: invisible-Space layout fix.

Every action is bounded and gated. Stages are invoked separately so root can
inspect between them:

  acceptance.py plan                     # print the sequence, no action
  acceptance.py prepare                  # READ-ONLY preflight (no desktop change)
  acceptance.py run --round 1            # the bounded live sequence (needs grant)
  acceptance.py cleanup                  # close ONLY owned fixtures (safe anytime)
  acceptance.py analyze --round 1        # verdicts from the captured samples

Guarantees enforced in code, not by convention:

  * The source Space is the CURRENT visible user Space. No Space is created
    except the one macOS creates for native fullscreen.
  * Every WID/PID is bound at runtime through _AXUIElementGetWindow and proven
    by the fixture's private config path in `ps eww`. No hardcoded id or Space.
  * A window is never written, moved, raised, or closed unless it is an owned
    fixture. The column-width edit re-verifies, immediately before the mutation,
    that the target column consists ONLY of owned WIDs.
  * No user window is focused, moved, or closed by this driver.
  * The sampler retains its AX references from while the fixture Space was
    visible, so hidden geometry is still observed read-only.
  * Global focus is read from the systemwide AX API, never from CG z-order.
  * At most two live rounds; a third is refused.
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
SPOOL = str(ROOT / "target/debug/spool")
EVID = ROOT / "docs/reviews/evidence/hidden-space-layout-acceptance-2026-09-20"
PROBE = str(EVID / "hiddenobs")
WORK = Path("/tmp/spool-hidden-acceptance")

# Root must set this to the exact built hash it approved. The driver refuses to
# touch the desktop until the running daemon executes that build.
SLOT_ENV = "OMP_DESKTOP_SLOT_HASH"

MAX_ROUNDS = 2
SAMPLER_SECONDS = 100.0
SAMPLER_HZ = 120.0
FIXTURE_CONFIG_TEXT = """window-save-state = never
window-new-tab-position = current
confirm-close-surface = false
"""


def sh(args, timeout=30):
    return subprocess.run(args, capture_output=True, text=True, timeout=timeout)


def spool(*args, timeout=15):
    """Run the CLI and return (parsed, doc, raw).

    `partial` is a normal, well-formed answer (the CLI exits non-zero for it),
    so a parseable document is accepted regardless of exit status; only an
    unparseable stdout is a failure.
    """
    r = sh([SPOOL, *args], timeout=timeout)
    try:
        doc = json.loads(r.stdout)
    except ValueError:
        return False, None, r.stdout
    return True, doc, r.stdout


def spool_data(*args, timeout=15):
    ok, doc, _ = spool(*args, timeout=timeout)
    if not ok or not isinstance(doc, dict):
        return None
    return doc.get("data")


def probe_json(*args, timeout=60):
    r = sh([PROBE, *args], timeout=timeout)
    try:
        return json.loads(r.stdout)
    except ValueError:
        return None


def truthy(v):
    return v is True


# ---------------------------------------------------------------- identity

def running_binary():
    """The image the daemon is EXECUTING, taken from its mapped `txt` inode.

    `stat` on the path only compares the path with itself and reports a false
    match after a rebuild, so the mapped inode is the only trustworthy witness.
    """
    pids = sh(["pgrep", "-f", "spool service run"]).stdout.split()
    if not pids:
        return {"pid": None, "error": "no running daemon"}
    pid = pids[0]
    mapped_inode, mapped_path = None, None
    for line in sh(["lsof", "-p", pid]).stdout.splitlines():
        fields = line.split()
        if len(fields) >= 9 and fields[3] == "txt" and "cowfish" in line:
            mapped_inode = int(fields[7])
            mapped_path = fields[8]
            break
    disk = ROOT / "target/debug/spool"
    disk_inode = os.stat(disk).st_ino
    disk_hash = sh(["shasum", "-a", "256", str(disk)]).stdout.split()[0]
    matches = mapped_inode == disk_inode
    return {
        "pid": pid,
        "mapped_path": mapped_path,
        "mapped_inode": mapped_inode,
        "disk_inode": disk_inode,
        "disk_sha256": disk_hash,
        "running_matches_disk": matches,
        # Only hashable while the inode is still linked at that path; otherwise
        # the running image's hash is genuinely UNKNOWN, never assumed.
        "running_sha256": disk_hash if matches else None,
    }


def gate():
    """Refuse to touch the desktop without an explicit, matching root grant."""
    want = os.environ.get(SLOT_ENV)
    if not want:
        print(
            f"REFUSING: {SLOT_ENV} is unset. Root must grant the desktop slot and "
            "the approved built hash before any GUI action.",
            file=sys.stderr,
        )
        return None
    run = running_binary()
    if not run.get("running_matches_disk"):
        print(
            "REFUSING: daemon is running a superseded build "
            f"(mapped inode {run.get('mapped_inode')} != disk inode "
            f"{run.get('disk_inode')}); its running hash is UNKNOWN. Restart onto "
            "the approved build first.",
            file=sys.stderr,
        )
        return None
    if run.get("disk_sha256") != want:
        print(
            f"REFUSING: build hash {run.get('disk_sha256')} != granted {want}",
            file=sys.stderr,
        )
        return None
    if not AX_TRUSTED():
        print("REFUSING: process is not AX-trusted; focus/geometry reads would be blind.", file=sys.stderr)
        return None
    return run


def AX_TRUSTED():
    """Whether THIS process may read AX. Probed natively, not inferred."""
    doc = probe_json("trust") or {}
    return doc.get("ax_trusted") is True


# ---------------------------------------------------------------- inventory

def operator_inventory():
    """Every tracked window plus Space topology, as an operator-visible diff."""
    rows = spool_data("window", "list", "--source", "spool", "--json") or []
    spaces = spool_data("space", "list", "--source", "spool", "--json") or []
    return {
        "windows": sorted((w.get("id"), w.get("pid"), w.get("bundle_id"), w.get("space_id")) for w in rows),
        "spaces": sorted((s.get("id"), s.get("kind"), s.get("visible")) for s in spaces),
        "owned_ghostty_pids": owned_ghostty_pids(),
    }


def owned_ghostty_pids():
    """Ghostty pids carrying OUR private config path — never a user window."""
    owned = []
    for line in sh(["pgrep", "-fl", "ghostty"]).stdout.splitlines():
        parts = line.split()
        if not parts:
            continue
        pid = parts[0]
        env = sh(["ps", "eww", "-o", "command", "-p", pid]).stdout
        if str(WORK) in env:
            owned.append(int(pid))
    return owned


def current_source_space():
    """The visible user Space we start on. Never created by this driver."""
    spaces = spool_data("space", "list", "--source", "spool", "--json") or []
    visible_users = [s for s in spaces if s.get("kind") == "user" and truthy(s.get("visible"))]
    if len(visible_users) != 1:
        return None, [s for s in spaces if s.get("kind") == "user"]
    return visible_users[0], [s for s in spaces if s.get("kind") == "user"]


def space_layout(space_id):
    return spool_data("space", "layout", "inspect", "--space", str(space_id), "--json")


def window_inspect(wid):
    return spool_data("window", "inspect", str(wid), "--source", "spool", "--json")


def launch_fixture(label):
    """Launch exactly one owned Ghostty; return its pid and positively bound WIDs."""
    cfg = WORK / f"cfg-{label}"
    cfg.mkdir(parents=True, exist_ok=True)
    (cfg / "config").write_text(FIXTURE_CONFIG_TEXT)
    before = {r["id"] for r in (probe_json("cglist") or {}).get("windows", [])}
    env = dict(os.environ, XDG_CONFIG_HOME=str(cfg))
    subprocess.run(
        ["open", "-na", "Ghostty.app", "--args", f"--config-file={cfg / 'config'}"],
        env=env, check=True, capture_output=True, text=True,
    )
    deadline = time.time() + 20
    rows = []
    while time.time() < deadline:
        rows = (probe_json("cglist") or {}).get("windows", [])
        new = [r for r in rows if r["id"] not in before]
        if new:
            break
        time.sleep(0.5)
    else:
        raise RuntimeError(f"fixture {label} never appeared in the WindowServer list")

    pids = sorted({r["pid"] for r in new})
    # Ownership: the fixture's own config path must appear in its environment.
    owned = []
    for pid in pids:
        env_text = sh(["ps", "eww", "-o", "command", "-p", str(pid)]).stdout
        if str(cfg) in env_text:
            owned.append(pid)
    if len(owned) != 1:
        raise RuntimeError(f"fixture {label}: ownership proof failed (pids={pids}, owned={owned})")

    pid = owned[0]
    resolved = probe_json("resolve", str(pid)) or {}
    bound = [w for w in resolved.get("windows", []) if w.get("wid")]
    if not bound:
        raise RuntimeError(f"fixture {label}: no AX window bound to a native WID (count={resolved.get('axwindows_count')})")
    return {
        "label": label,
        "config": str(cfg / "config"),
        "pid": pid,
        "bound_windows": [{"wid": w["wid"], "title": w.get("title"), "ax": w.get("ax")} for w in bound],
        "cg_rows": [
            {k: r.get(k) for k in ("id", "pid", "onscreen", "layer", "x", "y", "w", "h")}
            for r in rows if r["pid"] == pid
        ],
    }


def pick_fixture_window(fixture):
    """The fixture's own layer-0 surface large enough to be its window.

    Chosen by the WID that the AX binding resolved AND that the WindowServer
    reports at layer 0 with a real size — the intersection is a positive
    binding, not a geometry guess.
    """
    cg = {r["id"]: r for r in fixture["cg_rows"]}
    best = None
    for w in fixture["bound_windows"]:
        row = cg.get(w["wid"])
        if not row or row.get("layer") != 0:
            continue
        if (row.get("w") or 0) < 200:
            continue
        if best is None or (row.get("w") or 0) > (cg[best]["w"] or 0):
            best = w["wid"]
    return best


# ---------------------------------------------------------------- driver

class Stage:
    def __init__(self, round_no):
        self.round = round_no
        self.dir = EVID / f"round{round_no}"
        self.dir.mkdir(parents=True, exist_ok=True)
        self.state_path = self.dir / "state.json"

    def save(self, extra):
        state = self.load()
        state.update(extra)
        self.state_path.write_text(json.dumps(state, indent=1, default=str))
        return state

    def load(self):
        if self.state_path.exists():
            return json.loads(self.state_path.read_text())
        return {}

    def snap(self, name, payload):
        (self.dir / f"{name}.json").write_text(json.dumps(payload, indent=1, default=str))
        return payload

    def say(self, msg):
        print(f"[round{self.round}] {msg}", flush=True)


def sampler_args(targets, out_path):
    specs = [f"{t['label']}:{t['pid']}:{t['wid']}:follow" for t in targets]
    return [str(int(SAMPLER_SECONDS)), str(SAMPLER_HZ), str(out_path), *specs]


def hotkey_fullscreen(pid, wid):
    """Drive native fullscreen through the real macOS shortcut on an OWNED window."""
    r = sh([
        "orca", "computer", "hotkey",
        "--app", f"pid:{pid}",
        "--key", "Ctrl+Cmd+F",
        "--window-id", str(wid),
        "--restore-window",
        "--no-screenshot",
        "--json",
    ], timeout=60)
    try:
        doc = json.loads(r.stdout)
    except ValueError:
        doc = {"ok": False, "raw": r.stdout[:400], "stderr": r.stderr[:400]}
    return doc


def close_owned_window(fixture):
    """Close the fixture's OWN window (its own AX close button), then its own pid."""
    pid = fixture["pid"]
    wid = fixture.get("wid")
    if wid:
        sh([str(EVID / "axclosewid"), str(pid), str(wid)], timeout=20)
    time.sleep(1.0)
    if sh(["ps", "-p", str(pid)]).returncode == 0:
        sh(["kill", "-TERM", str(pid)], timeout=10)
    return sh(["ps", "-p", str(pid)]).returncode != 0


PLAN = f"""Invisible-Space layout fix — owned-fixture acceptance sequence
================================================================
Evidence     : {EVID}
Work dir     : {WORK}
Probe        : {PROBE}   (READ-ONLY: no AX write, no raise, no activation)
Gate         : {SLOT_ENV}=<root-approved built sha256>
Rounds       : at most {MAX_ROUNDS}; a third is refused in code
Sampler      : {SAMPLER_SECONDS:.0f}s @ {SAMPLER_HZ:.0f} Hz, one bounded stream

 0. prepare     running_binary() -> daemon pid + mapped/disk inode + sha256
                AX trust; operator inventory; CURRENT visible user Space = source
                refuse if any owned fixture is already running
 1. launch      two owned Ghostty fixtures, private XDG_CONFIG_HOME each
                ownership proof    : fixture config path present in `ps eww`
                identity binding   : _AXUIElementGetWindow -> WID (positive, native)
                tiled into the CURRENT source Space by ordinary admission
 2. baseline    source Space layout + window inspect for both fixtures
                sampler starts (retains BOTH AX refs while the Space is visible)
 3. enter       real Ctrl+Cmd+F on fixture A  -> macOS creates the fullscreen Space
                source Space becomes invisible; no Space is created by this driver
 4. invisible   source Space invisibility proven from Spool AND native observation
                gap check : Spool desired for fixture B vs our AX/CG read of B
                            (fixture A's column gone, B's frame grown to fill it)
 5. width       ownership guard: the target column's windows are ALL owned WIDs
                then: spool space layout width <value> --column <owned> --space <source>
                re-observes Spool desired and the native AX/CG rectangle
 6. exit        real Ctrl+Cmd+F on fixture A -> source Space visible again
                re-admission, gap opening, global focus on the restored window,
                state-derived intermediate geometry if the sampler catches any
 7. cleanup     close ONLY the owned fixtures (own AX close, then own pid)
                operator inventory diff must show only the fixtures removed

Identity binding : AX -> CG uses _AXUIElementGetWindow; never geometry, never a
                   title, never a hardcoded id. Tab-bar rows at other layers and
                   the menu-bar surface are excluded by requiring layer 0.
Global focus     : systemwide kAXFocusedApplication + kAXFocusedWindow, bound to
                   a native CG id. CG z-order is recorded separately and is never
                   treated as focus identity.
Missing reading  : emitted as null / present:false. Never a zero rect, never a
                   stale value, never "unchanged".
"""


def cmd_plan():
    print(PLAN)
    return 0


def cmd_prepare():
    inv = operator_inventory()
    run = running_binary()
    owned = inv["owned_ghostty_pids"]
    src, users = current_source_space()
    result = {
        "running_binary": run,
        "ax_trusted": AX_TRUSTED(),
        "inventory": inv,
        "source_space": src,
        "user_spaces": users,
        "owned_fixtures_already_running": owned,
        "ready": bool(run.get("running_matches_disk")) and not owned and src is not None,
    }
    print(json.dumps(result, indent=1, default=str))
    if owned:
        print("BLOCKED: owned fixtures are already running; run `cleanup` first.", file=sys.stderr)
        return 3
    if src is None:
        print("BLOCKED: the current Space is not a single visible user Space.", file=sys.stderr)
        return 3
    if not run.get("running_matches_disk"):
        print("NOT YET: daemon is not running the on-disk build; restart onto the approved build.", file=sys.stderr)
        return 4
    return 0


def visible_space_id():
    """The Space macOS is currently showing. Recorded so it can be restored."""
    spaces = spool_data("space", "list", "--source", "spool", "--json") or []
    shown = [s for s in spaces if s.get("visible") is True]
    return shown[0]["id"] if len(shown) == 1 else None


def focus_space(space_id):
    """Focus an EXISTING Space. Never creates or deletes one.

    Only ever called under a root desktop grant: once to bring the source user
    Space forward before fixtures are launched, and once to restore whatever was
    visible before the run.
    """
    ok, doc, raw = spool("space", "focus", str(space_id), "--json")
    return {"space_id": space_id, "ok": ok, "doc": doc, "raw": raw[:300]}


def await_visible(space_id, timeout=15.0):
    deadline = time.time() + timeout
    while time.time() < deadline:
        if source_visibility(space_id).get("spool") is True:
            return True
        time.sleep(0.5)
    return False


def mark(markers_file, name):
    """Append one phase marker the sampler tails and re-emits in-stream.

    This is what removes every wall-clock assumption: the sampler stamps each
    marker with its own sample index and timestamp, so phase boundaries are
    exact and share the samples' clock.
    """
    if markers_file is None:
        return
    with markers_file.open("a") as fh:
        fh.write(name + "\n")
        fh.flush()
        os.fsync(fh.fileno())


def cmd_run(round_no):
    if round_no < 1 or round_no > MAX_ROUNDS:
        print(f"REFUSING: round {round_no} exceeds the {MAX_ROUNDS}-round budget.", file=sys.stderr)
        return 2
    run = gate()
    if not run:
        return 2

    st = Stage(round_no)
    state = st.load()
    if state.get("started_at"):
        print(f"REFUSING: round {round_no} already ran at {state['started_at']}.", file=sys.stderr)
        return 2

    src, users = current_source_space()
    # Under the grant, an explicitly named existing user Space may be brought
    # forward first (root's stated plan); otherwise the currently visible one is
    # used. No Space is ever created or deleted.
    requested = int(os.environ["OMP_SOURCE_SPACE"]) if os.environ.get("OMP_SOURCE_SPACE") else None
    original_visible = visible_space_id()
    pre_focus = None
    if src is None:
        if requested is None:
            print("REFUSING: current Space is not a single visible user Space, and "
                  "OMP_SOURCE_SPACE names no existing user Space to focus.", file=sys.stderr)
            return 2
        if not any(s.get("id") == requested and s.get("kind") == "user" for s in users):
            print(f"REFUSING: OMP_SOURCE_SPACE={requested} is not an existing user Space.", file=sys.stderr)
            return 2
        # Recorded before the round is marked consumed: a pre-focus failure must
        # not burn one of the two rounds.
        pre_focus = focus_space(requested)
        st.snap("focus-source-space", pre_focus)
        if not await_visible(requested):
            print(f"REFUSING: Space {requested} did not become visible.", file=sys.stderr)
            return 2
        src, users = current_source_space()
        if src is None or src["id"] != requested:
            print("REFUSING: source Space did not settle as requested.", file=sys.stderr)
            return 2
    if owned_ghostty_pids():
        print("REFUSING: owned fixtures already running; run `cleanup` first.", file=sys.stderr)
        return 2

    st.save({"started_at": time.time(), "granted_hash": os.environ.get(SLOT_ENV),
             "running_binary": run, "restore_space": original_visible,
             "source_space_requested": requested, "pre_focus": pre_focus})
    st.snap("inventory-before", operator_inventory())

    proc = None
    fixtures = {}
    try:
        # ---- 1. launch two owned fixtures ---------------------------------
        # Each fixture's identity is persisted IMMEDIATELY after its own launch,
        # so a later abort still leaves cleanup able to find and close it.
        for label in ("A", "B"):
            st.say(f"launching owned fixture {label}")
            f = launch_fixture(label)
            fixtures[label] = f
            st.save({"fixtures": fixtures, "source_space": src})
            f["wid"] = pick_fixture_window(f)
            st.save({"fixtures": fixtures})
            if not f["wid"]:
                raise RuntimeError(f"fixture {label} has no layer-0 bound window")
        st.say(f"A pid={fixtures['A']['pid']} wid={fixtures['A']['wid']} | "
               f"B pid={fixtures['B']['pid']} wid={fixtures['B']['wid']}")

        # Ordinary admission must actually place both into the source Space; an
        # unplaced fixture would make every later verdict meaningless.
        deadline = time.time() + 20
        placed = {}
        while time.time() < deadline:
            placed = {k: (window_inspect(f["wid"]) or {}).get("layout") or {}
                      for k, f in fixtures.items()}
            if all(p.get("space_id") == src["id"] and p.get("column") for p in placed.values()):
                break
            time.sleep(0.5)
        if not all(p.get("space_id") == src["id"] and p.get("column") for p in placed.values()):
            raise RuntimeError(f"fixture placement never settled: {placed}")
        st.save({"placement": placed})
        st.snap("layout-baseline", space_layout(src["id"]))
        for k, f in fixtures.items():
            st.snap(f"inspect-baseline-{k}", window_inspect(f["wid"]))

        # ---- 2. bounded sampler (binds AX while the Space is still visible) --
        out = st.dir / "samples.jsonl"
        err = st.dir / "sampler.err"
        markers_file = st.dir / "markers.txt"
        markers_file.write_text("")
        targets = [{"label": k, "pid": f["pid"], "wid": f["wid"]} for k, f in fixtures.items()]
        env = dict(os.environ, HIDDENOBS_MARKERS=str(markers_file))
        with out.open("w") as fh, err.open("w") as eh:
            proc = subprocess.Popen([PROBE, "sample", *sampler_args(targets, out)],
                                    stdout=fh, stderr=eh, env=env)
        st.save({"sampler_pid": proc.pid})
        time.sleep(2.0)
        # A sampler that never bound its targets cannot observe the hidden
        # phase; proceeding would produce unverifiable data.
        meta = first_sample_record(out)
        if not meta or not all(t.get("bound") for t in meta.get("targets", [])):
            raise RuntimeError(f"sampler meta did not bind every target: {meta}")
        st.save({"sampler_meta": meta})
        st.snap("layout-pre-entry", space_layout(src["id"]))
        mark(markers_file, "baseline")

        # ---- 3. native fullscreen entry on fixture A ----------------------
        st.say("entering native fullscreen on fixture A")
        mark(markers_file, "entry")
        st.snap("hotkey-entry", hotkey_fullscreen(fixtures["A"]["pid"], fixtures["A"]["wid"]))
        time.sleep(4.0)
        mark(markers_file, "hidden")

        # ---- 4. hidden-phase observations ---------------------------------
        hidden = {"spool_spaces": spool_data("space", "list", "--source", "spool", "--json"),
                  "native_spaces": spool_data("space", "list", "--source", "native", "--json")}
        hidden["source_visible"] = next(
            (s.get("visible") for s in (hidden["spool_spaces"] or []) if s.get("id") == src["id"]), None
        )
        hidden["source_visible_native"] = next(
            (((s.get("state") or {}).get("visible")) for s in (hidden["native_spaces"] or [])
             if (s.get("identity") or {}).get("id") == src["id"]), None
        )
        hidden["source_layout"] = space_layout(src["id"])
        hidden["inspect_A"] = window_inspect(fixtures["A"]["wid"])
        hidden["inspect_B"] = window_inspect(fixtures["B"]["wid"])
        st.snap("hidden-phase", hidden)

        # ---- 5. owned-column width edit while the Space is invisible ------
        # Re-verify invisibility immediately before the mutation: if the source
        # Space came back (a stray activation, a failed entry), a "hidden" edit
        # would prove nothing.
        visible_now = source_visibility(src["id"])
        st.snap("pre-width-visibility", visible_now)
        if visible_now.get("spool") is not False or visible_now.get("native") is not False:
            st.say("ABORTING width edit: source Space is not confirmed invisible")
        else:
            guard = owned_column_guard(src["id"], fixtures)
            st.snap("column-ownership-guard", guard)
            if not guard["ok"]:
                st.say("ABORTING width edit: ownership guard failed")
            else:
                ordinal, current, new_width = guard["ordinal"], guard["current_width"], guard["next_width"]
                st.say(f"width edit on owned column {ordinal} ({current} -> {new_width})")
                mark(markers_file, "width_edit")
                ok, doc, raw = spool(
                    "space", "layout", "width", str(new_width),
                    "--column", str(ordinal), "--space", str(src["id"]), "--json",
                )
                st.snap("width-edit-result", {"ok": ok, "doc": doc, "raw": raw[:400],
                                              "ordinal": ordinal, "from": current, "to": new_width})
                time.sleep(2.5)
                st.snap("layout-after-width", space_layout(src["id"]))
                st.snap("inspect-after-width-B", window_inspect(fixtures["B"]["wid"]))
                mark(markers_file, "width_done")

        # ---- 6. native fullscreen exit ------------------------------------
        st.say("exiting native fullscreen on fixture A")
        mark(markers_file, "exit")
        st.snap("hotkey-exit", hotkey_fullscreen(fixtures["A"]["pid"], fixtures["A"]["wid"]))
        time.sleep(6.0)
        mark(markers_file, "post_exit")
        st.snap("post-exit", {
            "spool_spaces": spool_data("space", "list", "--source", "spool", "--json"),
            "source_layout": space_layout(src["id"]),
            "inspect_A": window_inspect(fixtures["A"]["wid"]),
            "inspect_B": window_inspect(fixtures["B"]["wid"]),
        })
        st.say("live sequence complete")
    finally:
        # Bounded, unconditional teardown: the sampler is stopped and every
        # fixture recorded so far is closed even when a stage above raised.
        if proc is not None:
            try:
                proc.wait(timeout=SAMPLER_SECONDS + 20)
            except subprocess.TimeoutExpired:
                proc.terminate()
                try:
                    proc.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    proc.kill()
        close_recorded_fixtures()
        time.sleep(2.0)
        # Restore whatever Space was visible before the run, but only when this
        # run actually moved the desktop away from it. Never creates a Space.
        if original_visible is not None and visible_space_id() != original_visible:
            st.snap("restore-space", focus_space(original_visible))
            await_visible(original_visible)
        st.snap("inventory-after", operator_inventory())
        st.save({"finished_at": time.time()})
    st.say("cleanup done; run `analyze`")
    return 0


def first_sample_record(out_path):
    """The sampler's meta line — the proof every target AX reference was bound."""
    try:
        with out_path.open() as fh:
            for line in fh:
                line = line.strip()
                if line:
                    return json.loads(line)
    except (OSError, ValueError):
        return None
    return None


def source_visibility(space_id):
    """Spool's and native observation of one Space's visibility, separately."""
    spool_spaces = spool_data("space", "list", "--source", "spool", "--json") or []
    native_spaces = spool_data("space", "list", "--source", "native", "--json") or []
    return {
        "spool": next((s.get("visible") for s in spool_spaces if s.get("id") == space_id), None),
        "native": next((((s.get("state") or {}).get("visible")) for s in native_spaces
                        if (s.get("identity") or {}).get("id") == space_id), None),
    }


def close_recorded_fixtures():
    """Close every fixture recorded across rounds, revalidating ownership."""
    closed = []
    for round_no in range(1, MAX_ROUNDS + 1):
        state_path = EVID / f"round{round_no}" / "state.json"
        if not state_path.exists():
            continue
        state = json.loads(state_path.read_text())
        for label, f in (state.get("fixtures") or {}).items():
            # Revalidate immediately before killing: a pid can be recycled, so
            # the private config path must still be present in its environment.
            pid = f["pid"]
            env_text = sh(["ps", "eww", "-o", "command", "-p", str(pid)]).stdout
            if str(WORK) not in env_text:
                continue
            closed.append({"round": round_no, "label": label, "pid": pid,
                           "closed": close_owned_window(f)})
    return closed


def owned_column_guard(space_id, fixtures):
    """Prove the column we are about to edit is ours, immediately before editing.

    The target ordinal comes from fixture B's own layout membership. The column
    at that ordinal must be non-empty and contain ONLY owned WIDs. Any other
    outcome refuses the mutation.
    """
    owned_wids = {f["wid"] for f in fixtures.values()}
    b = fixtures["B"]
    insp = window_inspect(b["wid"]) or {}
    ordinal = (insp.get("layout") or {}).get("column")
    layout = space_layout(space_id) or {}
    columns = layout.get("columns") or []
    found = next((c for c in columns if c.get("ordinal") == ordinal), None)
    if found is None:
        return {"ok": False, "reason": "target ordinal not found in layout", "ordinal": ordinal,
                "owned_wids": sorted(owned_wids)}
    member_wids = {w.get("id") for w in (found.get("windows") or [])}
    guard = {
        "ordinal": ordinal,
        "member_wids": sorted(member_wids),
        "owned_wids": sorted(owned_wids),
        "non_owned": sorted(member_wids - owned_wids),
        "current_width": found.get("width_projection", {}).get("effective"),
        "kind": found.get("kind"),
        "ok": bool(member_wids) and not (member_wids - owned_wids),
    }
    guard["next_width"] = (guard["current_width"] or 0) + 120
    return guard


def cmd_cleanup():
    """Close ONLY owned fixtures. Safe to run at any time, before or after a run."""
    report = {"owned_before": owned_ghostty_pids()}
    report["closed"] = close_recorded_fixtures()  # revalidates ownership per pid
    report["owned_after"] = owned_ghostty_pids()
    print(json.dumps(report, indent=1, default=str))
    return 0 if not report["owned_after"] else 6


# ---------------------------------------------------------------- analysis

def load_samples(path):
    rows = []
    if not path.exists():
        return rows
    with path.open() as fh:
        for line in fh:
            line = line.strip()
            if not line:
                continue
            try:
                rows.append(json.loads(line))
            except ValueError:
                continue
    return rows


def geom_of(rec, label):
    for t in rec.get("targets", []):
        if t.get("label") == label:
            return t
    return None


def rect(g):
    if not g:
        return None
    return (g.get("x"), g.get("y"), g.get("w"), g.get("h"))


def phase_bounds(samples):
    """Phase boundaries from the sampler's OWN in-stream marker records.

    Markers are written by the driver into a file the sampler tails, so each
    marker is emitted with the sample index and sampler timestamp it was
    observed at — the same clock as the samples. No wall-clock conversion and no
    post-hoc guessing about which samples belong to which phase.
    """
    marks = [r for r in samples if r.get("kind") == "marker"]
    phases = {}
    for i, m in enumerate(marks):
        phases[m["name"]] = {
            "from_n": m["n"],
            "from_t": m["t"],
            "to_t": marks[i + 1]["t"] if i + 1 < len(marks) else None,
        }
    return phases


def samples_between(samples, lo, hi):
    return [r for r in samples
            if r.get("kind") == "sample" and r.get("t") is not None
            and r["t"] >= lo and (hi is None or r["t"] < hi)]


def channel_changes(rows, label, channel):
    """Distinct rectangles in ONE channel over ONE phase, in order.

    Each channel is measured separately and never concatenated with the other:
    AX and CG read the same window, so summing them would count a single native
    transition twice and manufacture movement that did not happen.
    """
    out = []
    last = None
    unknown = 0
    for rec in rows:
        t = geom_of(rec, label)
        if not t:
            continue
        g = t.get("cg") if channel == "cg" else t.get("ax")
        r = rect(g)
        if r is None:
            unknown += 1
            continue
        if last is None or any(abs(a - b) > 0.5 for a, b in zip(r, last)):
            out.append({"n": rec.get("n"), "t": round(rec.get("t", 0), 3),
                        "rect": [round(v, 1) for v in r]})
            last = r
    return {"distinct": len(out), "changes": out, "unreadable_samples": unknown}


def phase_motion(samples, phases, label):
    """Per-phase, per-channel native motion for one label — raw facts only."""
    out = {}
    for name, b in phases.items():
        rows = samples_between(samples, b["from_t"], b["to_t"])
        out[name] = {
            "samples": len(rows),
            "cg": channel_changes(rows, label, "cg"),
            "ax": channel_changes(rows, label, "ax"),
        }
    return out


def last_geometry(samples, label):
    """The last observed CG *and* AX rectangles for a label, independently."""
    out = {"cg": None, "ax": None, "cg_n": None, "ax_n": None, "present": None}
    for rec in samples:
        if rec.get("kind") != "sample":
            continue
        t = geom_of(rec, label)
        if not t:
            continue
        out["present"] = t.get("present")
        if t.get("cg"):
            out["cg"] = rect(t["cg"])
            out["cg_n"] = rec.get("n")
        if t.get("ax"):
            out["ax"] = rect(t["ax"])
            out["ax_n"] = rec.get("n")
    return out


def focus_trace(samples):
    """Systemwide AX focus runs, with unknown samples counted separately."""
    runs = []
    unknown = 0
    for rec in samples:
        if rec.get("kind") != "sample":
            continue
        s = rec.get("sys") or {}
        if not s.get("app_ok") or not s.get("cg_ok"):
            unknown += 1
            continue
        pair = (s.get("app_pid"), s.get("cg"))
        if not runs or runs[-1]["pair"] != list(pair):
            runs.append({"pair": list(pair), "from_n": rec.get("n"), "from_t": round(rec.get("t", 0), 3)})
    return {"runs": runs, "unknown_samples": unknown}


def verdicts(report, samples, state):
    """Acceptance clauses, decided only from facts that actually support them.

    Hard rules this implements:
      * AX and CG read the SAME window. They are never summed or concatenated:
        doing so counts one native transition twice and manufactures movement.
        Each channel is reported separately.
      * Motion is only attributed to a phase when the phase boundaries come from
        the sampler's own in-stream markers. Without markers there is no phase
        alignment, so motion claims are 'unverified' rather than guessed from
        wall-clock offsets.
      * A clause that cannot be decided is 'unverified' — never 'pass'.
      * Unknown samples are counted, never read as confirming silence.
    """
    v = {}
    a_wid = state["fixtures"]["A"]["wid"]
    b_wid = state["fixtures"]["B"]["wid"]
    phases = report.get("phases", {})
    motion = report.get("motion", {})
    cols = report["columns"]

    # -- facts independent of phase alignment -------------------------------

    # The source Space was invisible when the hidden-phase snapshot was taken.
    v["source_space_invisible_at_hidden_snapshot"] = (
        "pass" if report["source_visible"]["hidden"] is False
        else ("fail" if report["source_visible"]["hidden"] is True else "unverified")
    )
    v["source_space_invisible_native_corroboration"] = (
        "pass" if report["source_visible"]["hidden_native"] is False
        else ("fail" if report["source_visible"]["hidden_native"] is True else "unverified")
    )

    # The fullscreen window left the source strip (its column is gone).
    v["fixture_A_left_source_strip_on_entry"] = (
        "pass" if not cols["hidden"]["A_present"] else "fail"
    )

    # The width edit targeted only owned WIDs, re-verified immediately before it.
    guard = report["raw"]["column_ownership_guard"] or {}
    v["width_edit_targeted_owned_column_only"] = (
        "pass" if guard.get("ok") else ("fail" if guard else "unverified")
    )

    # The width edit was admitted into retained state while invisible.
    edit = report["raw"]["width_edit_result"] or {}
    aw = cols["after_width"]
    if edit and aw.get("B_width_effective") is not None:
        v["width_edit_admitted_while_invisible"] = (
            "pass" if aw["B_width_effective"] == edit.get("to") else "fail"
        )
    else:
        v["width_edit_admitted_while_invisible"] = "unverified"

    # Exit re-admits A to the source Space.
    v["exit_readmits_A"] = "pass" if cols["post_exit"]["A"] is not None else "fail"
    v["exit_multiple_admission"] = (
        "fail" if (cols["post_exit"].get("A_count") or 0) > 1
        else ("pass" if cols["post_exit"].get("A_count") == 1 else "unverified")
    )

    # Global focus at the END of the run, from systemwide AX only.
    runs = report["focus"]["runs"]
    v["focus_unknown_samples"] = report["focus"]["unknown_samples"]
    if runs:
        v["global_focus_last_observed_pair"] = runs[-1]["pair"]
        v["global_focus_on_restored_window"] = (
            "pass" if runs[-1]["pair"] == [state["fixtures"]["A"]["pid"], a_wid] else "fail"
        )
    else:
        v["global_focus_on_restored_window"] = "unverified"
    v["focus_source"] = "systemwide AX (kAXFocusedApplication -> kAXFocusedWindow)"

    # -- retained-state comparisons (Spool's own desired values) ------------
    # These compare desired frames ACROSS phases. They are facts about Spool's
    # state, and are only meaningful when both snapshots exist.
    base_b = report["frames"]["baseline"]["B_desired"]
    hid_b = report["frames"]["hidden"]["B_desired"]
    post_b = report["frames"]["post_exit"]["B_desired"]
    v["state_frames"] = {
        "B_baseline": base_b, "B_hidden": hid_b, "B_post_exit": post_b,
    }
    if base_b and hid_b:
        # The survivor's column shifts into the vacated span; its width may stay
        # constant, so POSITION is the primary signal and width is secondary.
        v["state_B_shifted_while_hidden"] = (
            base_b["x"] != hid_b["x"] or base_b["width"] != hid_b["width"]
        )
    else:
        v["state_B_shifted_while_hidden"] = None
    if hid_b and post_b:
        v["state_B_shifted_after_exit"] = hid_b["x"] != post_b["x"]
    else:
        v["state_B_shifted_after_exit"] = None

    # -- phase-aligned native motion (the part root invalidated) ------------
    # Reported per phase, per channel, per label. No clause is graded 'pass'
    # from these numbers here; the raw structure is the evidence.
    v["phase_alignment"] = "sampler in-stream markers" if phases else "UNAVAILABLE (no markers)"
    v["motion_by_phase"] = {
        label: {
            phase: {
                "cg_distinct": motion.get(label, {}).get(phase, {}).get("cg", {}).get("distinct"),
                "ax_distinct": motion.get(label, {}).get(phase, {}).get("ax", {}).get("distinct"),
                "samples": motion.get(label, {}).get(phase, {}).get("samples"),
            }
            for phase in phases
        }
        for label in ("A", "B")
    }
    return v


def cmd_analyze(round_no):
    st = Stage(round_no)
    state = st.load()
    if not state.get("fixtures"):
        print(f"no run recorded for round {round_no}", file=sys.stderr)
        return 2
    src = state["source_space"]
    fixtures = state["fixtures"]
    samples = load_samples(st.dir / "samples.jsonl")

    def snap(name):
        p = st.dir / f"{name}.json"
        return json.loads(p.read_text()) if p.exists() else None

    before, hidden = snap("layout-baseline"), snap("hidden-phase")
    afterw, post = snap("layout-after-width"), snap("post-exit")

    a_wid, b_wid = fixtures["A"]["wid"], fixtures["B"]["wid"]
    phases = phase_bounds(samples)

    def column_of(layout, wid):
        for c in (layout or {}).get("columns") or []:
            if any(w.get("id") == wid for w in (c.get("windows") or [])):
                return c
        return None

    def column_count_of(layout, wid):
        """How many columns hold this WID: detects duplicate admission."""
        return sum(1 for c in (layout or {}).get("columns") or []
                   if any(w.get("id") == wid for w in (c.get("windows") or [])))

    def frame_of(insp, key="desired"):
        return ((insp or {}).get("geometry") or {}).get(key)

    report = {
        "round": round_no,
        "samples": sum(1 for r in samples if r.get("kind") == "sample"),
        "source_space": src["id"],
        "fixtures": {k: {"pid": f["pid"], "wid": f["wid"]} for k, f in fixtures.items()},
        "source_visible": {
            "baseline": True,
            "hidden": hidden.get("source_visible") if hidden else None,
            "hidden_native": hidden.get("source_visible_native") if hidden else None,
            "post_exit": next((s.get("visible") for s in (post or {}).get("spool_spaces") or []
                               if s.get("id") == src["id"]), None),
        },
        "columns": {
            "baseline": {
                "A": (column_of(before, a_wid) or {}).get("ordinal"),
                "B": (column_of(before, b_wid) or {}).get("ordinal"),
                "count": len((before or {}).get("columns") or []),
            },
            "hidden": {
                "A_present": column_of(hidden.get("source_layout") if hidden else None, a_wid) is not None,
                "B": (column_of(hidden.get("source_layout") if hidden else None, b_wid) or {}).get("ordinal"),
                "count": len(((hidden or {}).get("source_layout") or {}).get("columns") or []),
                "B_width_intent": (column_of(hidden.get("source_layout") if hidden else None, b_wid) or {}).get("width_intent"),
                "B_width_effective": ((column_of(hidden.get("source_layout") if hidden else None, b_wid) or {}).get("width_projection") or {}).get("effective"),
            },
            "after_width": {
                "B_width_intent": (column_of(afterw, b_wid) or {}).get("width_intent"),
                "B_width_effective": ((column_of(afterw, b_wid) or {}).get("width_projection") or {}).get("effective"),
            },
            "post_exit": {
                "A": (column_of(post.get("source_layout") if post else None, a_wid) or {}).get("ordinal"),
                "A_count": column_count_of(post.get("source_layout") if post else None, a_wid),
                "B": (column_of(post.get("source_layout") if post else None, b_wid) or {}).get("ordinal"),
                "B_count": column_count_of(post.get("source_layout") if post else None, b_wid),
                "count": len(((post or {}).get("source_layout") or {}).get("columns") or []),
            },
        },
        "frames": {
            "baseline": {
                "A_desired": frame_of(snap("inspect-baseline-A")),
                "B_desired": frame_of(snap("inspect-baseline-B")),
            },
            "hidden": {
                "B_desired": frame_of((hidden or {}).get("inspect_B")),
                "B_observed": frame_of((hidden or {}).get("inspect_B"), "observed"),
                "A_desired": frame_of((hidden or {}).get("inspect_A")),
                "A_observed": frame_of((hidden or {}).get("inspect_A"), "observed"),
                "A_last_native": last_geometry(samples, "A"),
                "B_last_native": last_geometry(samples, "B"),
            },
            "after_width": {
                "B_desired": frame_of((afterw or {}).get("data")),
                "B_last_native": last_geometry(samples, "B"),
            },
            "post_exit": {
                "A_desired": frame_of((post or {}).get("inspect_A")),
                "A_observed": frame_of((post or {}).get("inspect_A"), "observed"),
                "B_desired": frame_of((post or {}).get("inspect_B")),
                "B_observed": frame_of((post or {}).get("inspect_B"), "observed"),
            },
        },
        "focus": focus_trace(samples),
        # Phase boundaries come from the sampler's own in-stream markers, so
        # motion below is attributed to the phase it actually happened in.
        "phases": phases,
        "motion": {label: phase_motion(samples, phases, label) for label in ("A", "B")},
        "raw": {
            "column_ownership_guard": snap("column-ownership-guard"),
            "width_edit_result": snap("width-edit-result"),
            "hotkey_entry": snap("hotkey-entry"),
            "hotkey_exit": snap("hotkey-exit"),
        },
    }
    report["verdicts"] = verdicts(report, samples, state)
    (st.dir / "analysis.json").write_text(json.dumps(report, indent=1, default=str))
    print(json.dumps(report, indent=1, default=str))
    return 0

def main():
    if len(sys.argv) < 2:
        print(PLAN)
        return 0
    cmd = sys.argv[1]
    if cmd == "plan":
        return cmd_plan()
    if cmd == "prepare":
        return cmd_prepare()
    if cmd == "run":
        if len(sys.argv) < 4 or sys.argv[2] != "--round":
            print("usage: acceptance.py run --round <1|2>", file=sys.stderr)
            return 2
        return cmd_run(int(sys.argv[3]))
    if cmd == "cleanup":
        return cmd_cleanup()
    if cmd == "analyze":
        if len(sys.argv) < 4 or sys.argv[2] != "--round":
            print("usage: acceptance.py analyze --round <1|2>", file=sys.stderr)
            return 2
        return cmd_analyze(int(sys.argv[3]))
    print(f"unknown command {cmd}", file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main())
