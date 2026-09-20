"""Read-only live acceptance wrapper: native-tab presentation continuity.
ROOT acts; this records and mutates nothing.

Channels (raw JSONL, uninterpreted here): samples.jsonl (native probe: CG
geometry/alpha/layer + AX geometry + focus), poll.jsonl (session inspect,
window/space list, layout + window inspect per tracked wid), log.jsonl (daemon
lines from the trace namespace, from the run offset), markers.txt (root
boundaries, which the probe re-emits IN-STREAM so native phase bounds carry a
sample index).

Only a SUCCESSFUL read reports absence; failures are UNKNOWN (`parse_ok:false`).
Root owns ownership proofs, fixture derivation, census and verdicts.
"""
import argparse, json, os, subprocess, sys, threading, time
from pathlib import Path

ROOT = Path("/Users/W/.orca/workspaces/spool/cowfish")
SPOOL = ROOT / "target/debug/spool"
RUNS = Path(__file__).resolve().parent / "runs"
PROBES = [ROOT / "docs/reviews/evidence/hidden-space-layout-acceptance-2026-09-20/hiddenobs"]
TRACE = ["spool::focus_diagnostics", "spool::presentation_diagnostics"]
MAX_TARGETS = 4  # hiddenobs MAX_TARGETS
CONTRACT = "read-only observation; no mutation, no input, no focus/move/close, no restart"

def sh(args, timeout=25):
    try:
        r = subprocess.run([str(a) for a in args], capture_output=True, text=True, timeout=timeout)
        return r.returncode, r.stdout, r.stderr
    except subprocess.TimeoutExpired:
        return -1, "", "timeout"
    except OSError as e:
        return -1, "", f"spawn failed: {e}"

def cli(args):
    """A partial document (rc 3) is a normal answer: it parses and is kept."""
    rc, out, err = sh([SPOOL, *args])
    try:
        doc = json.loads(out)
    except ValueError:
        doc = None
    return {"cmd": args, "rc": rc, "parse_ok": doc is not None, "stderr": err.strip()[:200] or None,
            "status": (doc or {}).get("status"), "issues": (doc or {}).get("issues") or [],
            "data": (doc or {}).get("data")}

def dump(path, rec, pretty=False):
    text = json.dumps(rec, indent=2 if pretty else None, ensure_ascii=False, default=str) + "\n"
    if pretty:
        Path(path).write_text(text)
    else:
        with open(path, "a") as f:
            f.write(text)

def daemon_log():
    """The file the running daemon writes, resolved from its open descriptors."""
    pids = [p for p in sh(["pgrep", "-f", "spool service run"])[1].split() if p.isdigit()]
    logs = {}
    for line in sh(["lsof", "-p", pids[0]])[1].splitlines() if pids else []:
        f = line.split()
        if len(f) >= 9 and f[3] in ("1w", "2w"):
            logs[f[8]] = logs.get(f[8], 0) + 1
    return max(logs, key=logs.get) if logs else None

class Channel(threading.Thread):
    """Read-only recorder: CLI queries at `hz` and a daemon log tail each tick."""
    def __init__(self, run_dir, stop, wids, hz, log, trace):
        super().__init__(daemon=True)
        self.dir, self.stop, self.wids, self.period = run_dir, stop, wids, 1.0 / hz
        self.log, self.trace = log, trace
        self.n = self.failed = self.matched = self.errors = 0
        self.pending_line = ""
        if self.log and Path(self.log).exists():
            self.offset = Path(self.log).stat().st_size
            dump(self.dir / "log.jsonl", {"kind": "log_open", "t": time.time(), "path": str(self.log),
                                           "start_offset": self.offset, "trace_targets": list(trace)})
        else:
            self.offset = None
            dump(self.dir / "log.jsonl", {"kind": "log_open_failure", "t": time.time(),
                                           "path": str(self.log), "reason": "unreadable"})

    def run(self):
        queries = [("session", ["session", "inspect", "--json"]),
                   ("windows", ["window", "list", "--json"]),
                   ("spaces", ["space", "list", "--json"])]
        while not self.stop.is_set():
            t0 = time.time()
            self.tail_log()
            c = {name: cli(args) for name, args in queries}
            for sp in (c["spaces"]["data"] or []) if isinstance(c["spaces"]["data"], list) else []:
                if sp.get("id") is not None:
                    c[f"layout:{sp['id']}"] = cli(
                        ["space", "layout", "inspect", "--space", str(sp["id"]), "--json"])
            for w in self.wids:
                c[f"inspect:{w}"] = cli(["window", "inspect", str(w), "--source", "spool", "--json"])
            bad = [k for k, v in c.items() if not v["parse_ok"]]
            self.failed += bool(bad)
            dump(self.dir / "poll.jsonl", {"kind": "poll", "n": self.n, "t": t0, "calls": c,
                                            "read_failures": bad, "finished_at": time.time()})
            self.n += 1
            self.stop.wait(max(0.0, self.period - (time.time() - t0)))

    def tail_log(self):
        if self.offset is None:
            return
        try:
            with open(self.log, "r", errors="replace") as f:
                f.seek(self.offset)
                chunk, self.offset = f.read(), f.tell()
            lines = (self.pending_line + chunk).split("\n")
            self.pending_line = lines.pop()
            for line in lines:
                if line.strip() and any(t in line for t in self.trace):
                    self.matched += 1
                    dump(self.dir / "log.jsonl", {"kind": "trace", "t": time.time(), "raw": line})
        except OSError as e:
            self.errors += 1
            dump(self.dir / "log.jsonl", {"kind": "log_read_failure", "t": time.time(), "reason": str(e)})

