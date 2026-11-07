"""Check a known fixed border segment in continuous video, never infer identity.
Coordinates are video pixels. Choose/inspect crop from native frame + screenshot.
"""
import argparse,collections,json,pathlib,subprocess
p=argparse.ArgumentParser();p.add_argument('run');p.add_argument('--crop',required=True,help='w:h:x:y');a=p.parse_args()
base=pathlib.Path(__file__).resolve().parent/a.run
w,h,x,y=map(int,a.crop.split(':')); size=w*h*3
proc=subprocess.Popen(['ffmpeg','-v','error','-i',str(base/'screen.mov'),'-vf','crop='+a.crop,'-f','rawvideo','-pix_fmt','rgb24','-'],stdout=subprocess.PIPE)
counts=[]
while True:
 b=proc.stdout.read(size)
 if not b:break
 if len(b)!=size:raise RuntimeError('partial decoded video frame')
 counts.append(sum(b[j+2]>150 and b[j+2]>b[j]*1.3 and b[j+1]>75 for j in range(0,size,3)))
if proc.wait()!=0 or not counts:raise RuntimeError('decode failed or empty')
zero=[i for i,c in enumerate(counts) if c==0]
groups=[]
for _,g in __import__('itertools').groupby(enumerate(zero),lambda t:t[1]-t[0]):
 rows=[v for _,v in g];groups.append([rows[0],rows[-1]])
out={'method':'All decoded video frames; fixed verified border segment, blue threshold B>150,B>1.3R,G>75. This measures this segment only, not full border geometry.','crop':a.crop,'frames':len(counts),'minimum_blue_pixels':min(counts),'maximum_blue_pixels':max(counts),'zero_blue_ranges':groups,'counts':counts}
(base/'border-pixels.json').write_text(json.dumps(out,indent=2)+'\n');print(json.dumps({k:v for k,v in out.items() if k!='counts'}))
