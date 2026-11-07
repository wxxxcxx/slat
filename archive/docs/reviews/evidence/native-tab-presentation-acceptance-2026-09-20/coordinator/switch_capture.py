"""Coordinator-only capture for the already-owned empty Finder/Ghostty fixtures.
No creation, cleanup, daemon changes, or ownership discovery. Requires a reviewed
running binary hash and fails before input on ambiguous native fixture state.
"""
import argparse, hashlib, json, os, pathlib, subprocess, time
ROOT = pathlib.Path('/Users/W/.orca/workspaces/spool/cowfish')
BASE = pathlib.Path(__file__).resolve().parent
SPOOL = ROOT/'target/debug/spool'
PROBE = ROOT/'docs/reviews/evidence/hidden-space-layout-acceptance-2026-09-20/hiddenobs'
p = argparse.ArgumentParser()
p.add_argument('app', choices=['finder','ghostty'])
p.add_argument('name')
p.add_argument('--sha256', required=True)
p.add_argument('--daemon-pid', required=True, type=int)
p.add_argument('--log', required=True, type=pathlib.Path)
p.add_argument('--switches', type=int, default=6)
p.add_argument('--pause', type=float, default=.45)
a = p.parse_args()
pid, ids = (87963, [80913,80918]) if a.app=='finder' else (58008,[80868,80892])
def call(args):
 r=subprocess.run([str(x) for x in args],capture_output=True,text=True,timeout=25)
 if r.returncode not in (0,3): raise RuntimeError((args,r.returncode,r.stderr[:300]))
 return json.loads(r.stdout)
def census():
 d=call([PROBE,'cglist',pid])
 if d.get('ok') is not True: raise RuntimeError('native inventory unknown')
 return d
def current(d):
 ws=[w for w in d['windows'] if w['id'] in ids and w['onscreen'] and w.get('bounds_ok') and w['pid']==pid]
 if len(ws)!=1: raise RuntimeError('fixture active tab ambiguous')
 return ws[0]['id']
actual=hashlib.sha256(SPOOL.read_bytes()).hexdigest()
assert actual==a.sha256, 'unreviewed disk binary'
lsof=subprocess.run(['lsof','-p',str(a.daemon_pid)],capture_output=True,text=True,check=True).stdout
mapped=[line.split() for line in lsof.splitlines() if ' txt ' in line and str(SPOOL) in line]
assert any(int(row[7])==SPOOL.stat().st_ino for row in mapped),'daemon image differs from disk'
out=BASE/a.name
out.mkdir(exist_ok=False)
initial=census(); wid=current(initial)
(out/'initial.json').write_text(json.dumps(initial,indent=2))
call([SPOOL,'window','focus',wid,'--json'])
call(['orca','computer','get-app-state','--app',f'pid:{pid}','--window-id',wid,'--no-screenshot','--json'])
time.sleep(1)
log_offset=a.log.stat().st_size
markers=out/'markers.txt';markers.write_text('capture_start\n')
targets=[f'tab{i+1}:{pid}:{wid}' for i,wid in enumerate(ids)]
if a.app=='ghostty':targets.append(f'neighbor:{pid}:80897')
handles=[]
try:
 sf=(out/'samples.jsonl').open('w'); se=(out/'samples.err').open('w'); ve=(out/'video.err').open('w'); handles=[sf,se,ve]
 probe=subprocess.Popen([str(PROBE),'sample','24','120',str(out/'samples.jsonl'),*targets],stdout=sf,stderr=se,env={**os.environ,'HIDDENOBS_MARKERS':str(markers)})
 video=subprocess.Popen(['/usr/sbin/screencapture','-v','-V22','-D1',str(out/'screen.mov')],stdout=subprocess.DEVNULL,stderr=ve)
 start=time.time(); time.sleep(1.5)
 for i in range(a.switches):
  before=current(census()); expected=ids[1] if before==ids[0] else ids[0]
  key=('Control+Tab' if expected==ids[1] else 'Control+Shift+Tab') if a.app=='finder' else ('CmdOrCtrl+2' if expected==ids[1] else 'CmdOrCtrl+1')
  with markers.open('a') as f:f.write(f'switch_{i}_begin\n')
  ts=time.time()
  result=call(['orca','computer','hotkey','--app',f'pid:{pid}','--window-id',before,'--key',key,'--no-screenshot','--json'])
  reads=[]; deadline=time.monotonic()+1.5
  while True:
   native=census()
   try:after=current(native)
   except RuntimeError:after=None
   reads.append({'t':time.time(),'active':after,'native':native})
   if after==expected or time.monotonic()>=deadline:break
   time.sleep(.05)
  with (out/'actions.jsonl').open('a') as f:f.write(json.dumps({'i':i,'key':key,'start':ts,'end':time.time(),'before':before,'after':after,'expected':expected,'action':result,'native':native,'verification_reads':reads})+'\n')
  assert after==expected,'input did not switch to expected owned tab'
  with markers.open('a') as f:f.write(f'switch_{i}_verified\n')
  time.sleep(a.pause)
 end=time.time(); assert end-start<20,'actions outlasted continuous video'
 assert video.wait(timeout=30)==0,'video failed'
 assert probe.wait(timeout=8)==0,'native probe failed'
 with a.log.open('rb') as f:f.seek(log_offset);(out/'daemon-slice.log').write_bytes(f.read())
 (out/'capture.json').write_text(json.dumps({'start':start,'actions_end':end,'sha256':actual,'daemon_pid':a.daemon_pid,'log_offset':log_offset,'expected_switches':a.switches},indent=2)+'\n')
 print(json.dumps({'result':'captured','directory':str(out),'switches':a.switches}))
finally:
 if 'log_offset' in locals():
  with a.log.open('rb') as f:f.seek(log_offset);(out/'daemon-slice.log').write_bytes(f.read())
 for proc in [locals().get('video'),locals().get('probe')]:
  if proc and proc.poll() is None:proc.terminate();proc.wait(timeout=8)
 for h in handles:h.close()
