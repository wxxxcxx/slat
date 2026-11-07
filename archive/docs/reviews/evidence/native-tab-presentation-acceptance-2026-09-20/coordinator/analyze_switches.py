import collections,datetime,json,pathlib,re,sys
base=pathlib.Path(__file__).resolve().parent
name=sys.argv[1]; ids=set(map(int,sys.argv[2:]))
p=base/name
lines=(p/'daemon-slice.log').read_text().splitlines()
pat=re.compile(r'\(\((\d+), 1, Some\(Tracked\((\d+v\d+)\)\)\), Some\((\d+)\), Rect \{ x: ([^,]+), y: ([^,]+), width: ([^,]+), height: ([^}]+) \}, ([^)]+)\)')
bar=[]; overlay=[]; withdrawn=[]; switches=[]
for line in lines:
 if 'bar_presentation ' in line:
  rows=[{'space':int(m[0]),'key':m[1],'id':int(m[2]),'rect':list(map(float,m[3:7])),'opacity':float(m[7])} for m in pat.findall(line)]
  chosen=[r for r in rows if r['id'] in ids]
  bar.append({'time':line.split()[0],'event':re.search(r'event="([^"]+)"',line)[1],'entered':int(re.search(r'entered=(\d+)',line)[1]),'left':int(re.search(r'left=(\d+)',line)[1]),'subject':chosen,'space_1_count':sum(r['space']==1 for r in rows)})
 if 'overlay_target space_id=1 ' in line:
  m=re.search(r'window_id=(\d+) entity=(\d+v\d+) source=(\w+) frame=(.*)',line)
  overlay.append({'time':line.split()[0],'id':int(m[1]),'key':m[2],'source':m[3],'frame':m[4]})
 if 'overlay_target_withdrawn space_id=1' in line:withdrawn.append(line)
 if 'rebound native target from Space handover' in line:switches.append(line)
samples=[d for l in (p/'samples.jsonl').open() if (d:=json.loads(l)).get('kind')=='sample']
frames=collections.defaultdict(set); focus=set(); unknown=0
for s in samples:
 if s.get('sys',{}).get('cg_ok'):focus.add(s['sys'].get('cg'))
 for t in s['targets']:
  c=t.get('cg');unknown+=int(t.get('bounds_ok') is not True)
  if t.get('bounds_ok') and c and c.get('onscreen'):frames[t['label']].add(tuple(c[k] for k in ['x','y','w','h']))
keys={r['key'] for b in bar for r in b['subject']}; rects={tuple(r['rect']) for b in bar for r in b['subject']}; opacity={r['opacity'] for b in bar for r in b['subject']}
out={'run':name,'bar_frames':len(bar),'bar_subject_keys':sorted(keys),'bar_subject_rects':sorted(rects),'bar_subject_opacity':sorted(opacity),'bar_events':dict(collections.Counter(b['event'] for b in bar)),'bar_insert_delete_frames':sum(b['entered']!=0 or b['left']!=0 for b in bar),'bar_wrong_subject_count':sum(len(b['subject'])!=1 for b in bar),'space_1_counts':sorted({b['space_1_count'] for b in bar}),'overlay_observations':len(overlay),'overlay_keys':sorted({o['key'] for o in overlay}),'overlay_frames':sorted({o['frame'] for o in overlay}),'overlay_sources':dict(collections.Counter(o['source'] for o in overlay)),'overlay_withdrawn':len(withdrawn),'space_handover_rebinds':len(switches),'native_samples':len(samples),'native_max_gap_ms':max((b['t']-a['t'])*1000 for a,b in zip(samples,samples[1:])),'native_visible_frames':{k:sorted(v) for k,v in frames.items()},'native_unconfirmed_bounds_count':unknown,'native_focus_ids':sorted(focus)}
out['trace_continuity_pass']=bool(bar and overlay) and len(keys)==1 and len(rects)==1 and opacity=={1.0} and not out['bar_wrong_subject_count'] and not out['bar_insert_delete_frames'] and len(out['space_1_counts'])==1 and not withdrawn and len(out['overlay_keys'])==1 and len(out['overlay_frames'])==1
(p/'analysis.json').write_text(json.dumps(out,indent=2)+'\n');(p/'bar-frames.json').write_text(json.dumps(bar,indent=2)+'\n');print(json.dumps(out,indent=2))
