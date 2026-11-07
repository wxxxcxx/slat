import importlib.util, pathlib, time, json
p=pathlib.Path('/Users/W/.orca/workspaces/spool/cowfish/docs/reviews/evidence/hidden-space-layout-acceptance-2026-09-20/acceptance.py')
s=importlib.util.spec_from_file_location('acceptance',p);a=importlib.util.module_from_spec(s);s.loader.exec_module(a)
# Runs 1/2 never entered fullscreen (probe argv failure / unfocused shortcut).
# This is the single corrected live round trip, retaining both failed records.
a.MAX_ROUNDS=3
original_launch=a.launch_fixture
owned={}
def launch(label):
 f=original_launch(label);owned[label]=f
 wid=a.pick_fixture_window(f)
 ok,doc,_=a.spool('window','focus',str(wid),'--json')
 assert doc.get('status')=='accepted',doc
 time.sleep(1)
 if label=='B':
  awid=a.pick_fixture_window(owned['A'])
  ok,doc,_=a.spool('window','focus',str(awid),'--json');assert doc.get('status')=='accepted',doc
  time.sleep(1)
 return f
a.launch_fixture=launch
def fullscreen(pid,wid):
 ok,doc,_=a.spool('window','focus',str(wid),'--json');assert doc.get('status')=='accepted',doc
 time.sleep(0.5)
 r=a.sh(['orca','computer','hotkey','--app',f'pid:{pid}','--key','Ctrl+Cmd+F','--window-id',str(wid),'--no-screenshot','--json'],timeout=30)
 d=json.loads(r.stdout);assert d.get('ok'),d
 return d
a.hotkey_fullscreen=fullscreen
raise SystemExit(a.cmd_run(3))
