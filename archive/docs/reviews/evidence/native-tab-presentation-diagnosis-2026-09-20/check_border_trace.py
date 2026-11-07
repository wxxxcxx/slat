#!/usr/bin/env python3
"""Check a supplied known surface-switch interval, not infer tab identity."""
import sys,re,json,datetime
from pathlib import Path
p=Path(sys.argv[1]);ids=set(map(int,sys.argv[2:]));last=None;empty=None;fail=[];trace=[]
for raw in p.open():
 line=re.sub(r'\x1b\[[0-9;]*m','',raw).strip()
 if 'overlay_targets' not in line:continue
 m=re.search(r'frames=\[\(1, Some\((\d+)\), Some\((CGRect .*?)\)\)\]',line)
 t=datetime.datetime.fromisoformat(line.split()[0].replace('Z','+00:00'))
 if m:
  wid=int(m[1])
  if wid not in ids:last=None;empty=None;continue
  now=(wid,m[2],t)
  if last and empty and wid!=last[0] and m[2]==last[1]:
   fail.append({'old':last[0],'new':wid,'empty_at':empty.isoformat(),'restored_at':t.isoformat(),'gap_ms':(t-empty).total_seconds()*1000,'unchanged_rect':m[2]})
  last=now;empty=None;trace.append(line)
 elif 'frames=[(1, None, None)]' in line and last:
  empty=empty or t;trace.append(line)
print(json.dumps({'result':'FAIL' if fail else 'NO_MATCH','border_discontinuities':fail},indent=2))
Path(__file__).with_name('overlay-trace-'+'-'.join(map(str,sorted(ids)))+'.log').write_text('\n'.join(trace)+'\n')
sys.exit(1 if fail else 2)
