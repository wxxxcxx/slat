#!/usr/bin/env python3
"""Corrected-attribution retest analysis for ticket 09 scenarios.

The ticket-09 kit (real_machine_acceptance.py) assigns a daemon stand-in to a
helper by geometry only (nearest helper pre-rect) when the daemon log no longer
emits the `standinWindow` mapping. #120 suppresses the rect-rewrite log that
used to carry that mapping, so in a *swap* the two covers are geometrically
ambiguous (one window's 12% == the other's 88% of the twin's path) and the kit
swaps owners, then reports a false "reversed direction". This script assigns
owners by direction-consistent path fit and re-applies the same thresholds.

Read-only; does not touch the desktop.
"""
import json, sys, os
from pathlib import Path

ORIGIN_TOL = 1.0
SIZE_TOL = 2.0
PLATEAU_TOL_MS = 50.0
REVERSAL_TOL = 1.0

def load(raw):
    wins = {}
    markers = {}
    displays = []
    for line in open(raw):
        try: e = json.loads(line)
        except Exception: continue
        if e.get('event') == 'window':
            wins.setdefault(e['wid'], []).append(e)
        elif e.get('event') == 'marker':
            markers[e['index']] = e['t']
        elif e.get('event') == 'display':
            displays.append(e)
    return wins, markers, displays

def bounds(e): return (e['x'], e['y'], e['w'], e['h'])

def close(a, b, o, s):
    return abs(a[0]-b[0]) <= o and abs(a[1]-b[1]) <= o and abs(a[2]-b[2]) <= s and abs(a[3]-b[3]) <= s

def offscreen(b, displays):
    x, y, w, h = b; area = max(w*h, 1e-9); best = 0.0
    for d in displays:
        l = max(x, d['x']); t = max(y, d['y'])
        r = min(x+w, d['x']+d['w']); bo = min(y+h, d['y']+d['h'])
        if r > l and bo > t: best = max(best, (r-l)*(bo-t)/area)
    if best < 0.01: return True
    return any(b[0] >= d['x']+d['w']-2.0 for d in displays)

def path_fit(frames, p, f):
    """avg max-axis distance from frames to segment p->f, plus alignment."""
    dx = [f[i]-p[i] for i in range(4)]
    denom = sum(v*v for v in dx)
    if denom < 1e-6: return 1e9, 0.0
    dists = []
    for b in frames:
        t = sum((b[i]-p[i])*dx[i] for i in range(4))/denom
        t = max(0.0, min(1.0, t))
        pred = [p[i]+t*dx[i] for i in range(4)]
        dists.append(max(abs(b[i]-pred[i]) for i in range(4)))
    motion = [frames[-1][i]-frames[0][i] for i in range(4)]
    align = sum(motion[i]*dx[i] for i in range(4))
    return sum(dists)/len(dists), align

def metrics(frames, target):
    """frames: list of (t,bounds). Monotonic/plateau/endsAtTarget."""
    b = [x[1] for x in frames]
    first = next((i for i, v in enumerate(b) if v != b[0]), None)
    last = next((i for i in range(len(b)-1, -1, -1) if b[i] != b[-1]), None)
    if first is None or last is None:
        return dict(frames=len(frames), monotonic=False, reason='never changed')
    active = frames[first:last+2]
    start = active[0][1]; end = active[-1][1]
    reversals = []
    for axis in range(4):
        total = target[axis]-start[axis]
        if abs(total) < 2.0: continue
        sign = 1 if total > 0 else -1
        prev = start[axis]
        for t, bb in active[1:]:
            d = bb[axis]-prev
            if d*sign < -REVERSAL_TOL:
                reversals.append((axis, prev, bb[axis]))
            prev = bb[axis]
    # plateau
    runs = []
    run_rects = []
    rs = re = active[0][0]; rb = active[0][1]
    for t, bb in active[1:]:
        if bb == rb: re = t; continue
        if re-rs > PLATEAU_TOL_MS*1e6:
            runs.append((re-rs)/1e6); run_rects.append(list(rb))
        rs = re = t; rb = bb
    if re-rs > PLATEAU_TOL_MS*1e6:
        runs.append((re-rs)/1e6); run_rects.append(list(rb))
    return dict(frames=len(frames), start=list(start), end=list(end), target=list(target),
                monotonic=(len(reversals) == 0),
                reversalCount=len(reversals), reversals=reversals[:3],
                maxPlateauMs=round(max(runs, default=0.0), 1),
                plateauRects=run_rects,
                endsAtTarget=close(end, target, ORIGIN_TOL, SIZE_TOL),
                endDelta=max(abs(end[i]-target[i]) for i in range(4)))

