"""Close only the two known empty owned fixture tabs, with continuous evidence.
Requires binary + mapped daemon verification. No app-wide quit, no other windows.
"""
import argparse,hashlib,json,os,pathlib,subprocess,time
ROOT=pathlib.Path('/Users/W/.orca/workspaces/spool/cowfish');BASE=pathlib.Path(__file__).resolve().parent
SPOOL=ROOT/'target/debug/spool';PROBE=ROOT/'docs/reviews/evidence/hidden-space-layout-acceptance-2026-09-20/hiddenobs'
p=argparse.ArgumentParser();p.add_argument('app',choices=['finder','ghostty']);p.add_argument('name');p.add_argument('--sha256',required=True);p.add_argument('--daemon-pid',required=True,type=int);p.add_argument('--log',required=True,type=pathlib.Path);a=p.parse_args()
pid,ids=(87963,[80913,80918]) if a.app=='finder' else (58008,[80868,80892])
def call(args):
 r=subprocess.run([str(x) for x in args],capture_output=True,text=True,timeout=25)
 if r.returncode not in (0,3):raise RuntimeError((args,r.returncode,r.stderr[:200]))
 return json.loads(r.stdout)
def census():
 d=call([PROBE,'cglist',pid]);assert d.get('ok') is True;return d
def visible(d):return [w['id'] for w in d['windows'] if w['id'] in ids and w['pid']==pid and w['onscreen'] and w.get('bounds_ok')]
assert hashlib.sha256(SPOOL.read_bytes()).hexdigest()==a.sha256
rows=subprocess.run(['lsof','-p',str(a.daemon_pid)],capture_output=True,text=True,check=True).stdout.splitlines()
assert any(' txt ' in l and str(SPOOL) in l and int(l.split()[7])==SPOOL.stat().st_ino for l in rows)
out=BASE/a.name;out.mkdir(exist_ok=False)
initial=census();selected=visible(initial);assert len(selected)==1
call([SPOOL,'window','focus',selected[0],'--json'])
state=call(['orca','computer','get-app-state','--app',f'pid:{pid}','--window-id',selected[0],'--no-screenshot','--json'])
(out/'initial.json').write_text(json.dumps({'native':initial,'ui':state},indent=2));time.sleep(1)
offset=a.log.stat().st_size;markers=out/'markers.txt';markers.write_text('capture_start\n')
with (out/'samples.jsonl').open('w') as sf,(out/'samples.err').open('w') as se,(out/'video.err').open('w') as ve:
 probe=subprocess.Popen([str(PROBE),'sample','20','120',str(out/'samples.jsonl'),*[f'tab{i}:{pid}:{wid}' for i,wid in enumerate(ids)],*([f'neighbor:{pid}:80897'] if a.app=='ghostty' else [])],stdout=sf,stderr=se,env={**os.environ,'HIDDENOBS_MARKERS':str(markers)})
 video=subprocess.Popen(['/usr/sbin/screencapture','-v','-V18','-D1',str(out/'screen.mov')],stdout=subprocess.DEVNULL,stderr=ve)
 try:
  time.sleep(1.5)
  for i in range(2):
   before=visible(census());assert len(before)==1
   # Every input is explicitly bound to an owned fixture ID, never whatever is focused.
   ts=time.time();result=call(['orca','computer','hotkey','--app',f'pid:{pid}','--window-id',before[0],'--key','CmdOrCtrl+W','--no-screenshot','--json'])
   deadline=time.monotonic()+3;reads=[]
   while True:
    native=census();after=visible(native);reads.append({'t':time.time(),'native':native})
    expected=(len(after)==1 and after[0]!=before[0]) if i==0 else not after
    if expected or time.monotonic()>=deadline:break
    time.sleep(.05)
   time.sleep(.5)
   spool=call([SPOOL,'window','list','--pid',pid,'--json'])
   with (out/'actions.jsonl').open('a') as f:f.write(json.dumps({'i':i,'start':ts,'end':time.time(),'before':before,'after':after,'verified':expected,'action':result,'reads':reads,'spool':spool})+'\n')
   assert expected,'close did not produce expected owned fixture state'
   with markers.open('a') as f:f.write(f'close_{i}_verified\n')
   time.sleep(1)
  assert video.wait(timeout=25)==0;assert probe.wait(timeout=8)==0
  (out/'capture.json').write_text(json.dumps({'sha256':a.sha256,'daemon_pid':a.daemon_pid,'closes':2},indent=2))
  print(json.dumps({'captured':str(out),'closes':2}))
 finally:
  with a.log.open('rb') as f:f.seek(offset);(out/'daemon-slice.log').write_bytes(f.read())
  for proc in [probe,video]:
   if proc.poll() is None:proc.terminate();proc.wait(timeout=8)
