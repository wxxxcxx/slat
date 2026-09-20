"""Root acceptance checks; run only after worker source freeze."""
import hashlib,json,pathlib,subprocess,time,sys
root=pathlib.Path('/Users/W/.orca/workspaces/spool/cowfish')
base=pathlib.Path(__file__).resolve().parent
out=base/sys.argv[1];out.mkdir(exist_ok=False)
def source():
 paths=[*root.glob('src/**/*.rs'),*root.glob('crates/**/*.rs'),root/'Cargo.toml',*root.glob('crates/*/Cargo.toml'),root/'Cargo.lock']
 return {str(p.relative_to(root)):hashlib.sha256(p.read_bytes()).hexdigest() for p in sorted(set(paths)) if 'target' not in p.parts}
initial=source();(out/'source-before.json').write_text(json.dumps(initial,indent=2))
results=[]
for name,argv in [('fmt',['cargo','fmt','--check']),('workspace-tests',['cargo','test','--workspace']),('clippy',['cargo','clippy','--workspace','--all-targets']),('build',['cargo','build','-p','spool'])]:
 start=time.time()
 with (out/(name+'.log')).open('w') as f:r=subprocess.run(argv,cwd=root,stdout=f,stderr=subprocess.STDOUT)
 row={'name':name,'argv':argv,'exit':r.returncode,'seconds':time.time()-start};results.append(row);print(json.dumps(row),flush=True)
 (out/'results.json').write_text(json.dumps(results,indent=2))
 if r.returncode:sys.exit(r.returncode)
final=source();(out/'source-after.json').write_text(json.dumps(final,indent=2));assert initial==final,'source changed during acceptance checks'
binary=root/'target/debug/spool'
manifest={'sha256':hashlib.sha256(binary.read_bytes()).hexdigest(),'inode':binary.stat().st_ino,'source_stable':True,'verified_at':time.time()}
(out/'binary.json').write_text(json.dumps(manifest,indent=2));print(json.dumps(manifest),flush=True)
