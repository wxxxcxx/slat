"""Native fullscreen round trip of known owned Ghostty group, root only."""
import argparse,hashlib,json,os,pathlib,subprocess,time
ROOT=pathlib.Path('/Users/W/.orca/workspaces/spool/cowfish');BASE=pathlib.Path(__file__).resolve().parent
SPOOL=ROOT/'target/debug/spool';PROBE=ROOT/'docs/reviews/evidence/hidden-space-layout-acceptance-2026-09-20/hiddenobs'
p=argparse.ArgumentParser();p.add_argument('name');p.add_argument('--sha256',required=True);p.add_argument('--daemon-pid',required=True,type=int);p.add_argument('--log',required=True,type=pathlib.Path);a=p.parse_args()
pid=58008;ids=[80868,80892]
def call(args):
 r=subprocess.run([str(x) for x in args],capture_output=True,text=True,timeout=25)
 if r.returncode not in (0,3):raise RuntimeError((args,r.returncode,r.stderr[:200]))
 return json.loads(r.stdout)
def census():
 d=call([PROBE,'cglist',pid]);assert d.get('ok') is True;return d
def session():return call([SPOOL,'session','inspect','--show','active','--json'])
def source_space():return call([SPOOL,'space','inspect','1','--json'])
def stage(name):
 d={'time':time.time(),'native':census(),'session':session(),'source_space':source_space(),'neighbor_inspect':call([SPOOL,'window','inspect','80897','--source','native','--json'])};(out/(name+'.json')).write_text(json.dumps(d,indent=2));return d
assert hashlib.sha256(SPOOL.read_bytes()).hexdigest()==a.sha256
rows=subprocess.run(['lsof','-p',str(a.daemon_pid)],capture_output=True,text=True,check=True).stdout.splitlines()
assert any(' txt ' in l and str(SPOOL) in l and int(l.split()[7])==SPOOL.stat().st_ino for l in rows)
d=census();shown=[w['id'] for w in d['windows'] if w['id'] in ids and w['onscreen'] and w['pid']==pid];assert len(shown)==1;wid=shown[0]
out=BASE/a.name;out.mkdir(exist_ok=False)
call([SPOOL,'window','focus',wid,'--json']);call(['orca','computer','get-app-state','--app',f'pid:{pid}','--window-id',wid,'--no-screenshot','--json']);time.sleep(1)
initial=stage('before');assert initial['source_space']['data']['state']['visible']
offset=a.log.stat().st_size;markers=out/'markers.txt';markers.write_text('capture_start\n')
with (out/'samples.jsonl').open('w') as sf,(out/'samples.err').open('w') as se,(out/'video.err').open('w') as ve:
 probe=subprocess.Popen([str(PROBE),'sample','32','120',str(out/'samples.jsonl'),f'subject:{pid}:{wid}',f'neighbor:{pid}:80897'],stdout=sf,stderr=se,env={**os.environ,'HIDDENOBS_MARKERS':str(markers)})
 video=subprocess.Popen(['/usr/sbin/screencapture','-v','-V30','-D1',str(out/'screen.mov')],stdout=subprocess.DEVNULL,stderr=ve)
 try:
  time.sleep(1.5)
  entered=False
  for i in range(2):
   ts=time.time();result=call(['orca','computer','hotkey','--app',f'pid:{pid}','--window-id',wid,'--key','Control+CmdOrCtrl+F','--no-screenshot','--json'])
   deadline=time.monotonic()+6;reads=[]
   while True:
    s=source_space();active=session();reads.append({'t':time.time(),'source_space':s,'session':active})
    visible=s['data']['state']['visible']
    verified=(not visible) if i==0 else (visible and active['data']['active']['window_id']==wid)
    if verified or time.monotonic()>=deadline:break
    time.sleep(.1)
   with (out/'actions.jsonl').open('a') as f:f.write(json.dumps({'i':i,'start':ts,'end':time.time(),'verified':verified,'action':result,'reads':reads})+'\n')
   assert verified,'fullscreen state/focus not confirmed; no further input sent'
   time.sleep(2)
   recorded=stage('hidden' if i==0 else 'restored')
   if i==0:
    assert not recorded['source_space']['data']['state']['visible'];entered=True
    time.sleep(2);stage('hidden-late')
   else:
    assert recorded['session']['data']['active']['window_id']==wid;entered=False
   with markers.open('a') as f:f.write(('entered' if i==0 else 'restored')+'\n')
  assert video.wait(timeout=35)==0;assert probe.wait(timeout=8)==0
  (out/'capture.json').write_text(json.dumps({'sha256':a.sha256,'daemon_pid':a.daemon_pid,'window_id':wid,'round_trip_verified':True},indent=2));print(json.dumps({'captured':str(out),'window':wid}))
 finally:
  with a.log.open('rb') as f:f.seek(offset);(out/'daemon-slice.log').write_bytes(f.read())
  for proc in [probe,video]:
   if proc.poll() is None:proc.terminate();proc.wait(timeout=8)
