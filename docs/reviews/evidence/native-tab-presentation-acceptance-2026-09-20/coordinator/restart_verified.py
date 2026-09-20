"""Root-only restart of an exact verified owned daemon image."""
import json,pathlib,subprocess,os,signal,time,hashlib,sys
base=pathlib.Path(__file__).resolve().parent
root=base.parents[4]
binary=root/'target/debug/spool'
old=json.loads((base/sys.argv[1]).read_text());new=json.loads((base/sys.argv[2]/'binary.json').read_text())
pid=old.get('pid',old.get('daemon_pid'))
assert pid and hashlib.sha256(binary.read_bytes()).hexdigest()==new['sha256']
command=subprocess.check_output(['ps','-p',str(pid),'-o','command='],text=True).strip()
assert command==str(binary)+' service run',command
rows=subprocess.check_output(['lsof','-p',str(pid)],text=True).splitlines()
assert any(' txt ' in l and str(binary) in l and int(l.split()[7])==old['inode'] for l in rows)
os.kill(pid,signal.SIGTERM)
for i in range(100):
 try:os.kill(pid,0)
 except ProcessLookupError:break
 time.sleep(.05)
else:raise RuntimeError('old daemon not gone')
name=sys.argv[3]
with (base/(name+'.log')).open('x') as log:
 p=subprocess.Popen([str(binary),'service','run'],stdin=subprocess.DEVNULL,stdout=log,stderr=log,start_new_session=True,env={**os.environ,'NO_COLOR':'1','RUST_LOG':'info,spool::presentation_diagnostics=debug,spool::focus_diagnostics=debug,spool::ecs::handover=debug,spool::platform::notify=debug'})
 time.sleep(2)
 assert p.poll() is None
manifest={**new,'pid':p.pid,'command':str(binary)+' service run','log':str(base/(name+'.log'))}
(base/(name+'.json')).write_text(json.dumps(manifest,indent=2))
print(json.dumps(manifest))