def cmd_run(a):
    env_probe = os.environ.get("SPOOL_ACCEPTANCE_PROBE")
    candidates = [Path(a.probe)] if a.probe else ([Path(env_probe)] if env_probe else PROBES)
    p = next((c for c in candidates if c.is_file() and os.access(c, os.X_OK)), None)
    if not p:
        print("no probe; pass --probe PATH", file=sys.stderr)
        return 2
    targets, seen = [], set()
    for spec in a.target:
        parts = spec.split(":")
        if len(parts) != 3 or not parts[1].isdigit() or not parts[2].isdigit() or int(parts[1]) <= 0 or int(parts[2]) <= 0:
            print(f"bad --target {spec!r}; expected label:pid:wid", file=sys.stderr)
            return 2
        if (parts[1], parts[2]) not in seen:
            seen.add((parts[1], parts[2]))
            targets.append(parts[:3])
    if not targets:
        print("no targets: pass --target label:pid:wid (root derives owned ids)", file=sys.stderr)
        return 2
    if len(targets) > MAX_TARGETS:
        print(f"REFUSING: {len(targets)} targets > probe max {MAX_TARGETS}", file=sys.stderr)
        return 2
    log_path = os.environ.get("SPOOL_ACCEPTANCE_LOG") or daemon_log()
    run_dir = RUNS / (time.strftime("%Y%m%d-%H%M%S") + "-" + os.urandom(2).hex())
    run_dir.mkdir(parents=True, exist_ok=True)
    markers, start = run_dir / "markers.txt", time.time()
    markers.write_text(f"run_start|{start:.6f}\n")
    dump(run_dir / "manifest.json", {
        "run_id": run_dir.name, "seconds": a.seconds, "hz": a.hz, "poll_hz": a.poll_hz, "started_at": start,
        "probe": str(p), "log": log_path, "trace_targets": a.trace_target, "contract": CONTRACT,
        "targets": [{"label": l, "pid": int(pi), "wid": int(w)} for l, pi, w in targets]}, pretty=True)
    stop, env = threading.Event(), dict(os.environ, HIDDENOBS_MARKERS=str(markers))
    # The probe writes JSONL on stdout (its outfile argument appears only in the
    # meta record), so stdout is the samples channel and carries the markers.
    with open(run_dir / "samples.jsonl", "w") as sout, open(run_dir / "samples.err", "w") as serr:
        child = subprocess.Popen([str(p), "sample", str(a.seconds), str(a.hz),
                                  str(run_dir / "samples.jsonl"),
                                  *[f"{l}:{pi}:{w}" for l, pi, w in targets]],
                                 stdout=sout, stderr=serr, env=env)
    chan = Channel(run_dir, stop, [int(w) for _, _, w in targets], a.poll_hz, log_path, a.trace_target)
    chan.start()
    print(f"run {run_dir.name}: {a.seconds:.0f}s @ {a.hz:.0f} Hz, targets={[t[0] for t in targets]}"
          f" -> {run_dir}\nmark actions:  sampler.py mark <name> --run {run_dir}")
    try:
        while time.time() < start + a.seconds and child.poll() is None:
            time.sleep(0.2)
    except KeyboardInterrupt:
        pass
    with open(markers, "a") as f:
        f.write(f"run_end|{time.time():.6f}\n")
    stop.set()
    try:
        child.wait(timeout=10)
    except subprocess.TimeoutExpired:
        child.terminate()
        child.wait(timeout=10)
    chan.join(timeout=30)
    if not chan.is_alive():
        chan.tail_log()
    m = json.loads((run_dir / "manifest.json").read_text())
    m.update({"ended_at": time.time(), "probe_rc": child.returncode, "poll_records": chan.n,
              "poll_records_with_read_failures": chan.failed, "log_matched": chan.matched,
              "log_read_errors": chan.errors})
    dump(run_dir / "manifest.json", m, pretty=True)
    out = gaps_for(run_dir)
    dump(run_dir / "gaps.json", out, pretty=True)
    print(json.dumps(out, indent=2, default=str))
    return 0 if child.returncode == 0 and out["samples"]["count"] > 0 and not chan.is_alive() else 1