def analyze(evidence_path):
    ev = json.load(open(evidence_path))
    raw = None
    fr = ev.get('fixtureRoot')
    if fr: raw = os.path.join(fr, 'cg.jsonl')
    if not raw or not os.path.exists(raw):
        return {'scenario': ev.get('scenario'), 'status': 'NO_RAW', 'raw': raw}
    wins, markers, displays = load(raw)
    trigger = markers.get(0)
    if trigger is None:
        return {'scenario': ev.get('scenario'), 'status': 'NO_TRIGGER'}
    daemon_pid = ev.get('daemonPid')
    # helper wids from analysis helpers
    helpers = {}
    for wid_s, rep in (ev.get('analysis', {}).get('helpers') or {}).items():
        wid = int(wid_s)
        fr_list = sorted(wins.get(wid, []), key=lambda e: e['t'])
        before = [e for e in fr_list if e['t'] <= trigger]
        if not before: continue
        pre = bounds(before[-1]); final = bounds(fr_list[-1])
        helpers[wid] = dict(pre=pre, final=final,
                            moved=not close(pre, final, ORIGIN_TOL, SIZE_TOL),
                            last_onscreen=fr_list[-1].get('onscreen'),
                            visible_between=[])
    # real window checks
    real_viol = []
    for wid, h in helpers.items():
        fr_list = sorted(wins.get(wid, []), key=lambda e: e['t'])
        after = [e for e in fr_list if e['t'] > trigger]
        # anchor = first post-trigger bounds != pre
        anchor = None; landing = None
        for e in after:
            b = bounds(e)
            if anchor is None and b != h['pre']: anchor = b
            if anchor is not None and close(b, h['final'], ORIGIN_TOL, SIZE_TOL): landing = e['t']; break
        h['anchor'] = anchor; h['landingMs'] = round((landing-trigger)/1e6,1) if landing else None
        if h['moved']:
            if anchor is not None and not offscreen(anchor, displays):
                real_viol.append(f'helper {wid} anchor visible')
            if landing is None:
                real_viol.append(f'helper {wid} never landed')
            # visible intermediate before landing
            for e in after:
                b = bounds(e)
                if landing and e['t'] >= landing: break
                if not close(b, h['final'], ORIGIN_TOL, SIZE_TOL) and b != h['pre'] and not offscreen(b, displays):
                    h['visible_between'].append(list(b))
            if h['visible_between']:
                real_viol.append(f'helper {wid} visible intermediate {h["visible_between"][:2]}')
    # covers: daemon windows with large frames near trigger
    covers = {}
    for wid, fr_list in wins.items():
        if helpers.get(wid): continue
        fr_list = sorted(fr_list, key=lambda e: e['t'])
        around = [e for e in fr_list if trigger-20_000_000 <= e['t'] <= trigger+600_000_000]
        big = [e for e in around if e['w'] > 100 and e['h'] > 100]
        if len(big) < 3: continue
        frames = [(e['t'], bounds(e)) for e in around if e['w'] > 2 and e['h'] > 2]
        if len(frames) < 3: continue
        # owner: direction-consistent path fit among moved helpers
        best = None
        for hwid, h in helpers.items():
            if not h['moved']: continue
            avg, align = path_fit([b for _, b in frames], h['pre'], h['final'])
            if align <= 0: continue
            score = avg
            if best is None or score < best[0]:
                best = (score, hwid, avg)
        if best is None or best[2] > 25:
            continue  # underlay/backdrop/other, not a transition cover
        covers[wid] = dict(owner=best[1], fit=round(best[2],1), frames=frames)
    cover_metrics = {}
    cover_viol = []
    for wid, c in covers.items():
        h = helpers[c['owner']]
        m = metrics(c['frames'], h['final'])
        m['ownerHelper'] = c['owner']; m['fit'] = c['fit']
        cover_metrics[wid] = m
        if not m.get('monotonic', False):
            cover_viol.append(f'cover {wid} (helper {c["owner"]}) reversal count {m.get("reversalCount")}')
        if m.get('maxPlateauMs', 0) > PLATEAU_TOL_MS:
            cover_viol.append(f'cover {wid} (helper {c["owner"]}) plateau {m.get("maxPlateauMs")}ms')
        if not m.get('endsAtTarget', False):
            cover_viol.append(f'cover {wid} (helper {c["owner"]}) end {m.get("end")} target {m.get("target")} delta {m.get("endDelta")}')
    return dict(scenario=ev.get('scenario'), raw=raw, kit_status=ev.get('status'),
                kit_violations=ev.get('violations'),
                helpers={str(k): {kk: v.get(kk) for kk in ('pre','final','moved','anchor','landingMs','last_onscreen')} for k,v in helpers.items()},
                covers={str(k): cover_metrics[k] for k in cover_metrics},
                real_violations=real_viol, cover_violations=cover_viol,
                corrected_verdict=(not real_viol and not cover_viol))

if __name__ == '__main__':
    base = Path(sys.argv[1])
    names = [a for a in sys.argv[2:] if a != '--json']
    as_json = '--json' in sys.argv
    out = []
    for name in names:
        p = base / f'{name}.json'
        if not p.exists():
            if as_json: out.append({'scenario': name, 'status': 'MISSING'})
            else: print(f'== {name}: missing evidence')
            continue
        r = analyze(str(p))
        out.append(r)
        if as_json:
            continue
        if r.get('status'):
            print(f'== {name}: {r["status"]}'); continue
        print(f'== {name}: kit={r["kit_status"]} corrected={"PASS" if r["corrected_verdict"] else "FAIL"}')
        for wid, h in r['helpers'].items():
            if h['moved']:
                print(f'   real {wid}: pre={h["pre"]} final={h["final"]} landing={h["landingMs"]}ms anchor={h["anchor"]}')
        for wid, m in r['covers'].items():
            print(f'   cover {wid}->{m["ownerHelper"]}: start={m["start"]} end={m["end"]} target={m["target"]} '
                  f'rev={m["reversalCount"]} plateau={m["maxPlateauMs"]}ms endDelta={m["endDelta"]} ends={m["endsAtTarget"]} frames={m["frames"]}')
        for v in r['real_violations']: print('   REAL-VIOL:', v)
        for v in r['cover_violations']: print('   COVER-VIOL:', v)
    if as_json:
        print(json.dumps(out, ensure_ascii=False, indent=1))