def cmd_mark(a):
    run_dir = Path(a.run)
    if not (run_dir / "markers.txt").exists():
        print(f"no run at {run_dir}", file=sys.stderr)
        return 2
    wall = time.time()
    with open(run_dir / "markers.txt", "a") as f:
        f.write(f"{a.name}|{wall:.6f}\n"); f.flush(); os.fsync(f.fileno())
    dump(run_dir / "actions.jsonl", {"kind": "marker", "name": a.name, "wall": wall})
    print(f"marked {a.name} @ {wall:.6f}")
    return 0

def read_run(run_dir, name):
    f = run_dir / name
    return [json.loads(l) for l in f.read_text().splitlines() if l.strip()] if f.exists() else []

def gaps_for(run_dir):
    """Sampling gaps and channel counts. Absence of a channel is reported, not hidden."""
    recs = read_run(run_dir, "samples.jsonl")
    ts = [r["t"] for r in recs if r.get("kind") == "sample" and isinstance(r.get("t"), (int, float))]
    d = [round((b - x) * 1000, 2) for x, b in zip(ts, ts[1:])]
    out = {"samples": {
        "count": len(ts), "requested_hz": json.loads((run_dir / "manifest.json").read_text()).get("hz"),
        "process_seconds": round(ts[-1] - ts[0], 3) if len(ts) > 1 else None,
        "max_gap_ms": max(d) if d else None, "median_gap_ms": sorted(d)[len(d) // 2] if d else None,
        "gaps_over_50ms": sum(1 for g in d if g > 50),
        "markers_in_stream": [{"raw_name": r.get("name"), "n": r.get("n"), "t": r.get("t")}
                              for r in recs if r.get("kind") == "marker"]}}
    for name in ("poll.jsonl", "log.jsonl"):
        rs = read_run(run_dir, name)
        if rs or (run_dir / name).exists():
            out[name] = {"records": len(rs), "records_with_read_failures": sum(
                1 for r in rs if r.get("kind") == "poll" and r.get("read_failures"))}
    return out

def cmd_gaps(a):
    run_dir = Path(a.run)
    if not run_dir.exists():
        print(f"no run at {run_dir}", file=sys.stderr)
        return 2
    out = gaps_for(run_dir)
    dump(run_dir / "gaps.json", out, pretty=True)
    print(json.dumps(out, indent=2, default=str))
    return 0

def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    s = p.add_subparsers(dest="cmd", required=True)
    r = s.add_parser("run"); r.add_argument("--probe")
    r.add_argument("--seconds", type=float, default=90.0); r.add_argument("--hz", type=float, default=120.0)
    r.add_argument("--poll-hz", type=float, default=4.0); r.add_argument("--target", action="append", default=[])
    r.add_argument("--trace-target", action="append")
    r.set_defaults(func=cmd_run)
    m = s.add_parser("mark"); m.add_argument("name"); m.add_argument("--run", required=True)
    m.set_defaults(func=cmd_mark)
    g = s.add_parser("gaps"); g.add_argument("--run", required=True); g.set_defaults(func=cmd_gaps)
    a = p.parse_args()
    if getattr(a, "trace_target", None) is None:
        a.trace_target = list(TRACE)
    return a.func(a)

if __name__ == "__main__":
    sys.exit(main())
